//! `shelfmere://` back-links (written by notes export, `bs_send::notes::backlink`):
//! `shelfmere://open?book=<uuid>&loc=<percent-encoded epubcfi>`.
//! Notes exported before the rename carry the same links as `bookshelf://…`: that
//! scheme stays registered (tauri.conf.json) and means exactly the same.
//!
//! URLs arrive from `tauri-plugin-deep-link` (macOS: Apple Events; Windows/Linux:
//! argv of a fresh launch, forwarded to the running app by single-instance).
//! They are parsed strictly here — only `open`, only `book` (a book key: the
//! uuid) and an optional `loc` (an EPUB CFI) — and queued; the UI drains the
//! queue with [`deeplink_take`] (on start and on every `deeplink` event, so a
//! link that arrives before the WebView listens is not lost) and resolves the
//! book in the open library with [`deeplink_resolve`]. Nothing in a link is
//! ever used as a path.

use super::bookshelf::{blocking, St};
use serde::Serialize;
use std::sync::Mutex;
use tauri::{AppHandle, Emitter, Manager, Runtime};

/// The scheme we write, then the ones we only read (the app was called Bookshelf until 2026-12).
pub const SCHEMES: [&str; 2] = ["shelfmere", "bookshelf"];
const MAX_URL: usize = 4096;
const MAX_BOOK: usize = 64;
const MAX_LOC: usize = 2048;

/// A parsed `shelfmere://open` link.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Link {
    pub book: String,
    pub loc: Option<String>,
}

