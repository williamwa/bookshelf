//! Rebuild `library.db` from the `metadata.opf` sidecars (F-212).
//!
//! When `library.db` is lost or corrupt, [`restore`] walks `books/*` and
//! `trash/*`, reads each `metadata.opf` (written by [`crate::opf::render`]
//! after every metadata change), checks the files it lists against the disk
//! and writes a **new** database. The old one (with its `-wal`/`-shm`) is
//! moved to `.bookshelf/backup/library-<ts>.db`, never deleted.
//!
//! What the OPF carries: uuid, title, title sort, authors (+ sort names),
//! series (all, with index), tags, languages, identifiers, publisher, pubdate,
//! description, rating, added/modified times, files (format, name, size,
//! sha256, role), cover. What it does not: shelves, custom fields, field locks,
//! Calibre links, edit history, jobs. Those are copied from the old database
//! table by table (matched on book uuid) when it is still readable; a table
//! that cannot be read is reported and skipped.
//!
//! The library uuid comes from the old database, else `.bookshelf/library-id`
//! (kept by [`crate::Library::open`]), else a new one is made (reported: the
//! app then sees a different library and reading data keyed by the old id
//! will not follow).

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use rusqlite::{params, Connection, OptionalExtension, Transaction};
use serde::Serialize;

use crate::extract::{attr, walk_xml};
use crate::{fsx, import, now_ms, opf, schema, short_id, BOOKS, DB_NAME, LIBRARY_ID, META_DIR, TRASH};

#[derive(Clone, Debug, Default, Serialize)]
pub struct RestoreReport {
    pub books: usize,
    pub trashed: usize,
    /// Book directories without a readable metadata.opf (rebuilt from the files: title from the folder name).
    pub without_opf: Vec<String>,
    /// Files listed in an OPF but missing on disk (dropped).
    pub missing_files: Vec<String>,
    /// Files on disk not in the OPF (added, re-hashed) or with another size (re-hashed).
    pub rehashed_files: Vec<String>,
    /// Directories whose uuid was already taken by another folder (got a new uuid).
    pub duplicate_uuids: Vec<String>,
    /// Directories with no book file at all, or half-imported (left alone, not in the new DB).
    pub skipped: Vec<String>,
    /// The same directories with the reason: `no_book_file` | `half_imported`.
    pub skips: Vec<SkipReason>,
    /// Tables copied from the old database: (table, rows).
    pub salvaged: Vec<(String, usize)>,
    /// Tables that could not be copied: (table, error).
    pub salvage_failed: Vec<(String, String)>,
    pub library_uuid: String,
    /// The library uuid could not be recovered; a new one was made.
    pub new_uuid: bool,
    /// Where the old library.db went (None: there was none).
    pub backup: Option<String>,
    pub ms: f64,
}

/// A book directory that did not become a book, and why.
#[derive(Clone, Debug, Serialize)]
pub struct SkipReason {
    /// Library-relative path (`books/<dir>` or `trash/<dir>`).
    pub path: String,
    /// `no_book_file` (no file of a known format) | `half_imported` (an import that never committed).
    pub reason: &'static str,
}

/// The library uuid kept outside the database (`.bookshelf/library-id`, written by [`crate::Library::open`]).
pub fn saved_uuid(root: &Path) -> Option<String> {
    std::fs::read_to_string(root.join(META_DIR).join(LIBRARY_ID)).ok().map(|s| s.trim().to_string()).filter(|s| uuid::Uuid::parse_str(s).is_ok())
}

/// `root` is a Bookshelf library folder (`.bookshelf/` and `books/`) whose
/// `library.db` cannot be used: missing, empty or unreadable. Returns the
/// doctor's detail for it (`E:DB_MISSING` or the SQLite error), else None.
/// Read-only. These are the libraries [`restore`] can bring back.
pub fn db_problem(root: &Path) -> Option<String> {
    if !root.join(META_DIR).is_dir() || !root.join(BOOKS).is_dir() {
        return None;
    }
    let rep = crate::doctor::examine(root, false).ok()?;
    rep.issues.into_iter().find(|i| i.kind == "db_unreadable").map(|i| i.detail)
}

