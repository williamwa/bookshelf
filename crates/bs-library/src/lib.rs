//! Bookshelf's own library (M2, F-201): `library.db` + a managed folder.
//!
//! ```text
//! <root>/
//!   library.db                 SQLite (WAL, synchronous=FULL) — schema.rs
//!   books/<short id> <title head>/
//!       <Title> - <Author>.epub  …   imported files (never modified)
//!       cover.jpg
//!       metadata.opf           sidecar: the DB can be rebuilt from these
//!   trash/<dir>/               deleted books (tombstone in the DB)
//!   cache/thumbs/              derived, disposable
//!   .bookshelf/lock            single-writer lock (held while open)
//!   .bookshelf/staging/        imports in progress (wiped on open)
//!   .bookshelf/library-id      copy of the library uuid (for `restore`)
//!   .bookshelf/orphans/        what the doctor moved aside (never deleted)
//!   .bookshelf/backup/         old library.db files replaced by `restore`
//!   .bookshelf/reports/        doctor fix logs (JSON lines)
//! ```
//!
//! Crash safety (R-1): a book directory is fully written (files `.part` →
//! fsync → rename, cover, OPF) in `staging/`, carries an `.import` marker
//! naming its uuid, is renamed into `books/`, and only then is the DB row
//! committed (with its job item). Recovery on open deletes marked
//! directories the DB does not know and wipes staging, so a half-imported
//! book is never visible and the job item is simply redone on resume.
//!
//! Naming follows the D4 recommendation (pending William's decision):
//! directory `<short id> <title head>`, files `<Title> - <Author>.<ext>`,
//! edits never rename; [`Library::tidy`] renames on demand and is undoable.

pub mod cleanup;
pub mod doctor;
pub mod edit;
pub mod extract;
pub mod fsx;
pub mod import;
pub mod inbox;
pub mod merge;
pub mod migrate;
pub mod opf;
pub mod restore;
pub mod sanitize;
pub mod schema;
pub mod shelves;

use std::collections::HashMap;
use std::fs::File;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex, MutexGuard};

use anyhow::{bail, Context, Result};
use rusqlite::{params, Connection, OptionalExtension};

pub const DB_NAME: &str = "library.db";
pub const META_DIR: &str = ".bookshelf";
pub const BOOKS: &str = "books";
pub const TRASH: &str = "trash";
pub const IMPORT_MARKER: &str = ".import";
/// `.bookshelf/library-id`: copy of `meta.library_uuid` (kept by `open`, read by `restore`).
pub const LIBRARY_ID: &str = "library-id";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Durability {
    /// `synchronous=FULL` (default, N3): a committed import survives power loss.
    Full,
    /// `synchronous=NORMAL`: may lose the last commits on power loss (not on a crash).
    Normal,
}

#[derive(Clone, Debug)]
pub struct Options {
    pub durability: Durability,
    /// Stable id of this installation (ADR-0013 `origin_device`).
    pub device: Option<String>,
}

impl Default for Options {
    fn default() -> Self {
        Self { durability: Durability::Full, device: None }
    }
}

pub struct Library {
    root: PathBuf,
    conn: Mutex<Connection>,
    _lock: File,
    device: String,
    /// (path, size, mtime ns) → sha256, filled by the preview, reused by the run.
    pub(crate) hashes: Mutex<HashMap<(PathBuf, u64, i128), String>>,
    pub(crate) cancels: Mutex<HashMap<i64, Arc<AtomicBool>>>,
    /// Optional extractor per format (the app plugs PDFium in for PDFs).
    pub(crate) hook: Mutex<Option<Arc<extract::Hook>>>,
}

pub fn now_ms() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as i64).unwrap_or(0)
}

pub fn new_uuid() -> String {
    uuid::Uuid::now_v7().to_string()
}

/// 8 chars of Crockford-ish base32 from the random tail of a UUIDv7.
pub fn short_id(uuid: &str) -> String {
    const A: &[u8; 32] = b"0123456789abcdefghjkmnpqrstvwxyz";
    let u = uuid::Uuid::parse_str(uuid).map(|u| u.as_u128()).unwrap_or_else(|_| uuid::Uuid::now_v7().as_u128());
    let mut x = u as u64 ^ (u >> 64) as u64 & 0x0fff; // random bits (v7: low 62 + rand_a 12)
    let mut s = String::with_capacity(8);
    for _ in 0..8 {
        s.push(A[(x & 31) as usize] as char);
        x >>= 5;
    }
    s
}