/// Why a URL was not accepted.
#[derive(Debug, PartialEq)]
pub enum Reject {
    /// Not a `shelfmere:` URL at all (e.g. a file the OS asked us to open): ignored silently.
    Foreign,
    /// A `shelfmere:` URL we don't accept: reported to the user.
    Invalid(&'static str),
}

/// A book key as written by notes export: Calibre uuid, folder id (`f<hex>`), …
fn valid_book(s: &str) -> bool {
    !s.is_empty() && s.len() <= MAX_BOOK && s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
}

/// An EPUB CFI (foliate-js uses them for PDFs too): `epubcfi(…)`, printable, bounded.
fn valid_loc(s: &str) -> bool {
    s.len() <= MAX_LOC && s.starts_with("epubcfi(") && s.ends_with(')') && !s.chars().any(char::is_control)
}

/// Parse `shelfmere://open?book=<uuid>[&loc=<cfi>]`. Anything else is rejected.
pub fn parse(raw: &str) -> Result<Link, Reject> {
    let is_ours = raw.split_once(':').is_some_and(|(s, _)| SCHEMES.iter().any(|x| s.eq_ignore_ascii_case(x)));
    let ours = |why| if is_ours { Reject::Invalid(why) } else { Reject::Foreign };
    if raw.len() > MAX_URL {
        return Err(ours("too long"));
    }
    let u = url::Url::parse(raw).map_err(|_| ours("malformed"))?;
    if !SCHEMES.contains(&u.scheme()) {
        return Err(Reject::Foreign);
    }
    if !u.host_str().is_some_and(|h| h.eq_ignore_ascii_case("open")) || !(u.path().is_empty() || u.path() == "/") {
        return Err(Reject::Invalid("unknown action"));
    }
    if !u.username().is_empty() || u.password().is_some() || u.port().is_some() || u.fragment().is_some() {
        return Err(Reject::Invalid("unexpected url parts"));
    }
    let (mut book, mut loc) = (None, None);
    for (k, v) in u.query_pairs() {
        let slot = match k.as_ref() {
            "book" => &mut book,
            "loc" => &mut loc,
            _ => return Err(Reject::Invalid("unknown parameter")),
        };
        if slot.replace(v.into_owned()).is_some() {
            return Err(Reject::Invalid("duplicate parameter"));
        }
    }
    let book = book.filter(|b| valid_book(b)).ok_or(Reject::Invalid("bad book"))?;
    let loc = match loc {
        Some(l) if l.is_empty() => None,
        Some(l) if valid_loc(&l) => Some(l),
        Some(_) => return Err(Reject::Invalid("bad loc")),
        None => None,
    };
    Ok(Link { book, loc })
}

/// What the UI gets from [`deeplink_take`]: a link, or an error code for a rejected `shelfmere:` URL.
#[derive(Clone, Debug, Serialize)]
#[serde(untagged)]
pub enum Pending {
    Open(Link),
    Error { error: String },
}

#[derive(Default)]
pub struct Queue(Mutex<Vec<Pending>>);

/// Queue `urls`, tell the UI, bring the main window to the front.
pub fn handle<R: Runtime>(app: &AppHandle<R>, urls: impl IntoIterator<Item = String>) {
    let mut add = Vec::new();
    for raw in urls {
        match parse(&raw) {
            Ok(l) => add.push(Pending::Open(l)),
            Err(Reject::Foreign) => {}
            Err(Reject::Invalid(why)) => {
                eprintln!("[deeplink] rejected ({why}): {}", raw.chars().take(200).collect::<String>());
                add.push(Pending::Error { error: "E:DEEPLINK_INVALID".into() });
            }
        }
    }
    if add.is_empty() {
        return;
    }
    if let Some(q) = app.try_state::<Queue>() {
        let mut v = q.0.lock().unwrap();
        v.extend(add);
        let n = v.len();
        v.drain(..n.saturating_sub(16)); // a flood of links: keep the newest
    }
    let _ = app.emit("deeplink", ());
    focus_main(app);
}

pub fn focus_main<R: Runtime>(app: &AppHandle<R>) {
    if let Some(w) = app.get_webview_window("main") {
        let _ = w.unminimize();
        let _ = w.show();
        let _ = w.set_focus();
    }
}

/// Install the handlers (call from `setup`, after the deep-link plugin).
pub fn install<R: Runtime>(app: &tauri::App<R>, bench: bool) {
    use tauri_plugin_deep_link::DeepLinkExt;
    app.manage(Queue::default());
    // Windows/Linux: write the scheme handler for this executable (an unbundled / AppImage run
    // isn't registered by an installer). Benches never touch the user's registry / mimeapps.
    #[cfg(any(windows, target_os = "linux"))]
    if !bench {
        if let Err(e) = app.deep_link().register_all() {
            eprintln!("[deeplink] register {SCHEMES:?} failed: {e}");
        }
    }
    #[cfg(not(any(windows, target_os = "linux")))]
    let _ = bench;
    let h = app.handle().clone();
    app.deep_link().on_open_url(move |e| handle(&h, e.urls().into_iter().map(String::from)));
    // started by a link (Windows/Linux: argv; macOS delivers it later through on_open_url)
    if let Ok(Some(urls)) = app.deep_link().get_current() {
        handle(app.handle(), urls.into_iter().map(String::from));
    }
}

/// Drain the queued links (oldest first).
#[tauri::command]
pub fn deeplink_take(q: tauri::State<'_, Queue>) -> Vec<Pending> {
    std::mem::take(&mut *q.0.lock().unwrap())
}

#[derive(Serialize)]
pub struct Found {
    id: i64,
    title: String,
}

/// The book with key `book` in the open library (waits for the index).
/// `E:DEEPLINK_NOT_FOUND|{"title"}` when it isn't there (title from reading data, if known).
#[tauri::command]
pub async fn deeplink_resolve(state: St<'_>, book: String) -> Result<Found, String> {
    if !valid_book(&book) {
        return Err("E:DEEPLINK_INVALID".into());
    }
    let st = state.inner().clone();
    blocking(move || {
        let l = st.wait_lib()?;
        let lib = &l.lib;
        if let Some(r) = (0..lib.ids.len()).find(|&r| lib.uuid.get(r) == book) {
            return Ok(Found { id: lib.ids[r], title: lib.title.get(r).to_string() });
        }
        let title = st.ud().notes(None).ok().and_then(|v| v.into_iter().find(|n| n.book == book)).map(|n| n.title).unwrap_or_default();
        Err(format!("E:DEEPLINK_NOT_FOUND|{}", serde_json::json!({ "title": title })))
    })
    .await
}

#[cfg(test)]
mod tests {
    use super::*;
    use bs_send::notes::backlink;

    fn ok(book: &str, loc: Option<&str>) -> Result<Link, Reject> {
        Ok(Link { book: book.into(), loc: loc.map(str::to_string) })
    }