/// A book directory read back into a [`opf::BookFull`] (`id` 0, not inserted).
pub(crate) struct DirBook {
    pub full: opf::BookFull,
    pub from_opf: bool,
    pub missing: Vec<String>,
    pub rehashed: Vec<String>,
    pub cover: Option<(u32, u32)>,
}

/// Fields of our own OPF that [`crate::extract::parse_opf`] does not keep.
#[derive(Default)]
struct OwnOpf {
    uuid: Option<String>,
    title_sort: Option<String>,
    rating: i64,
    added: Option<i64>,
    modified: Option<i64>,
    files: Vec<opf::FileRec>,
    author_sorts: Vec<(String, String)>,
    identifiers: Vec<(String, String)>,
}

fn own_opf(xml: &str) -> OwnOpf {
    let mut o = OwnOpf::default();
    walk_xml(xml, |n, a, t| match n {
        "identifier" => {
            if attr(a, "id") == Some("uuid_id") {
                o.uuid = Some(t.trim().trim_start_matches("urn:uuid:").to_string()).filter(|s| !s.is_empty());
            } else if let Some((k, v)) = match attr(a, "scheme") {
                // we wrote it: keep any scheme as is (the import filter would drop e.g. url:)
                Some(k) if !k.trim().is_empty() && !t.trim().is_empty() => Some((k.trim().to_lowercase(), t.trim().to_string())),
                _ => crate::extract::norm_identifier(None, t),
            } {
                if !o.identifiers.iter().any(|(x, _)| *x == k) {
                    o.identifiers.push((k, v));
                }
            }
        }
        "creator" if !t.is_empty() => {
            if let Some(fa) = attr(a, "file-as") {
                o.author_sorts.push((t.to_string(), fa.to_string()));
            }
        }
        "meta" => {
            let c = attr(a, "content").unwrap_or("");
            match attr(a, "name").unwrap_or("") {
                "calibre:title_sort" => o.title_sort = Some(c.to_string()),
                "calibre:rating" => o.rating = c.trim().parse::<f64>().map(|x| x.round() as i64).unwrap_or(0).clamp(0, 10),
                "bookshelf:added" => o.added = c.trim().parse().ok(),
                "bookshelf:modified" => o.modified = c.trim().parse().ok(),
                "bookshelf:file" => {
                    if let Ok(f) = serde_json::from_str::<opf::FileRec>(c) {
                        o.files.push(f);
                    }
                }
                _ => {}
            }
        }
        _ => {}
    });
    o
}

fn mtime_ms(p: &Path) -> Option<i64> {
    let m = std::fs::metadata(p).ok()?.modified().ok()?;
    Some(m.duration_since(std::time::UNIX_EPOCH).ok()?.as_millis() as i64)
}

