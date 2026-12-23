//! R-1 crash test: SIGKILL `bslib import` / `bslib resume` at random moments,
//! ≥ 20 times, and check after every kill that the library is consistent
//! (DB integrity, every live file present with the recorded size and hash,
//! no stray dirs/markers/.part files), that the book count never goes down,
//! and that the final state holds every book exactly once.
//!
//! Kill delays are drawn uniformly from the duration of a measured uninterrupted
//! import, and the library starts over once full, so (nearly) every kill hits a
//! live import of a partially populated library.
//!
//! `BS_CRASH_LOOPS` overrides the number of kills (default 24).

use std::io::Write;
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::Duration;

const BOOKS: usize = 320;

fn epub(path: &Path, i: usize) {
    let opf = format!(
        r#"<?xml version="1.0"?><package xmlns="http://www.idpf.org/2007/opf" version="3.0"><metadata xmlns:dc="http://purl.org/dc/elements/1.1/">
<dc:title>Crash Book {i:04}</dc:title><dc:creator>Author {}</dc:creator><dc:language>en</dc:language></metadata>
<manifest><item id="t" href="t.xhtml" media-type="application/xhtml+xml"/></manifest><spine><itemref idref="t"/></spine></package>"#,
        i % 17
    );
    // ~256 KiB of incompressible-ish content so copies and fsyncs take time
    let mut x: u64 = 0x9E3779B97F4A7C15 ^ i as u64;
    let body: Vec<u8> = (0..256 * 1024)
        .map(|_| {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            b'a' + (x % 26) as u8
        })
        .collect();
    let mut w = zip::ZipWriter::new(std::fs::File::create(path).unwrap());
    let st = zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);
    for (n, b) in [
        ("mimetype", &b"application/epub+zip"[..]),
        ("META-INF/container.xml", br#"<container><rootfiles><rootfile full-path="content.opf"/></rootfiles></container>"#),
        ("content.opf", opf.as_bytes()),
        ("t.xhtml", &body),
    ] {
        w.start_file(n, st).unwrap();
        w.write_all(b).unwrap();
    }
    w.finish().unwrap();
}

fn bslib() -> Command {
    Command::new(env!("CARGO_BIN_EXE_bslib"))
}

/// Consistency check beyond `Library::check`: recompute every live file's
/// sha256 and compare with the DB.
fn verify(root: &Path) -> i64 {
    let out = bslib().arg("check").arg(root).output().unwrap();
    assert!(out.status.success(), "check failed: {}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
    let c = rusqlite::Connection::open(root.join("library.db")).unwrap();
    let mut st = c
        .prepare("SELECT b.path, f.name, f.size, f.sha256 FROM file f JOIN book b ON b.id=f.book_id WHERE f.deleted=0 AND b.deleted=0")
        .unwrap();
    let rows: Vec<(String, String, i64, String)> =
        st.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?))).unwrap().map(|r| r.unwrap()).collect();
    for (dir, name, size, sha) in &rows {
        let p = root.join(dir).join(name);
        let bytes = std::fs::read(&p).unwrap_or_else(|e| panic!("{}: {e}", p.display()));
        assert_eq!(bytes.len() as i64, *size, "{}", p.display());
        use sha2::Digest;
        let h = sha2::Sha256::digest(&bytes);
        let hex: String = h.iter().map(|b| format!("{b:02x}")).collect();
        assert_eq!(&hex, sha, "{}", p.display());
    }
    let dup: i64 = c
        .query_row("SELECT COUNT(*) FROM (SELECT sha256 FROM file WHERE deleted=0 GROUP BY sha256 HAVING COUNT(*)>1)", [], |r| r.get(0))
        .unwrap();
    assert_eq!(dup, 0, "duplicate files after crash");
    c.query_row("SELECT COUNT(*) FROM book WHERE deleted=0", [], |r| r.get(0)).unwrap()
}

/// One uninterrupted `bslib import` of `src` into a scratch library: (full
/// run, rerun that finds only duplicates). Kill delays are drawn from these so
/// the test keeps hitting live imports however fast the machine is.
fn calibrate(dir: &Path, src: &Path) -> (Duration, Duration) {
    let root = dir.join("calibrate");
    assert!(bslib().arg("create").arg(&root).stdout(Stdio::null()).status().unwrap().success());
    let run = || {
        let t = std::time::Instant::now();
        assert!(bslib().arg("import").arg(&root).arg(src).args(["--threads", "4"]).stdout(Stdio::null()).status().unwrap().success());
        t.elapsed()
    };
    let (full, dups) = (run(), run());
    assert_eq!(verify(&root), BOOKS as i64);
    let _ = std::fs::remove_dir_all(&root);
    (full, dups)
}

