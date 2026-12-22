//! Library doctor (F-212): find what is out of step between `library.db` and
//! the folder, and offer explicit, safe fixes.
//!
//! [`examine`] only reads (a read-only connection; works whether or not the
//! library is open). Each [`Issue`] has a stable `id` and at most one fix;
//! [`crate::Library::doctor_fix`] applies the fixes the user picked, after
//! re-examining, and appends one JSON line per fix to
//! `.bookshelf/reports/doctor-<ts>.jsonl`.
//!
//! Fixes never delete a user's file: what does not belong is moved to
//! `.bookshelf/orphans/<ts>/…`. Only our own leftovers are deleted (`.part`
//! files, stray import markers, staging/tmp, folders of books whose trash was
//! already emptied).
//!
//! | kind | what | fix |
//! |---|---|---|
//! | `db_unreadable` | library.db cannot be opened / fails `quick_check` / has no `meta` | `restore` (rebuild from OPF; done by [`crate::restore`], not here) |
//! | `schema_newer` | DB from a newer app | — (update the app) |
//! | `schema_older` | DB not yet migrated | — (opening migrates it) |
//! | `missing_table` | a table/index of the current schema is missing | `create` |
//! | `dangling_rows` | `PRAGMA foreign_key_check` rows (per table) | `drop_rows` |
//! | `missing_dir` | live book whose folder is gone | `relink` (folder found by its OPF uuid) or `forget` |
//! | `missing_file` | live file row whose file is gone | `drop_file` (or `forget` if it was the last one) |
//! | `size_mismatch` / `hash_mismatch` (deep) | file differs from the DB | `accept` (re-hash, take the disk version) |
//! | `orphan_dir` | folder in books/ no book points to | `adopt` (has a metadata.opf with an unknown uuid) or `quarantine` |
//! | `orphan_file` | unknown file inside a book folder | `quarantine` |
//! | `partial_file` / `stray_marker` | `.part` file / `.import` marker of a committed book | `delete` |
//! | `broken_cover` | cover row but cover.jpg missing or not an image | `drop_cover` |
//! | `leftover_staging` | staging/tmp content not from a running import | `delete` |
//! | `trash_missing` | book in the trash whose folder is gone | `relink` (still in books/: finish the move) or `forget` |
//! | `trash_orphan` | folder in trash/ no trashed book points to | `adopt` (into the trash) or `quarantine` |
//! | `purged_leftover` | folder of a book whose trash was emptied | `delete` |

use std::collections::{HashMap, HashSet};
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime};

use anyhow::{bail, Context, Result};
use rusqlite::{params, Connection, OptionalExtension};
use serde::Serialize;

use crate::{fsx, now_ms, schema, Library, BOOKS, DB_NAME, IMPORT_MARKER, META_DIR, TRASH};

#[derive(Clone, Debug, Serialize)]
pub struct Issue {
    /// Stable across runs while the problem persists (`kind:key`).
    pub id: String,
    pub kind: String,
    /// `error` | `warning` | `info`
    pub severity: &'static str,
    pub book_id: Option<i64>,
    pub title: Option<String>,
    /// Library-relative path (or table name) the issue is about.
    pub path: String,
    /// Extra detail (counts, sizes, where a folder was found).
    pub detail: String,
    /// Fix action (see the module table), or None.
    pub fix: Option<String>,
    /// Human-readable summary (English, for the CLI; the UI builds its own from kind/path/detail).
    pub message: String,
}

#[derive(Clone, Debug, Default, Serialize)]
pub struct Report {
    pub deep: bool,
    pub schema_version: i64,
    pub schema_latest: i64,
    pub books: i64,
    pub files: usize,
    pub bytes_hashed: u64,
    pub ms: f64,
    pub issues: Vec<Issue>,
}

#[derive(Clone, Debug, Serialize)]
pub struct FixResult {
    pub id: String,
    pub ok: bool,
    pub message: String,
}

