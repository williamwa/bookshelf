//! Inbox (F-205), cleanup rules (F-213), merge (F-206) and online metadata
//! (F-204) commands for Shelfmere libraries.
//!
//! The rules and suggestion store live in `bs_library::inbox`; HTTP lives in
//! `bs_online` (Rust side, so the webview's CSP stays closed). Online lookups
//! only send ISBN / title / first author, and only when the user asks for
//! them — or, if they opted in (`auto_fetch`, off by default), for the ISBNs
//! of freshly imported books, whose results become Inbox suggestions.
//!
//! Events: `inbox-changed` (open suggestion count) after every change.

use crate::bookshelf::{active, blocking, e, mutate, St};
use bs_library::Library as Shelf;
use bs_online::{Cached, Candidate, GoogleBooks, NetHttp, OpenLibrary, Provider, Query};
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};
use std::path::PathBuf;
use std::sync::OnceLock;
use tauri::Emitter;

// ---------------------------------------------------------------- settings

/// App-wide online settings (`metadata-online.json` in the app data dir).
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct OnlineCfg {
    /// The user's own Google Books API key (keyless requests share a tiny quota).
    pub google_key: Option<String>,
    /// Look up freshly imported books by ISBN and file the results as suggestions.
    pub auto_fetch: bool,
}

fn cfg_path() -> PathBuf {
    bs_calibre::attach::default_data_dir().join("metadata-online.json")
}

fn cfg() -> OnlineCfg {
    std::fs::read(cfg_path()).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
}

fn http() -> &'static Cached<NetHttp> {
    static H: OnceLock<Cached<NetHttp>> = OnceLock::new();
    H.get_or_init(|| Cached::new(NetHttp::new(), bs_calibre::attach::default_data_dir().join("online-cache")))
}

fn emit_count(app: &tauri::AppHandle, shelf: &Shelf) {
    if let Ok(n) = shelf.inbox_count() {
        let _ = app.emit("inbox-changed", n);
    }
}

#[derive(Serialize)]
pub struct InboxSettings {
    /// Per library: run the cleanup rules on new imports (default on).
    auto_rules: Option<bool>,
    auto_fetch: bool,
    google_key: String,
}

#[tauri::command]
pub async fn shelf_inbox_settings_get(state: St<'_>) -> Result<InboxSettings, String> {
    let st = state.inner().clone();
    blocking(move || {
        let c = cfg();
        Ok(InboxSettings { auto_rules: active(&st).ok().map(|s| s.auto_rules()), auto_fetch: c.auto_fetch, google_key: c.google_key.unwrap_or_default() })
    })
    .await
}

#[tauri::command]
pub async fn shelf_inbox_settings_set(state: St<'_>, auto_rules: Option<bool>, auto_fetch: Option<bool>, google_key: Option<String>) -> Result<(), String> {
    let st = state.inner().clone();
    blocking(move || {
        if let Some(on) = auto_rules {
            active(&st)?.set_auto_rules(on).map_err(e)?;
        }
        if auto_fetch.is_some() || google_key.is_some() {
            let mut c = cfg();
            if let Some(a) = auto_fetch {
                c.auto_fetch = a;
            }
            if let Some(k) = google_key {
                let k = k.trim().to_string();
                c.google_key = (!k.is_empty()).then_some(k);
            }
            let p = cfg_path();
            let _ = std::fs::create_dir_all(p.parent().unwrap());
            std::fs::write(&p, serde_json::to_vec_pretty(&c).unwrap()).map_err(|x| x.to_string())?;
        }
        Ok(())
    })
    .await
}

// ---------------------------------------------------------------- inbox

#[tauri::command]
pub async fn shelf_inbox_list(state: St<'_>) -> Result<Vec<bs_library::inbox::Suggestion>, String> {
    let st = state.inner().clone();
    blocking(move || active(&st)?.suggestions().map_err(e)).await
}

/// Open suggestion count (sidebar badge). 0 for non-Shelfmere libraries.
#[tauri::command]
pub async fn shelf_inbox_count(state: St<'_>) -> Result<i64, String> {
    let st = state.inner().clone();
    blocking(move || Ok(active(&st).ok().map(|s| s.inbox_count().unwrap_or(0)).unwrap_or(0))).await
}

/// Re-run the rules (all books, or `ids`).
#[tauri::command]
pub async fn shelf_inbox_scan(app: tauri::AppHandle, state: St<'_>, ids: Option<Vec<i64>>) -> Result<usize, String> {
    let st = state.inner().clone();
    blocking(move || {
        let s = active(&st)?;
        scan_tracked(&app, &st, &s, ids.as_deref())
    })
    .await
}