/// End of an epoch: resume everything, then a plain import must find only
/// duplicates, and the library holds every book exactly once.
fn finish(root: &Path, src: &Path) {
    assert!(bslib().arg("resume").arg(root).stdout(Stdio::null()).status().unwrap().success());
    assert!(bslib().arg("import").arg(root).arg(src).stdout(Stdio::null()).status().unwrap().success());
    assert_eq!(verify(root), BOOKS as i64);
    let staging = root.join(".bookshelf/staging");
    assert!(!staging.exists() || std::fs::read_dir(&staging).unwrap().next().is_none());
}

#[test]
fn kill_during_import() {
    let loops: usize = std::env::var("BS_CRASH_LOOPS").ok().and_then(|s| s.parse().ok()).unwrap_or(24);
    let d = tempfile::tempdir().unwrap();
    let src = d.path().join("src");
    std::fs::create_dir_all(&src).unwrap();
    for i in 0..BOOKS {
        epub(&src.join(format!("b{i:04}.epub")), i);
    }
    let (full, dups) = calibrate(d.path(), &src);
    eprintln!("uninterrupted import of {BOOKS} books: {full:?} (rerun, all duplicates: {dups:?})");
    let per_book = full.saturating_sub(dups) / BOOKS as u32;

    let mut rng: u64 = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos() as u64 | 1;
    let mut next = move || {
        rng ^= rng << 13;
        rng ^= rng >> 7;
        rng ^= rng << 17;
        rng
    };
    // Epochs: once a library is full every further import is all duplicates, so
    // start over with an empty one (after checking the full one).
    let mut epoch = 0;
    let mut root = d.path().join("lib0");
    assert!(bslib().arg("create").arg(&root).status().unwrap().success());
    let mut last = 0i64;
    let (mut killed_mid, mut partial) = (0, 0);
    for k in 0..loops {
        if last == BOOKS as i64 {
            finish(&root, &src);
            let _ = std::fs::remove_dir_all(&root);
            epoch += 1;
            root = d.path().join(format!("lib{epoch}"));
            assert!(bslib().arg("create").arg(&root).status().unwrap().success());
            last = 0;
        }
        // alternate: fresh import job (re-plans, dups of committed books) / resume
        let mut cmd = bslib();
        if k % 3 == 2 {
            cmd.arg("resume").arg(&root).args(["--threads", "4"]);
        } else {
            cmd.arg("import").arg(&root).arg(&src).args(["--threads", "4"]);
        }
        // Kill uniformly within the run's expected duration (startup/planning +
        // the remaining books), the window capped at half the books so an
        // epoch takes several kills.
        let rem = (BOOKS as i64 - last).min(BOOKS as i64 / 2) as u32;
        let window = (dups + per_book * rem).as_micros().max(1000) as u64;
        let delay = Duration::from_micros(next() % window);
        let mut child = cmd.stdout(Stdio::null()).stderr(Stdio::null()).spawn().unwrap();
        std::thread::sleep(delay);
        let finished = child.try_wait().unwrap().is_some();
        // SIGKILL on Unix, TerminateProcess on Windows: no chance to clean up either way
        let _ = child.kill();
        let _ = child.wait();
        let n = verify(&root);
        assert!(n >= last, "book count went down: {last} -> {n}");
        assert!(n <= BOOKS as i64);
        if !finished {
            killed_mid += 1;
            if n < BOOKS as i64 {
                partial += 1;
            }
        }
        eprintln!("kill {k:2} (epoch {epoch}) after {:5.1} ms: {n} books{}", delay.as_secs_f64() * 1e3, if finished { " (had finished)" } else { "" });
        last = n;
    }
    finish(&root, &src);
    eprintln!("{killed_mid}/{loops} kills landed mid-run ({partial} left a partially populated library); {} epochs, all consistent", epoch + 1);
    // Test power: the delays come from a measured run, so most kills must hit a live
    // import (a few finish early when a run is faster than the calibration run).
    assert!(killed_mid * 2 >= loops, "only {killed_mid}/{loops} kills landed mid-run");
    assert!(partial * 3 >= loops, "only {partial}/{loops} kills left a partially populated library");
}
