//! Shelfmere desktop shell.
//!
//! Startup (M1): the Calibre library is attached read-only
//! ([`bs_calibre::attach`]); the first screen is served from one SQL query
//! while the full in-memory index loads; a watcher reloads the index when
//! Calibre writes to the library and emits `library-changed`.
//!
//! * `cover://localhost/<book id>` — thumbnail protocol (async, thread pool,
//!   on-disk thumbnail cache, `Cache-Control: immutable`).
//! * `book://localhost/<file name>` — serves corpus files to foliate-js.
//!
//! Libraries: a registry (`<data dir>/libraries.json`) of Calibre libraries
//! and plain book folders ([`bs_calibre::folder`]); `library_switch` swaps the
//! active one at runtime. Both kinds are strictly read-only.
//!
//! * commands: `lib_window` (sorted/filtered window of rows), `libraries`,
//!   `library_add`/`library_switch`/`library_remove`, `book_detail`, `bench_config`,
//!   `bench_report`, `ann_save`/`ann_load` (highlight persistence for spike ③),
//!   reading data ([`reading`]: progress, status, highlights, bookmarks).
//!
//! Environment (all optional; used by bench/run.py):
//!   BS_LIB        library dir (Calibre or folder) to open at startup; overrides
//!                 the registry's current library (default: registry, else data/synth/lib-2k)
//!   BS_CORPUS     corpus dir for book://         (default data/corpus)
//!   BS_DATA_DIR   Shelfmere data dir (sidecars)  (default: platform app-data dir)
//!   BS_THUMBS     thumbnail cache dir            (default <sidecar>/thumbs)
//!   BS_BENCH      bench mode: startup|scroll|search|hl-write|hl-verify
//!   BS_BENCH_OUT  where bench_report writes JSON
//!   BS_BENCH_VISIBLE  show the bench window (default: invisible, no focus, no Dock icon)
//!   BS_T0_MS      harness spawn time (unix ms) for end-to-end cold start
//!   BS_ANN        annotation store file          (default <tmp>/bookshelf-m0-ann.json)
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod reader;
mod chrome;
mod bookshelf;
mod migrate;
mod hardening;
mod inbox;
mod reading;
mod search;
mod userdata;
mod shelves;
mod fts;
mod prefs;
mod jobs;
mod crash;
mod updates;
mod txt;
mod doctor;
mod kindle;
mod convert;
mod export;
mod devices;
mod menu;
mod deeplink;
mod rename;

use bs_calibre::attach::{first_page, Attached, FirstRow};
use bs_calibre::{folder, sort::Key, Library};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Instant, SystemTime, UNIX_EPOCH};
use tauri::http::{header, Response, StatusCode};
use tauri::{Emitter, Manager};

fn env_path(k: &str, default: impl Into<PathBuf>) -> PathBuf {
    std::env::var_os(k).map(PathBuf::from).unwrap_or_else(|| default.into())
}

fn now_ms() -> f64 {
    SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_secs_f64() * 1000.0
}

struct Loaded {
    /// Bumped on every reload; a [`View`] built for another generation is stale.
    gen: u64,
    lib: Arc<Library>,
    added: Arc<Vec<u32>>,
    /// ICU collation ranks for title/author, filled by a background thread
    /// right after publish (M0 §4.6); a sort request that comes first waits.
    ranks: std::sync::OnceLock<bs_calibre::sort::Ranks>,
    load_ms: f64,
    ready_at_ms: f64,
}

impl Loaded {
    fn new(gen: u64, lib: Library, added: Arc<Vec<u32>>, load_ms: f64) -> Arc<Self> {
        let l = Arc::new(Loaded { gen, lib: Arc::new(lib), added, ranks: Default::default(), load_ms, ready_at_ms: now_ms() });
        let l2 = l.clone();
        std::thread::spawn(move || {
            let _busy = hardening::busy();
            l2.ranks();
        });
        l
    }
    fn ranks(&self) -> &bs_calibre::sort::Ranks {
        self.ranks.get_or_init(|| {
            let t = Instant::now();
            let r = bs_calibre::sort::Ranks::compute(&self.lib, &bs_calibre::sort::collator(&prefs::sort_locale()));
            eprintln!("[lib] sort ranks gen {} in {:.0}ms", self.gen, t.elapsed().as_secs_f64() * 1000.0);
            r
        })
    }
}

/// Rows shown before the full index is ready (default view: recently added).
struct Fast {
    /// `None` for a folder library (no fast path: scanning is the index).
    att: Option<Attached>,
    rows: Vec<FirstRow>,
    total: usize,
    thumbs: PathBuf,
    ready_at_ms: f64,
}

/// Rows the fast path serves; matches the UI's first page so the first
/// screen never waits for the full index.
const FAST_ROWS: usize = 240;

/// A value set once (or replaced) by a background thread, awaited by commands.
struct Slot<T> {
    v: Mutex<Option<T>>,
    cv: Condvar,
}

impl<T: Clone> Slot<T> {
    fn new() -> Self {
        Self { v: Mutex::new(None), cv: Condvar::new() }
    }
    fn set(&self, t: T) {
        *self.v.lock().unwrap() = Some(t);
        self.cv.notify_all();
    }
    fn get(&self) -> Option<T> {
        self.v.lock().unwrap().clone()
    }
    fn clear(&self) {
        *self.v.lock().unwrap() = None;
    }
    fn wait_timeout(&self, d: std::time::Duration) {
        let g = self.v.lock().unwrap();
        let _ = self.cv.wait_timeout_while(g, d, |v| v.is_none()).unwrap();
    }
    fn wait(&self) -> T {
        let mut g = self.v.lock().unwrap();
        while g.is_none() {
            g = self.cv.wait(g).unwrap();
        }
        g.clone().unwrap()
    }
}

#[derive(Default)]
struct View {
    gen: u64,
    sorts: HashMap<String, Arc<Vec<u32>>>,
    key: (String, String),
    rows: Arc<Vec<u32>>,
}

/// One entry of the library registry.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
struct LibEntry {
    id: String,
    name: String,
    path: PathBuf,
    /// "calibre" | "folder" (read-only) | "bookshelf" (our own library, [`bookshelf`])
    kind: String,
}

