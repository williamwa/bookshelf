//! Crash-safe file primitives: clone-or-copy with hashing, atomic writes,
//! directory fsync.

use std::fs::File;
use std::io::{Read, Write};
use std::path::Path;

use anyhow::{Context, Result};
use sha2::{Digest, Sha256};

pub fn hex(b: &[u8]) -> String {
    const H: &[u8; 16] = b"0123456789abcdef";
    let mut s = String::with_capacity(b.len() * 2);
    for &x in b {
        s.push(H[(x >> 4) as usize] as char);
        s.push(H[(x & 15) as usize] as char);
    }
    s
}

/// Stream `r` into `w`, returning (bytes, sha256 hex).
pub fn copy_hash(mut r: impl Read, mut w: impl Write) -> std::io::Result<(u64, String)> {
    let mut h = Sha256::new();
    let mut buf = vec![0u8; 256 << 10];
    let mut n = 0u64;
    loop {
        let k = match r.read(&mut buf) {
            Ok(0) => break,
            Ok(k) => k,
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(e),
        };
        h.update(&buf[..k]);
        w.write_all(&buf[..k])?;
        n += k as u64;
    }
    Ok((n, hex(&h.finalize())))
}

pub fn sha256_file(p: &Path) -> Result<String> {
    let f = File::open(p).with_context(|| format!("open {}", p.display()))?;
    Ok(copy_hash(f, std::io::sink())?.1)
}

/// Copy-on-write clone where the filesystem supports it (APFS clonefile,
/// Linux FICLONE on btrfs/xfs). `dst` must not exist. Returns false if
/// cloning is unsupported (different volume, other fs) — caller copies.
pub fn try_clone(src: &Path, dst: &Path) -> bool {
    // measurement switch: force the plain-copy path
    if std::env::var_os("BS_NO_CLONE").is_some() {
        return false;
    }
    #[cfg(target_os = "macos")]
    {
        use std::os::unix::ffi::OsStrExt;
        let (Ok(s), Ok(d)) = (std::ffi::CString::new(src.as_os_str().as_bytes()), std::ffi::CString::new(dst.as_os_str().as_bytes())) else {
            return false;
        };
        // CLONE_NOFOLLOW | CLONE_NOOWNERCOPY
        unsafe { libc::clonefile(s.as_ptr(), d.as_ptr(), 0x0001 | 0x0002) == 0 }
    }
    #[cfg(target_os = "linux")]
    {
        use std::os::fd::AsRawFd;
        let Ok(s) = File::open(src) else { return false };
        let Ok(d) = std::fs::OpenOptions::new().write(true).create_new(true).open(dst) else { return false };
        let ok = unsafe { libc::ioctl(d.as_raw_fd(), libc::FICLONE as _, s.as_raw_fd()) } == 0;
        if !ok {
            drop(d);
            let _ = std::fs::remove_file(dst);
        }
        ok
    }
    #[cfg(not(any(target_os = "macos", target_os = "linux")))]
    {
        let _ = (src, dst);
        false
    }
}

/// How a file got into the library.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize)]
pub enum CopyKind {
    Clone,
    Copy,
}

/// Copy `src` to `dst` (clone if possible) and fsync it. Returns (size, sha256, kind).
/// `known_sha` skips re-reading a cloned file whose hash is already known
/// (from the preview; keyed by size+mtime so a changed source is re-hashed).
pub fn copy_into(src: &Path, dst: &Path, known_sha: Option<&str>) -> Result<(u64, String, CopyKind)> {
    let _ = std::fs::remove_file(dst);
    if try_clone(src, dst) {
        let f = File::open(dst)?;
        let size = f.metadata()?.len();
        let t = prof::start();
        sync_file(&f)?;
        prof::end(prof::SYNC_FILE, t);
        let sha = match known_sha {
            Some(s) => s.to_string(),
            None => sha256_file(dst)?,
        };
        return Ok((size, sha, CopyKind::Clone));
    }
    let r = File::open(src).with_context(|| format!("open {}", src.display()))?;
    let w = File::create(dst).with_context(|| format!("create {}", dst.display()))?;
    let mut bw = std::io::BufWriter::with_capacity(256 << 10, w);
    let (n, sha) = copy_hash(r, &mut bw)?;
    let w = bw.into_inner().map_err(|e| e.into_error())?;
    let t = prof::start();
    sync_file(&w)?;
    prof::end(prof::SYNC_FILE, t);
    Ok((n, sha, CopyKind::Copy))
}