/// Read the book directory `root/rel` (`rel` = `books/<dir>` or `trash/<dir>`).
/// `None` when it holds no book file at all.
pub(crate) fn read_dir_book(root: &Path, rel: &str) -> Option<DirBook> {
    let dir = root.join(rel);
    let name = rel.rsplit('/').next().unwrap_or(rel).to_string();
    let opf_path = dir.join("metadata.opf");
    let xml = std::fs::read(&opf_path).ok().map(|b| String::from_utf8_lossy(&b).into_owned());
    let parsed = xml.as_deref().map(|x| (crate::extract::parse_opf(x), own_opf(x))).filter(|(m, _)| m.title.is_some());
    let from_opf = parsed.is_some();
    let (m, o) = parsed.unwrap_or_default();
    let mut missing = Vec::new();
    let mut rehashed = Vec::new();
    // files: the OPF list, checked against the disk, plus unlisted book files on disk
    let mut files: Vec<opf::FileRec> = Vec::new();
    for f in o.files {
        let p = dir.join(&f.name);
        if f.name.contains('/') || f.name.contains("..") {
            continue;
        }
        match std::fs::metadata(&p) {
            Ok(md) if md.is_file() => {
                if md.len() as i64 == f.size && f.sha256.len() == 64 {
                    files.push(f);
                } else {
                    let sha = fsx::sha256_file(&p).unwrap_or_default();
                    rehashed.push(format!("{rel}/{}", f.name));
                    files.push(opf::FileRec { size: md.len() as i64, sha256: sha, ..f });
                }
            }
            _ => missing.push(format!("{rel}/{}", f.name)),
        }
    }
    let mut extra: Vec<String> = std::fs::read_dir(&dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| e.file_type().map(|t| t.is_file()).unwrap_or(false))
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .filter(|n| !n.starts_with('.') && !n.ends_with(".part") && import::format_of(n).is_some() && !files.iter().any(|f| f.name == *n))
        .collect();
    extra.sort();
    for n in extra {
        let p = dir.join(&n);
        let Ok(md) = std::fs::metadata(&p) else { continue };
        let Ok(sha) = fsx::sha256_file(&p) else { continue };
        let fmt = import::format_of(&n).map(|f| f.0).unwrap_or("TXT");
        rehashed.push(format!("{rel}/{n}"));
        files.push(opf::FileRec { format: fmt.into(), name: n, size: md.len() as i64, sha256: sha, role: "original".into() });
    }
    if files.is_empty() {
        return None;
    }
    let cover = image::ImageReader::open(dir.join("cover.jpg")).ok().and_then(|r| r.with_guessed_format().ok()).and_then(|r| r.into_dimensions().ok()).filter(|(w, h)| *w > 0 && *h > 0);
    // a folder named `<short id> <title head>` (trash: possibly `… (2)`)
    let base = strip_dup_suffix(&name);
    let (sid, head) = match base.split_once(' ') {
        Some((s, h)) if s.len() == 8 && s.chars().all(|c| c.is_ascii_alphanumeric()) => (Some(s.to_string()), h.to_string()),
        _ => (None, base.to_string()),
    };
    let title = m.title.clone().unwrap_or_else(|| if head.trim().is_empty() { name.clone() } else { head.clone() });
    let authors: Vec<(String, String)> = m
        .authors
        .iter()
        .map(|a| {
            let sort = o.author_sorts.iter().find(|(n, _)| n == a).map(|x| x.1.clone()).filter(|s| !s.is_empty()).unwrap_or_else(|| bs_calibre::folder::author_sort(a));
            (a.clone(), sort)
        })
        .collect();
    let dir_mtime = mtime_ms(&dir).unwrap_or_else(now_ms);
    let full = opf::BookFull {
        uuid: o.uuid.clone().unwrap_or_default(),
        short_id: sid.unwrap_or_default(),
        path: format!("{BOOKS}/{base}"),
        title_sort: o.title_sort.clone().filter(|s| !s.is_empty()).unwrap_or_else(|| import::title_sort(&title)),
        title,
        author_sort: authors.iter().map(|a| a.1.clone()).collect::<Vec<_>>().join(" & "),
        authors,
        series: m.series.iter().map(|(s, i)| (s.clone(), i.unwrap_or(1.0))).collect(),
        tags: m.tags.clone(),
        languages: m.languages.clone(),
        identifiers: if from_opf { o.identifiers } else { vec![] },
        publisher: m.publisher.clone(),
        pubdate: m.pubdate.clone(),
        description: m.description.clone(),
        rating: o.rating,
        added_at: o.added.unwrap_or(dir_mtime),
        modified_at: o.modified.or(o.added).unwrap_or(dir_mtime),
        deleted: rel.starts_with(TRASH),
        trash_path: rel.starts_with(TRASH).then(|| rel.to_string()),
        files,
        has_cover: cover.is_some(),
        ..Default::default()
    };
    Some(DirBook { full, from_opf, missing, rehashed, cover })
}

/// `name (2)` → `name` (trash de-duplication suffix).
fn strip_dup_suffix(n: &str) -> &str {
    if let Some(i) = n.rfind(" (") {
        let tail = &n[i + 2..];
        if tail.ends_with(')') && tail.len() > 1 && tail[..tail.len() - 1].chars().all(|c| c.is_ascii_digit()) {
            return &n[..i];
        }
    }
    n
}