    #[test]
    fn round_trips_notes_export_links() {
        let uuid = "0b1c2d3e-4f50-6172-8394-a5b6c7d8e9f0";
        let cfi = "epubcfi(/6/4!/4/2[c1]/10,/1:0,/1:42)";
        assert_eq!(parse(&backlink(uuid, cfi)), ok(uuid, Some(cfi)));
        assert_eq!(parse(&backlink(uuid, "")), ok(uuid, None));
        assert_eq!(parse(&backlink("f1a2b", "epubcfi(/6/2!/4:0)")), ok("f1a2b", Some("epubcfi(/6/2!/4:0)")));
        assert_eq!(parse("shelfmere://open?book=u-1&loc=epubcfi%28%2F6%2F4%21%2F4%3A0%29"), ok("u-1", Some("epubcfi(/6/4!/4:0)")));
        assert_eq!(parse("shelfmere://open/?book=u-1"), ok("u-1", None));
        assert_eq!(parse("SHELFMERE://OPEN?book=u-1"), ok("u-1", None)); // scheme and action are case-insensitive
        assert_eq!(parse("shelfmere://open?book=u-1&loc="), ok("u-1", None));
    }

    #[test]
    fn links_from_before_the_rename_still_open() {
        let uuid = "0b1c2d3e-4f50-6172-8394-a5b6c7d8e9f0";
        assert_eq!(parse(&format!("bookshelf://open?book={uuid}&loc=epubcfi%28%2F6%2F4%21%2F4%3A0%29")), ok(uuid, Some("epubcfi(/6/4!/4:0)")));
        assert_eq!(parse("BOOKSHELF://OPEN?book=u-1"), ok("u-1", None));
        assert!(matches!(parse("bookshelf://delete?book=u-1"), Err(Reject::Invalid(_))));
        assert!(matches!(parse("bookshelf://open?book=../../etc/passwd"), Err(Reject::Invalid(_))));
    }

    /// The OS hands us a link only if its scheme is registered.
    #[test]
    fn every_scheme_is_registered() {
        let conf: serde_json::Value = serde_json::from_str(include_str!("../tauri.conf.json")).unwrap();
        assert_eq!(conf["plugins"]["deep-link"]["desktop"]["schemes"], serde_json::json!(SCHEMES));
    }

    #[test]
    fn ignores_other_schemes() {
        for u in ["file:///Users/x/book.epub", "https://example.com/open?book=u-1", "shelfmerex://open?book=u-1", "bookshelfx://open?book=u-1", "", "not a url", "/etc/passwd"] {
            assert_eq!(parse(u), Err(Reject::Foreign), "{u}");
        }
    }

    #[test]
    fn rejects_everything_else() {
        let bad = [
            "shelfmere://delete?book=u-1",
            "shelfmere://open/../../etc?book=u-1",
            "shelfmere://open/x?book=u-1",
            "shelfmere:open?book=u-1",
            "shelfmere:///open?book=u-1",
            "shelfmere://open",
            "shelfmere://open?",
            "shelfmere://open?book=",
            "shelfmere://open?loc=epubcfi(/6/2)",
            "shelfmere://open?book=u-1&book=u-2",
            "shelfmere://open?book=u-1&loc=epubcfi(/6/2)&loc=epubcfi(/6/4)",
            "shelfmere://open?book=u-1&path=/etc/passwd",
            "shelfmere://open?book=u-1&cmd=rm",
            "shelfmere://open?book=../../etc/passwd",
            "shelfmere://open?book=%2Fetc%2Fpasswd",
            "shelfmere://open?book=C:%5Cwin",
            "shelfmere://open?book=id:12",
            "shelfmere://open?book=u%201",
            "shelfmere://open?book=u-1%00",
            "shelfmere://open?book=u-1&loc=/etc/passwd",
            "shelfmere://open?book=u-1&loc=javascript:alert(1)",
            "shelfmere://open?book=u-1&loc=epubcfi(/6/2",
            "shelfmere://open?book=u-1&loc=epubcfi(/6/2%0A)",
            "shelfmere://open?book=u-1#frag",
            "shelfmere://user:pw@open?book=u-1",
            "shelfmere://open:80?book=u-1",
        ];
        for u in bad {
            assert!(matches!(parse(u), Err(Reject::Invalid(_))), "{u} -> {:?}", parse(u));
        }
        let long = format!("shelfmere://open?book={}", "a".repeat(MAX_BOOK + 1));
        assert!(matches!(parse(&long), Err(Reject::Invalid(_))));
        let long = format!("shelfmere://open?book=u-1&loc=epubcfi({})", "a".repeat(MAX_LOC));
        assert!(matches!(parse(&long), Err(Reject::Invalid(_))));
        let huge = format!("shelfmere://open?book=u-1&x={}", "a".repeat(MAX_URL));
        assert_eq!(parse(&huge), Err(Reject::Invalid("too long")));
    }
}