/// Inbox scan reported to the activity centre.
pub(crate) fn scan_tracked(app: &tauri::AppHandle, st: &crate::AppState, s: &Shelf, ids: Option<&[i64]>) -> Result<usize, String> {
    let jid = crate::jobs::start(app, "inbox-scan", crate::jobs::lib_of(st), None, None);
    match s.scan(ids).map_err(e) {
        Ok(n) => {
            emit_count(app, s);
            crate::jobs::progress(app, jid, n, n, 0, "");
            crate::jobs::finish(app, jid, "done", None, vec![], Some(json!({ "flagged": n })));
            Ok(n)
        }
        Err(x) => {
            crate::jobs::finish(app, jid, "failed", Some(x.clone()), vec![], None);
            Err(x)
        }
    }
}

#[tauri::command]
pub async fn shelf_inbox_accept(app: tauri::AppHandle, state: St<'_>, ids: Vec<i64>) -> Result<bs_library::inbox::AcceptReport, String> {
    let a = app.clone();
    mutate(app, state.inner().clone(), move |s| {
        let r = s.accept(&ids);
        emit_count(&a, s);
        r
    })
    .await
}

#[tauri::command]
pub async fn shelf_inbox_accept_rule(app: tauri::AppHandle, state: St<'_>, rule: String) -> Result<bs_library::inbox::AcceptReport, String> {
    let a = app.clone();
    mutate(app, state.inner().clone(), move |s| {
        let r = s.accept_rule(&rule);
        emit_count(&a, s);
        r
    })
    .await
}

#[tauri::command]
pub async fn shelf_inbox_reject(app: tauri::AppHandle, state: St<'_>, ids: Option<Vec<i64>>, rule: Option<String>) -> Result<usize, String> {
    let st = state.inner().clone();
    blocking(move || {
        let s = active(&st)?;
        let mut n = 0;
        if let Some(ids) = ids {
            n += s.reject(&ids).map_err(e)?;
        }
        if let Some(r) = rule {
            n += s.reject_rule(&r).map_err(e)?;
        }
        emit_count(&app, &s);
        Ok(n)
    })
    .await
}

// ---------------------------------------------------------------- locks, merge, cover

#[tauri::command]
pub async fn shelf_locks_get(state: St<'_>, id: i64) -> Result<Vec<String>, String> {
    let st = state.inner().clone();
    blocking(move || active(&st)?.locks(id).map_err(e)).await
}

#[tauri::command]
pub async fn shelf_locks_set(app: tauri::AppHandle, state: St<'_>, id: i64, field: String, on: bool) -> Result<Vec<String>, String> {
    let st = state.inner().clone();
    blocking(move || {
        let s = active(&st)?;
        s.set_lock(id, &field, on).map_err(e)?;
        emit_count(&app, &s);
        s.locks(id).map_err(e)
    })
    .await
}

/// Merge `others` into `keep`. `winners`: `{field: book id | "union"}`.
#[tauri::command]
pub async fn shelf_merge(app: tauri::AppHandle, state: St<'_>, keep: i64, others: Vec<i64>, winners: Map<String, Value>) -> Result<bs_library::merge::MergeReport, String> {
    let a = app.clone();
    mutate(app, state.inner().clone(), move |s| {
        let r = s.merge(keep, &others, &winners);
        emit_count(&a, s);
        r
    })
    .await
}

/// Replace a book's cover from an image file (`path: null` removes it). Undoable.
#[tauri::command]
pub async fn shelf_set_cover(app: tauri::AppHandle, state: St<'_>, id: i64, path: Option<String>) -> Result<i64, String> {
    mutate(app, state.inner().clone(), move |s| {
        let bytes = match &path {
            Some(p) => {
                let m = std::fs::metadata(p)?;
                anyhow::ensure!(m.len() < 40 << 20, "image too large");
                Some(std::fs::read(p)?)
            }
            None => None,
        };
        s.set_cover_file(id, bytes.as_deref(), if path.is_some() { "file" } else { "removed" })
    })
    .await
}

// ---------------------------------------------------------------- online

fn providers(c: &OnlineCfg) -> (OpenLibrary, GoogleBooks) {
    (OpenLibrary, GoogleBooks { key: c.google_key.clone() })
}