#[derive(Default, Serialize, Deserialize)]
struct Registry {
    current: Option<String>,
    libs: Vec<LibEntry>,
}

/// What the watcher polls for the active library.
#[derive(Clone)]
enum Src {
    None,
    Calibre(Box<Attached>),
    Folder { root: PathBuf, fp: u64 },
}

/// The active library. `epoch` bumps on every switch; loads started for an
/// older epoch are discarded.
struct Active {
    epoch: u64,
    entry: Option<LibEntry>,
    src: Src,
}

struct AppState {
    active: Mutex<Active>,
    registry: Mutex<Registry>,
    /// Save registry changes (off in bench mode).
    persist: bool,
    gen: std::sync::atomic::AtomicU64,
    fast: Slot<Result<Arc<Fast>, String>>,
    loaded: Slot<Result<Arc<Loaded>, String>>,
    view: Mutex<View>,
    /// Windows served by the fast path (bench diagnostics).
    fast_windows: std::sync::atomic::AtomicUsize,
    /// Set once the first screen has been served from the fast path; the
    /// full index load waits for it so it doesn't compete with WebView boot.
    first_served: Slot<()>,
    corpus: PathBuf,
    ann: PathBuf,
    /// Reading data (progress, highlights, bookmarks) — `<data dir>/userdata.db`,
    /// opened on first use (keeps it off the startup path).
    ud: std::sync::OnceLock<userdata::Store>,
    main_ms: f64,
}

impl AppState {
    fn ud(&self) -> &userdata::Store {
        self.ud.get_or_init(open_userdata)
    }
    fn wait_lib(&self) -> Result<Arc<Loaded>, String> {
        self.loaded.wait()
    }
    fn wait_fast(&self) -> Result<Arc<Fast>, String> {
        self.fast.wait()
    }
    fn next_gen(&self) -> u64 {
        self.gen.fetch_add(1, std::sync::atomic::Ordering::SeqCst) + 1
    }
    fn save_registry(&self) {
        if !self.persist {
            return;
        }
        let r = self.registry.lock().unwrap();
        let p = registry_path();
        let _ = std::fs::create_dir_all(p.parent().unwrap());
        let tmp = p.with_extension("tmp");
        if std::fs::write(&tmp, serde_json::to_vec_pretty(&*r).unwrap()).is_ok() {
            let _ = std::fs::rename(&tmp, &p);
        }
    }
}

fn open_userdata() -> userdata::Store {
    let p = bs_calibre::attach::default_data_dir().join("userdata.db");
    userdata::Store::open(&p).unwrap_or_else(|e| {
        // keep the app usable; reading data then lives for this session only
        eprintln!("[userdata] {}: {e}; using an in-memory store", p.display());
        userdata::Store::memory()
    })
}

fn registry_path() -> PathBuf {
    bs_calibre::attach::default_data_dir().join("libraries.json")
}

fn expand_home(p: &str) -> PathBuf {
    let p = p.trim();
    match p.strip_prefix("~/").or((p == "~").then_some("")) {
        Some(rest) => std::env::var_os("HOME").map(PathBuf::from).unwrap_or_default().join(rest),
        None => PathBuf::from(p),
    }
}

/// Classify a directory as a Calibre library (has `metadata.db`) or a plain folder.
fn detect(path: &Path) -> Result<LibEntry, String> {
    let canon = path.canonicalize().map_err(|e| format!("{}: {e}", path.display()))?;
    if !canon.is_dir() {
        return Err(format!("E:NOT_A_FOLDER|{}", serde_json::json!({"path": canon.display().to_string()})));
    }
    let data = bs_calibre::attach::default_data_dir();
    if data.canonicalize().is_ok_and(|d| d.starts_with(&canon)) {
        return Err("E:DATA_DIR_LIBRARY".into());
    }
    let kind = if bookshelf::is_shelf(&canon) { "bookshelf" } else if canon.join("metadata.db").is_file() { "calibre" } else { "folder" };
    let name = canon.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| canon.display().to_string());
    let id = bookshelf::lib_id(&canon).unwrap_or_else(|| format!("{:016x}", folder::hash64(&canon.to_string_lossy())));
    Ok(LibEntry { id, name, path: canon, kind: kind.into() })
}

fn authors_of(lib: &Library, r: usize) -> String {
    lib.authors.of(r).iter().map(|&a| lib.dict_authors.name.get(a as usize)).collect::<Vec<_>>().join(" & ")
}

#[derive(Serialize)]
struct RowDto {
    id: i64,
    title: String,
    authors: String,
    cover: bool,
    /// Cover URL version (`last_modified`): `cover://` responses are cached
    /// as immutable, so a changed cover needs a new URL.
    v: i64,
}

#[derive(Serialize)]
struct WindowResp {
    total: usize,
    offset: usize,
    rows: Vec<RowDto>,
    rust_ms: f64,
}

#[derive(Serialize)]
struct FormatDto {
    fmt: String,
    size: u64,
}

/// Full metadata of one book for the book page / inspector.
#[derive(Serialize)]
struct BookDetail {
    id: i64,
    title: String,
    sort: String,
    authors: Vec<String>,
    author_sort: String,
    series: Option<String>,
    series_index: f64,
    tags: Vec<String>,
    publisher: Option<String>,
    pubdate: String,
    timestamp: String,
    last_modified: String,
    languages: Vec<String>,
    formats: Vec<FormatDto>,
    rating: u8,
    identifiers: std::collections::BTreeMap<String, String>,
    comments: Option<String>,
    path: String,
    has_cover: bool,
    v: i64,
}

fn dict_opt(d: &bs_calibre::Dict, i: u32) -> Option<String> {
    (i != bs_calibre::NONE).then(|| d.name.get(i as usize).to_string())
}