/// Insert a book read back from its directory. `b.uuid`/`b.short_id` must be
/// set and unused. Returns the new row id.
pub(crate) fn insert_full(tx: &Transaction, b: &opf::BookFull, cover: Option<(u32, u32)>, device: &str) -> Result<i64> {
    let now = now_ms();
    tx.execute(
        "INSERT INTO book(uuid, short_id, path, title, title_sort, author_sort, description, publisher, pubdate, rating,
                          added_at, modified_at, updated_at, origin_device, deleted, deleted_at, trash_path)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17)",
        params![
            b.uuid, b.short_id, b.path, b.title, b.title_sort, b.author_sort, b.description, b.publisher, b.pubdate, b.rating,
            b.added_at, b.modified_at, now, device, b.deleted as i64, b.deleted.then_some(now), b.trash_path
        ],
    )?;
    let id = tx.last_insert_rowid();
    crate::edit::set_authors(tx, id, &b.authors.iter().map(|a| a.0.clone()).collect::<Vec<_>>(), device, b.added_at)?;
    // keep the sort names the OPF recorded (set_authors computes them only for new authors)
    for (name, sort) in &b.authors {
        tx.execute("UPDATE author SET sort_name=?2 WHERE name=?1", params![name, sort])?;
    }
    crate::edit::set_series(tx, id, &b.series, device, b.added_at)?;
    crate::edit::set_tags(tx, id, &b.tags, device, b.added_at)?;
    crate::edit::set_languages(tx, id, &b.languages)?;
    crate::edit::set_identifiers(tx, id, &b.identifiers)?;
    for f in &b.files {
        let role = if f.role == "derived" { "derived" } else { "original" };
        tx.execute(
            "INSERT INTO file(uuid, book_id, format, name, size, sha256, role, updated_at, origin_device) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
            params![crate::new_uuid(), id, f.format, f.name, f.size, f.sha256, role, now, device],
        )?;
    }
    if let Some((w, h)) = cover {
        tx.execute("INSERT INTO cover(book_id, name, w, h, source, updated_at) VALUES (?1, 'cover.jpg', ?2, ?3, 'restored', ?4)", params![id, w, h, now])?;
    }
    Ok(id)
}

/// Make `b.uuid` and `b.short_id` unique against `tx` (and each other).
pub(crate) fn assign_ids(tx: &Transaction, b: &mut opf::BookFull) -> Result<bool> {
    let taken = |col: &str, v: &str| -> Result<bool> { Ok(tx.query_row(&format!("SELECT 1 FROM book WHERE {col}=?"), [v], |_| Ok(())).optional()?.is_some()) };
    let mut dup = false;
    if b.uuid.is_empty() || taken("uuid", &b.uuid)? {
        dup = !b.uuid.is_empty();
        b.uuid = crate::new_uuid();
    }
    if b.short_id.is_empty() || taken("short_id", &b.short_id)? {
        b.short_id = short_id(&b.uuid);
        while taken("short_id", &b.short_id)? {
            b.short_id = short_id(&crate::new_uuid());
        }
    }
    Ok(dup)
}

/// Rebuild `<root>/library.db` from the sidecars. Takes the library lock
/// (fails if the library is open). See the module docs.
pub fn restore(root: &Path) -> Result<RestoreReport> {
    restore_with(root, &|_, _, _| {})
}

