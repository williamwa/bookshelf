//! Bookshelf → Shelfmere (2026-12-23): carry the WebView's storage over.
//!
//! The app was called Bookshelf until the rename. Everything keyed by a name we
//! control (identifier `dev.bookshelf.m0`, data dir `…/Bookshelf`, keychain service,
//! `.bookshelf/` in a library) deliberately keeps the old value, so libraries and
//! settings are simply still there. One thing follows the *executable's* name: a bare
//! (unbundled) macOS binary has no bundle id, so WebKit files its localStorage —
//! language, theme, layout, "onboarding done" — under `~/Library/WebKit/<binary name>`.
//! The binary went from `bookshelf-app` to `shelfmere`, so copy that folder once,
//! before the first WebView opens it. The old folder is never changed or deleted.

use std::path::{Path, PathBuf};

const OLD: &str = "bookshelf-app";
/// Written into the new folder: the copy is done, never do it again.
const MARK: &str = ".copied-from-bookshelf-app";

#[derive(Debug, PartialEq)]
enum Outcome {
    /// No storage of the old binary (or we are the old binary).
    Nothing,
    AlreadyDone,
    Copied,
}

fn copy_dir(src: &Path, dst: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(dst)?;
    for e in std::fs::read_dir(src)? {
        let e = e?;
        let (t, to) = (e.file_type()?, dst.join(e.file_name()));
        if t.is_dir() {
            copy_dir(&e.path(), &to)?;
        } else if t.is_file() && !e.file_name().to_string_lossy().ends_with("-shm") {
            // (-shm is SQLite's shared-memory index of the -wal: rebuilt on open)
            std::fs::copy(e.path(), &to)?;
        }
    }
    Ok(())
}

/// Copy `<webkit>/bookshelf-app` to `<webkit>/<exe>` unless that was done before.
/// A folder without our mark was made by a bench or a `BS_DATA_DIR` run, not by
/// the user's app: it is moved aside, not merged or deleted.
fn carry_over(webkit: &Path, exe: &str) -> std::io::Result<Outcome> {
    let (old, new) = (webkit.join(OLD), webkit.join(exe));
    if exe == OLD || !old.is_dir() {
        return Ok(Outcome::Nothing);
    }
    if new.join(MARK).exists() {
        return Ok(Outcome::AlreadyDone);
    }
    let pid = std::process::id();
    let tmp = webkit.join(format!(".{exe}.{pid}.tmp"));
    let _ = std::fs::remove_dir_all(&tmp);
    let done = copy_dir(&old, &tmp).and_then(|()| std::fs::write(tmp.join(MARK), b""));
    if let Err(e) = done {
        let _ = std::fs::remove_dir_all(&tmp);
        return Err(e);
    }
    if new.exists() {
        let mut aside = webkit.join(format!("{exe}.before-copy"));
        let mut n = 1;
        while aside.exists() {
            n += 1;
            aside = webkit.join(format!("{exe}.before-copy-{n}"));
        }
        std::fs::rename(&new, aside)?;
    }
    std::fs::rename(&tmp, &new)?;
    Ok(Outcome::Copied)
}

/// Call before the first WebView is created. Skipped for benches and for runs with
/// their own data dir: those must not depend on, or touch, the user's settings.
pub fn webview_storage(bench: bool) {
    if !cfg!(target_os = "macos") || bench || std::env::var_os("BS_DATA_DIR").is_some() {
        return;
    }
    let Some(home) = std::env::var_os("HOME").map(PathBuf::from) else { return };
    let Some(exe) = std::env::current_exe().ok().and_then(|p| p.file_name().map(|n| n.to_string_lossy().into_owned())) else { return };
    match carry_over(&home.join("Library/WebKit"), &exe) {
        Ok(Outcome::Copied) => eprintln!("[rename] copied the WebView settings of {OLD} to {exe}"),
        Ok(_) => {}
        Err(e) => eprintln!("[rename] could not copy the WebView settings of {OLD}: {e}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const LS: &str = "WebsiteData/Default/abc/abc/LocalStorage";

    fn put(root: &Path, rel: &str, s: &str) {
        let p = root.join(rel);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, s).unwrap();
    }
    fn get(root: &Path, rel: &str) -> Option<String> {
        std::fs::read_to_string(root.join(rel)).ok()
    }

    #[test]
    fn copies_once_and_keeps_the_old_folder() {
        let t = tempfile::tempdir().unwrap();
        let w = t.path();
        put(w, &format!("bookshelf-app/{LS}/localstorage.sqlite3"), "old settings");
        put(w, &format!("bookshelf-app/{LS}/localstorage.sqlite3-wal"), "wal");
        put(w, &format!("bookshelf-app/{LS}/localstorage.sqlite3-shm"), "shm");
        assert_eq!(carry_over(w, "shelfmere").unwrap(), Outcome::Copied);
        assert_eq!(get(w, &format!("shelfmere/{LS}/localstorage.sqlite3")).as_deref(), Some("old settings"));
        assert_eq!(get(w, &format!("shelfmere/{LS}/localstorage.sqlite3-wal")).as_deref(), Some("wal"));
        assert_eq!(get(w, &format!("shelfmere/{LS}/localstorage.sqlite3-shm")), None);
        assert_eq!(get(w, &format!("bookshelf-app/{LS}/localstorage.sqlite3")).as_deref(), Some("old settings"));
        // settings changed since: a second start must not bring the old ones back
        put(w, &format!("shelfmere/{LS}/localstorage.sqlite3"), "new settings");
        assert_eq!(carry_over(w, "shelfmere").unwrap(), Outcome::AlreadyDone);
        assert_eq!(get(w, &format!("shelfmere/{LS}/localstorage.sqlite3")).as_deref(), Some("new settings"));
        assert_eq!(std::fs::read_dir(w).unwrap().count(), 2, "no temp folder left");
    }

    #[test]
    fn a_folder_left_by_a_bench_does_not_block_the_copy() {
        let t = tempfile::tempdir().unwrap();
        let w = t.path();
        put(w, "bookshelf-app/x", "old settings");
        put(w, "shelfmere/x", "bench");
        assert_eq!(carry_over(w, "shelfmere").unwrap(), Outcome::Copied);
        assert_eq!(get(w, "shelfmere/x").as_deref(), Some("old settings"));
        assert_eq!(get(w, "shelfmere.before-copy/x").as_deref(), Some("bench"));
    }

    #[test]
    fn nothing_to_do() {
        let t = tempfile::tempdir().unwrap();
        assert_eq!(carry_over(t.path(), "shelfmere").unwrap(), Outcome::Nothing);
        assert_eq!(carry_over(&t.path().join("missing"), "shelfmere").unwrap(), Outcome::Nothing);
        put(t.path(), "bookshelf-app/x", "old");
        assert_eq!(carry_over(t.path(), "bookshelf-app").unwrap(), Outcome::Nothing);
        assert_eq!(std::fs::read_dir(t.path()).unwrap().count(), 1);
    }
}