#[tauri::command]
async fn book_detail(state: tauri::State<'_, Arc<AppState>>, id: i64) -> Result<BookDetail, String> {
    let st = state.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        let l = st.wait_lib()?;
        let lib = &l.lib;
        let r = lib.ids.binary_search(&id).map_err(|_| format!("no book {id}"))?;
        let names = |links: &bs_calibre::Links, d: &bs_calibre::Dict| -> Vec<String> {
            links.of(r).iter().map(|&i| d.name.get(i as usize).to_string()).collect()
        };
        let (timestamp, pubdate, last_modified) = lib.raw_dates(r).map_err(|e| e.to_string())?;
        let formats = lib
            .format_files(r)
            .map_err(|e| e.to_string())?
            .into_iter()
            .map(|(fmt, p, sz)| FormatDto { size: std::fs::metadata(&p).map(|m| m.len()).unwrap_or(sz), fmt })
            .collect();
        Ok(BookDetail {
            id,
            title: lib.title.get(r).to_string(),
            sort: lib.sort.get(r).to_string(),
            authors: names(&lib.authors, &lib.dict_authors),
            author_sort: lib.author_sort.get(r).to_string(),
            series: dict_opt(&lib.dict_series, lib.series[r]),
            series_index: lib.series_index[r],
            tags: names(&lib.tags, &lib.dict_tags),
            publisher: dict_opt(&lib.dict_publishers, lib.publisher[r]),
            pubdate,
            timestamp,
            last_modified,
            languages: names(&lib.languages, &lib.dict_languages),
            formats,
            rating: lib.rating[r],
            identifiers: lib.identifiers.iter().filter(|x| x.0 as usize == r).map(|x| (x.1.clone(), x.2.clone())).collect(),
            comments: lib.comments(r).map_err(|e| e.to_string())?,
            path: lib.path.get(r).to_string(),
            has_cover: lib.has_cover[r],
            v: lib.last_modified[r],
        })
    })
    .await
    .map_err(|e| e.to_string())?
}

/// `bookfile://localhost/<id>/<fmt>` → raw bytes of that format file from the
/// attached Calibre library (read-only).
fn book_file(state: &AppState, path: &str) -> Result<(&'static str, Vec<u8>), String> {
    let mut it = path.trim_matches('/').splitn(2, '/');
    let id: i64 = it.next().unwrap_or("").parse().map_err(|_| "bad id".to_string())?;
    let fmt = it.next().ok_or("no format")?.to_uppercase();
    let l = state.wait_lib()?;
    let r = l.lib.ids.binary_search(&id).map_err(|_| format!("no book {id}"))?;
    let files = l.lib.format_files(r).map_err(|e| e.to_string())?;
    let (_, p, _) = files.into_iter().find(|f| f.0 == fmt).ok_or_else(|| format!("book {id} has no {fmt}"))?;
    let p = hardening::library_file(&l.lib, &p)?;
    if fmt == "TXT" {
        // F-209: decoded + chaptered, as an EPUB for the reader
        return txt::epub(&l.lib, r, &p, txt::rules_for(state, id)).map(|b| ("application/epub+zip", b));
    }
    let ctype = match fmt.as_str() {
        "EPUB" | "KEPUB" => "application/epub+zip",
        "PDF" => "application/pdf",
        "CBZ" | "ZIP" => "application/zip",
        "FB2" => "application/x-fictionbook+xml",
        _ => "application/octet-stream",
    };
    std::fs::read(&p).map(|b| (ctype, b)).map_err(|e| format!("{}: {e}", p.display()))
}

fn sort_key(s: &str) -> Key {
    match s {
        "title" => Key::TitleIcu,
        "author" => Key::AuthorIcu,
        "pubdate" => Key::Pubdate,
        _ => Key::Added,
    }
}

/// The UI only ever asks for a window `(sort, query, offset, limit)`.
#[tauri::command]
async fn lib_window(
    state: tauri::State<'_, Arc<AppState>>,
    sort: String,
    query: String,
    offset: usize,
    limit: usize,
    filter: Option<String>,
) -> Result<WindowResp, String> {
    let t = Instant::now();
    let status = search::status_set(&state, filter.as_deref())?;
    let is_shelf = filter.as_deref().is_some_and(|f| f.starts_with("shelf:"));
    // Fast path: default view, index still loading, window inside the first rows.
    if state.loaded.get().is_none() && sort == "added" && query.trim().is_empty() && status.is_none() && !is_shelf {
        let f = state.wait_fast()?;
        if state.loaded.get().is_none() && offset < f.rows.len() && (offset + limit <= f.rows.len() || f.rows.len() == f.total) {
            let rows = f.rows[offset..(offset + limit).min(f.rows.len())]
                .iter()
                .map(|r| RowDto { id: r.id, title: r.title.clone(), authors: r.authors.clone(), cover: r.has_cover, v: r.last_modified })
                .collect();
            state.fast_windows.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            state.first_served.set(());
            return Ok(WindowResp { total: f.total, offset, rows, rust_ms: t.elapsed().as_secs_f64() * 1000.0 });
        }
    }
    state.wait_lib()?;
    let shelf = shelves::selection(&state, filter.as_deref())?;
    let qc = search::qctx(&state, query.trim())?;
    let mut v = state.view.lock().unwrap();
    // Read the index under the view lock so a concurrent reload can't pair
    // an old index with a new view (or the reverse).
    let l = state.wait_lib()?;
    let lib = &l.lib;
    if v.gen != l.gen {
        *v = View { gen: l.gen, ..View::default() };
        v.sorts.insert("added".into(), l.added.clone());
    }
    let key = (
        sort.clone(),
        query.trim().to_string() + &search::filter_key(filter.as_deref(), status.as_ref()) + &qc.key + shelf.as_ref().map_or("", |s| &s.key),
    );
    if v.key != key || v.rows.is_empty() {
        // "list": a manual list's own order (other filters: recently added)
        let sort_by = if sort == "list" { "added".to_string() } else { sort.clone() };
        let perm = match v.sorts.get(&sort_by) {
            Some(p) => p.clone(),
            None => {
                let coll = bs_calibre::sort::collator(&prefs::sort_locale());
                let p = Arc::new(lib.sorted_ranked(sort_key(&sort_by), l.ranks(), &coll));
                v.sorts.insert(sort_by.clone(), p.clone());
                p
            }
        };
        v.rows = match &shelf {
            Some(s) => s.rows(lib, &perm, search::tiers(lib, query.trim(), &qc), sort == "list" && s.is_list()),
            None => search::rows(lib, &perm, query.trim(), status.as_ref(), &qc),
        };
        v.key = key;
    }
    let total = v.rows.len();
    let rows = v.rows[offset.min(total)..(offset + limit).min(total)]
        .iter()
        .map(|&r| {
            let r = r as usize;
            RowDto { id: lib.ids[r], title: lib.title.get(r).to_string(), authors: authors_of(lib, r), cover: lib.has_cover[r], v: lib.last_modified[r] }
        })
        .collect();
    Ok(WindowResp { total, offset, rows, rust_ms: t.elapsed().as_secs_f64() * 1000.0 })
}