/// Calibre-style timestamp string from unix ms.
pub fn fmt_ms(ms: i64) -> String {
    bs_calibre::folder::fmt_unix(ms.div_euclid(1000))
}

pub fn is_library(root: &Path) -> bool {
    root.join(META_DIR).is_dir() && root.join(DB_NAME).is_file()
}

/// The library's uuid without opening it for writing (no lock, no
/// recovery) — for registries that want a path-independent id.
pub fn peek_uuid(root: &Path) -> Option<String> {
    if !is_library(root) {
        return None;
    }
    let c = Connection::open_with_flags(root.join(DB_NAME), rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY).ok()?;
    c.query_row("SELECT value FROM meta WHERE key='library_uuid'", [], |r| r.get(0)).ok()
}

/// Take the single-writer lock of the library at `root` (held while the
/// returned file is open).
pub(crate) fn take_lock(root: &Path) -> Result<File> {
    let lock_path = root.join(META_DIR).join("lock");
    let lock = std::fs::OpenOptions::new().create(true).truncate(false).write(true).open(&lock_path)?;
    match lock.try_lock() {
        Ok(()) => {}
        Err(std::fs::TryLockError::WouldBlock) => bail!("library is open in another Bookshelf window or process ({})", lock_path.display()),
        Err(std::fs::TryLockError::Error(e)) => return Err(e).context("lock library"),
    }
    let _ = lock.set_len(0);
    let _ = std::io::Write::write_all(&mut &lock, std::process::id().to_string().as_bytes());
    Ok(lock)
}

pub(crate) fn open_conn(db: &Path, d: Durability) -> Result<Connection> {
    let c = Connection::open(db).with_context(|| format!("open {}", db.display()))?;
    c.busy_timeout(std::time::Duration::from_secs(10))?;
    c.pragma_update(None, "journal_mode", "WAL")?;
    c.pragma_update(None, "synchronous", if d == Durability::Full { "FULL" } else { "NORMAL" })?;
    c.pragma_update(None, "foreign_keys", "ON")?;
    Ok(c)
}

impl Library {
    /// Create a new library at `root` (must be missing or an empty directory).
    pub fn create(root: &Path, opts: Options) -> Result<Library> {
        if root.exists() {
            anyhow::ensure!(root.is_dir(), "{} is not a directory", root.display());
            let nonempty = std::fs::read_dir(root)?.flatten().any(|e| !e.file_name().to_string_lossy().starts_with('.'));
            if is_library(root) {
                bail!("{} already is a Bookshelf library", root.display());
            }
            anyhow::ensure!(!nonempty, "{} is not empty; choose an empty or new folder", root.display());
            anyhow::ensure!(!root.join("metadata.db").exists(), "{} is a Calibre library", root.display());
        }
        for d in [META_DIR, BOOKS, TRASH, "cache"] {
            std::fs::create_dir_all(root.join(d))?;
        }
        {
            let mut c = open_conn(&root.join(DB_NAME), opts.durability)?;
            schema::migrate(&mut c)?;
            let dev = opts.device.clone().unwrap_or_else(new_uuid);
            c.execute(
                "INSERT OR IGNORE INTO meta(key, value) VALUES ('library_uuid', ?1), ('created_at', ?2), ('device_id', ?3)",
                params![new_uuid(), now_ms().to_string(), dev],
            )?;
        }
        fsx::fsync_dir(root);
        Self::open(root, opts)
    }

    /// Open an existing library: take the writer lock, migrate, recover.
    pub fn open(root: &Path, opts: Options) -> Result<Library> {
        anyhow::ensure!(is_library(root), "{} is not a Bookshelf library", root.display());
        let lock = take_lock(root)?;
        let mut c = open_conn(&root.join(DB_NAME), opts.durability)?;
        // an empty file (truncated, or replaced) is not a fresh library: never migrate it into one and show 0 books
        let tables: i64 = c.query_row("SELECT count(*) FROM sqlite_master", [], |r| r.get(0))?;
        anyhow::ensure!(tables > 0 || schema::version(&c)? > 0, "{} is empty; rebuild it from the books' metadata.opf (restore)", root.join(DB_NAME).display());
        schema::migrate(&mut c)?;
        // the uuid outside the DB too, so `restore` keeps it if library.db is lost
        if let Ok(u) = c.query_row("SELECT value FROM meta WHERE key='library_uuid'", [], |r| r.get::<_, String>(0)) {
            let f = root.join(META_DIR).join(LIBRARY_ID);
            if std::fs::read_to_string(&f).map(|x| x.trim() != u).unwrap_or(true) {
                let _ = fsx::write_atomic(&f, u.as_bytes());
            }
        }
        let device = match opts.device {
            Some(d) => d,
            None => c.query_row("SELECT value FROM meta WHERE key='device_id'", [], |r| r.get(0)).optional()?.unwrap_or_else(new_uuid),
        };
        let lib = Library {
            root: root.to_path_buf(),
            conn: Mutex::new(c),
            _lock: lock,
            device,
            hashes: Mutex::default(),
            cancels: Mutex::default(),
            hook: Mutex::new(None),
        };
        lib.recover()?;
        Ok(lib)
    }