#[derive(Clone, Debug, Default, Serialize)]
pub struct FixReport {
    pub fixed: usize,
    pub failed: usize,
    pub results: Vec<FixResult>,
    /// Library-relative path of the JSON-lines log.
    pub log: String,
}

/// Staging entries younger than this may belong to a running import.
const STAGING_GRACE: Duration = Duration::from_secs(3600);

struct Ctx {
    out: Vec<Issue>,
}

impl Ctx {
    #[allow(clippy::too_many_arguments)]
    fn push(&mut self, kind: &str, key: &str, severity: &'static str, book: Option<(i64, &str)>, path: &str, detail: String, fix: Option<&str>, message: String) {
        self.out.push(Issue {
            id: format!("{kind}:{key}"),
            kind: kind.into(),
            severity,
            book_id: book.map(|b| b.0),
            title: book.map(|b| b.1.to_string()),
            path: path.into(),
            detail,
            fix: fix.map(str::to_string),
            message,
        });
    }
}

fn names_in(dir: &Path) -> Vec<(String, bool)> {
    let mut v: Vec<(String, bool)> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| (e.file_name().to_string_lossy().into_owned(), e.file_type().map(|t| t.is_dir()).unwrap_or(false)))
        .collect();
    v.sort();
    v
}

/// uuid recorded in `dir/metadata.opf`, if any.
fn opf_uuid(dir: &Path) -> Option<String> {
    let xml = std::fs::read_to_string(dir.join("metadata.opf")).ok()?;
    let mut u = None;
    crate::extract::walk_xml(&xml, |n, a, t| {
        if n == "identifier" && crate::extract::attr(a, "id") == Some("uuid_id") && u.is_none() {
            u = Some(t.trim().trim_start_matches("urn:uuid:").to_string());
        }
    });
    u.filter(|s| !s.is_empty())
}

/// Is somebody holding the library's writer lock (the app, an import)?
fn lock_busy(root: &Path) -> bool {
    let Ok(f) = std::fs::OpenOptions::new().write(true).open(root.join(META_DIR).join("lock")) else { return false };
    match f.try_lock() {
        Ok(()) => {
            let _ = f.unlock();
            false
        }
        Err(_) => true,
    }
}

/// The tables and indexes a fresh database has: name → CREATE statement.
fn expected_schema() -> Result<Vec<(String, String, String)>> {
    let mut m = Connection::open_in_memory()?;
    schema::migrate(&mut m)?;
    let mut s = m.prepare("SELECT type, name, sql FROM sqlite_master WHERE sql IS NOT NULL AND name NOT LIKE 'sqlite_%' ORDER BY type DESC, rowid")?;
    let v = s.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?.collect::<rusqlite::Result<_>>()?;
    Ok(v)
}

#[derive(Clone)]
struct BookRow {
    id: i64,
    uuid: String,
    title: String,
    path: String,
    trash: Option<String>,
    deleted: i64,
}