#[tauri::command]
fn bench_config(state: tauri::State<'_, Arc<AppState>>) -> serde_json::Value {
    let (load_ms, ready_at) = match state.loaded.get() {
        Some(Ok(x)) => (x.load_ms, x.ready_at_ms),
        _ => (-1.0, -1.0),
    };
    let (fast_at, access) = match state.fast.get() {
        Some(Ok(f)) => (f.ready_at_ms, f.att.as_ref().map(|a| serde_json::to_value(&a.access).unwrap_or_default()).unwrap_or_default()),
        _ => (-1.0, serde_json::Value::Null),
    };
    serde_json::json!({
        "mode": std::env::var("BS_BENCH").unwrap_or_default(),
        "t0_ms": std::env::var("BS_T0_MS").ok().and_then(|v| v.parse::<f64>().ok()),
        "main_ms": state.main_ms,
        "lib_load_ms": load_ms,
        "lib_ready_at_ms": ready_at,
        "fast_ready_at_ms": fast_at,
        "access": access,
        "fast_windows": state.fast_windows.load(std::sync::atomic::Ordering::Relaxed),
        "pdfium_loaded": bs_pdf::loaded(),
        "os": std::env::consts::OS,
        "books": std::env::var("BS_BOOKS").unwrap_or_default(),
        "params": std::env::var("BS_BENCH_PARAMS").ok().and_then(|v| serde_json::from_str::<serde_json::Value>(&v).ok()),
    })
}

#[tauri::command]
fn bench_report(app: tauri::AppHandle, report: serde_json::Value, exit: bool) -> Result<(), String> {
    let out = std::env::var("BS_BENCH_OUT").unwrap_or_else(|_| "bench-report.json".into());
    std::fs::write(&out, serde_json::to_vec_pretty(&report).unwrap()).map_err(|e| e.to_string())?;
    eprintln!("bench report written to {out}");
    if exit {
        app.exit(0);
    }
    Ok(())
}

#[tauri::command]
fn bench_log(msg: String) {
    eprintln!("[js {:.0}] {msg}", now_ms());
}

#[tauri::command]
fn ann_save(state: tauri::State<'_, Arc<AppState>>, book: String, items: serde_json::Value) -> Result<(), String> {
    let mut all: serde_json::Map<String, serde_json::Value> = std::fs::read(&state.ann)
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or_default();
    all.insert(book, items);
    std::fs::write(&state.ann, serde_json::to_vec_pretty(&all).unwrap()).map_err(|e| e.to_string())
}

#[tauri::command]
fn ann_load(state: tauri::State<'_, Arc<AppState>>, book: String) -> serde_json::Value {
    std::fs::read(&state.ann)
        .ok()
        .and_then(|b| serde_json::from_slice::<serde_json::Value>(&b).ok())
        .and_then(|v| v.get(&book).cloned())
        .unwrap_or(serde_json::Value::Null)
}

fn respond(status: StatusCode, ctype: &str, body: Vec<u8>, immutable: bool) -> Response<Vec<u8>> {
    let mut b = Response::builder()
        .status(status)
        .header(header::CONTENT_TYPE, ctype)
        .header(header::ACCESS_CONTROL_ALLOW_ORIGIN, "*");
    if immutable {
        b = b.header(header::CACHE_CONTROL, "public, max-age=31536000, immutable");
    }
    b.body(body).unwrap()
}

const THUMB_W: u32 = 280; // 2x a 140 css px tile

/// (book uuid, cover file) for `id`, from the full index or, while it loads,
/// from the fast first-screen rows.
/// For a folder library's PDF, also the PDF to render page 1 from when the
/// cover file (in our sidecar) doesn't exist yet.
fn cover_source(state: &AppState, f: &Fast, id: i64) -> Result<(String, PathBuf, Option<PathBuf>), String> {
    if let (None, Some(att)) = (state.loaded.get(), &f.att) {
        if let Some(r) = f.rows.iter().find(|r| r.id == id) {
            if !r.has_cover {
                return Err("no cover".into());
            }
            return Ok((r.uuid.clone(), hardening::calibre_file(&att.root, &att.root.join(&r.path).join("cover.jpg"))?, None));
        }
    }
    let l = state.wait_lib()?;
    let lib = &l.lib;
    let row = lib.ids.binary_search(&id).map_err(|_| format!("no book {id}"))?;
    let pdf = lib.folder.as_ref().filter(|fd| fd.primary[row] == "PDF").and_then(|fd| fd.files[row].iter().find(|x| x.0 == "PDF").map(|x| x.1.clone()));
    let src = lib.cover_path(row).ok_or("no cover")?;
    let src = if lib.folder.is_some() { src } else { hardening::calibre_file(&lib.root, &src)? };
    Ok((lib.uuid.get(row).to_string(), src, pdf))
}

/// PDF cover renders are slow and PDFium is single-threaded; one at a time.
static PDF_RENDER: Mutex<()> = Mutex::new(());

