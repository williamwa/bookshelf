//! F-211 crash reporting, local only and opt-in (prefs `crash_reports`,
//! default off). A Rust panic hook and the frontend's `window.onerror` /
//! `unhandledrejection` write reports to `<data dir>/crash-reports/`.
//! Nothing is uploaded: the user copies a report or opens the folder.
//!
//! Each report is two files: `<id>.json` is scrubbed (home folder, absolute
//! paths, e-book file names and quoted titles replaced) and is what "copy"
//! gives by default; `<id>.private.json` keeps the original text, used only
//! when the user ticks "include titles and paths" for that one report.

use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Once;

static ENABLED: AtomicBool = AtomicBool::new(false);
static HOOK: Once = Once::new();
/// Frontend reports this session (capped: an error in a render loop must
/// not fill the disk).
static JS_COUNT: AtomicUsize = AtomicUsize::new(0);
const JS_MAX: usize = 20;
const KEEP: usize = 50;

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Report {
    pub id: String,
    pub time_ms: f64,
    /// "panic" | "js"
    pub kind: String,
    pub version: String,
    pub os: String,
    pub arch: String,
    pub thread: String,
    pub message: String,
    pub location: String,
    pub backtrace: String,
    /// Frontend: the screen that was open.
    pub route: String,
}

#[derive(Serialize)]
pub struct Summary {
    id: String,
    time_ms: f64,
    kind: String,
    /// First line of the scrubbed message.
    title: String,
    version: String,
}

pub fn dir() -> PathBuf {
    bs_calibre::attach::default_data_dir().join("crash-reports")
}

/// Turn reporting on/off; the panic hook is installed once and checks the flag.
pub fn install(enabled: bool) {
    ENABLED.store(enabled, Ordering::SeqCst);
    if !enabled {
        return;
    }
    HOOK.call_once(|| {
        let prev = std::panic::take_hook();
        std::panic::set_hook(Box::new(move |info| {
            if ENABLED.load(Ordering::SeqCst) {
                let message = info.payload().downcast_ref::<&str>().map(|s| s.to_string()).or_else(|| info.payload().downcast_ref::<String>().cloned()).unwrap_or_else(|| "panic".into());
                let location = info.location().map(|l| format!("{}:{}:{}", l.file(), l.line(), l.column())).unwrap_or_default();
                let thread = std::thread::current().name().unwrap_or("?").to_string();
                let bt = std::backtrace::Backtrace::force_capture().to_string();
                let _ = write(Report { kind: "panic".into(), thread, message, location, backtrace: cap(&bt, 16_000), ..base() });
            }
            prev(info);
        }));
    });
}

fn base() -> Report {
    let t = super::now_ms();
    Report {
        id: format!("{}-{:04x}", t as u64, std::process::id() as u16 ^ (t as u64 % 65536) as u16),
        time_ms: t,
        version: env!("CARGO_PKG_VERSION").into(),
        os: std::env::consts::OS.into(),
        arch: std::env::consts::ARCH.into(),
        ..Default::default()
    }
}

fn cap(s: &str, n: usize) -> String {
    if s.len() <= n {
        return s.to_string();
    }
    let mut i = n;
    while !s.is_char_boundary(i) {
        i -= 1;
    }
    format!("{}\n…", &s[..i])
}

fn write(raw: Report) -> std::io::Result<()> {
    let d = dir();
    std::fs::create_dir_all(&d)?;
    let home = std::env::var("HOME").or_else(|_| std::env::var("USERPROFILE")).unwrap_or_default();
    let clean = Report {
        message: scrub(&raw.message, &home),
        location: scrub(&raw.location, &home),
        backtrace: scrub(&raw.backtrace, &home),
        route: scrub(&raw.route, &home),
        thread: scrub(&raw.thread, &home),
        ..raw.clone()
    };
    std::fs::write(d.join(format!("{}.private.json", raw.id)), serde_json::to_vec_pretty(&raw).unwrap_or_default())?;
    std::fs::write(d.join(format!("{}.json", raw.id)), serde_json::to_vec_pretty(&clean).unwrap_or_default())?;
    prune(&d);
    Ok(())
}

/// Keep the newest `KEEP` reports.
fn prune(d: &Path) {
    let mut ids = ids(d);
    if ids.len() <= KEEP {
        return;
    }
    ids.sort();
    for id in &ids[..ids.len() - KEEP] {
        remove(d, id);
    }
}