/// Examine the library at `root` (read-only). `deep` also hashes every file.
pub fn examine(root: &Path, deep: bool) -> Result<Report> {
    let t0 = Instant::now();
    let mut rep = Report { deep, schema_latest: schema::MIGRATIONS.len() as i64, ..Default::default() };
    let mut cx = Ctx { out: Vec::new() };
    anyhow::ensure!(root.join(BOOKS).is_dir() || root.join(DB_NAME).is_file(), "{} is not a Bookshelf library", root.display());
    // ---- database
    let db = root.join(DB_NAME);
    let opened = Connection::open_with_flags(&db, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY).map_err(anyhow::Error::from).and_then(|c| {
        c.busy_timeout(Duration::from_secs(10))?;
        let ok: String = c.query_row(if deep { "PRAGMA integrity_check" } else { "PRAGMA quick_check" }, [], |r| r.get(0))?;
        anyhow::ensure!(ok == "ok", "{ok}");
        c.query_row("SELECT value FROM meta WHERE key='library_uuid'", [], |r| r.get::<_, String>(0)).context("meta.library_uuid")?;
        Ok(c)
    });
    let c = match opened {
        Ok(c) => c,
        Err(e) => {
            // detail: the error, or a UI code (translated by the frontend) when the file is missing
            let (what, detail) = if db.exists() { (format!("{e:#}"), format!("{e:#}")) } else { ("library.db missing".to_string(), "E:DB_MISSING".to_string()) };
            cx.push("db_unreadable", "library.db", "error", None, DB_NAME, detail, Some("restore"), format!("library database unreadable ({what}); it can be rebuilt from the books' metadata.opf"));
            rep.issues = cx.out;
            rep.ms = t0.elapsed().as_secs_f64() * 1000.0;
            return Ok(rep);
        }
    };
    rep.schema_version = schema::version(&c)?;
    if rep.schema_version > rep.schema_latest {
        let d = format!("v{} > v{}", rep.schema_version, rep.schema_latest);
        cx.push("schema_newer", "version", "error", None, DB_NAME, d.clone(), None, format!("database is from a newer Bookshelf ({d}); update the app"));
    } else if rep.schema_version < rep.schema_latest {
        let d = format!("v{} < v{}", rep.schema_version, rep.schema_latest);
        cx.push("schema_older", "version", "info", None, DB_NAME, d.clone(), None, format!("database not upgraded yet ({d}); it is upgraded when the library opens"));
    } else {
        let have: HashSet<String> = c.prepare("SELECT name FROM sqlite_master")?.query_map([], |r| r.get(0))?.collect::<rusqlite::Result<_>>()?;
        for (ty, name, _) in expected_schema()? {
            if !have.contains(&name) {
                cx.push("missing_table", &name, "error", None, &name, ty.clone(), Some("create"), format!("database lacks {} '{name}'", if ty == "table" { "table" } else { "index" }));
            }
        }
    }
    {
        let mut s = c.prepare("PRAGMA foreign_key_check")?;
        let mut per: HashMap<String, usize> = HashMap::new();
        let rows = s.query_map([], |r| r.get::<_, String>(0))?;
        for t in rows.flatten() {
            *per.entry(t).or_default() += 1;
        }
        let mut per: Vec<_> = per.into_iter().collect();
        per.sort();
        for (t, n) in per {
            cx.push("dangling_rows", &t, "warning", None, &t, n.to_string(), Some("drop_rows"), format!("table {t}: {n} rows point to missing records"));
        }
    }
    let has = |t: &str| -> bool { c.query_row("SELECT 1 FROM sqlite_master WHERE type='table' AND name=?", [t], |_| Ok(())).optional().ok().flatten().is_some() };
    if !(has("book") && has("file")) {
        rep.issues = cx.out;
        rep.ms = t0.elapsed().as_secs_f64() * 1000.0;
        return Ok(rep);
    }
    let books: Vec<BookRow> = c
        .prepare("SELECT id, uuid, title, path, trash_path, deleted FROM book ORDER BY id")?
        .query_map([], |r| Ok(BookRow { id: r.get(0)?, uuid: r.get(1)?, title: r.get(2)?, path: r.get(3)?, trash: r.get(4)?, deleted: r.get(5)? }))?
        .collect::<rusqlite::Result<_>>()?;
    rep.books = books.iter().filter(|b| b.deleted == 0).count() as i64;
    let mut files: HashMap<i64, Vec<(String, i64, String)>> = HashMap::new();
    for r in c.prepare("SELECT book_id, name, size, sha256 FROM file WHERE deleted=0 ORDER BY id")?.query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))? {
        let (b, n, s, h) = r?;
        files.entry(b).or_default().push((n, s, h));
    }
    let covers: HashSet<i64> = if has("cover") { c.prepare("SELECT book_id FROM cover")?.query_map([], |r| r.get(0))?.collect::<rusqlite::Result<_>>()? } else { HashSet::new() };
    // folders on disk, and which uuid their OPF names (for relink/adopt)
    let disk_books = names_in(&root.join(BOOKS));
    let disk_trash = names_in(&root.join(TRASH));
    let live_paths: HashSet<&str> = books.iter().filter(|b| b.deleted == 0).map(|b| b.path.as_str()).collect();
    let trash_paths: HashSet<&str> = books.iter().filter(|b| b.deleted == 1).filter_map(|b| b.trash.as_deref()).collect();
    let purged: HashSet<&str> = books.iter().filter(|b| b.deleted == 2).filter_map(|b| b.trash.as_deref()).filter(|t| !t.is_empty()).collect();
    let known_uuid: HashMap<&str, &BookRow> = books.iter().map(|b| (b.uuid.as_str(), b)).collect();
    let mut unclaimed: Vec<(String, Option<String>)> = Vec::new(); // (rel, opf uuid)
    for (top, list, claimed) in [(BOOKS, &disk_books, &live_paths), (TRASH, &disk_trash, &trash_paths)] {
        for (n, is_dir) in list {
            let rel = format!("{top}/{n}");
            if !is_dir || n.starts_with('.') || claimed.contains(rel.as_str()) {
                continue;
            }
            if top == TRASH && purged.contains(rel.as_str()) {
                cx.push("purged_leftover", &rel, "info", None, &rel, String::new(), Some("delete"), format!("{rel}: book purged from the trash, its folder is still there"));
                continue;
            }
            // a live book whose folder sits in books/ under the trash name, etc. is handled from the book side
            unclaimed.push((rel.clone(), opf_uuid(&root.join(&rel))));
        }
    }
    let mut used: HashSet<String> = HashSet::new();
    let find_by_uuid = |uuid: &str, used: &HashSet<String>| -> Option<String> {
        unclaimed.iter().find(|(r, u)| u.as_deref() == Some(uuid) && !used.contains(r)).map(|x| x.0.clone())
    };
    let busy = lock_busy(root);
    // ---- books
    for b in &books {
        let bk = Some((b.id, b.title.as_str()));
        match b.deleted {
            0 => {
                let dir = root.join(&b.path);
                if !dir.is_dir() {
                    let found = find_by_uuid(&b.uuid, &used).or_else(|| b.trash.clone().filter(|t| !t.is_empty() && root.join(t).is_dir()));
                    match found {
                        Some(f) => {
                            used.insert(f.clone());
                            cx.push("missing_dir", &b.id.to_string(), "error", bk, &b.path, f.clone(), Some("relink"), format!("folder of \"{}\" is gone; found at {f}", b.title));
                        }
                        None => cx.push("missing_dir", &b.id.to_string(), "error", bk, &b.path, String::new(), Some("forget"), format!("folder of \"{}\" is gone: {}", b.title, b.path)),
                    }
                    continue;
                }
                let fl = files.get(&b.id).cloned().unwrap_or_default();
                let mut alive = 0;
                let mut missing = Vec::new();
                for (name, size, sha) in &fl {
                    let p = dir.join(name);
                    let rel = format!("{}/{name}", b.path);
                    rep.files += 1;
                    match std::fs::metadata(&p) {
                        Ok(m) if m.is_file() => {
                            alive += 1;
                            if m.len() as i64 != *size {
                                cx.push("size_mismatch", &format!("{}:{name}", b.id), "warning", bk, &rel, format!("{} ≠ {size}", m.len()), Some("accept"), format!("{rel}: {} bytes, recorded as {size}", m.len()));
                            } else if deep {
                                rep.bytes_hashed += m.len();
                                match fsx::sha256_file(&p) {
                                    Ok(h) if h == *sha => {}
                                    Ok(_) => cx.push("hash_mismatch", &format!("{}:{name}", b.id), "warning", bk, &rel, String::new(), Some("accept"), format!("{rel}: content differs from import (sha256 mismatch)")),
                                    Err(e) => cx.push("hash_mismatch", &format!("{}:{name}", b.id), "warning", bk, &rel, e.to_string(), None, format!("{rel}: unreadable ({e})")),
                                }
                            }
                        }
                        _ => missing.push(rel),
                    }
                }
                for rel in missing {
                    let name = rel.rsplit('/').next().unwrap_or("").to_string();
                    let fix = if alive > 0 { "drop_file" } else { "forget" };
                    cx.push("missing_file", &format!("{}:{name}", b.id), "error", bk, &rel, String::new(), Some(fix), format!("{rel}: file is gone"));
                }
                // unknown things inside the folder
                let known: HashSet<&str> = fl.iter().map(|f| f.0.as_str()).collect();
                for (n, is_dir) in names_in(&dir) {
                    let rel = format!("{}/{n}", b.path);
                    if n == "metadata.opf" || n == "cover.jpg" || known.contains(n.as_str()) {
                        continue;
                    }
                    if n == IMPORT_MARKER {
                        cx.push("stray_marker", &b.id.to_string(), "info", bk, &rel, String::new(), Some("delete"), format!("{rel}: import marker left behind"));
                    } else if n.ends_with(".part") {
                        cx.push("partial_file", &format!("{}:{n}", b.id), "info", bk, &rel, String::new(), Some("delete"), format!("{rel}: unfinished temporary file"));
                    } else if n.starts_with('.') && !is_dir {
                        continue; // .DS_Store and friends
                    } else {
                        cx.push("orphan_file", &format!("{}:{n}", b.id), "warning", bk, &rel, String::new(), Some("quarantine"), format!("{rel}: {} unknown to the library", if is_dir { "folder" } else { "file" }));
                    }
                }
                if covers.contains(&b.id) {
                    let p = dir.join("cover.jpg");
                    let ok = image::ImageReader::open(&p).ok().and_then(|r| r.with_guessed_format().ok()).and_then(|r| r.into_dimensions().ok()).is_some_and(|(w, h)| w > 0 && h > 0);
                    if !ok {
                        let d = if p.exists() { "unreadable" } else { "missing" };
                        cx.push("broken_cover", &b.id.to_string(), "warning", bk, &format!("{}/cover.jpg", b.path), d.into(), Some("drop_cover"), format!("cover of \"{}\" {}", b.title, if p.exists() { "unreadable" } else { "is gone" }));
                    }
                }
            }
            1 => {
                let Some(t) = b.trash.as_deref().filter(|t| !t.is_empty()) else { continue };
                if !root.join(t).is_dir() {
                    let found = if root.join(&b.path).is_dir() && !live_paths.contains(b.path.as_str()) { Some(b.path.clone()) } else { find_by_uuid(&b.uuid, &used) };
                    match found {
                        Some(f) => {
                            used.insert(f.clone());
                            cx.push("trash_missing", &b.id.to_string(), "warning", bk, t, f.clone(), Some("relink"), format!("\"{}\" in the trash is not at {t}; found at {f}", b.title));
                        }
                        None => cx.push("trash_missing", &b.id.to_string(), "warning", bk, t, String::new(), Some("forget"), format!("folder of \"{}\" in the trash is gone", b.title)),
                    }
                }
            }
            _ => {}
        }
    }
    // ---- folders nobody points to
    for (rel, uuid) in &unclaimed {
        if used.contains(rel) {
            continue;
        }
        let in_trash = rel.starts_with(TRASH);
        let kind = if in_trash { "trash_orphan" } else { "orphan_dir" };
        // half-imported (crash before commit): recovery deletes these on open
        if root.join(rel).join(IMPORT_MARKER).exists() {
            cx.push(kind, rel, "info", None, rel, "import".into(), Some("delete"), format!("{rel}: folder left by an interrupted import"));
            continue;
        }
        let adoptable = uuid.as_deref().is_some_and(|u| !known_uuid.contains_key(u)) && crate::restore::read_dir_book(root, rel).is_some();
        let (fix, msg) = if adoptable {
            ("adopt", format!("{rel}: not in the library records but has a metadata.opf; can be adopted into the {}", if in_trash { "trash" } else { "library" }))
        } else if let Some(b) = uuid.as_deref().and_then(|u| known_uuid.get(u)) {
            ("quarantine", format!("{rel}: extra copy of \"{}\"", b.title))
        } else {
            ("quarantine", format!("{rel}: folder unknown to the library"))
        };
        cx.push(kind, rel, "warning", None, rel, uuid.clone().unwrap_or_default(), Some(fix), msg);
    }
    // loose files directly in books/ or trash/
    for (top, list) in [(BOOKS, &disk_books), (TRASH, &disk_trash)] {
        for (n, is_dir) in list {
            if !is_dir && !n.starts_with('.') {
                let rel = format!("{top}/{n}");
                cx.push("orphan_file", &rel, "warning", None, &rel, String::new(), Some("quarantine"), format!("{rel}: file unknown to the library"));
            }
        }
    }
    // ---- leftovers of interrupted work
    for sub in ["staging", "tmp"] {
        let d = root.join(META_DIR).join(sub);
        for (n, _) in names_in(&d) {
            let p = d.join(&n);
            let age = std::fs::symlink_metadata(&p).and_then(|m| m.modified()).ok().and_then(|m| SystemTime::now().duration_since(m).ok()).unwrap_or_default();
            if busy && age < STAGING_GRACE {
                continue;
            }
            let rel = format!("{META_DIR}/{sub}/{n}");
            cx.push("leftover_staging", &rel, "info", None, &rel, String::new(), Some("delete"), format!("{rel}: temporary file left by an interrupted import or tidy-up"));
        }
    }
    rep.issues = cx.out;
    rep.ms = t0.elapsed().as_secs_f64() * 1000.0;
    Ok(rep)
}