fn thumb_for(state: &AppState, id: i64) -> Result<Vec<u8>, String> {
    let f = state.wait_fast()?;
    let (uuid, src, pdf) = cover_source(state, &f, id)?;
    if let (Some(pdf), false) = (&pdf, src.exists()) {
        let _g = PDF_RENDER.lock().unwrap();
        if !src.exists() {
            let p = bs_pdf::global().ok_or("PDFium unavailable")?;
            let jpg = bs_pdf::cover_file(p, pdf, 2 * THUMB_W as i32).map_err(|e| format!("{e:#}"))?;
            let tmp = src.with_extension("tmp");
            std::fs::write(&tmp, &jpg).and_then(|_| std::fs::rename(&tmp, &src)).map_err(|e| e.to_string())?;
        }
    }
    // Thumbnails live in our sidecar, never in the Calibre library. Keyed by
    // the cover file's mtime+size too, so a replaced cover gets a new thumb.
    let md = std::fs::metadata(&src).map_err(|e| format!("{}: {e}", src.display()))?;
    let mtime = md.modified().ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map_or(0, |d| d.as_nanos());
    let cache = f.thumbs.join(format!("{uuid}-{THUMB_W}-{mtime:x}-{:x}.jpg", md.len()));
    if let Ok(b) = std::fs::read(&cache) {
        return Ok(b);
    }
    let img = image::open(&src).map_err(|e| format!("{}: {e}", src.display()))?;
    let h = (img.height() as f64 * THUMB_W as f64 / img.width() as f64).round() as u32;
    let t = img.thumbnail(THUMB_W, h).to_rgb8();
    let mut out = Vec::with_capacity(24 << 10);
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, 80).encode_image(&t).map_err(|e| e.to_string())?;
    let tmp = cache.with_extension("tmp");
    if std::fs::write(&tmp, &out).is_ok() {
        let _ = std::fs::rename(&tmp, &cache);
    }
    Ok(out)
}

fn safe_corpus_path(root: &Path, name: &str) -> Option<PathBuf> {
    let name = name.trim_start_matches('/');
    if name.is_empty() || name.contains("..") || name.contains('/') || name.contains('\\') {
        return None;
    }
    Some(root.join(name))
}

