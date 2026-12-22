//! Read-only attach of a Calibre library (DESIGN §3.4 option A).
//!
//! Hard rule: **nothing inside the Calibre library directory is ever created,
//! modified or deleted**, including SQLite side files (`-journal`, `-wal`,
//! `-shm`), thumbnails and lock files. M1 acceptance checks this with a
//! per-file sha256 before/after test (`tests/readonly.rs`).
//!
//! How each on-disk state of `metadata.db` is handled:
//!
//! | state | access |
//! |---|---|
//! | rollback journal (Calibre's default), no hot journal | **direct**: `mode=ro`, `query_only`, busy timeout. A read-only connection only takes POSIX/Win32 locks; it never writes. |
//! | `-journal` present (Calibre mid-write, or crashed) | try direct with retries; if the journal is still there, **snapshot** |
//! | WAL mode | always **snapshot**: even a read-only connection writes read marks into `-shm`, and would have to create `-shm` if missing |
//!
//! A snapshot copies `metadata.db` (+ `-wal`/`-journal`) into the sidecar
//! directory, checks the source fingerprint did not change during the copy
//! (retrying otherwise), then lets SQLite recover the *copy* (roll back the
//! journal / checkpoint the WAL) and switches it to DELETE mode.
//!
//! The sidecar lives outside the library: `<data dir>/attached/<library uuid>/`.

use anyhow::{bail, Context, Result};
use rusqlite::{Connection, OpenFlags};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

/// Stat-level identity of the database files; any write by Calibre changes it.
#[derive(Clone, Debug, PartialEq, Eq, Default, serde::Serialize)]
pub struct Fingerprint {
    pub db: Option<(u64, u128)>,
    pub wal: Option<(u64, u128)>,
    pub journal: Option<(u64, u128)>,
}

fn stat(p: &Path) -> Option<(u64, u128)> {
    let m = std::fs::metadata(p).ok()?;
    let t = m.modified().ok()?.duration_since(SystemTime::UNIX_EPOCH).ok()?.as_nanos();
    Some((m.len(), t))
}

fn side(db: &Path, suffix: &str) -> PathBuf {
    let mut s = db.as_os_str().to_owned();
    s.push(suffix);
    PathBuf::from(s)
}

impl Fingerprint {
    pub fn of(db: &Path) -> Self {
        Self { db: stat(db), wal: stat(&side(db, "-wal")), journal: stat(&side(db, "-journal")) }
    }
    fn hot_journal(&self) -> bool {
        matches!(self.journal, Some((n, _)) if n > 0)
    }
}

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
pub enum Access {
    /// Queries go to the library's own `metadata.db`, opened read-only.
    Direct,
    /// Queries go to a recovered copy in the sidecar directory.
    Snapshot { reason: String },
}

#[derive(Clone, Debug)]
pub struct Attached {
    /// Calibre library root (book folders, covers).
    pub root: PathBuf,
    /// The database we actually query: `root/metadata.db` or the snapshot.
    pub db: PathBuf,
    pub access: Access,
    pub library_uuid: String,
    pub user_version: i64,
    /// Our private per-library directory (thumbnails, snapshot, later: sidecar db).
    pub sidecar: PathBuf,
    /// Fingerprint of the *source* files when `db` was (re)opened.
    pub fingerprint: Fingerprint,
}

/// SQLite header bytes 18/19 are 2 for WAL, 1 for rollback journal.
fn is_wal(db: &Path) -> Result<bool> {
    use std::io::Read;
    let mut h = [0u8; 20];
    std::fs::File::open(db)
        .with_context(|| format!("open {}", db.display()))?
        .read_exact(&mut h)
        .with_context(|| format!("{} is too short to be a SQLite database", db.display()))?;
    if &h[..16] != b"SQLite format 3\0" {
        bail!("{} is not a SQLite database", db.display());
    }
    Ok(h[18] == 2 || h[19] == 2)
}

/// Read-only connection to `db`. Never creates any file next to `db`.
pub fn open_ro(db: &Path) -> Result<Connection> {
    // `file:` URI so `mode=ro` is honoured; percent-encode the characters that
    // are special in URIs (paths with '?' or '#' or '%' are legal on disk).
    let mut p = String::new();
    for ch in db.to_string_lossy().chars() {
        match ch {
            '%' => p.push_str("%25"),
            '?' => p.push_str("%3f"),
            '#' => p.push_str("%23"),
            '\\' => p.push('/'),
            c => p.push(c),
        }
    }
    if cfg!(windows) && !p.starts_with('/') {
        p.insert(0, '/');
    }
    let c = Connection::open_with_flags(
        format!("file:{p}?mode=ro"),
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_URI | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )
    .with_context(|| format!("open {}", db.display()))?;
    c.busy_timeout(Duration::from_secs(2))?;
    c.execute_batch("PRAGMA query_only=1; PRAGMA cache_size=-65536; PRAGMA temp_store=MEMORY;")?;
    Ok(c)
}

