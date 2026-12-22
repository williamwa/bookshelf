//! Full-text search over book content (F-208), on demand per library
//! ([`bs_search::content`]).
//!
//! * Index location: `<library>/cache/fts` for a Bookshelf library, else
//!   `<data dir>/fts/<registry id>` (Calibre libraries and folders stay
//!   read-only). Deleting it only costs a rebuild.
//! * `fts_build` runs on a background thread (App Nap opt-out via
//!   [`hardening::busy`], 2–3 extraction threads so the UI stays smooth),
//!   is incremental (new/changed files only) and cancellable (`fts_cancel`
//!   commits what is done). Progress: event `fts-progress`.
//! * `fts_search` returns books (current row ids, title, authors) with
//!   snippet hits; `sec` is the spine index (EPUB) / page (PDF) of a hit.

use super::{authors_of, bookshelf, hardening, AppState, LibEntry};
use bs_calibre::query::book_key;
use bs_search::content::{self, ContentIndex, DocSrc, Progress, UpdateOpts};
use serde::Serialize;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Instant;
use tauri::Emitter;

type St<'a> = tauri::State<'a, Arc<AppState>>;

/// The open index (one: the active library's).
static OPEN: Mutex<Option<(String, Arc<ContentIndex>)>> = Mutex::new(None);

struct Job {
    lib: String,
    cancel: Arc<AtomicBool>,
    progress: Progress,
}

/// The running build, if any (at most one at a time).
static JOB: Mutex<Option<Job>> = Mutex::new(None);

fn entry(st: &AppState) -> Result<LibEntry, String> {
    let e = st.active.lock().unwrap().entry.clone().ok_or("E:NO_LIBRARY")?;
    if e.id.is_empty() {
        return Err("E:NO_LIBRARY".into());
    }
    Ok(e)
}

fn index_dir(e: &LibEntry) -> PathBuf {
    if e.kind == "bookshelf" {
        e.path.join("cache").join("fts")
    } else {
        bs_calibre::attach::default_data_dir().join("fts").join(&e.id)
    }
}

/// The index of `e`, opened on first use; `create` = false returns `None`
/// when no index exists yet (status/search never create one).
fn index(e: &LibEntry, create: bool) -> Result<Option<Arc<ContentIndex>>, String> {
    let mut g = OPEN.lock().unwrap();
    if let Some((id, ix)) = g.as_ref() {
        if *id == e.id {
            return Ok(Some(ix.clone()));
        }
    }
    let dir = index_dir(e);
    if !create && !dir.join("meta.json").is_file() {
        return Ok(None);
    }
    let ix = Arc::new(ContentIndex::open(&dir).map_err(|x| format!("E:FTS_OPEN|{}", serde_json::json!({"error": format!("{x:#}")})))?);
    *g = Some((e.id.clone(), ix.clone()));
    Ok(Some(ix))
}

fn pdf_text(p: &Path) -> anyhow::Result<Vec<String>> {
    let pdfium = bs_pdf::global().ok_or_else(|| anyhow::anyhow!("E:PDFIUM_MISSING"))?;
    let doc = pdfium.load_pdf_from_file(p, None).map_err(|e| anyhow::anyhow!("{}: {e:?}", p.display()))?;
    let t = bs_pdf::text(&doc)?;
    Ok(t.split('\u{c}').map(str::to_string).collect())
}

#[derive(Serialize, Clone)]
pub struct Status {
    /// An index exists for the active library.
    exists: bool,
    stats: Option<content::Stats>,
    /// Books in the library.
    books: usize,
    /// A build of this library is running.
    running: Option<Progress>,
    dir: String,
}

#[tauri::command]
pub async fn fts_status(state: St<'_>) -> Result<Status, String> {
    let st = state.inner().clone();
    bookshelf::blocking(move || {
        let e = entry(&st)?;
        let books = st.loaded.get().and_then(|l| l.ok()).map_or(0, |l| l.lib.len());
        let ix = index(&e, false)?;
        let running = JOB.lock().unwrap().as_ref().filter(|j| j.lib == e.id).map(|j| j.progress.clone());
        Ok(Status { exists: ix.is_some(), stats: ix.map(|i| i.stats()), books, running, dir: index_dir(&e).display().to_string() })
    })
    .await
}