/// A candidate as `shelf_update`-shaped fields. `identifiers` keeps the
/// book's existing ones and adds the ISBN.
fn candidate_fields(c: &Candidate, ids: &[(String, String)]) -> Map<String, Value> {
    let mut m = Map::new();
    if !c.title.is_empty() {
        m.insert("title".into(), json!(c.title));
    }
    if !c.authors.is_empty() {
        m.insert("authors".into(), json!(c.authors));
    }
    if let Some(p) = &c.publisher {
        m.insert("publisher".into(), json!(p));
    }
    if let Some(d) = &c.pubdate {
        m.insert("pubdate".into(), json!(d));
    }
    if let Some(d) = &c.description {
        m.insert("description".into(), json!(d));
    }
    if !c.languages.is_empty() {
        m.insert("languages".into(), json!(c.languages));
    }
    if !c.tags.is_empty() {
        m.insert("tags".into(), json!(c.tags));
    }
    if let Some(i) = &c.isbn {
        let mut o: Map<String, Value> = ids.iter().map(|(k, v)| (k.clone(), json!(v))).collect();
        if o.get("isbn").and_then(Value::as_str).and_then(bs_online::norm_isbn).as_deref() != Some(i) {
            o.insert("isbn".into(), json!(i));
            m.insert("identifiers".into(), Value::Object(o));
        }
    }
    m
}

#[derive(Serialize)]
pub struct OnlineCandidate {
    #[serde(flatten)]
    candidate: Candidate,
    fields: Map<String, Value>,
}

#[derive(Serialize)]
pub struct OnlineLookup {
    query: Query,
    /// Current values, same shapes as `fields`.
    current: Map<String, Value>,
    locks: Vec<String>,
    candidates: Vec<OnlineCandidate>,
    errors: Vec<(String, String)>,
}

fn current_fields(b: &bs_library::opf::BookFull) -> Map<String, Value> {
    let mut m = Map::new();
    m.insert("title".into(), json!(b.title));
    m.insert("authors".into(), json!(b.authors.iter().map(|a| &a.0).collect::<Vec<_>>()));
    m.insert("publisher".into(), json!(b.publisher));
    m.insert("pubdate".into(), json!(b.pubdate.as_deref().map(|d| d.get(..10).unwrap_or(d))));
    m.insert("description".into(), json!(b.description));
    m.insert("languages".into(), json!(b.languages));
    m.insert("tags".into(), json!(b.tags));
    m.insert("identifiers".into(), Value::Object(b.identifiers.iter().map(|(k, v)| (k.clone(), json!(v))).collect()));
    m.insert("has_cover".into(), json!(b.has_cover));
    m
}

/// Look a book up online (user-triggered). `query` overrides the search
/// terms (the dialog lets the user edit them); default: the book's ISBN,
/// title and first author.
#[tauri::command]
pub async fn shelf_online_lookup(app: tauri::AppHandle, state: St<'_>, id: i64, query: Option<Query>) -> Result<OnlineLookup, String> {
    let st = state.inner().clone();
    blocking(move || {
        let s = active(&st)?;
        let b = s.book(id).map_err(e)?;
        let jid = crate::jobs::start(&app, "online-lookup", crate::jobs::lib_of(&st), None, None);
        crate::jobs::progress(&app, jid, 0, 1, 0, &b.title);
        let q = query.unwrap_or_else(|| Query {
            isbn: b.identifiers.iter().find(|(k, _)| k == "isbn").map(|(_, v)| v.clone()),
            title: Some(b.title.clone()),
            authors: b.authors.iter().take(1).map(|a| a.0.clone()).collect(),
        });
        let c = cfg();
        let (ol, gb) = providers(&c);
        let ps: [&dyn Provider; 2] = [&ol, &gb];
        let r = bs_online::lookup(http(), &ps, &q);
        let failed = !r.errors.is_empty() && r.candidates.is_empty();
        crate::jobs::progress(&app, jid, 1, 1, usize::from(failed), &b.title);
        let errs: Vec<String> = r.errors.iter().map(|(p, m)| format!("{p}: {m}")).collect();
        crate::jobs::finish(&app, jid, if failed { "failed" } else { "done" }, failed.then(|| errs.join("; ")), errs, Some(json!({ "book": b.title, "candidates": r.candidates.len() })));
        let candidates = r.candidates.into_iter().take(10).map(|c| OnlineCandidate { fields: candidate_fields(&c, &b.identifiers), candidate: c }).collect();
        Ok(OnlineLookup { query: q, current: current_fields(&b), locks: s.locks(id).map_err(e)?, candidates, errors: r.errors })
    })
    .await
}

/// A candidate's cover as a data URL (the webview cannot load remote images).
#[tauri::command]
pub async fn shelf_online_cover(url: String) -> Result<String, String> {
    blocking(move || {
        let b = bs_online::fetch_cover(http(), &url).map_err(e)?;
        let mime = if b.starts_with(b"\x89PNG") { "image/png" } else if b.starts_with(b"GIF8") { "image/gif" } else if b.starts_with(b"RIFF") { "image/webp" } else { "image/jpeg" };
        Ok(format!("data:{mime};base64,{}", b64(&b)))
    })
    .await
}