fn probe(db: &Path) -> Result<(String, i64)> {
    let c = open_ro(db)?;
    let uv: i64 = c.query_row("PRAGMA user_version", [], |r| r.get(0))?;
    if uv < 20 {
        bail!("{}: unexpected Calibre schema version {uv}", db.display());
    }
    let uuid: String = c
        .query_row("SELECT uuid FROM library_id LIMIT 1", [], |r| r.get(0))
        .context("not a Calibre library (no library_id)")?;
    Ok((uuid, uv))
}

/// Default base directory for sidecars: `$BS_DATA_DIR` or the platform data dir.
pub fn default_data_dir() -> PathBuf {
    if let Some(d) = std::env::var_os("BS_DATA_DIR") {
        return PathBuf::from(d);
    }
    let home = std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE")).map(PathBuf::from);
    let base = if cfg!(target_os = "macos") {
        home.map(|h| h.join("Library/Application Support"))
    } else if cfg!(windows) {
        std::env::var_os("APPDATA").map(PathBuf::from)
    } else {
        std::env::var_os("XDG_DATA_HOME").map(PathBuf::from).or_else(|| home.map(|h| h.join(".local/share")))
    };
    base.unwrap_or_else(std::env::temp_dir).join("Bookshelf")
}

/// Is `p` (which may not exist yet) inside `dir`? Resolves symlinks of the
/// longest existing prefix, so the check works before anything is created.
fn is_inside(dir: &Path, p: &Path) -> bool {
    let Ok(dir) = dir.canonicalize() else { return false };
    let mut existing = p;
    let mut rest = Vec::new();
    while !existing.exists() {
        match (existing.parent(), existing.file_name()) {
            (Some(parent), Some(name)) => {
                rest.push(name.to_os_string());
                existing = parent;
            }
            _ => return false,
        }
    }
    let Ok(mut full) = existing.canonicalize() else { return false };
    for n in rest.iter().rev() {
        full.push(n);
    }
    full.starts_with(&dir)
}

impl Attached {
    /// Attach `root` (a Calibre library directory). `data_dir` holds sidecars
    /// and must not be inside the library.
    pub fn attach(root: &Path, data_dir: &Path) -> Result<Self> {
        let src = root.join("metadata.db");
        if !src.is_file() {
            bail!("{} is not a Calibre library (no metadata.db)", root.display());
        }
        if is_inside(root, data_dir) {
            bail!("data dir {} must not be inside the Calibre library", data_dir.display());
        }
        std::fs::create_dir_all(data_dir).with_context(|| format!("create {}", data_dir.display()))?;
        let fp = Fingerprint::of(&src);
        let mut a = if is_wal(&src)? {
            Self::snapshot(root, data_dir, "WAL mode (a reader would write -shm)")?
        } else {
            match Self::direct(root, data_dir) {
                Ok(a) => a,
                Err(e) => Self::snapshot(root, data_dir, &format!("direct read failed: {e:#}"))?,
            }
        };
        if a.access == Access::Direct {
            a.fingerprint = fp;
        }
        Ok(a)
    }

    fn direct(root: &Path, data_dir: &Path) -> Result<Self> {
        let db = root.join("metadata.db");
        // A writer holding the journal is normally done within milliseconds;
        // a journal that outlives the retries is treated as hot (crashed writer).
        let mut last = None;
        for i in 0..5 {
            let fp = Fingerprint::of(&db);
            if !fp.hot_journal() {
                match probe(&db) {
                    Ok((uuid, uv)) => {
                        return Ok(Self {
                            root: root.to_path_buf(),
                            sidecar: data_dir.join("attached").join(&uuid),
                            db,
                            access: Access::Direct,
                            library_uuid: uuid,
                            user_version: uv,
                            fingerprint: fp,
                        })
                    }
                    Err(e) => last = Some(e),
                }
            } else {
                last = Some(anyhow::anyhow!("rollback journal present"));
            }
            std::thread::sleep(Duration::from_millis(50 << i));
        }
        Err(last.unwrap())
    }