    pub fn root(&self) -> &Path {
        &self.root
    }
    pub fn db_path(&self) -> PathBuf {
        self.root.join(DB_NAME)
    }
    pub fn device(&self) -> &str {
        &self.device
    }
    pub fn thumbs_dir(&self) -> PathBuf {
        self.root.join("cache").join("thumbs")
    }
    pub(crate) fn staging(&self) -> PathBuf {
        self.root.join(META_DIR).join("staging")
    }
    pub(crate) fn conn(&self) -> MutexGuard<'_, Connection> {
        self.conn.lock().unwrap_or_else(|e| e.into_inner())
    }
    pub fn set_hook(&self, h: Option<Arc<extract::Hook>>) {
        *self.hook.lock().unwrap() = h;
    }
    pub fn uuid(&self) -> Result<String> {
        Ok(self.conn().query_row("SELECT value FROM meta WHERE key='library_uuid'", [], |r| r.get(0))?)
    }

    /// Bring files and DB back in agreement after a crash. Idempotent.
    fn recover(&self) -> Result<()> {
        let st = self.staging();
        if st.exists() {
            std::fs::remove_dir_all(&st).with_context(|| format!("clean {}", st.display()))?;
        }
        let _ = std::fs::remove_dir_all(self.root.join(META_DIR).join("tmp"));
        std::fs::create_dir_all(&st)?;
        for d in [BOOKS, TRASH] {
            std::fs::create_dir_all(self.root.join(d))?;
        }
        let c = self.conn();
        // 1) book dirs renamed into books/ whose DB commit never happened
        let books = self.root.join(BOOKS);
        for e in std::fs::read_dir(&books)?.flatten() {
            let marker = e.path().join(IMPORT_MARKER);
            let Ok(uuid) = std::fs::read_to_string(&marker) else { continue };
            let rel = format!("{BOOKS}/{}", e.file_name().to_string_lossy());
            // known by uuid, or a folder a book row points at (a marker with odd content must not delete a real book)
            let known: bool = c.query_row("SELECT 1 FROM book WHERE uuid=?1 OR path=?2", params![uuid.trim(), rel], |_| Ok(true)).optional()?.unwrap_or(false);
            if known {
                let _ = std::fs::remove_file(&marker);
            } else {
                std::fs::remove_dir_all(e.path()).with_context(|| format!("remove orphan {}", e.path().display()))?;
            }
        }
        fsx::fsync_dir(&books);
        // 2) trash/restore: the DB is updated first; finish the move it describes
        let mut s = c.prepare("SELECT path, trash_path, deleted FROM book WHERE trash_path IS NOT NULL")?;
        let rows: Vec<(String, String, i64)> = s.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?.collect::<rusqlite::Result<_>>()?;
        drop(s);
        for (path, trash, deleted) in rows {
            if deleted == 2 {
                // emptied trash: the DB commit happened, finish the delete
                let p = self.root.join(&trash);
                if !trash.is_empty() && p.starts_with(self.root.join(TRASH)) && p.exists() {
                    std::fs::remove_dir_all(&p)?;
                }
                continue;
            }
            let (want, other) = if deleted == 1 { (&trash, &path) } else { (&path, &trash) };
            let (w, o) = (self.root.join(want), self.root.join(other));
            if !w.exists() && o.exists() {
                std::fs::rename(&o, &w).with_context(|| format!("finish move {} → {}", o.display(), w.display()))?;
            }
        }
        drop(c);
        // 3) interrupted renames (tidy)
        edit::recover_renames(self)?;
        // 4) cover blobs only a cleared redo stack referred to
        let _ = self.gc_cover_blobs();
        Ok(())
    }

    /// Absolute directory of a book (in books/ or trash/).
    pub fn book_dir(&self, id: i64) -> Result<PathBuf> {
        let (p, t, del): (String, Option<String>, bool) =
            self.conn().query_row("SELECT path, trash_path, deleted FROM book WHERE id=?", [id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?;
        Ok(self.root.join(if del { t.unwrap_or(p) } else { p }))
    }

    pub fn book_count(&self) -> Result<i64> {
        Ok(self.conn().query_row("SELECT count(*) FROM book WHERE deleted=0", [], |r| r.get(0))?)
    }

    /// Full metadata of a book.
    pub fn book(&self, id: i64) -> Result<opf::BookFull> {
        let c = self.conn();
        read_book(&c, id)
    }

    /// The in-memory index the app uses for wall/search/detail/reader.
    pub fn index(&self) -> Result<bs_calibre::Library> {
        let c = self.conn();
        let books = read_all(&c, &self.root)?;
        let mut lib = bs_calibre::builder::build(self.root.clone(), self.db_path(), books);
        lib.custom = read_custom(&c, &lib.ids)?;
        Ok(lib)
    }

    /// Integrity check for tests and the CLI: every live book row has its
    /// directory and files with the recorded size; no stray markers; no
    /// unknown dirs in books/. Returns a list of problems (empty = consistent).
    pub fn check(&self) -> Result<Vec<String>> {
        let mut out = Vec::new();
        let c = self.conn();
        let ok: String = c.query_row("PRAGMA integrity_check", [], |r| r.get(0))?;
        if ok != "ok" {
            out.push(format!("sqlite: {ok}"));
        }
        let mut s = c.prepare(
            "SELECT b.id, CASE WHEN b.deleted THEN b.trash_path ELSE b.path END, f.name, f.size
             FROM file f JOIN book b ON b.id=f.book_id WHERE f.deleted=0",
        )?;
        let rows: Vec<(i64, String, String, i64)> = s.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))?.collect::<rusqlite::Result<_>>()?;
        for (id, dir, name, size) in rows {
            let p = self.root.join(&dir).join(&name);
            match std::fs::metadata(&p) {
                Ok(m) if m.len() as i64 == size => {}
                Ok(m) => out.push(format!("book {id}: {} has {} bytes, DB says {size}", p.display(), m.len())),
                Err(_) => out.push(format!("book {id}: missing {}", p.display())),
            }
        }
        let known: std::collections::HashSet<String> =
            c.prepare("SELECT path FROM book WHERE deleted=0")?.query_map([], |r| r.get(0))?.collect::<rusqlite::Result<_>>()?;
        for e in std::fs::read_dir(self.root.join(BOOKS))?.flatten() {
            let rel = format!("{BOOKS}/{}", e.file_name().to_string_lossy());
            if !known.contains(&rel) {
                out.push(format!("unknown dir {rel}"));
            }
            if e.path().join(IMPORT_MARKER).exists() {
                out.push(format!("stray import marker in {rel}"));
            }
            for f in std::fs::read_dir(e.path()).into_iter().flatten().flatten() {
                if f.file_name().to_string_lossy().ends_with(".part") {
                    out.push(format!("partial file {rel}/{}", f.file_name().to_string_lossy()));
                }
            }
        }
        Ok(out)
    }
}