/// Apply the fields the user picked (and optionally a candidate's cover) as
/// one undoable action. Locked fields are skipped and returned.
#[tauri::command]
pub async fn shelf_online_apply(app: tauri::AppHandle, state: St<'_>, id: i64, fields: Map<String, Value>, cover_url: Option<String>) -> Result<Value, String> {
    let a = app.clone();
    mutate(app, state.inner().clone(), move |s| {
        let cover = match &cover_url {
            Some(u) => Some(bs_online::fetch_cover(http(), u)?),
            None => None,
        };
        let (grp, skipped) = s.apply_online(id, &fields, cover.as_deref())?;
        emit_count(&a, s);
        Ok(json!({ "grp": grp, "skipped": skipped }))
    })
    .await
}

// ---------------------------------------------------------------- after import

/// Called on the import thread when a job ends: cleanup rules (if on), then
/// the opt-in ISBN auto-fetch on a background thread.
pub fn after_import(app: &tauri::AppHandle, st: &crate::AppState, shelf: &std::sync::Arc<Shelf>, job: i64) {
    if shelf.auto_rules() {
        if let Err(x) = shelf.scan_job(job) {
            eprintln!("[inbox] scan job {job}: {x:#}");
        }
        emit_count(app, shelf);
    }
    let c = cfg();
    if !c.auto_fetch {
        return;
    }
    let (app, shelf, lib) = (app.clone(), shelf.clone(), crate::jobs::lib_of(st));
    let _ = std::thread::Builder::new().name(format!("autofetch-{job}")).spawn(move || {
        let (ol, gb) = providers(&c);
        // keyless Google shares a near-zero quota: only use it with the user's key
        let ps: Vec<&dyn Provider> = if gb.key.is_some() { vec![&ol, &gb] } else { vec![&ol] };
        let ids: Vec<i64> = shelf.job_books(job).unwrap_or_default().into_iter().take(200).collect();
        if ids.is_empty() {
            return;
        }
        let stop = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let s2 = stop.clone();
        let jid = crate::jobs::start(&app, "autofetch", lib, None, Some(Box::new(move || s2.store(true, std::sync::atomic::Ordering::SeqCst))));
        let total = ids.len();
        let (mut n, mut errors, mut limited) = (0, Vec::new(), false);
        for (i, id) in ids.into_iter().enumerate() {
            if stop.load(std::sync::atomic::Ordering::SeqCst) {
                break;
            }
            crate::jobs::progress(&app, jid, i, total, errors.len(), "");
            let Ok(b) = shelf.book(id) else { continue };
            // ISBN only: no title/author searches without the user looking
            let Some(isbn) = b.identifiers.iter().find(|(k, _)| k == "isbn").map(|(_, v)| v.clone()) else { continue };
            let r = bs_online::lookup(http(), &ps, &Query { isbn: Some(isbn), title: None, authors: vec![] });
            if let Some(best) = r.candidates.into_iter().find(|c| c.matched_by == "isbn") {
                let mut f = candidate_fields(&best, &b.identifiers);
                f.remove("identifiers");
                n += shelf.suggest_online(id, &f, 0.8, &best.source).unwrap_or(0);
            }
            if !r.errors.is_empty() && errors.len() < 50 {
                errors.push(format!("{}: {}", b.title, r.errors.iter().map(|(p, m)| format!("{p} {m}")).collect::<Vec<_>>().join("; ")));
            }
            if r.errors.len() == ps.len() && r.errors.iter().all(|(_, m)| m.contains("429")) {
                // providers are throttling us: stop rather than hammer them
                eprintln!("[inbox] auto-fetch stopped: rate limited");
                limited = true;
                break;
            }
        }
        if n > 0 {
            emit_count(&app, &shelf);
        }
        let state = if stop.load(std::sync::atomic::Ordering::SeqCst) { "cancelled" } else if limited { "failed" } else { "done" };
        if state == "done" {
            crate::jobs::progress(&app, jid, total, total, errors.len(), "");
        }
        crate::jobs::finish(&app, jid, state, limited.then(|| "E:ONLINE_RATE_LIMITED".to_string()), errors, Some(json!({ "suggested": n })));
    });
}

pub(crate) fn b64(b: &[u8]) -> String {
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut o = String::with_capacity(b.len().div_ceil(3) * 4);
    for ch in b.chunks(3) {
        let n = (ch[0] as u32) << 16 | (*ch.get(1).unwrap_or(&0) as u32) << 8 | *ch.get(2).unwrap_or(&0) as u32;
        o.push(T[(n >> 18) as usize & 63] as char);
        o.push(T[(n >> 12) as usize & 63] as char);
        o.push(if ch.len() > 1 { T[(n >> 6) as usize & 63] as char } else { '=' });
        o.push(if ch.len() > 2 { T[n as usize & 63] as char } else { '=' });
    }
    o
}