fn ids(d: &Path) -> Vec<String> {
    std::fs::read_dir(d)
        .map(|rd| {
            rd.flatten()
                .filter_map(|e| {
                    let n = e.file_name().to_string_lossy().into_owned();
                    let id = n.strip_suffix(".json")?;
                    (!id.ends_with(".private") && valid_id(id)).then(|| id.to_string())
                })
                .collect()
        })
        .unwrap_or_default()
}

fn valid_id(id: &str) -> bool {
    !id.is_empty() && id.len() < 40 && id.chars().all(|c| c.is_ascii_hexdigit() || c.is_ascii_digit() || c == '-')
}

fn remove(d: &Path, id: &str) {
    let _ = std::fs::remove_file(d.join(format!("{id}.json")));
    let _ = std::fs::remove_file(d.join(format!("{id}.private.json")));
}

const BOOK_EXT: &[&str] = &["epub", "kepub", "pdf", "mobi", "azw", "azw3", "prc", "txt", "fb2", "cbz", "cbr", "djvu", "docx", "rtf", "zip", "opf", "jpg", "jpeg", "png", "html", "htm", "db"];

/// Remove what could identify the user's books or folders: the home folder,
/// absolute paths (Rust source paths keep their last two parts), e-book
/// file names and text in title quotes (《》「」“”‘’). Generic by design:
/// it may over-scrub, never on purpose under-scrub.
pub fn scrub(s: &str, home: &str) -> String {
    let s = if home.len() > 1 { s.replace(home, "~") } else { s.to_string() };
    // 1. quoted titles
    let mut out = String::with_capacity(s.len());
    let pairs = [('《', '》'), ('「', '」'), ('『', '』'), ('“', '”'), ('‘', '’')];
    let mut it = s.chars().peekable();
    while let Some(c) = it.next() {
        if let Some(&(_, close)) = pairs.iter().find(|(o, _)| *o == c) {
            let mut inner = String::new();
            let mut closed = false;
            for d in it.by_ref() {
                if d == close {
                    closed = true;
                    break;
                }
                inner.push(d);
            }
            out.push(c);
            out.push('…');
            if closed {
                out.push(close);
            }
            continue;
        }
        out.push(c);
    }
    // 2. paths
    let chars: Vec<char> = out.chars().collect();
    let mut res = String::with_capacity(out.len());
    let mut i = 0;
    let stop = |c: char| matches!(c, '"' | '\'' | '`' | '\n' | ')' | ']' | '>' | ',' | ';' | '，' | '：' | '」' | '》' | '”');
    while i < chars.len() {
        let c = chars[i];
        let prev = if i == 0 { ' ' } else { chars[i - 1] };
        let starts = matches!(prev, ' ' | '\t' | '\n' | '"' | '\'' | '`' | '(' | '[' | '<' | '=' | ',' | '「' | '“' | '：')
            && (c == '/' && chars.get(i + 1).is_some_and(|n| !n.is_whitespace() && *n != '/')
                || c == '~' && chars.get(i + 1) == Some(&'/')
                || c.is_ascii_alphabetic() && chars.get(i + 1) == Some(&':') && matches!(chars.get(i + 2), Some('\\') | Some('/')));
        if !starts {
            res.push(c);
            i += 1;
            continue;
        }
        let mut j = i;
        while j < chars.len() && !stop(chars[j]) && !(chars[j] == ':' && chars.get(j + 1).is_none_or(|n| n.is_whitespace() || n.is_ascii_digit())) {
            j += 1;
        }
        let p: String = chars[i..j].iter().collect();
        let p = p.trim_end();
        let end = i + p.chars().count();
        if p.ends_with(".rs") {
            let parts: Vec<&str> = p.split(['/', '\\']).collect();
            res.push_str("…/");
            res.push_str(&parts[parts.len().saturating_sub(2)..].join("/"));
        } else {
            res.push_str("<path>");
        }
        i = end;
    }
    // 3. bare file names of books / images
    res.split_inclusive(char::is_whitespace)
        .map(|w| {
            let t = w.trim_end();
            let core = t.trim_matches(|c: char| matches!(c, '"' | '\'' | '`' | '(' | ')' | ',' | ':' | ';' | '.'));
            match core.rsplit_once('.') {
                Some((stem, ext)) if !stem.is_empty() && BOOK_EXT.contains(&ext.to_ascii_lowercase().as_str()) => w.replace(core, &format!("<file>.{}", ext.to_ascii_lowercase())),
                _ => w.to_string(),
            }
        })
        .collect()
}