// ------------------------------------------------------------------ reads

pub(crate) fn read_book(c: &Connection, id: i64) -> Result<opf::BookFull> {
    let mut b = c.query_row(
        "SELECT id, uuid, short_id, path, title, title_sort, author_sort, description, publisher, pubdate, rating,
                added_at, modified_at, deleted, trash_path FROM book WHERE id=?",
        [id],
        |r| {
            Ok(opf::BookFull {
                id: r.get(0)?,
                uuid: r.get(1)?,
                short_id: r.get(2)?,
                path: r.get(3)?,
                title: r.get(4)?,
                title_sort: r.get(5)?,
                author_sort: r.get(6)?,
                description: r.get(7)?,
                publisher: r.get(8)?,
                pubdate: r.get(9)?,
                rating: r.get(10)?,
                added_at: r.get(11)?,
                modified_at: r.get(12)?,
                deleted: r.get(13)?,
                trash_path: r.get(14)?,
                ..Default::default()
            })
        },
    )?;
    b.authors = c
        .prepare_cached("SELECT a.name, a.sort_name FROM book_author ba JOIN author a ON a.id=ba.author_id WHERE ba.book_id=? AND ba.role='aut' ORDER BY ba.position")?
        .query_map([id], |r| Ok((r.get(0)?, r.get(1)?)))?
        .collect::<rusqlite::Result<_>>()?;
    b.series = c
        .prepare_cached("SELECT s.name, bs.series_index FROM book_series bs JOIN series s ON s.id=bs.series_id WHERE bs.book_id=? ORDER BY bs.position")?
        .query_map([id], |r| Ok((r.get(0)?, r.get(1)?)))?
        .collect::<rusqlite::Result<_>>()?;
    b.tags = c
        .prepare_cached("SELECT t.name FROM book_tag bt JOIN tag t ON t.id=bt.tag_id WHERE bt.book_id=? ORDER BY bt.position")?
        .query_map([id], |r| r.get(0))?
        .collect::<rusqlite::Result<_>>()?;
    b.languages = c.prepare_cached("SELECT lang FROM book_language WHERE book_id=? ORDER BY position")?.query_map([id], |r| r.get(0))?.collect::<rusqlite::Result<_>>()?;
    b.identifiers = c.prepare_cached("SELECT scheme, value FROM identifier WHERE book_id=? ORDER BY scheme")?.query_map([id], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<rusqlite::Result<_>>()?;
    b.files = c
        .prepare_cached("SELECT format, name, size, sha256, role FROM file WHERE book_id=? AND deleted=0 ORDER BY id")?
        .query_map([id], |r| Ok(opf::FileRec { format: r.get(0)?, name: r.get(1)?, size: r.get(2)?, sha256: r.get(3)?, role: r.get(4)? }))?
        .collect::<rusqlite::Result<_>>()?;
    b.has_cover = c.query_row("SELECT 1 FROM cover WHERE book_id=?", [id], |_| Ok(true)).optional()?.unwrap_or(false);
    Ok(b)
}

/// Custom field values for the index (`#key:value` searches): Calibre-style
/// datatypes, values as text, rows in index order.
fn read_custom(c: &Connection, ids: &[i64]) -> Result<Vec<bs_calibre::CustomCol>> {
    let row: HashMap<i64, u32> = ids.iter().enumerate().map(|(r, &id)| (id, r as u32)).collect();
    let mut cols = Vec::new();
    let fields: Vec<(i64, String, String)> = {
        let mut st = c.prepare("SELECT id, key, type FROM custom_field WHERE deleted=0 ORDER BY id")?;
        let v = st.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?.collect::<rusqlite::Result<_>>()?;
        v
    };
    if fields.is_empty() {
        return Ok(cols);
    }
    let mut st = c.prepare("SELECT book_id, COALESCE(value_text, CAST(value_int AS TEXT), CAST(value_real AS TEXT)) FROM custom_value WHERE field_id=?1 ORDER BY book_id, position")?;
    for (fid, key, ty) in fields {
        let (datatype, multi) = match ty.as_str() {
            "date" => ("datetime", false),
            "enum" => ("enumeration", false),
            "multi" => ("text", true),
            t => (t, false),
        };
        let values = st
            .query_map([fid], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, Option<String>>(1)?)))?
            .filter_map(|x| x.ok())
            .filter_map(|(b, v)| Some((*row.get(&b)?, v?)))
            .collect();
        cols.push(bs_calibre::CustomCol { label: key.to_lowercase(), datatype: datatype.into(), is_multiple: multi, values });
    }
    Ok(cols)
}