/// Write `bytes` to `path` via `path.tmp` + fsync + rename.
pub fn write_atomic(path: &Path, bytes: &[u8]) -> Result<()> {
    let tmp = path.with_extension(format!("{}.part", path.extension().and_then(|e| e.to_str()).unwrap_or("")));
    {
        let mut f = File::create(&tmp).with_context(|| format!("create {}", tmp.display()))?;
        f.write_all(bytes)?;
        let t = prof::start();
        sync_file(&f)?;
        prof::end(prof::SYNC_FILE, t);
    }
    std::fs::rename(&tmp, path)?;
    Ok(())
}

/// fsync a directory so renames inside it are durable (no-op where unsupported).
pub fn fsync_dir(p: &Path) {
    #[cfg(unix)]
    if let Ok(f) = File::open(p) {
        let t = prof::start();
        let _ = sync_file(&f);
        prof::end(prof::SYNC_DIR, t);
    }
    #[cfg(not(unix))]
    let _ = p;
}

thread_local! {
    static DEFERRED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Run `f` with deferred syncs on this thread: on macOS the fsyncs done by
/// [`copy_into`], [`write_atomic`] and [`fsync_dir`] become plain `fsync`
/// (data handed to the drive) instead of `F_FULLFSYNC` (drive cache flushed
/// too, several ms each and serialised across the whole APFS container).
/// The caller MUST call [`barrier`] before anything (a DB commit) relies on
/// the files being durable. Elsewhere `fsync` already flushes the drive
/// cache, so this is a no-op.
pub fn deferred<R>(f: impl FnOnce() -> R) -> R {
    struct Reset(bool);
    impl Drop for Reset {
        fn drop(&mut self) {
            DEFERRED.with(|d| d.set(self.0));
        }
    }
    // measurement switch: keep a full sync per file (the pre-M3 behaviour)
    static OFF: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    let on = !*OFF.get_or_init(|| std::env::var_os("BS_NO_DEFER_SYNC").is_some());
    let _reset = Reset(DEFERRED.with(|d| d.replace(on)));
    f()
}

/// fsync `f`: `F_FULLFSYNC` on macOS, plain `fsync` inside [`deferred`].
pub fn sync_file(f: &File) -> std::io::Result<()> {
    #[cfg(target_os = "macos")]
    if DEFERRED.with(|d| d.get()) {
        use std::os::fd::AsRawFd;
        return if unsafe { libc::fsync(f.as_raw_fd()) } == 0 { Ok(()) } else { Err(std::io::Error::last_os_error()) };
    }
    f.sync_all()
}

/// Durability barrier after [`deferred`] writes: one full sync
/// (`F_FULLFSYNC` on macOS, which also commits the APFS transaction holding
/// the renames) of directory `p`. Everything this thread fsynced before the
/// call is on stable storage when it returns. Concurrent callers share a
/// flush: a flush that started after a caller arrived covers it too, so
/// with N workers there are far fewer than N flushes in flight.
pub fn barrier(p: &Path) -> Result<()> {
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::sync::Mutex;
    static ARRIVED: AtomicU64 = AtomicU64::new(0);
    static COVERED: Mutex<u64> = Mutex::new(0);
    let t = prof::start();
    // Windows: a directory can't be opened for a flush, `deferred` is a no-op
    // there (every file already got FlushFileBuffers) and directory entries
    // were never synced (see `fsync_dir`), so there is nothing left to do.
    // (A scratch-file fallback here left `.barrier-*` files in books/ when the
    // process was killed mid-flush.)
    #[cfg(not(unix))]
    {
        let _ = (p, &ARRIVED, &COVERED);
        prof::end(prof::BARRIER, t);
        return Ok(());
    }
    #[allow(unreachable_code)]
    let me = ARRIVED.fetch_add(1, Ordering::SeqCst) + 1;
    let mut covered = COVERED.lock().unwrap_or_else(|e| e.into_inner());
    if *covered < me {
        // every caller that arrived so far has finished its fsyncs
        let upto = ARRIVED.load(Ordering::SeqCst);
        let tf = prof::start();
        if File::open(p).and_then(|f| f.sync_all()).is_err() {
            // a filesystem that cannot full-sync a directory: the drive
            // cache flush is device-wide, so full-sync a scratch file instead
            // (in the library's staging dir when there is one: it is wiped on open, so a kill can't leave it behind)
            let st = p.parent().map(|r| r.join(".bookshelf").join("staging")).filter(|d| d.is_dir());
            let s = st.as_deref().unwrap_or(p).join(format!(".barrier-{}", std::process::id()));
            let r = File::create(&s).and_then(|mut f| f.write_all(b"x").and_then(|_| f.sync_all()));
            let _ = std::fs::remove_file(&s);
            r.with_context(|| format!("sync {}", p.display()))?;
        }
        prof::end(prof::FULL_FLUSH, tf);
        *covered = upto;
    }
    drop(covered);
    prof::end(prof::BARRIER, t);
    Ok(())
}

/// Free bytes on the volume holding `p`.
pub fn free_space(p: &Path) -> Option<u64> {
    #[cfg(unix)]
    {
        use std::os::unix::ffi::OsStrExt;
        let c = std::ffi::CString::new(p.as_os_str().as_bytes()).ok()?;
        let mut s: libc::statvfs = unsafe { std::mem::zeroed() };
        if unsafe { libc::statvfs(c.as_ptr(), &mut s) } != 0 {
            return None;
        }
        Some(s.f_bavail as u64 * s.f_frsize as u64)
    }
    #[cfg(not(unix))]
    {
        let _ = p;
        None
    }
}

/// Same filesystem (so a clone is possible)?
pub fn same_volume(a: &Path, b: &Path) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        match (std::fs::metadata(a), std::fs::metadata(b)) {
            (Ok(x), Ok(y)) => x.dev() == y.dev(),
            _ => false,
        }
    }
    #[cfg(not(unix))]
    {
        let _ = (a, b);
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn copy_and_hash() {
        let d = tempfile::tempdir().unwrap();
        let src = d.path().join("a.txt");
        std::fs::write(&src, b"abc").unwrap();
        let (n, sha, _) = copy_into(&src, &d.path().join("b.txt"), None).unwrap();
        assert_eq!(n, 3);
        assert_eq!(sha, "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
        assert_eq!(std::fs::read(d.path().join("b.txt")).unwrap(), b"abc");
        write_atomic(&d.path().join("c.opf"), b"x").unwrap();
        assert!(!d.path().join("c.opf.part").exists());
    }
}

/// Opt-in phase timing for measurement (`BS_MIGRATE_PROFILE=1`, migrate and import): wall time
/// summed over worker threads per phase, printed to stderr by the caller.
pub mod prof {
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::sync::OnceLock;
    use std::time::Instant;

    pub const NAMES: [&str; 14] = ["copy", "cover_read", "cover_write", "opf_write", "marker", "fsync_stage", "rename_books", "identity", "db_wait", "db_tx", "sync_file", "sync_dir", "barrier", "full_flush"];
    pub const COPY: usize = 0;
    pub const COVER_READ: usize = 1;
    pub const COVER_WRITE: usize = 2;
    pub const OPF_WRITE: usize = 3;
    pub const MARKER: usize = 4;
    pub const FSYNC_STAGE: usize = 5;
    pub const RENAME_BOOKS: usize = 6;
    pub const IDENTITY: usize = 7;
    pub const DB_WAIT: usize = 8;
    pub const DB_TX: usize = 9;
    pub const SYNC_FILE: usize = 10;
    pub const SYNC_DIR: usize = 11;
    pub const BARRIER: usize = 12;
    pub const FULL_FLUSH: usize = 13;
    static NS: [AtomicU64; 14] = [const { AtomicU64::new(0) }; 14];
    static N: [AtomicU64; 14] = [const { AtomicU64::new(0) }; 14];

    pub fn on() -> bool {
        static ON: OnceLock<bool> = OnceLock::new();
        *ON.get_or_init(|| std::env::var_os("BS_MIGRATE_PROFILE").is_some())
    }
    pub fn start() -> Option<Instant> {
        on().then(Instant::now)
    }
    pub fn end(slot: usize, t: Option<Instant>) {
        if let Some(t) = t {
            NS[slot].fetch_add(t.elapsed().as_nanos() as u64, Ordering::Relaxed);
            N[slot].fetch_add(1, Ordering::Relaxed);
        }
    }
    /// `{phase: {s, n}}` since the last call (resets the counters).
    pub fn take() -> serde_json::Value {
        let mut m = serde_json::Map::new();
        for (i, k) in NAMES.iter().enumerate() {
            let ns = NS[i].swap(0, Ordering::Relaxed);
            let n = N[i].swap(0, Ordering::Relaxed);
            if n > 0 {
                m.insert(k.to_string(), serde_json::json!({ "s": (ns as f64 / 1e7).round() / 100.0, "n": n }));
            }
        }
        serde_json::Value::Object(m)
    }
}
