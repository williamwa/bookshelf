//! Content-security hardening (ADR-0020; M1 slice 4).
//!
//! The main layer is the CSP in `tauri.conf.json` (book content renders in
//! same-origin `blob:` iframes, which inherit it; iframe `sandbox` does nothing
//! on WebKit). This module adds the Rust-side layers:
//!
//! - [`nav_guard`]: no frame (the app or a book's iframe) may navigate away
//!   from the app's own origin — catches `<meta refresh>`, `target=_top` links
//!   and anything else CSP has no directive for (`navigate-to` was dropped).
//! - [`library_file`]: files served by `bookfile://` / `cover://` must lie
//!   inside the current library; Calibre paths are built from `metadata.db`
//!   strings, which a crafted library could point anywhere.
//! - [`bench_only`]: the M0 `book://` corpus protocol is for benches only.

use bs_calibre::Library;
use std::path::{Component, Path, PathBuf};
use tauri::plugin::{Builder, TauriPlugin};
use tauri::{Manager, Runtime, Url};

/// May a frame navigate to `url`? Only the app's own origin (`tauri://localhost`
/// on macOS/Linux, `http(s)://tauri.localhost` on Windows, the Vite dev server
/// in debug builds), `blob:` documents of that origin (book sections) and
/// `about:blank`/`about:srcdoc`.
pub fn nav_allowed(url: &Url, dev: Option<&Url>) -> bool {
    let own = |u: &Url| match u.scheme() {
        "tauri" => u.host_str() == Some("localhost"),
        "http" | "https" => u.host_str() == Some("tauri.localhost") || dev.is_some_and(|d| d.origin() == u.origin()),
        _ => false,
    };
    match url.scheme() {
        "about" => matches!(url.path(), "blank" | "srcdoc"),
        // blob:<origin>/<uuid>
        "blob" => Url::parse(url.path()).is_ok_and(|inner| own(&inner)),
        _ => own(url),
    }
}

/// Tauri plugin applying [`nav_allowed`] to every navigation of every frame
/// (wry's WKWebView navigation delegate asks for subframes too).
pub fn nav_guard<R: Runtime>() -> TauriPlugin<R> {
    Builder::new("nav-guard")
        .on_navigation(|wv, url| {
            let dev = if cfg!(debug_assertions) { wv.config().build.dev_url.clone() } else { None };
            let ok = nav_allowed(url, dev.as_ref());
            if !ok {
                eprintln!("[nav] blocked navigation to {url}");
            }
            ok
        })
        .build()
}

/// `p` with no `..`, root or prefix components after `root` (no filesystem access).
fn lexically_under(root: &Path, p: &Path) -> bool {
    p.strip_prefix(root).is_ok_and(|rel| rel.components().all(|c| matches!(c, Component::Normal(_))))
}

/// Calibre library file: `p` resolved (symlinks, `..`) must lie under the
/// resolved library root. Returns the resolved path to read.
pub fn calibre_file(root: &Path, p: &Path) -> Result<PathBuf, String> {
    let root_c = root.canonicalize().map_err(|e| format!("{}: {e}", root.display()))?;
    let pc = p.canonicalize().map_err(|e| format!("{}: {e}", p.display()))?;
    if pc.starts_with(&root_c) {
        Ok(pc)
    } else {
        eprintln!("[sec] refused {} (outside library {})", p.display(), root.display());
        Err(format!("refused: {} is outside the library", p.display()))
    }
}

/// A file of `lib` about to be served. Folder libraries list only scanned
/// entries (`root.join(rel)`; symlinked *files* are followed on purpose), so a
/// lexical check suffices; Calibre paths are resolved and contained.
pub fn library_file(lib: &Library, p: &Path) -> Result<PathBuf, String> {
    if lib.folder.is_some() {
        if lexically_under(&lib.root, p) {
            Ok(p.to_path_buf())
        } else {
            eprintln!("[sec] refused {} (outside folder {})", p.display(), lib.root.display());
            Err(format!("refused: {} is outside the library", p.display()))
        }
    } else {
        calibre_file(&lib.root, p)
    }
}

