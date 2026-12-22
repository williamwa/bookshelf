//! Calibre's `ebook-convert`, installed by the user (F-305, ADR-0012: called
//! as a separate process, never bundled).
//!
//! `ebook-convert in.epub out.azw3` prints progress lines like
//! `34% Running transforms on e-book...`; [`run`] reports them and can be
//! cancelled (the process is killed). On Windows the process gets
//! `CREATE_NO_WINDOW` so no console flashes up.

use anyhow::{bail, Context, Result};
use std::io::{BufRead, BufReader, Read};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

/// Target formats offered in the UI. KEPUB is made by `bs-epubout`, not ebook-convert.
pub const TARGETS: &[&str] = &["EPUB", "AZW3", "MOBI", "PDF", "DOCX", "TXT", "KEPUB"];

/// Formats ebook-convert reads well, most faithful source first.
pub const SOURCES: &[&str] = &["EPUB", "KEPUB", "AZW3", "MOBI", "AZW", "DOCX", "FB2", "HTMLZ", "RTF", "ODT", "HTML", "HTM", "PDF", "TXT", "CBZ"];

/// File extension for a target format (KEPUB → `kepub.epub`).
pub fn extension(target: &str) -> String {
    match target.to_ascii_uppercase().as_str() {
        "KEPUB" => "kepub.epub".into(),
        t => t.to_lowercase(),
    }
}

/// Best source among `have` (upper-case formats) to make `target` from; `None` if nothing fits.
pub fn pick_source<'a>(have: &[&'a str], target: &str) -> Option<&'a str> {
    let target = target.to_ascii_uppercase();
    if target == "KEPUB" {
        return have.iter().copied().find(|f| f.eq_ignore_ascii_case("EPUB"));
    }
    SOURCES.iter().find_map(|s| have.iter().copied().find(|f| f.eq_ignore_ascii_case(s) && !f.eq_ignore_ascii_case(&target)))
}

const EXE: &str = if cfg!(windows) { "ebook-convert.exe" } else { "ebook-convert" };

/// Where Calibre usually installs `ebook-convert`, besides `PATH`.
pub fn known_locations() -> Vec<PathBuf> {
    let mut v: Vec<PathBuf> = Vec::new();
    if cfg!(target_os = "macos") {
        v.push("/Applications/calibre.app/Contents/MacOS/ebook-convert".into());
        if let Some(h) = std::env::var_os("HOME") {
            v.push(PathBuf::from(h).join("Applications/calibre.app/Contents/MacOS/ebook-convert"));
        }
    } else if cfg!(windows) {
        for var in ["ProgramFiles", "ProgramFiles(x86)", "ProgramW6432"] {
            if let Some(p) = std::env::var_os(var) {
                v.push(PathBuf::from(&p).join("Calibre2").join(EXE));
                v.push(PathBuf::from(p).join("Calibre").join(EXE));
            }
        }
        v.push(r"C:\Program Files\Calibre2\ebook-convert.exe".into());
    } else {
        v.push("/usr/bin/ebook-convert".into());
        v.push("/usr/local/bin/ebook-convert".into());
        v.push("/opt/calibre/ebook-convert".into());
    }
    v
}

/// Find `ebook-convert`: `$BS_EBOOK_CONVERT`, then `PATH`, then [`known_locations`].
pub fn find() -> Option<PathBuf> {
    if let Some(p) = std::env::var_os("BS_EBOOK_CONVERT").map(PathBuf::from) {
        return p.is_file().then_some(p);
    }
    let path = std::env::var_os("PATH").unwrap_or_default();
    std::env::split_paths(&path).map(|d| d.join(EXE)).chain(known_locations()).find(|p| p.is_file())
}

fn command(exe: &Path) -> Command {
    #[allow(unused_mut)]
    let mut c = Command::new(exe);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        c.creation_flags(CREATE_NO_WINDOW);
    }
    c
}

/// `ebook-convert --version` → e.g. "ebook-convert (calibre 7.26.0)".
pub fn version(exe: &Path) -> Option<String> {
    let out = command(exe).arg("--version").stdin(Stdio::null()).stderr(Stdio::null()).output().ok()?;
    String::from_utf8_lossy(&out.stdout).lines().map(str::trim).find(|l| !l.is_empty()).map(str::to_string)
}