fn text(r: &Report) -> String {
    let mut s = format!("Bookshelf {} crash report ({})\nid: {}\nos: {} {}\n", r.version, r.kind, r.id, r.os, r.arch);
    if !r.thread.is_empty() {
        s += &format!("thread: {}\n", r.thread);
    }
    if !r.route.is_empty() {
        s += &format!("screen: {}\n", r.route);
    }
    if !r.location.is_empty() {
        s += &format!("at: {}\n", r.location);
    }
    s += &format!("\n{}\n", r.message);
    if !r.backtrace.is_empty() {
        s += &format!("\n{}\n", r.backtrace);
    }
    s
}

fn read(id: &str, private: bool) -> Result<Report, String> {
    if !valid_id(id) {
        return Err("bad id".into());
    }
    let f = dir().join(if private { format!("{id}.private.json") } else { format!("{id}.json") });
    let b = std::fs::read(&f).map_err(|e| e.to_string())?;
    serde_json::from_slice(&b).map_err(|e| e.to_string())
}

// ---------------------------------------------------------------- commands

/// A frontend error (`window.onerror`, unhandled rejections, React error
/// boundary). Ignored unless the user enabled crash reports.
#[tauri::command]
pub fn crash_report_js(message: String, stack: Option<String>, route: Option<String>) -> bool {
    if !ENABLED.load(Ordering::SeqCst) || JS_COUNT.fetch_add(1, Ordering::SeqCst) >= JS_MAX {
        return false;
    }
    write(Report { kind: "js".into(), thread: "webview".into(), message: cap(&message, 4000), backtrace: cap(&stack.unwrap_or_default(), 12_000), route: route.unwrap_or_default(), ..base() }).is_ok()
}

#[tauri::command]
pub fn crash_list() -> Vec<Summary> {
    let mut v: Vec<Summary> = ids(&dir())
        .into_iter()
        .filter_map(|id| read(&id, false).ok())
        .map(|r| Summary { title: r.message.lines().next().unwrap_or("").chars().take(160).collect(), id: r.id, time_ms: r.time_ms, kind: r.kind, version: r.version })
        .collect();
    v.sort_by(|a, b| b.time_ms.total_cmp(&a.time_ms));
    v
}

/// The report as text; `details` = the unscrubbed version (per report, the
/// user's explicit choice).
#[tauri::command]
pub fn crash_get(id: String, details: Option<bool>) -> Result<String, String> {
    let d = details.unwrap_or(false);
    read(&id, d).or_else(|e| if d { read(&id, false) } else { Err(e) }).map(|r| text(&r))
}

/// Delete one report, or all when `id` is absent.
#[tauri::command]
pub fn crash_delete(id: Option<String>) -> usize {
    let d = dir();
    let ids = match id {
        Some(i) if valid_id(&i) => vec![i],
        Some(_) => vec![],
        None => ids(&d),
    };
    for i in &ids {
        remove(&d, i);
    }
    ids.len()
}

#[tauri::command]
pub fn crash_open_folder() -> Result<String, String> {
    let d = dir();
    std::fs::create_dir_all(&d).map_err(|e| e.to_string())?;
    #[cfg(target_os = "macos")]
    let r = std::process::Command::new("/usr/bin/open").arg(&d).spawn();
    #[cfg(target_os = "windows")]
    let r = std::process::Command::new("explorer").arg(&d).spawn();
    #[cfg(all(unix, not(target_os = "macos")))]
    let r = std::process::Command::new("xdg-open").arg(&d).spawn();
    r.map(|_| d.display().to_string()).map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::scrub;

    #[test]
    fn scrubs_paths_titles_and_files() {
        let h = "/Users/alice";
        assert_eq!(scrub("open /Users/alice/Books/Dune - Frank Herbert/Dune.epub: no such file", h), "open <path>: no such file");
        assert_eq!(scrub("failed: \"/Volumes/USB/My Books/x.pdf\"", h), "failed: \"<path>\"");
        assert_eq!(scrub("导入《三体》失败", h), "导入《…》失败");
        assert_eq!(scrub("cannot read Dune.epub now", h), "cannot read <file>.epub now");
        assert_eq!(scrub("at /Users/alice/.cargo/registry/src/x/foo-1.0/src/lib.rs:12:5", h), "at …/src/lib.rs:12:5");
        assert_eq!(scrub("see https://openlibrary.org/isbn/123", h), "see https://openlibrary.org/isbn/123");
        assert_eq!(scrub("C:\\Users\\bob\\Books\\a.mobi", h), "<path>");
        assert_eq!(scrub("index out of bounds: the len is 3 but the index is 7", h), "index out of bounds: the len is 3 but the index is 7");
    }
}