/// `book://` serves the M0 bench corpus; refuse it outside bench runs.
pub fn bench_only() -> bool {
    std::env::var_os("BS_BENCH").is_some()
}

/// While a [`Busy`] is alive the process opts out of macOS App Nap. Without
/// it, hiding the window for 60s made index work 4.4x slower (bench
/// `app-bg`: Rust threads drop to background QoS, not just WebKit). Counted,
/// so overlapping jobs share one activity; idle time still naps.
pub struct Busy(());

#[cfg(target_os = "macos")]
mod nap {
    use objc2::rc::Retained;
    use objc2::runtime::{NSObjectProtocol, ProtocolObject};
    use objc2_foundation::{NSActivityOptions, NSProcessInfo, NSString};
    use std::sync::Mutex;

    struct Token(Retained<ProtocolObject<dyn NSObjectProtocol>>);
    // The activity token is an immutable Foundation object; endActivity is
    // documented thread-safe.
    unsafe impl Send for Token {}
    static STATE: Mutex<(usize, Option<Token>)> = Mutex::new((0, None));

    pub fn begin() {
        let mut s = STATE.lock().unwrap();
        s.0 += 1;
        if s.1.is_none() {
            let t = NSProcessInfo::processInfo().beginActivityWithOptions_reason(
                NSActivityOptions::UserInitiatedAllowingIdleSystemSleep,
                &NSString::from_str("Bookshelf background work"),
            );
            s.1 = Some(Token(t));
        }
    }
    pub fn end() {
        let mut s = STATE.lock().unwrap();
        s.0 -= 1;
        if s.0 == 0 {
            if let Some(Token(t)) = s.1.take() {
                unsafe { NSProcessInfo::processInfo().endActivity(&t) };
            }
        }
    }
}
#[cfg(not(target_os = "macos"))]
mod nap {
    pub fn begin() {}
    pub fn end() {}
}

pub fn busy() -> Busy {
    nap::begin();
    Busy(())
}
impl Drop for Busy {
    fn drop(&mut self) {
        nap::end();
    }
}