// ------------------------------------------------------------------ fixes

impl Library {
    /// [`examine`] this library.
    pub fn doctor(&self, deep: bool) -> Result<Report> {
        examine(self.root(), deep)
    }

    /// Apply the fixes of the issues `ids` (from a fresh [`examine`]; ids no
    /// longer present are reported as such). `deep` must match the run the
    /// ids came from (hash mismatches only exist in deep runs).
    pub fn doctor_fix(&self, ids: &[String], deep: bool) -> Result<FixReport> {
        let rep = examine(self.root(), deep)?;
        let ts = now_ms();
        let log_dir = self.root().join(META_DIR).join("reports");
        std::fs::create_dir_all(&log_dir)?;
        let log_path = log_dir.join(format!("doctor-{ts}.jsonl"));
        let mut log = std::fs::OpenOptions::new().create(true).append(true).open(&log_path)?;
        let mut out = FixReport { log: log_path.strip_prefix(self.root()).unwrap_or(&log_path).to_string_lossy().into_owned(), ..Default::default() };
        let mut touched: Vec<i64> = Vec::new();
        for want_id in ids {
            let Some(is) = rep.issues.iter().find(|i| i.id == *want_id) else {
                out.results.push(FixResult { id: want_id.clone(), ok: false, message: "not found (already fixed?)".into() });
                out.failed += 1;
                continue;
            };
            let r = match is.fix.as_deref() {
                Some(f) => self.apply(is, f, ts),
                None => Err(anyhow::anyhow!("no automatic fix")),
            };
            let (ok, message) = match r {
                Ok(m) => (true, m),
                Err(e) => (false, format!("{e:#}")),
            };
            if ok {
                out.fixed += 1;
                touched.extend(is.book_id);
            } else {
                out.failed += 1;
            }
            let _ = writeln!(
                log,
                "{}",
                serde_json::json!({ "ts": now_ms(), "id": is.id, "kind": is.kind, "fix": is.fix, "path": is.path, "book_id": is.book_id, "ok": ok, "message": message })
            );
            out.results.push(FixResult { id: is.id.clone(), ok, message });
        }
        let _ = log.sync_all();
        touched.sort();
        touched.dedup();
        self.write_opf(&touched);
        Ok(out)
    }