    fn snapshot(root: &Path, data_dir: &Path, reason: &str) -> Result<Self> {
        let src = root.join("metadata.db");
        let tmp = data_dir.join("attached").join(".incoming");
        let _ = std::fs::remove_dir_all(&tmp);
        std::fs::create_dir_all(&tmp)?;
        let copy = tmp.join("metadata.db");
        let mut fp = Fingerprint::default();
        let mut stable = false;
        for i in 0..8 {
            let before = Fingerprint::of(&src);
            let _ = std::fs::remove_file(side(&copy, "-wal"));
            let _ = std::fs::remove_file(side(&copy, "-journal"));
            std::fs::copy(&src, &copy).with_context(|| format!("copy {}", src.display()))?;
            for s in ["-wal", "-journal"] {
                let f = side(&src, s);
                if f.exists() {
                    // may vanish between exists() and copy(): that is a change,
                    // caught by the fingerprint comparison below
                    let _ = std::fs::copy(&f, side(&copy, s));
                }
            }
            if Fingerprint::of(&src) == before {
                fp = before;
                stable = true;
                break;
            }
            std::thread::sleep(Duration::from_millis(50 << i.min(4)));
        }
        if !stable {
            bail!("metadata.db kept changing while copying it; is Calibre busy writing?");
        }
        // Recover the copy (rollback / WAL checkpoint happen on open) and make
        // it a plain rollback-journal db so later read-only opens need no -shm.
        {
            let c = Connection::open(&copy)?;
            c.busy_timeout(Duration::from_secs(2))?;
            c.query_row("PRAGMA journal_mode=DELETE", [], |_| Ok(()))?;
            let ok: String = c.query_row("PRAGMA quick_check", [], |r| r.get(0))?;
            if ok != "ok" {
                bail!("snapshot of metadata.db failed integrity check: {ok}");
            }
        }
        let (uuid, uv) = probe(&copy)?;
        let sidecar = data_dir.join("attached").join(&uuid);
        std::fs::create_dir_all(&sidecar)?;
        let snap = sidecar.join("snapshot.db");
        std::fs::rename(&copy, &snap)?;
        let _ = std::fs::remove_dir_all(&tmp);
        Ok(Self {
            root: root.to_path_buf(),
            db: snap,
            access: Access::Snapshot { reason: reason.to_string() },
            library_uuid: uuid,
            user_version: uv,
            sidecar,
            fingerprint: fp,
        })
    }

    pub fn source_db(&self) -> PathBuf {
        self.root.join("metadata.db")
    }

    /// Cheap (three `stat`s): has Calibre written anything since we opened?
    pub fn changed(&self) -> bool {
        Fingerprint::of(&self.source_db()) != self.fingerprint
    }

    /// Re-attach after [`changed`](Self::changed) returned true.
    pub fn reattach(&self) -> Result<Self> {
        let data_dir = self.sidecar.parent().and_then(Path::parent).context("sidecar layout")?;
        let a = Self::attach(&self.root, data_dir)?;
        if a.library_uuid != self.library_uuid {
            bail!("library at {} was replaced (uuid {} -> {})", self.root.display(), self.library_uuid, a.library_uuid);
        }
        Ok(a)
    }

    pub fn connect(&self) -> Result<Connection> {
        open_ro(&self.db)
    }
}

/// One row of the first screen, served before the full index is loaded.
#[derive(Clone, Debug, PartialEq, serde::Serialize)]
pub struct FirstRow {
    pub id: i64,
    pub title: String,
    pub authors: String,
    pub has_cover: bool,
    pub path: String,
    pub uuid: String,
    /// `books.last_modified` as [`crate::parse_ts`] (same value as `Library::last_modified`).
    pub last_modified: i64,
}

/// The first `n` books in "recently added" order with one indexed query, so the
/// cover wall can paint while the full index loads in the background (M0
/// report §4.5: warm start was 0.41–0.44s because the first screen waited for
/// the whole index). Order matches `sort::Key::Added` exactly: timestamp
/// (second resolution) descending, then id ascending.
pub fn first_page(c: &Connection, n: usize) -> Result<Vec<FirstRow>> {
    let mut st = c.prepare_cached(
        "SELECT b.id, b.title, b.has_cover, b.path, b.uuid, \
           (SELECT group_concat(name, ' & ') FROM \
              (SELECT a.name FROM books_authors_link l JOIN authors a ON a.id = l.author \
               WHERE l.book = b.id ORDER BY l.id)), \
           b.last_modified \
         FROM books b \
         ORDER BY CASE WHEN length(b.timestamp) >= 19 THEN substr(b.timestamp, 1, 19) END DESC NULLS LAST, b.id \
         LIMIT ?",
    )?;
    let rows = st
        .query_map([n as i64], |r| {
            Ok(FirstRow {
                id: r.get(0)?,
                title: r.get::<_, Option<String>>(1)?.unwrap_or_default(),
                has_cover: r.get::<_, Option<bool>>(2)?.unwrap_or(false),
                path: r.get::<_, Option<String>>(3)?.unwrap_or_default(),
                uuid: r.get::<_, Option<String>>(4)?.unwrap_or_default(),
                authors: r.get::<_, Option<String>>(5)?.unwrap_or_default(),
                last_modified: crate::parse_ts(&r.get::<_, Option<String>>(6)?.unwrap_or_default()),
            })
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(rows)
}