/// [`restore`] with progress: `progress(done, total, current folder)` once
/// before the first book folder and after each one.
pub fn restore_with(root: &Path, progress: &dyn Fn(usize, usize, &str)) -> Result<RestoreReport> {
    let t0 = std::time::Instant::now();
    anyhow::ensure!(root.join(BOOKS).is_dir(), "{} has no books/ folder; not a Bookshelf library", root.display());
    std::fs::create_dir_all(root.join(META_DIR))?;
    let _lock = crate::take_lock(root)?;
    let mut rep = RestoreReport::default();
    let old = root.join(DB_NAME);
    let ts = now_ms();
    let new = root.join(META_DIR).join(format!("restore-{ts}.db"));
    let _ = std::fs::remove_file(&new);
    let mut c = crate::open_conn(&new, crate::Durability::Full)?;
    schema::migrate(&mut c)?;
    // the old DB's identity, when readable
    let old_meta: HashMap<String, String> = if old.exists() {
        (|| -> Result<HashMap<String, String>> {
            let o = Connection::open_with_flags(&old, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)?;
            let mut s = o.prepare("SELECT key, value FROM meta")?;
            let v = s.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<rusqlite::Result<_>>()?;
            Ok(v)
        })()
        .unwrap_or_default()
    } else {
        HashMap::new()
    };
    let lib_uuid = match old_meta.get("library_uuid").cloned().or_else(|| saved_uuid(root)) {
        Some(u) => u,
        None => {
            rep.new_uuid = true;
            crate::new_uuid()
        }
    };
    let device = old_meta.get("device_id").cloned().unwrap_or_else(crate::new_uuid);
    let created = old_meta.get("created_at").cloned().unwrap_or_else(|| ts.to_string());
    c.execute(
        "INSERT OR REPLACE INTO meta(key, value) VALUES ('library_uuid', ?1), ('created_at', ?2), ('device_id', ?3), ('restored_at', ?4)",
        params![lib_uuid, created, device, ts.to_string()],
    )?;
    rep.library_uuid = lib_uuid.clone();
    // every book folder, live then trashed, in name order
    let mut rels: Vec<String> = Vec::new();
    for top in [BOOKS, TRASH] {
        let mut v: Vec<String> = std::fs::read_dir(root.join(top))
            .into_iter()
            .flatten()
            .flatten()
            .filter(|e| e.file_type().map(|t| t.is_dir()).unwrap_or(false))
            .map(|e| format!("{top}/{}", e.file_name().to_string_lossy()))
            .collect();
        v.sort();
        rels.extend(v);
    }
    {
        let tx = c.transaction()?;
        let total = rels.len();
        progress(0, total, "");
        for (k, rel) in rels.iter().enumerate() {
            progress(k, total, rel);
            // half-imported folders (never committed) are not books
            if root.join(rel).join(crate::IMPORT_MARKER).exists() {
                rep.skipped.push(rel.clone());
                rep.skips.push(SkipReason { path: rel.clone(), reason: "half_imported" });
                continue;
            }
            let Some(mut d) = read_dir_book(root, rel) else {
                rep.skipped.push(rel.clone());
                rep.skips.push(SkipReason { path: rel.clone(), reason: "no_book_file" });
                continue;
            };
            if !d.from_opf {
                rep.without_opf.push(rel.clone());
            }
            if assign_ids(&tx, &mut d.full)? {
                rep.duplicate_uuids.push(rel.clone());
            }
            if !d.full.deleted {
                d.full.path = rel.clone();
            }
            insert_full(&tx, &d.full, d.cover, &device)?;
            rep.missing_files.extend(d.missing);
            rep.rehashed_files.extend(d.rehashed);
            if d.full.deleted {
                rep.trashed += 1;
            } else {
                rep.books += 1;
            }
        }
        tx.commit()?;
        progress(total, total, "");
    }
    if old.exists() {
        salvage(&c, &old, &mut rep);
    }
    // a self-contained file: no -wal left next to the new DB
    c.pragma_update(None, "wal_checkpoint", "TRUNCATE").ok();
    c.pragma_update(None, "journal_mode", "DELETE")?;
    drop(c);
    // swap: old → backup (with its WAL), new → library.db
    let backup = root.join(META_DIR).join("backup");
    std::fs::create_dir_all(&backup)?;
    if old.exists() {
        let b = backup.join(format!("library-{ts}.db"));
        std::fs::rename(&old, &b).with_context(|| format!("move {} aside", old.display()))?;
        rep.backup = Some(b.strip_prefix(root).unwrap_or(&b).to_string_lossy().into_owned());
    }
    for x in ["-wal", "-shm"] {
        let p = PathBuf::from(format!("{}{x}", old.display()));
        if p.exists() {
            let _ = std::fs::rename(&p, backup.join(format!("library-{ts}.db{x}")));
        }
    }
    std::fs::rename(&new, &old).with_context(|| format!("move new database into {}", old.display()))?;
    for d in [TRASH, "cache"] {
        std::fs::create_dir_all(root.join(d))?;
    }
    fsx::write_atomic(&root.join(META_DIR).join(LIBRARY_ID), lib_uuid.as_bytes())?;
    fsx::fsync_dir(root);
    rep.ms = t0.elapsed().as_secs_f64() * 1000.0;
    Ok(rep)
}

/// Tables not in the OPF, copied from the old DB where readable. Book-keyed
/// rows follow the book uuid; the others keep their ids.
const SALVAGE: &[(&str, Option<&str>)] = &[
    ("custom_field", None),
    ("custom_value", Some("book_id")),
    ("shelf", None),
    ("shelf_book", Some("book_id")),
    ("field_lock", Some("book_id")),
    ("calibre_source", Some("book_id")),
    ("calibre_shelf", None),
    ("calibre_annotation", Some("book_id")),
];