#[derive(Serialize, Clone)]
struct Event {
    lib: String,
    #[serde(flatten)]
    progress: Progress,
    /// Set on the last event of a build.
    finished: bool,
    result: Option<content::UpdateStats>,
    error: Option<String>,
}

/// Start (or resume) indexing the active library in the background.
/// Returns at once; progress arrives as `fts-progress`.
#[tauri::command]
pub async fn fts_build(app: tauri::AppHandle, state: St<'_>) -> Result<(), String> {
    start_build(app, state.inner().clone())
}

/// `fts_build` (also the activity centre's retry).
pub(crate) fn start_build(app: tauri::AppHandle, st: Arc<AppState>) -> Result<(), String> {
    let e = entry(&st)?;
    let cancel = Arc::new(AtomicBool::new(false));
    {
        let mut j = JOB.lock().unwrap();
        if j.is_some() {
            return Err("E:FTS_BUSY".into());
        }
        *j = Some(Job { lib: e.id.clone(), cancel: cancel.clone(), progress: Progress::default() });
    }
    let c2 = cancel.clone();
    let jid = crate::jobs::start(&app, "fts", (e.id.clone(), e.name.clone(), e.path.display().to_string()), None, Some(Box::new(move || c2.store(true, Ordering::SeqCst))));
    let app2 = app.clone();
    std::thread::Builder::new()
        .name("fts-build".into())
        .spawn(move || {
            let _busy = hardening::busy();
            let lib_id = e.id.clone();
            let r = build(&st, &e, &cancel, &app, jid);
            let progress = JOB.lock().unwrap().take().map(|j| j.progress).unwrap_or_default();
            let (result, error) = match r {
                Ok(s) => (Some(s), None),
                Err(x) => (None, Some(x)),
            };
            if let Some(s) = &result {
                eprintln!("[fts] {lib_id}: +{} -{} ={} failed {} in {:.0}ms{}", s.added, s.removed, s.unchanged, s.failed, s.ms, if s.cancelled { " (cancelled)" } else { "" });
            }
            let state = match (&result, &error) {
                (Some(s), _) if s.cancelled => "cancelled",
                (Some(_), _) => "done",
                _ => "failed",
            };
            crate::jobs::progress(&app, jid, progress.done, progress.total, progress.failed, "");
            crate::jobs::finish(&app, jid, state, error.clone(), vec![], result.as_ref().and_then(|s| serde_json::to_value(s).ok()));
            let _ = app.emit("fts-progress", Event { lib: lib_id, progress, finished: true, result, error });
        })
        .map_err(|x| {
            *JOB.lock().unwrap() = None;
            crate::jobs::finish(&app2, jid, "failed", Some(x.to_string()), vec![], None);
            x.to_string()
        })?;
    Ok(())
}

fn build(st: &AppState, e: &LibEntry, cancel: &AtomicBool, app: &tauri::AppHandle, jid: u64) -> Result<content::UpdateStats, String> {
    let l = st.wait_lib()?;
    let lib = &l.lib;
    let files = lib.all_format_files().map_err(|x| format!("{x:#}"))?;
    let pdf = bs_pdf::global().is_some();
    let docs: Vec<DocSrc> = files
        .iter()
        .enumerate()
        .filter_map(|(r, f)| {
            let f: Vec<(String, PathBuf)> = f.iter().map(|(a, b, _)| (a.clone(), b.clone())).collect();
            let (fmt, path) = content::pick(&f, pdf)?;
            Some(DocSrc { key: book_key(lib, r), book: lib.ids[r] as u64, format: fmt.clone(), path: path.clone() })
        })
        .collect();
    let ix = index(e, true)?.ok_or("E:FTS_OPEN")?;
    let threads = std::thread::available_parallelism().map_or(2, |n| n.get()).saturating_sub(2).clamp(1, 3);
    let mut last = Instant::now();
    let lib_id = e.id.clone();
    let mut progress = |p: &Progress| {
        if let Some(j) = JOB.lock().unwrap().as_mut() {
            j.progress = p.clone();
        }
        crate::jobs::progress(app, jid, p.done, p.total, p.failed, "");
        if last.elapsed().as_millis() >= 250 || p.done == p.total {
            last = Instant::now();
            let _ = app.emit("fts-progress", Event { lib: lib_id.clone(), progress: p.clone(), finished: false, result: None, error: None });
        }
    };
    let hook: &content::PdfHook = &pdf_text;
    ix.update(&docs, UpdateOpts { threads, cancel, pdf: pdf.then_some(hook), progress: &mut progress }).map_err(|x| format!("{x:#}"))
}