fn pct_decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' && i + 2 < b.len() {
            if let Ok(v) = u8::from_str_radix(&s[i + 1..i + 3], 16) {
                out.push(v);
                i += 3;
                continue;
            }
        }
        out.push(b[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Attach read-only and fetch the first screen with one query.
fn attach_fast(lib_dir: &Path) -> Result<Fast, String> {
    let e = |e: anyhow::Error| format!("{e:#}");
    let data_dir = bs_calibre::attach::default_data_dir();
    let att = Attached::attach(lib_dir, &data_dir).map_err(e)?;
    let c = att.connect().map_err(e)?;
    let rows = first_page(&c, FAST_ROWS).map_err(e)?;
    let total: i64 = c.query_row("SELECT count(*) FROM books", [], |r| r.get(0)).map_err(|x| x.to_string())?;
    let thumbs = thumbs_dir(&att.sidecar)?;
    if std::env::var_os("BS_BENCH").is_some() {
        eprintln!("[lib] attached {:?} uuid {}, first {} rows", att.access, att.library_uuid, rows.len());
    }
    Ok(Fast { att: Some(att), rows, total: total as usize, thumbs, ready_at_ms: now_ms() })
}

fn thumbs_dir(sidecar: &Path) -> Result<PathBuf, String> {
    let thumbs = std::env::var_os("BS_THUMBS").map(PathBuf::from).unwrap_or_else(|| sidecar.join("thumbs"));
    std::fs::create_dir_all(&thumbs).map_err(|x| format!("{}: {x}", thumbs.display()))?;
    Ok(thumbs)
}

/// Metadata for folder libraries beyond EPUB: PDF (PDFium's document info
/// dictionary) and MOBI/AZW3 (MOBI header + EXTH, [`bs_library::extract::mobi`]).
fn pdf_meta(fmt: &str, path: &Path) -> Option<folder::Meta> {
    if matches!(fmt, "MOBI" | "AZW" | "AZW3" | "PRC") {
        let m = bs_library::extract::mobi(path)?;
        let ser = m.series.first();
        return Some(folder::Meta {
            title: m.title,
            authors: m.authors,
            publisher: m.publisher,
            pubdate: m.pubdate,
            languages: m.languages,
            description: m.description,
            tags: m.tags,
            series: ser.map(|s| s.0.clone()),
            series_index: ser.and_then(|s| s.1),
            identifiers: m.identifiers,
            cover: None,
        });
    }
    if fmt != "PDF" {
        return None;
    }
    let i = bs_pdf::info(bs_pdf::global()?, path).ok()?;
    let split = |s: &str, seps: &[char]| -> Vec<String> { s.split(seps).map(|x| x.trim().to_string()).filter(|x| !x.is_empty()).collect() };
    Some(folder::Meta {
        title: i.title,
        authors: i.author.map(|a| split(&a, &[';', '&', '、'])).unwrap_or_default(),
        // CreationDate is when the file was made, not published: not a pubdate.
        description: i.subject,
        tags: i.keywords.map(|k| split(&k, &[',', ';', '，', '；']).into_iter().take(12).collect()).unwrap_or_default(),
        ..Default::default()
    })
}

/// Scan a plain folder into a full index (there is no separate fast path).
fn load_folder(gen: u64, root: &Path) -> Result<(Fast, Arc<Loaded>), String> {
    let _busy = hardening::busy();
    let t = Instant::now();
    let sidecar = folder::sidecar_for(&bs_calibre::attach::default_data_dir(), root);
    let lib = folder::open(root, &sidecar, Some(&pdf_meta)).map_err(|e| format!("{e:#}"))?;
    let load_ms = t.elapsed().as_secs_f64() * 1000.0;
    eprintln!("[lib] folder {} : {} books in {load_ms:.0}ms", root.display(), lib.len());
    let coll = bs_calibre::sort::collator("zh");
    let added = Arc::new(lib.sorted(Key::Added, &coll));
    let fast = Fast { att: None, rows: Vec::new(), total: lib.len(), thumbs: thumbs_dir(&sidecar)?, ready_at_ms: now_ms() };
    Ok((fast, Loaded::new(gen, lib, added, load_ms)))
}

/// Open `entry` for `epoch` and publish it unless a newer switch happened.
/// `first`: startup, where the full Calibre index waits for the first screen.
fn open_library(st: &AppState, app: Option<&tauri::AppHandle>, entry: &LibEntry, epoch: u64, first: bool) {
    let _busy = hardening::busy();
    let publish_err = |e: String| {
        eprintln!("[lib] open {} failed: {e}", entry.path.display());
        let a = st.active.lock().unwrap();
        if a.epoch == epoch {
            st.fast.set(Err(e.clone()));
            st.loaded.set(Err(e));
        }
    };
    let emit = |n: usize| {
        if let Some(app) = app {
            let _ = app.emit("library-changed", n);
        }
    };
    if entry.kind != "bookshelf" {
        bookshelf::close();
    }
    if entry.kind == "folder" || entry.kind == "bookshelf" {
        let shelf = entry.kind == "bookshelf";
        let fp = if shelf { 0 } else { folder::fingerprint(&entry.path) };
        let r = if shelf { bookshelf::load(st.next_gen(), &entry.path) } else { load_folder(st.next_gen(), &entry.path) };
        match r {
            Ok((f, l)) => {
                let mut a = st.active.lock().unwrap();
                if a.epoch != epoch {
                    return;
                }
                // a Shelfmere library publishes its own changes (no polling)
                a.src = if shelf { Src::None } else { Src::Folder { root: entry.path.clone(), fp } };
                let n = l.lib.len();
                st.fast.set(Ok(Arc::new(f)));
                st.loaded.set(Ok(l));
                drop(a);
                emit(n);
            }
            Err(e) => publish_err(e),
        }
        return;
    }
    match attach_fast(&entry.path) {
        Ok(f) => {
            let att = f.att.clone().expect("calibre attach");
            {
                let mut a = st.active.lock().unwrap();
                if a.epoch != epoch {
                    return;
                }
                a.src = Src::Calibre(Box::new(att.clone()));
                st.fast.set(Ok(Arc::new(f)));
            }
            // Building the index uses every core; doing it while the
            // WebView boots delayed the first screen ~30ms (M1 measurement).
            // The first screen doesn't need it, so start once that's served.
            if first {
                st.first_served.wait_timeout(std::time::Duration::from_secs(1));
            }
            let l = load_full(st.next_gen(), &att);
            let a = st.active.lock().unwrap();
            if a.epoch != epoch {
                return;
            }
            let n = l.as_ref().map_or(0, |l| l.lib.len());
            st.loaded.set(l);
            drop(a);
            emit(n);
        }
        Err(e) => publish_err(e),
    }
}

#[derive(Serialize)]
struct LibsResp {
    current: Option<String>,
    libs: Vec<LibEntry>,
    /// Book count of the current library once loaded.
    books: Option<usize>,
    error: Option<String>,
}

#[tauri::command]
fn libraries(state: tauri::State<'_, Arc<AppState>>) -> LibsResp {
    let cur = state.active.lock().unwrap().entry.as_ref().map(|e| e.id.clone());
    let (books, error) = match state.loaded.get() {
        Some(Ok(l)) => (Some(l.lib.len()), None),
        Some(Err(e)) => (None, Some(e)),
        None => (None, None),
    };
    LibsResp { current: cur, libs: state.registry.lock().unwrap().libs.clone(), books, error }
}

/// Register a Calibre library or book folder (not opened until switched to).
#[tauri::command]
async fn library_add(state: tauri::State<'_, Arc<AppState>>, path: String) -> Result<LibEntry, String> {
    let e = detect(&expand_home(&path))?;
    {
        let mut r = state.registry.lock().unwrap();
        if let Some(x) = r.libs.iter().find(|x| x.id == e.id) {
            return Ok(x.clone());
        }
        r.libs.push(e.clone());
    }
    state.save_registry();
    Ok(e)
}

/// Make `id` the active library. Returns at once; `library-changed` fires
/// when it is loaded (commands issued meanwhile wait for it).
#[tauri::command]
fn library_switch(app: tauri::AppHandle, state: tauri::State<'_, Arc<AppState>>, id: String) -> Result<LibEntry, String> {
    let entry = state.registry.lock().unwrap().libs.iter().find(|x| x.id == id).cloned().ok_or("E:UNKNOWN_LIBRARY")?;
    if !entry.path.is_dir() {
        return Err(format!("E:FOLDER_NOT_FOUND|{}", serde_json::json!({"path": entry.path.display().to_string()})));
    }
    let epoch = {
        let mut a = state.active.lock().unwrap();
        a.epoch += 1;
        a.entry = Some(entry.clone());
        a.src = Src::None;
        state.fast.clear();
        state.loaded.clear();
        a.epoch
    };
    state.registry.lock().unwrap().current = Some(entry.id.clone());
    state.save_registry();
    let st = state.inner().clone();
    let e2 = entry.clone();
    std::thread::spawn(move || open_library(&st, Some(&app), &e2, epoch, false));
    Ok(entry)
}

/// Forget a library (its files are never touched). The active one can't be removed.
#[tauri::command]
fn library_remove(state: tauri::State<'_, Arc<AppState>>, id: String) -> Result<(), String> {
    if state.active.lock().unwrap().entry.as_ref().is_some_and(|e| e.id == id) {
        return Err("E:LIBRARY_IN_USE".into());
    }
    state.registry.lock().unwrap().libs.retain(|x| x.id != id);
    state.save_registry();
    Ok(())
}

/// Build the full index and warm the default sort.
fn load_full(gen: u64, att: &Attached) -> Result<Arc<Loaded>, String> {
    let _busy = hardening::busy();
    // Bench knob: emulate a slower machine / bigger library to exercise the
    // fast first-screen path (only honoured in bench mode).
    if gen == 1 && std::env::var_os("BS_BENCH").is_some() {
        if let Some(ms) = std::env::var("BS_BENCH_SLOW_INDEX_MS").ok().and_then(|v| v.parse().ok()) {
            std::thread::sleep(std::time::Duration::from_millis(ms));
        }
    }
    let t = Instant::now();
    let lib = Library::open_attached(att).map_err(|e| format!("{e:#}"))?;
    let load_ms = t.elapsed().as_secs_f64() * 1000.0;
    if std::env::var_os("BS_BENCH").is_some() {
        eprintln!("[lib] load {load_ms:.1}ms timings {:?}", lib.timings);
    }
    let coll = bs_calibre::sort::collator("zh");
    let added = Arc::new(lib.sorted(Key::Added, &coll));
    Ok(Loaded::new(gen, lib, added, load_ms))
}

/// Poll the active library and reload when it changes on disk: a Calibre
/// library's database files (three stats), a folder's file list. The UI
/// refetches its window on `library-changed`.
fn spawn_watcher(app: tauri::AppHandle) {
    std::thread::spawn(move || {
        let st = app.state::<Arc<AppState>>().inner().clone();
        let mut tick = 0u64;
        loop {
            std::thread::sleep(std::time::Duration::from_millis(1500));
            tick += 1;
            let (epoch, src) = {
                let a = st.active.lock().unwrap();
                (a.epoch, a.src.clone())
            };
            match src {
                Src::None => {}
                Src::Calibre(att) => {
                    if st.loaded.get().is_none() || !att.changed() {
                        continue;
                    }
                    // let Calibre finish its burst of writes before re-reading
                    std::thread::sleep(std::time::Duration::from_millis(300));
                    match att.reattach() {
                        Ok(a) => match load_full(st.next_gen(), &a) {
                            Ok(l) => {
                                let mut act = st.active.lock().unwrap();
                                if act.epoch != epoch {
                                    continue;
                                }
                                let n = l.lib.len();
                                eprintln!("[lib] library changed: reloaded {n} books ({:?}) in {:.0}ms", a.access, l.load_ms);
                                st.loaded.set(Ok(l));
                                act.src = Src::Calibre(Box::new(a));
                                drop(act);
                                let _ = app.emit("library-changed", n);
                            }
                            Err(e) => eprintln!("[lib] reload failed: {e}"),
                        },
                        Err(e) => eprintln!("[lib] reattach failed: {e:#}"),
                    }
                }
                Src::Folder { root, fp } => {
                    // a folder walk costs more than three stats: every 3s
                    if !tick.is_multiple_of(2) || folder::fingerprint(&root) == fp {
                        continue;
                    }
                    std::thread::sleep(std::time::Duration::from_millis(300));
                    let fp = folder::fingerprint(&root);
                    match load_folder(st.next_gen(), &root) {
                        Ok((f, l)) => {
                            let mut act = st.active.lock().unwrap();
                            if act.epoch != epoch {
                                continue;
                            }
                            let n = l.lib.len();
                            st.fast.set(Ok(Arc::new(f)));
                            st.loaded.set(Ok(l));
                            act.src = Src::Folder { root, fp };
                            drop(act);
                            let _ = app.emit("library-changed", n);
                        }
                        Err(e) => eprintln!("[lib] folder rescan failed: {e}"),
                    }
                }
            }
        }
    });
}

fn main() {
    let t_main = now_ms();
    let bench = std::env::var_os("BS_BENCH").is_some();
    let mut registry: Registry = if bench {
        Registry::default()
    } else {
        std::fs::read(registry_path()).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
    };
    // Startup library: BS_LIB, else the registry's current, else the dev default.
    let pick = std::env::var_os("BS_LIB")
        .map(PathBuf::from)
        .or_else(|| registry.current.as_ref().and_then(|c| registry.libs.iter().find(|x| &x.id == c)).map(|x| x.path.clone()))
        .unwrap_or_else(|| PathBuf::from("data/synth/lib-2k"));
    let entry = detect(&pick).unwrap_or_else(|e| {
        eprintln!("[lib] {e}");
        // keep going: the UI shows the error and lets the user pick another library
        LibEntry { id: String::new(), name: pick.display().to_string(), path: pick.clone(), kind: "calibre".into() }
    });
    if !entry.id.is_empty() {
        if !registry.libs.iter().any(|x| x.id == entry.id) {
            registry.libs.push(entry.clone());
        }
        registry.current = Some(entry.id.clone());
    }
    let state = Arc::new(AppState {
        active: Mutex::new(Active { epoch: 1, entry: Some(entry.clone()), src: Src::None }),
        registry: Mutex::new(registry),
        persist: !bench,
        gen: Default::default(),
        fast: Slot::new(),
        loaded: Slot::new(),
        view: Mutex::new(View::default()),
        fast_windows: Default::default(),
        first_served: Slot::new(),
        corpus: env_path("BS_CORPUS", "data/corpus"),
        ann: env_path("BS_ANN", std::env::temp_dir().join("bookshelf-m0-ann.json")),
        ud: std::sync::OnceLock::new(),
        main_ms: t_main,
    });
    // Load the index on a thread started before Tauri/WebView init so the
    // two overlap (starting it in `setup` cost ~165ms of serial WebView boot).
    state.save_registry();
    {
        let st = state.clone();
        std::thread::spawn(move || open_library(&st, None, &entry, 1, true));
    }
    let pool = Arc::new(rayon::ThreadPoolBuilder::new().num_threads(6).thread_name(|i| format!("cover-{i}")).build().unwrap());
    let pool2 = pool.clone();

    rename::webview_storage(bench); // before the first WebView
    crash::install(prefs::get().crash_reports);
    let mut ctx = tauri::generate_context!();
    let updater = updates::configure(&mut ctx);
    let mut builder = tauri::Builder::default();
    if !bench {
        // must be the first plugin: a second launch (e.g. a clicked shelfmere:// link on Windows/Linux)
        // hands its argv to this instance (→ deep-link plugin → deeplink::handle) and exits.
        // Benches skip it so they run next to a user's instance.
        builder = builder.plugin(tauri_plugin_single_instance::init(|app, _argv, _cwd| deeplink::focus_main(app)));
    }
    builder = builder.plugin(tauri_plugin_deep_link::init()).plugin(tauri_plugin_dialog::init()).plugin(tauri_plugin_notification::init());
    if updater {
        builder = builder.plugin(tauri_plugin_updater::Builder::new().build());
    }
    builder
        .plugin(hardening::nav_guard())
        .manage(state)
        .manage(menu::MenuState::default())
        .on_menu_event(menu::on_event)
        .setup(move |app| {
            // A bare (unbundled) binary started from a terminal/harness is not
            // activated on macOS; WebKit then reports visibility=hidden and
            // pauses rAF. Activate + focus so benches measure a visible window.
            let background = bench && std::env::var_os("BS_BENCH_VISIBLE").is_none();
            #[cfg(target_os = "macos")]
            app.set_activation_policy(if background {
                tauri::ActivationPolicy::Accessory
            } else {
                tauri::ActivationPolicy::Regular
            });
            if let Some(w) = app.get_webview_window("main") {
                if background {
                    chrome::background_window(&w);
                } else {
                    let _ = w.show();
                    let _ = w.set_focus();
                }
            }
            spawn_watcher(app.handle().clone());
            hardening::maybe_bg_bench(app.handle().clone());
            updates::auto_check(app.handle());
            deeplink::install(app, bench);
            Ok(())
        })
        .register_asynchronous_uri_scheme_protocol("cover", move |ctx, req, responder| {
            let app = ctx.app_handle().clone();
            let path = req.uri().path().trim_start_matches('/').to_string();
            pool.spawn(move || {
                let _busy = hardening::busy();
                let st = app.state::<Arc<AppState>>();
                let r = path.parse::<i64>().map_err(|e| e.to_string()).and_then(|id| thumb_for(&st, id));
                responder.respond(match r {
                    Ok(b) => respond(StatusCode::OK, "image/jpeg", b, true),
                    Err(e) => respond(StatusCode::NOT_FOUND, "text/plain", e.into_bytes(), false),
                });
            });
        })
        .register_asynchronous_uri_scheme_protocol("book", move |ctx, req, responder| {
            let app = ctx.app_handle().clone();
            let name = pct_decode(req.uri().path());
            if !hardening::bench_only() {
                return responder.respond(respond(StatusCode::FORBIDDEN, "text/plain", b"bench only".to_vec(), false));
            }
            pool2.spawn(move || {
                let st = app.state::<Arc<AppState>>();
                let r = safe_corpus_path(&st.corpus, &name).ok_or("bad path".to_string()).and_then(|p| std::fs::read(&p).map_err(|e| e.to_string()));
                responder.respond(match r {
                    Ok(b) => respond(StatusCode::OK, "application/octet-stream", b, false),
                    Err(e) => respond(StatusCode::NOT_FOUND, "text/plain", e.into_bytes(), false),
                });
            });
        })
        .register_asynchronous_uri_scheme_protocol("bookfile", move |ctx, req, responder| {
            let app = ctx.app_handle().clone();
            let path = pct_decode(req.uri().path());
            std::thread::spawn(move || {
                let st = app.state::<Arc<AppState>>();
                responder.respond(match book_file(&st, &path) {
                    Ok((ct, b)) => respond(StatusCode::OK, ct, b, false),
                    Err(e) => respond(StatusCode::NOT_FOUND, "text/plain", e.into_bytes(), false),
                });
            });
        })
        .invoke_handler(tauri::generate_handler![lib_window, book_detail, libraries, library_add, library_switch, library_remove, bench_config, bench_report, bench_log, ann_save, ann_load, reading::reading_get, reading::reading_progress, txt::txt_rules, txt::txt_resplit, reading::reading_status, reading::ann_put, reading::ann_del, reading::reading_list, reading::notes_list, reading::save_text, reader::reader_prefs_get, reader::reader_prefs_set, reader::reader_traffic_lights, chrome::window_buttons,
            chrome::shot_capture, chrome::open_external, bookshelf::shelf_create, bookshelf::shelf_status, bookshelf::shelf_import_preview, bookshelf::shelf_import_start, bookshelf::shelf_import_resume, bookshelf::shelf_import_cancel, bookshelf::shelf_jobs, bookshelf::shelf_job_items, bookshelf::shelf_book, bookshelf::shelf_update, bookshelf::shelf_trash, bookshelf::shelf_restore, bookshelf::shelf_trash_list, bookshelf::shelf_trash_empty, bookshelf::shelf_undo, bookshelf::shelf_redo, bookshelf::shelf_history, bookshelf::shelf_tidy,
            bookshelf::shelf_edit, bookshelf::shelf_cover_preview, bookshelf::shelf_batch,
            doctor::shelf_doctor, doctor::shelf_doctor_fix, doctor::shelf_rebuild_db,
            inbox::shelf_inbox_settings_get, inbox::shelf_inbox_settings_set, inbox::shelf_inbox_list, inbox::shelf_inbox_count, inbox::shelf_inbox_scan, inbox::shelf_inbox_accept, inbox::shelf_inbox_accept_rule, inbox::shelf_inbox_reject, inbox::shelf_locks_get, inbox::shelf_locks_set, inbox::shelf_merge, inbox::shelf_set_cover, inbox::shelf_online_lookup, inbox::shelf_online_cover, inbox::shelf_online_apply,
            shelves::shelves_list, shelves::shelves_preview, shelves::shelves_create, shelves::shelves_update, shelves::shelves_delete, shelves::shelves_order, shelves::shelves_add, shelves::shelves_remove, shelves::shelves_reorder, shelves::shelves_of_book,
            fts::fts_status, fts::fts_build, fts::fts_cancel, fts::fts_delete, fts::fts_search,
            migrate::shelf_migrate_preview, migrate::shelf_migrate_start, migrate::shelf_migrate_report,
            prefs::prefs_get, prefs::prefs_set, jobs::jobs_list, jobs::set_notify_strings, jobs::job_cancel, jobs::job_retry, jobs::job_errors, jobs::jobs_clear, reading::reading_stats,
            crash::crash_report_js, crash::crash_list, crash::crash_get, crash::crash_delete, crash::crash_open_folder, updates::update_status, updates::update_check, updates::update_install,
            kindle::kindle_config_get, kindle::kindle_config_set, kindle::kindle_test, kindle::kindle_send, convert::convert_info, convert::convert_start, export::notes_export,
            devices::devices_list, devices::device_books, devices::device_send, devices::device_delete, devices::device_import, devices::device_eject, devices::device_forget, devices::device_converter,
            menu::menu_set, menu::menu_state, deeplink::deeplink_take, deeplink::deeplink_resolve])
        .run(ctx)
        .expect("error while running tauri application");
}