/// Parse a progress line: `"34% Running transforms on e-book..."` → (34, "Running transforms on e-book...").
pub fn parse_progress(line: &str) -> Option<(u8, String)> {
    let l = line.trim();
    let (num, rest) = l.split_once('%')?;
    let n: u32 = num.trim().parse().ok()?;
    if n > 100 || num.trim().is_empty() || num.len() > 4 {
        return None;
    }
    Some((n as u8, rest.trim().to_string()))
}

/// Convert `src` to `dst` (format from `dst`'s extension). `progress(pct, message)`
/// is called for every progress line. Setting `cancel` kills the process.
/// On failure the last lines of output are part of the error.
pub fn run(exe: &Path, src: &Path, dst: &Path, cancel: &AtomicBool, mut progress: impl FnMut(u8, &str)) -> Result<()> {
    let mut child = command(exe)
        .arg(src)
        .arg(dst)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .with_context(|| format!("E:CANNOT_START|{}", serde_json::json!({"path": exe.display().to_string()})))?;
    let out = child.stdout.take().unwrap();
    let mut err = child.stderr.take().unwrap();
    let err_t = std::thread::spawn(move || {
        let mut s = String::new();
        let _ = err.read_to_string(&mut s);
        s
    });
    let (tx, rx) = std::sync::mpsc::channel::<String>();
    let out_t = std::thread::spawn(move || {
        for l in BufReader::new(out).split(b'\n').map_while(Result::ok) {
            // ebook-convert uses \r for in-place updates on some platforms
            for part in String::from_utf8_lossy(&l).split('\r') {
                if tx.send(part.to_string()).is_err() {
                    return;
                }
            }
        }
    });
    let mut tail: std::collections::VecDeque<String> = Default::default();
    let status = loop {
        while let Ok(l) = rx.try_recv() {
            if let Some((p, m)) = parse_progress(&l) {
                progress(p, &m);
            } else if !l.trim().is_empty() {
                tail.push_back(l.trim().to_string());
                if tail.len() > 8 {
                    tail.pop_front();
                }
            }
        }
        if cancel.load(Ordering::Relaxed) {
            let _ = child.kill();
            let _ = child.wait();
            let _ = std::fs::remove_file(dst);
            bail!("E:CANCELLED");
        }
        if let Some(s) = child.try_wait()? {
            break s;
        }
        std::thread::sleep(Duration::from_millis(50));
    };
    let _ = out_t.join();
    for l in rx.try_iter() {
        if let Some((p, m)) = parse_progress(&l) {
            progress(p, &m);
        } else if !l.trim().is_empty() {
            tail.push_back(l.trim().to_string());
        }
    }
    let stderr = err_t.join().unwrap_or_default();
    if !status.success() {
        let _ = std::fs::remove_file(dst);
        let msg: Vec<String> = stderr.lines().rev().filter(|l| !l.trim().is_empty()).take(4).map(str::to_string).collect::<Vec<_>>().into_iter().rev().chain(tail.iter().rev().take(2).cloned()).collect();
        bail!("E:EBOOK_CONVERT_FAILED|{}", serde_json::json!({"status": status.to_string(), "error": msg.join(" / ")}));
    }
    let ok = std::fs::metadata(dst).map(|m| m.len() > 0).unwrap_or(false);
    if !ok {
        bail!("E:EBOOK_CONVERT_NO_OUTPUT");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn progress_lines() {
        assert_eq!(parse_progress("34% Running transforms on e-book..."), Some((34, "Running transforms on e-book...".into())));
        assert_eq!(parse_progress("  1% Converting input to HTML...\r"), Some((1, "Converting input to HTML...".into())));
        assert_eq!(parse_progress("100%"), Some((100, String::new())));
        for no in ["InputFormatPlugin: EPUB Input running", "Parsed 50% of the file", "%", "101% x", "-3% x", "abc% x", ""] {
            assert_eq!(parse_progress(no), None, "{no}");
        }
    }

    #[test]
    fn sources_and_targets() {
        assert_eq!(pick_source(&["PDF", "EPUB"], "AZW3"), Some("EPUB"));
        assert_eq!(pick_source(&["EPUB"], "EPUB"), None);
        assert_eq!(pick_source(&["MOBI", "PDF"], "EPUB"), Some("MOBI"));
        assert_eq!(pick_source(&["PDF"], "KEPUB"), None);
        assert_eq!(pick_source(&["EPUB", "PDF"], "KEPUB"), Some("EPUB"));
        assert_eq!(extension("KEPUB"), "kepub.epub");
        assert_eq!(extension("azw3"), "azw3");
        assert!(TARGETS.contains(&"MOBI"));
        assert!(!known_locations().is_empty());
    }

    /// A fake `ebook-convert` (shell script): prints progress, writes the output file.
    #[cfg(unix)]
    fn fake(dir: &Path, body: &str) -> PathBuf {
        use std::os::unix::fs::PermissionsExt;
        let p = dir.join("ebook-convert");
        std::fs::write(&p, format!("#!/bin/sh\n[ \"$1\" = --noop ] && exit 0\n{body}\n")).unwrap();
        std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
        // Linux ETXTBSY: a parallel test forking right after our write can briefly hold the fd; wait until it execs
        for _ in 0..100 {
            match std::process::Command::new(&p).arg("--noop").stdout(Stdio::null()).stderr(Stdio::null()).status() {
                Err(e) if e.raw_os_error() == Some(26) => std::thread::sleep(std::time::Duration::from_millis(20)),
                _ => break,
            }
        }
        p
    }

    #[cfg(unix)]
    #[test]
    fn runs_fake_converter() {
        let d = tempfile::tempdir().unwrap();
        let exe = fake(
            d.path(),
            r#"if [ "$1" = "--version" ]; then echo "ebook-convert (calibre 7.0.0)"; exit 0; fi
echo "1% Converting input to HTML..."
echo "InputFormatPlugin: EPUB Input running"
printf "34%% Running transforms on e-book...\r"
echo "67% Creating AZW3 Output..."
echo "converted" > "$2"
echo "100% Output saved to $2""#,
        );
        assert_eq!(version(&exe).as_deref(), Some("ebook-convert (calibre 7.0.0)"));
        let src = d.path().join("a.epub");
        std::fs::write(&src, b"x").unwrap();
        let dst = d.path().join("a.azw3");
        let mut seen = Vec::new();
        run(&exe, &src, &dst, &AtomicBool::new(false), |p, m| seen.push((p, m.to_string()))).unwrap();
        assert_eq!(seen.iter().map(|s| s.0).collect::<Vec<_>>(), vec![1, 34, 67, 100]);
        assert_eq!(seen[1].1, "Running transforms on e-book...");
        assert_eq!(std::fs::read_to_string(&dst).unwrap().trim(), "converted");
    }

    #[cfg(unix)]
    #[test]
    fn failure_and_cancel() {
        let d = tempfile::tempdir().unwrap();
        let src = d.path().join("a.epub");
        std::fs::write(&src, b"x").unwrap();
        let dst = d.path().join("a.pdf");
        let bad = fake(d.path(), "echo '5% Converting'\necho 'ValueError: no such thing' >&2\nexit 3");
        let e = run(&bad, &src, &dst, &AtomicBool::new(false), |_, _| {}).unwrap_err().to_string();
        assert!(e.contains("ValueError"), "{e}");
        assert!(!dst.exists());

        let d2 = tempfile::tempdir().unwrap();
        let slow = fake(d2.path(), "echo '1% start'\nsleep 30\necho x > \"$2\"");
        let cancel = std::sync::Arc::new(AtomicBool::new(false));
        let c2 = cancel.clone();
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(300));
            c2.store(true, Ordering::Relaxed);
        });
        let t = std::time::Instant::now();
        let e = run(&slow, &src, &dst, &cancel, |_, _| {}).unwrap_err().to_string();
        assert!(e.contains("E:CANCELLED"), "{e}");
        assert!(t.elapsed() < Duration::from_secs(10));
    }
}