/// Bench `BS_BENCH=bg-task` (M0 §4.2: WebKit throttles background windows;
/// our long work must not care). Runs a real background workload — open the
/// `BS_LIB` Calibre index and compute its sort ranks — on a plain Rust
/// thread: window visible; hidden for 60s without [`busy`] (control: App
/// Nap); still hidden, holding [`busy`] like the app's job paths. Writes
/// `BS_BENCH_OUT`, exits.
pub fn maybe_bg_bench<R: Runtime>(app: tauri::AppHandle<R>) {
    if std::env::var("BS_BENCH").ok().as_deref() != Some("bg-task") {
        return;
    }
    std::thread::spawn(move || {
        use std::time::{Duration, Instant};
        let params: serde_json::Value =
            std::env::var("BS_BENCH_PARAMS").ok().and_then(|v| serde_json::from_str(&v).ok()).unwrap_or_default();
        let wait = Duration::from_secs(params["wait_s"].as_u64().unwrap_or(60));
        let reps = params["reps"].as_u64().unwrap_or(7) as usize;
        let lib = PathBuf::from(std::env::var("BS_LIB").unwrap_or_default());
        let coll = bs_calibre::sort::collator("zh");
        let work = || -> Result<Vec<f64>, String> {
            (0..reps)
                .map(|_| {
                    let t = Instant::now();
                    let l = Library::open(&lib).map_err(|e| format!("{e:#}"))?;
                    std::hint::black_box(bs_calibre::sort::Ranks::compute(&l, &coll));
                    Ok(t.elapsed().as_secs_f64() * 1000.0)
                })
                .collect()
        };
        let win = app.get_webview_window("main");
        let run = || -> Result<serde_json::Value, String> {
            std::thread::sleep(Duration::from_secs(2));
            let visible = work()?;
            if let Some(w) = &win {
                w.hide().map_err(|e| e.to_string())?;
            }
            std::thread::sleep(wait);
            let hidden_no_guard = work()?; // control: App Nap, as before the fix
            std::thread::sleep(Duration::from_secs(10));
            // a job that starts while the app is already napping, as the
            // app's index/scan/thumbnail paths do
            let hidden = {
                let _b = busy();
                work()?
            };
            Ok(serde_json::json!({ "bench": "bg-task", "wait_s": wait.as_secs(), "reps": reps,
                "visible_ms": visible, "hidden_no_guard_ms": hidden_no_guard, "hidden_after_wait_ms": hidden }))
        };
        let report = run().unwrap_or_else(|e| serde_json::json!({ "bench": "bg-task", "error": e }));
        let out = std::env::var("BS_BENCH_OUT").unwrap_or_else(|_| "bench-report.json".into());
        let _ = std::fs::write(&out, serde_json::to_vec_pretty(&report).unwrap_or_default());
        app.exit(0);
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn u(s: &str) -> Url {
        Url::parse(s).unwrap()
    }

    #[test]
    fn navigation() {
        let dev = u("http://localhost:5173");
        for ok in [
            "tauri://localhost/",
            "tauri://localhost/index.html#x",
            "http://tauri.localhost/",
            "blob:tauri://localhost/0b6e0a0e-1a2b-4c3d-9e8f-001122334455",
            "blob:http://tauri.localhost/0b6e0a0e",
            "about:blank",
            "about:srcdoc",
        ] {
            assert!(nav_allowed(&u(ok), None), "{ok}");
        }
        assert!(nav_allowed(&u("http://localhost:5173/src/main.jsx"), Some(&dev)));
        assert!(nav_allowed(&u("blob:http://localhost:5173/abc"), Some(&dev)));
        for bad in [
            "http://127.0.0.1:8000/exec/meta-refresh",
            "https://example.com/",
            "http://localhost:5173/",
            "http://evil.tauri.localhost/",
            "tauri://evil/",
            "blob:https://example.com/abc",
            "javascript:alert(1)",
            "data:text/html,<script>1</script>",
            "file:///etc/passwd",
            "bookfile://localhost/1/EPUB",
            "ipc://localhost/plugin:x",
            "about:config",
        ] {
            assert!(!nav_allowed(&u(bad), None), "{bad}");
        }
        assert!(!nav_allowed(&u("http://localhost:5174/"), Some(&dev)));
    }

    #[test]
    fn calibre_containment() {
        let base = std::env::temp_dir().join(format!("bs-hardening-{}", std::process::id()));
        let lib = base.join("lib");
        let book = lib.join("Author/Title (1)");
        std::fs::create_dir_all(&book).unwrap();
        std::fs::write(book.join("Title.epub"), b"x").unwrap();
        std::fs::write(base.join("secret.epub"), b"s").unwrap();
        assert!(calibre_file(&lib, &book.join("Title.epub")).is_ok());
        // `path`/`name` columns crafted to escape
        assert!(calibre_file(&lib, &lib.join("Author/../../secret.epub")).is_err());
        assert!(calibre_file(&lib, &lib.join("/etc/hosts")).is_err());
        assert!(calibre_file(&lib, &book.join("missing.epub")).is_err());
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(base.join("secret.epub"), book.join("Link.epub")).unwrap();
            assert!(calibre_file(&lib, &book.join("Link.epub")).is_err(), "symlink out of the library");
            // library root itself reached through a symlink is fine
            std::os::unix::fs::symlink(&lib, base.join("alias")).unwrap();
            assert!(calibre_file(&base.join("alias"), &base.join("alias/Author/Title (1)/Title.epub")).is_ok());
        }
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn folder_containment() {
        let root = Path::new("/books");
        assert!(lexically_under(root, Path::new("/books/a/b.epub")));
        assert!(!lexically_under(root, Path::new("/books/../etc/passwd")));
        assert!(!lexically_under(root, Path::new("/other/b.epub")));
        assert!(!lexically_under(root, Path::new("/booksx/b.epub")));
    }
}