    fn quarantine(&self, rel: &str, ts: i64) -> Result<String> {
        let src = self.root().join(rel);
        anyhow::ensure!(src.exists(), "{rel} is gone");
        let dst = self.root().join(META_DIR).join("orphans").join(ts.to_string()).join(rel);
        std::fs::create_dir_all(dst.parent().unwrap())?;
        anyhow::ensure!(!dst.exists(), "{} exists", dst.display());
        std::fs::rename(&src, &dst).with_context(|| format!("move {rel} aside"))?;
        Ok(format!("moved to {}", dst.strip_prefix(self.root()).unwrap_or(&dst).display()))
    }

    fn apply(&self, is: &Issue, fix: &str, ts: i64) -> Result<String> {
        let root = self.root().to_path_buf();
        let under = |rel: &str| -> Result<PathBuf> {
            anyhow::ensure!(!rel.split('/').any(|s| s == ".."), "bad path {rel}");
            Ok(root.join(rel))
        };
        let book = is.book_id;
        match (is.kind.as_str(), fix) {
            ("missing_table", "create") => {
                let sql = expected_schema()?.into_iter().find(|x| x.1 == is.path).map(|x| x.2).context("unknown table")?;
                self.conn().execute_batch(&sql)?;
                Ok(format!("created {}", is.path))
            }
            ("dangling_rows", "drop_rows") => {
                let mut c = self.conn();
                let tx = c.transaction()?;
                let rows: Vec<Option<i64>> = tx.prepare("PRAGMA foreign_key_check")?.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, Option<i64>>(1)?)))?.flatten().filter(|(t, _)| *t == is.path).map(|x| x.1).collect();
                anyhow::ensure!(is.path.chars().all(|c| c.is_ascii_alphanumeric() || c == '_'), "bad table");
                let mut n = 0;
                for r in rows.into_iter().flatten() {
                    n += tx.execute(&format!("DELETE FROM {} WHERE rowid=?", is.path), [r])?;
                }
                tx.commit()?;
                Ok(format!("deleted {n} rows from {}", is.path))
            }
            ("missing_dir", "relink") | ("trash_missing", "relink") => {
                let id = book.context("no book")?;
                let found = is.detail.clone();
                let col = if is.kind == "missing_dir" { "path" } else { "trash_path" };
                let src = under(&found)?;
                anyhow::ensure!(src.is_dir(), "{found} is gone");
                // keep the folder where the DB's convention wants it: live books in books/, trashed in trash/
                let top = if is.kind == "missing_dir" { BOOKS } else { TRASH };
                if found.starts_with(&format!("{top}/")) {
                    self.conn().execute(&format!("UPDATE book SET {col}=?1, updated_at=?2 WHERE id=?3"), params![found, now_ms(), id])?;
                    Ok(format!("{col} → {found}"))
                } else {
                    let dst = under(&is.path)?;
                    anyhow::ensure!(!dst.exists(), "{} exists", is.path);
                    std::fs::rename(&src, &dst)?;
                    Ok(format!("moved {found} → {}", is.path))
                }
            }
            ("missing_dir", "forget") | ("trash_missing", "forget") | ("missing_file", "forget") => {
                let id = book.context("no book")?;
                let mut c = self.conn();
                let tx = c.transaction()?;
                tx.execute("UPDATE file SET deleted=1, updated_at=?1 WHERE book_id=?2", params![now_ms(), id])?;
                tx.execute("UPDATE book SET deleted=2, deleted_at=?1, updated_at=?1 WHERE id=?2", params![now_ms(), id])?;
                tx.execute("DELETE FROM edit_log WHERE book_id=?", [id])?;
                let path: String = tx.query_row("SELECT path FROM book WHERE id=?", [id], |r| r.get(0))?;
                tx.commit()?;
                drop(c);
                // what is left of the folder (OPF, cover) goes aside, not into the void
                let moved = if is.kind == "missing_file" && root.join(&path).is_dir() { Some(self.quarantine(&path, ts)?) } else { None };
                Ok(format!("record removed (book files were already gone){}", moved.map(|m| format!("; folder {m}")).unwrap_or_default()))
            }
            ("missing_file", "drop_file") => {
                let id = book.context("no book")?;
                let name = is.path.rsplit('/').next().unwrap_or("");
                let n = self.conn().execute("UPDATE file SET deleted=1, updated_at=?1 WHERE book_id=?2 AND name=?3 AND deleted=0", params![now_ms(), id, name])?;
                anyhow::ensure!(n > 0, "file row not found");
                Ok(format!("dropped {name}"))
            }
            ("size_mismatch", "accept") | ("hash_mismatch", "accept") => {
                let id = book.context("no book")?;
                let p = under(&is.path)?;
                let size = std::fs::metadata(&p)?.len() as i64;
                let sha = fsx::sha256_file(&p)?;
                let name = is.path.rsplit('/').next().unwrap_or("");
                self.conn().execute("UPDATE file SET size=?1, sha256=?2, updated_at=?3 WHERE book_id=?4 AND name=?5 AND deleted=0", params![size, sha, now_ms(), id, name])?;
                Ok(format!("{size} bytes, sha256 {}", &sha[..12]))
            }
            ("orphan_dir", "adopt") | ("trash_orphan", "adopt") => {
                let mut d = crate::restore::read_dir_book(&root, &is.path).context("no book files")?;
                let mut c = self.conn();
                let tx = c.transaction()?;
                crate::restore::assign_ids(&tx, &mut d.full)?;
                if !d.full.deleted {
                    d.full.path = is.path.clone();
                }
                let id = crate::restore::insert_full(&tx, &d.full, d.cover, self.device())?;
                tx.commit()?;
                drop(c);
                self.write_opf(&[id]);
                Ok(format!("adopted as book {id}"))
            }
            ("orphan_dir", "quarantine") | ("trash_orphan", "quarantine") | ("orphan_file", "quarantine") => self.quarantine(&is.path, ts),
            ("broken_cover", "drop_cover") => {
                let id = book.context("no book")?;
                let p = under(&is.path)?;
                let moved = if p.exists() { Some(self.quarantine(&is.path, ts)?) } else { None };
                self.conn().execute("DELETE FROM cover WHERE book_id=?", [id])?;
                Ok(moved.unwrap_or_else(|| "cover record removed".into()))
            }
            ("partial_file", "delete") | ("stray_marker", "delete") | ("leftover_staging", "delete") | ("purged_leftover", "delete") | ("orphan_dir", "delete") | ("trash_orphan", "delete") => {
                let p = under(&is.path)?;
                let ours = is.path.starts_with(&format!("{META_DIR}/")) || is.kind == "partial_file" || is.kind == "stray_marker" || is.kind == "purged_leftover" || p.join(IMPORT_MARKER).exists();
                anyhow::ensure!(ours, "refusing to delete {}", is.path);
                if p.is_dir() {
                    std::fs::remove_dir_all(&p)?;
                } else if p.exists() {
                    std::fs::remove_file(&p)?;
                }
                Ok(format!("deleted {}", is.path))
            }
            (k, f) => bail!("fix {f} does not apply to {k}"),
        }
    }
}
