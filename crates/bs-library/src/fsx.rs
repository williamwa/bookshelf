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
        f.sync_all()?;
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
    w.sync_all()?;
    Ok((n, sha, CopyKind::Copy))
}

/// Write `bytes` to `path` via `path.tmp` + fsync + rename.
pub fn write_atomic(path: &Path, bytes: &[u8]) -> Result<()> {
    let tmp = path.with_extension(format!("{}.part", path.extension().and_then(|e| e.to_str()).unwrap_or("")));
    {
        let mut f = File::create(&tmp).with_context(|| format!("create {}", tmp.display()))?;
        f.write_all(bytes)?;
        f.sync_all()?;
    }
    std::fs::rename(&tmp, path)?;
    Ok(())
}

/// fsync a directory so renames inside it are durable (no-op where unsupported).
pub fn fsync_dir(p: &Path) {
    #[cfg(unix)]
    if let Ok(f) = File::open(p) {
        let _ = f.sync_all();
    }
    #[cfg(not(unix))]
    let _ = p;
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