#[tauri::command]
pub fn fts_cancel() {
    if let Some(j) = JOB.lock().unwrap().as_ref() {
        j.cancel.store(true, Ordering::SeqCst);
    }
}

/// Delete the active library's content index.
#[tauri::command]
pub async fn fts_delete(state: St<'_>) -> Result<(), String> {
    let st = state.inner().clone();
    bookshelf::blocking(move || {
        let e = entry(&st)?;
        if JOB.lock().unwrap().as_ref().is_some_and(|j| j.lib == e.id) {
            return Err("E:FTS_BUSY_STOP".into());
        }
        {
            let mut g = OPEN.lock().unwrap();
            if g.as_ref().is_some_and(|(id, _)| *id == e.id) {
                *g = None;
            }
        }
        ContentIndex::delete(&index_dir(&e)).map_err(|x| format!("E:FTS_DELETE|{}", serde_json::json!({"error": format!("{x:#}")})))
    })
    .await
}

#[derive(Serialize)]
pub struct BookDto {
    id: i64,
    title: String,
    authors: String,
    cover: bool,
    v: i64,
    /// Best content format (what the hit positions refer to).
    fmt: Option<String>,
    score: f32,
    chunks: u32,
    hits: Vec<content::Hit>,
}

#[derive(Serialize)]
pub struct SearchResp {
    books: Vec<BookDto>,
    total_books: usize,
    total_chunks: usize,
    terms: Vec<String>,
    ms: f64,
    /// No index yet.
    missing: bool,
}

/// Key → row map of the current index generation.
type KeyRows = Arc<HashMap<String, u32>>;
static KEYS: Mutex<Option<(u64, KeyRows)>> = Mutex::new(None);

fn key_rows(l: &super::Loaded) -> KeyRows {
    let mut g = KEYS.lock().unwrap();
    if let Some((gen, m)) = g.as_ref() {
        if *gen == l.gen {
            return m.clone();
        }
    }
    let m: KeyRows = Arc::new((0..l.lib.len()).map(|r| (book_key(&l.lib, r), r as u32)).collect());
    *g = Some((l.gen, m.clone()));
    m
}

/// Books whose content matches every term of `q` (page `offset..offset+limit`).
#[tauri::command]
pub async fn fts_search(state: St<'_>, q: String, offset: usize, limit: usize) -> Result<SearchResp, String> {
    let st = state.inner().clone();
    bookshelf::blocking(move || {
        let e = entry(&st)?;
        let Some(ix) = index(&e, false)? else {
            return Ok(SearchResp { books: Vec::new(), total_books: 0, total_chunks: 0, terms: Vec::new(), ms: 0.0, missing: true });
        };
        let f = ix.search(&q, offset, limit.clamp(1, 100), 3).map_err(|x| format!("{x:#}"))?;
        let l = st.wait_lib()?;
        let lib = &l.lib;
        let keys = key_rows(&l);
        let books = f
            .books
            .into_iter()
            .filter_map(|b| {
                let r = *keys.get(&b.key)? as usize;
                let fmt = ix.entry(&b.key).and_then(|en| en.fp.split('|').next().map(str::to_string));
                Some(BookDto {
                    id: lib.ids[r],
                    title: lib.title.get(r).to_string(),
                    authors: authors_of(lib, r),
                    cover: lib.has_cover[r],
                    v: lib.last_modified[r],
                    fmt,
                    score: b.score,
                    chunks: b.chunks,
                    hits: b.hits,
                })
            })
            .collect();
        Ok(SearchResp { books, total_books: f.total_books, total_chunks: f.total_chunks, terms: f.terms, ms: f.ms, missing: false })
    })
    .await
}