fn salvage(c: &Connection, old: &Path, rep: &mut RestoreReport) {
    let uri = format!("file:{}?mode=ro", old.display().to_string().replace('?', "%3f").replace('#', "%23"));
    if let Err(e) = c.execute("ATTACH DATABASE ?1 AS old", [&uri]) {
        rep.salvage_failed.push(("*".into(), e.to_string()));
        return;
    }
    let cols = |db: &str, t: &str| -> Vec<String> {
        c.prepare(&format!("PRAGMA {db}.table_info({t})"))
            .and_then(|mut s| s.query_map([], |r| r.get::<_, String>(1))?.collect::<rusqlite::Result<Vec<_>>>())
            .unwrap_or_default()
    };
    // shelves keep their builtin markers; drop seeded ones of the new DB (none yet) to avoid clashes
    for (t, key) in SALVAGE {
        let new_cols: HashSet<String> = cols("main", t).into_iter().collect();
        let both: Vec<String> = cols("old", t).into_iter().filter(|x| new_cols.contains(x)).collect();
        if both.is_empty() {
            continue;
        }
        let list = both.join(", ");
        let sel = both.iter().map(|x| if Some(x.as_str()) == *key { "nb.id".to_string() } else { format!("t.{x}") }).collect::<Vec<_>>().join(", ");
        let sql = match key {
            Some(k) => format!(
                "INSERT OR IGNORE INTO main.{t}({list}) SELECT {sel} FROM old.{t} t JOIN old.book ob ON ob.id=t.{k} JOIN main.book nb ON nb.uuid=ob.uuid"
            ),
            None => format!("INSERT OR IGNORE INTO main.{t}({list}) SELECT {sel} FROM old.{t} t"),
        };
        let r = (|| -> rusqlite::Result<usize> {
            c.execute_batch("SAVEPOINT s")?;
            match c.execute(&sql, []) {
                Ok(n) => {
                    c.execute_batch("RELEASE s")?;
                    Ok(n)
                }
                Err(e) => {
                    let _ = c.execute_batch("ROLLBACK TO s; RELEASE s");
                    Err(e)
                }
            }
        })();
        match r {
            Ok(n) => rep.salvaged.push((t.to_string(), n)),
            Err(e) => rep.salvage_failed.push((t.to_string(), e.to_string())),
        }
    }
    // rows pointing at fields/shelves whose own row was lost
    let _ = c.execute_batch(
        "DELETE FROM custom_value WHERE field_id NOT IN (SELECT id FROM custom_field);
         DELETE FROM shelf_book WHERE shelf_id NOT IN (SELECT id FROM shelf);
         DELETE FROM calibre_shelf WHERE shelf_id NOT IN (SELECT id FROM shelf);",
    );
    let _ = c.execute("DETACH DATABASE old", []);
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn dup_suffix() {
        assert_eq!(strip_dup_suffix("abc x (2)"), "abc x");
        assert_eq!(strip_dup_suffix("abc (x)"), "abc (x)");
        assert_eq!(strip_dup_suffix("abc"), "abc");
    }
    #[test]
    fn own_fields() {
        let b = opf::BookFull {
            uuid: "0190-x".into(),
            title: "T".into(),
            title_sort: "T, The".into(),
            rating: 8,
            added_at: 5,
            modified_at: 7,
            identifiers: vec![("uuid".into(), "other".into()), ("isbn".into(), "9787536692930".into())],
            authors: vec![("A B".into(), "B, A".into())],
            files: vec![opf::FileRec { format: "EPUB".into(), name: "a.epub".into(), size: 3, sha256: "x".into(), role: "original".into() }],
            ..Default::default()
        };
        let o = own_opf(&opf::render(&b));
        assert_eq!(o.uuid.as_deref(), Some("0190-x"));
        assert_eq!((o.title_sort.as_deref(), o.rating, o.added, o.modified), (Some("T, The"), 8, Some(5), Some(7)));
        assert_eq!(o.identifiers, b.identifiers);
        assert_eq!(o.author_sorts, vec![("A B".to_string(), "B, A".to_string())]);
        assert_eq!(o.files.len(), 1);
    }
}