/// Every live book as index records, in a handful of whole-table queries.
fn read_all(c: &Connection, root: &Path) -> Result<Vec<bs_calibre::builder::BookRec>> {
    use bs_calibre::builder::BookRec;
    let mut recs: Vec<BookRec> = Vec::new();
    let mut pos: HashMap<i64, usize> = HashMap::new();
    let mut s = c.prepare(
        "SELECT b.id, b.uuid, b.title, b.title_sort, b.author_sort, b.path, b.publisher, b.rating, b.description,
                b.added_at, b.pubdate, b.modified_at, (SELECT 1 FROM cover WHERE book_id=b.id)
         FROM book b WHERE b.deleted=0 ORDER BY b.id",
    )?;
    let mut rows = s.query([])?;
    while let Some(r) = rows.next()? {
        let id: i64 = r.get(0)?;
        let path: String = r.get(5)?;
        let has_cover: Option<i64> = r.get(12)?;
        pos.insert(id, recs.len());
        recs.push(BookRec {
            id,
            uuid: r.get(1)?,
            title: r.get(2)?,
            sort: r.get(3)?,
            author_sort: r.get(4)?,
            publisher: r.get(6)?,
            rating: r.get::<_, i64>(7)?.clamp(0, 10) as u8,
            comments: r.get(8)?,
            timestamp: fmt_ms(r.get(9)?),
            pubdate: r.get::<_, Option<String>>(10)?.unwrap_or_default(),
            last_modified: fmt_ms(r.get(11)?),
            cover: has_cover.map(|_| root.join(&path).join("cover.jpg")),
            path,
            ..Default::default()
        });
    }
    drop(rows);
    let mut each = |sql: &str, f: &mut dyn FnMut(&mut BookRec, &rusqlite::Row) -> rusqlite::Result<()>| -> Result<()> {
        let mut s = c.prepare(sql)?;
        let mut rows = s.query([])?;
        while let Some(r) = rows.next()? {
            if let Some(&i) = pos.get(&r.get::<_, i64>(0)?) {
                f(&mut recs[i], r)?;
            }
        }
        Ok(())
    };
    each(
        "SELECT ba.book_id, a.name, a.sort_name FROM book_author ba JOIN author a ON a.id=ba.author_id WHERE ba.role='aut' ORDER BY ba.book_id, ba.position",
        &mut |b, r| {
            b.authors.push((r.get(1)?, r.get(2)?));
            Ok(())
        },
    )?;
    each("SELECT bt.book_id, t.name FROM book_tag bt JOIN tag t ON t.id=bt.tag_id ORDER BY bt.book_id, bt.position", &mut |b, r| {
        b.tags.push(r.get(1)?);
        Ok(())
    })?;
    each(
        "SELECT bs.book_id, s.name, bs.series_index FROM book_series bs JOIN series s ON s.id=bs.series_id ORDER BY bs.book_id, bs.position",
        &mut |b, r| {
            if b.series.is_none() {
                b.series = Some((r.get(1)?, r.get(2)?));
            }
            Ok(())
        },
    )?;
    each("SELECT book_id, lang FROM book_language ORDER BY book_id, position", &mut |b, r| {
        b.languages.push(r.get(1)?);
        Ok(())
    })?;
    each("SELECT book_id, scheme, value FROM identifier ORDER BY book_id, scheme", &mut |b, r| {
        b.identifiers.push((r.get(1)?, r.get(2)?));
        Ok(())
    })?;
    let rank = |f: &str| import::PRIMARY.iter().position(|x| *x == f).unwrap_or(99);
    each("SELECT book_id, format, name, size FROM file WHERE deleted=0 AND role='original' ORDER BY book_id, id", &mut |b, r| {
        let fmt: String = r.get(1)?;
        let name: String = r.get(2)?;
        let size: i64 = r.get(3)?;
        if b.primary.is_empty() || rank(&fmt) < rank(&b.primary) {
            b.primary = fmt.clone();
        }
        b.files.push((fmt, root.join(&b.path).join(name), size.max(0) as u64));
        Ok(())
    })?;
    // PDFs without an embedded cover: the app renders page 1 into cover.jpg lazily
    for b in &mut recs {
        if b.cover.is_none() && b.primary == "PDF" {
            b.cover = Some(root.join(&b.path).join("cover.jpg"));
        }
    }
    Ok(recs)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn create_open_lock() {
        let d = tempfile::tempdir().unwrap();
        let root = d.path().join("lib");
        let lib = Library::create(&root, Options::default()).unwrap();
        assert!(is_library(&root));
        assert!(Library::open(&root, Options::default()).is_err(), "second writer must be refused");
        assert!(Library::create(&root, Options::default()).is_err());
        let jm: String = lib.conn().query_row("PRAGMA journal_mode", [], |r| r.get(0)).unwrap();
        let sy: i64 = lib.conn().query_row("PRAGMA synchronous", [], |r| r.get(0)).unwrap();
        assert_eq!((jm.as_str(), sy), ("wal", 2));
        drop(lib);
        let lib = Library::open(&root, Options::default()).unwrap();
        assert_eq!(lib.book_count().unwrap(), 0);
        assert!(lib.check().unwrap().is_empty());
        // non-empty and Calibre folders are refused
        let other = d.path().join("x");
        std::fs::create_dir_all(&other).unwrap();
        std::fs::write(other.join("a.txt"), b"").unwrap();
        assert!(Library::create(&other, Options::default()).is_err());
    }

    #[test]
    fn short_ids() {
        let a: std::collections::HashSet<String> = (0..2000).map(|_| short_id(&new_uuid())).collect();
        assert!(a.len() >= 1999);
        assert!(a.iter().all(|s| s.len() == 8));
    }
}
