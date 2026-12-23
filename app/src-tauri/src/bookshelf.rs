//! Bookshelf's own library in the app (M2 slice 1, F-201): registry kind
//! `bookshelf`, import (preview → job → progress events), trash, metadata
//! edits with undo/redo, tidy file names.
//!
//! The open [`bs_library::Library`] (it holds the single-writer lock) lives
//! in [`OPEN`]; the wall/search/book page/reader use the same in-memory index
//! as the other kinds ([`bs_library::Library::index`]), republished into
//! `AppState` after every change, followed by `library-changed`.
//!
//! Events: `import-progress` ([`bs_library::import::Progress`], throttled),
//! `library-changed` (book count).

use super::{detect, expand_home, now_ms, AppState, Fast, LibEntry, Loaded};
use bs_calibre::sort::Key;
use bs_library::extract::{Hook, Meta};
use bs_library::import::{JobInfo, Preview, Progress};
use bs_library::{Library as Shelf, Options};
use serde::Serialize;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tauri::Emitter;

pub(crate) type St<'a> = tauri::State<'a, Arc<AppState>>;

/// The open Bookshelf library (at most one: the active one, or the one an
/// import is still running in after a switch — that import keeps its `Arc`).
static OPEN: Mutex<Option<Arc<Shelf>>> = Mutex::new(None);

/// A Bookshelf library, also one whose library.db is gone (it opens with
/// `E:DB_UNREADABLE` and the UI offers to rebuild it from the OPFs).
pub fn is_shelf(p: &Path) -> bool {
    bs_library::is_library(p) || (p.join(bs_library::META_DIR).is_dir() && p.join(bs_library::BOOKS).is_dir())
}

/// Registry id of a Bookshelf library: its own uuid, so moving the folder
/// keeps reading data (userdata.db is keyed by `(lib id, book uuid)`).
pub fn lib_id(p: &Path) -> Option<String> {
    bs_library::peek_uuid(p).or_else(|| bs_library::restore::saved_uuid(p)).map(|u| format!("bs-{u}"))
}

pub(crate) fn e(x: anyhow::Error) -> String {
    format!("{x:#}")
}

/// PDFium for PDF metadata (handles compressed object streams the built-in
/// parser skips). Covers are rendered lazily by the cover protocol.
fn pdf_hook() -> Arc<Hook> {
    Arc::new(|fmt: &str, path: &Path| -> Option<Meta> {
        if fmt != "PDF" {
            return None;
        }
        let i = bs_pdf::info(bs_pdf::global()?, path).ok()?;
        if i.title.is_none() && i.author.is_none() {
            return None; // let the built-in parser / file name decide
        }
        let split = |s: &str, seps: &[char]| -> Vec<String> { s.split(seps).map(|x| x.trim().to_string()).filter(|x| !x.is_empty()).collect() };
        Some(Meta {
            title: i.title,
            authors: i.author.map(|a| split(&a, &[';', '&', '、'])).unwrap_or_default(),
            description: i.subject,
            tags: i.keywords.map(|k| split(&k, &[',', ';', '，', '；']).into_iter().take(12).collect()).unwrap_or_default(),
            ..Default::default()
        })
    })
}

/// Open (or reuse) the library at `root`, releasing any other one.
fn open(root: &Path) -> Result<Arc<Shelf>, String> {
    let mut g = OPEN.lock().unwrap();
    if let Some(l) = g.as_ref().filter(|l| l.root() == root) {
        return Ok(l.clone());
    }
    *g = None;
    let l = Arc::new(Shelf::open(root, Options::default()).map_err(|x| unreadable(root).unwrap_or_else(|| e(x)))?);
    l.set_hook(Some(pdf_hook()));
    *g = Some(l.clone());
    Ok(l)
}

/// `E:DB_UNREADABLE` when library.db is missing or not a database (the
/// books and their metadata.opf are there: the UI offers to rebuild it).
fn unreadable(root: &Path) -> Option<String> {
    let d = bs_library::restore::db_problem(root)?;
    Some(format!("E:DB_UNREADABLE|{}", serde_json::json!({"path": root.display().to_string(), "detail": d})))
}

/// Release the writer lock when another kind of library becomes active.
pub fn close() {
    *OPEN.lock().unwrap() = None;
}

fn build(gen: u64, shelf: &Shelf) -> Result<(Fast, Arc<Loaded>), String> {
    let t = Instant::now();
    let lib = shelf.index().map_err(e)?;
    let load_ms = t.elapsed().as_secs_f64() * 1000.0;
    let coll = bs_calibre::sort::collator("zh");
    let added = Arc::new(lib.sorted(Key::Added, &coll));
    let thumbs = std::env::var_os("BS_THUMBS").map(PathBuf::from).unwrap_or_else(|| shelf.thumbs_dir());
    std::fs::create_dir_all(&thumbs).map_err(|x| format!("{}: {x}", thumbs.display()))?;
    let fast = Fast { att: None, rows: Vec::new(), total: lib.len(), thumbs, ready_at_ms: now_ms() };
    Ok((fast, Arc::new(Loaded { gen, lib: Arc::new(lib), added, ranks: Default::default(), load_ms, ready_at_ms: now_ms() })))
}

/// Open + index (called by `open_library` for kind `bookshelf`).
pub fn load(gen: u64, root: &Path) -> Result<(Fast, Arc<Loaded>), String> {
    let shelf = open(root)?;
    let r = build(gen, &shelf)?;
    eprintln!("[lib] bookshelf {} : {} books in {:.0}ms", root.display(), r.1.lib.len(), r.1.load_ms);
    Ok(r)
}

/// Republish the index of `shelf` if it is still the active library.
pub(crate) fn reload(st: &AppState, app: &tauri::AppHandle, shelf: &Shelf) {
    let epoch = {
        let a = st.active.lock().unwrap();
        if !a.entry.as_ref().is_some_and(|x| x.kind == "bookshelf" && x.path == shelf.root()) {
            return;
        }
        a.epoch
    };
    match build(st.next_gen(), shelf) {
        Ok((f, l)) => {
            let a = st.active.lock().unwrap();
            if a.epoch != epoch {
                return;
            }
            let n = l.lib.len();
            st.fast.set(Ok(Arc::new(f)));
            st.loaded.set(Ok(l));
            drop(a);
            let _ = app.emit("library-changed", n);
        }
        Err(x) => eprintln!("[bookshelf] reload failed: {x}"),
    }
}

/// The active library if it is a Bookshelf library. Calibre libraries and
/// folders are read-only: the error tells the UI to offer creating one.
pub(crate) fn active(st: &AppState) -> Result<Arc<Shelf>, String> {
    let entry = st.active.lock().unwrap().entry.clone().ok_or("E:NO_LIBRARY")?;
    if entry.kind != "bookshelf" {
        return Err(format!("NOT_BOOKSHELF:{}", entry.kind));
    }
    open(&entry.path)
}

pub(crate) async fn blocking<T: Send + 'static>(f: impl FnOnce() -> Result<T, String> + Send + 'static) -> Result<T, String> {
    tauri::async_runtime::spawn_blocking(f).await.map_err(|x| x.to_string())?
}

// ---------------------------------------------------------------- library

/// Create a new Bookshelf library at `path` (missing or empty folder) and
/// register it. The UI switches to it with `library_switch`.
#[tauri::command]
pub async fn shelf_create(state: St<'_>, path: String) -> Result<LibEntry, String> {
    let st = state.inner().clone();
    blocking(move || {
        let root = expand_home(&path);
        if root.join("metadata.db").exists() {
            return Err("E:IS_CALIBRE_LIBRARY".into());
        }
        drop(Shelf::create(&root, Options::default()).map_err(e)?);
        let mut entry = detect(&root)?;
        if let Some(name) = root.file_name() {
            entry.name = name.to_string_lossy().into_owned();
        }
        {
            let mut r = st.registry.lock().unwrap();
            if !r.libs.iter().any(|x| x.id == entry.id) {
                r.libs.push(entry.clone());
            }
        }
        st.save_registry();
        Ok(entry)
    })
    .await
}

#[derive(Serialize)]
pub struct Status {
    /// The active library is a Bookshelf library (import/edit allowed).
    writable: bool,
    kind: Option<String>,
    books: Option<i64>,
    /// Interrupted imports that can be resumed.
    resumable: Vec<JobInfo>,
    history: Option<bs_library::edit::History>,
}

#[tauri::command]
pub async fn shelf_status(state: St<'_>) -> Result<Status, String> {
    let st = state.inner().clone();
    blocking(move || {
        let kind = st.active.lock().unwrap().entry.as_ref().map(|x| x.kind.clone());
        let Ok(s) = active(&st) else {
            return Ok(Status { writable: false, kind, books: None, resumable: vec![], history: None });
        };
        let ids = s.resumable_jobs().map_err(e)?;
        let resumable = s.jobs(50).map_err(e)?.into_iter().filter(|j| ids.contains(&j.id)).collect();
        Ok(Status { writable: true, kind, books: Some(s.book_count().map_err(e)?), resumable, history: Some(s.history().map_err(e)?) })
    })
    .await
}

// ---------------------------------------------------------------- import

fn paths(v: &[String]) -> Vec<PathBuf> {
    v.iter().map(|p| expand_home(p)).collect()
}

/// What importing `paths` (files, folders, ZIPs) would do. Never writes.
#[tauri::command]
pub async fn shelf_import_preview(state: St<'_>, paths: Vec<String>) -> Result<Preview, String> {
    let st = state.inner().clone();
    blocking(move || active(&st)?.preview(&self::paths(&paths)).map_err(e)).await
}

/// Import/migration threads. Since durability barriers are batched (one
/// F_FULLFSYNC per 16 books) what is left is mostly APFS create/rename
/// contention, and more threads only add to it: 3000 books on an M2 Pro,
/// median of 3, 2/4/6/8 threads: import 3.9/3.5/3.9/4.2 s, migration
/// 4.6/3.6/3.8/4.0 s (docs/M2-PROGRESS.md).
pub(crate) fn threads() -> usize {
    std::thread::available_parallelism().map_or(4, |n| n.get()).clamp(2, 4)
}

pub(crate) fn run(app: tauri::AppHandle, st: Arc<AppState>, shelf: Arc<Shelf>, job: i64) {
    std::thread::Builder::new()
        .name(format!("import-{job}"))
        .spawn(move || {
            let last_emit = Mutex::new(Instant::now() - Duration::from_secs(1));
            let last_reload = Mutex::new((Instant::now(), 0usize));
            let s2 = shelf.clone();
            let jid = crate::jobs::start(&app, "import", crate::jobs::lib_of(&st), Some(job), Some(Box::new(move || s2.cancel_job(job))));
            let r = shelf.run_job(job, threads(), &|p: &Progress| {
                crate::jobs::progress(&app, jid, p.done, p.total, p.failed, &p.current);
                if let Ok(mut t) = last_emit.try_lock() {
                    if t.elapsed() >= Duration::from_millis(100) {
                        *t = Instant::now();
                        let _ = app.emit("import-progress", p);
                    }
                }
                // let the wall fill while a big import runs
                if let Ok(mut g) = last_reload.try_lock() {
                    if g.0.elapsed() >= Duration::from_secs(2) && p.imported > g.1 {
                        *g = (Instant::now(), p.imported);
                        reload(&st, &app, &shelf);
                    }
                }
            });
            reload(&st, &app, &shelf);
            crate::inbox::after_import(&app, &st, &shelf, job); // F-205/F-204: rules + opt-in auto-fetch
            match r {
                Ok(p) => {
                    let _ = app.emit("import-progress", &p);
                    crate::jobs::progress(&app, jid, p.done, p.total, p.failed, "");
                    let summary = serde_json::json!({ "imported": p.imported, "duplicates": p.duplicates, "failed": p.failed });
                    let errors = if p.failed > 0 { crate::jobs::item_errors(&shelf, job) } else { vec![] };
                    crate::jobs::finish(&app, jid, &p.state, None, errors, Some(summary));
                }
                Err(x) => {
                    let p = Progress { job_id: job, state: "failed".into(), current: format!("{x:#}"), ..Default::default() };
                    let _ = app.emit("import-progress", &p);
                    crate::jobs::finish(&app, jid, "failed", Some(format!("{x:#}")), vec![], None);
                }
            }
        })
        .expect("spawn import thread");
}

/// Plan and start an import (returns the job id at once; progress arrives
/// as `import-progress` events). `skip`: preview item indices to leave out.
#[tauri::command]
pub async fn shelf_import_start(app: tauri::AppHandle, state: St<'_>, paths: Vec<String>, skip: Option<Vec<usize>>) -> Result<i64, String> {
    let st = state.inner().clone();
    blocking(move || {
        let shelf = active(&st)?;
        let job = shelf.create_import_job_skip(&self::paths(&paths), &skip.unwrap_or_default()).map_err(e)?;
        run(app, st, shelf, job);
        Ok(job)
    })
    .await
}

/// Continue an interrupted import job.
#[tauri::command]
pub async fn shelf_import_resume(app: tauri::AppHandle, state: St<'_>, job: i64) -> Result<(), String> {
    let st = state.inner().clone();
    blocking(move || {
        let shelf = active(&st)?;
        run(app, st, shelf, job);
        Ok(())
    })
    .await
}

#[tauri::command]
pub fn shelf_import_cancel(state: St<'_>, job: i64) -> Result<(), String> {
    active(&state)?.cancel_job(job);
    Ok(())
}

#[tauri::command]
pub async fn shelf_jobs(state: St<'_>) -> Result<Vec<JobInfo>, String> {
    let st = state.inner().clone();
    blocking(move || active(&st)?.jobs(30).map_err(e)).await
}

#[tauri::command]
pub async fn shelf_job_items(state: St<'_>, job: i64) -> Result<Vec<bs_library::import::ItemInfo>, String> {
    let st = state.inner().clone();
    blocking(move || active(&st)?.job_items(job).map_err(e)).await
}

// ---------------------------------------------------------------- edits, trash, undo

/// Run a mutation, then republish the index.
pub(crate) async fn mutate<T: Send + 'static>(app: tauri::AppHandle, st: Arc<AppState>, f: impl FnOnce(&Shelf) -> anyhow::Result<T> + Send + 'static) -> Result<T, String> {
    blocking(move || {
        let shelf = active(&st)?;
        let r = f(&shelf).map_err(e)?;
        reload(&st, &app, &shelf);
        Ok(r)
    })
    .await
}

/// Full editable metadata of a book (authors with sort names, all series,
/// identifiers, files).
#[tauri::command]
pub async fn shelf_book(state: St<'_>, id: i64) -> Result<bs_library::opf::BookFull, String> {
    let st = state.inner().clone();
    blocking(move || active(&st)?.book(id).map_err(e)).await
}

/// Set fields of a book: `{title, authors:[..], series:[[name, idx]], tags, languages, publisher,
/// pubdate, description, rating, identifiers:{scheme: value}, title_sort, author_sort}`.
/// Returns the undo group, or null when nothing changed. Never renames files (D4).
#[tauri::command]
pub async fn shelf_update(app: tauri::AppHandle, state: St<'_>, id: i64, fields: serde_json::Map<String, serde_json::Value>) -> Result<Option<i64>, String> {
    mutate(app, state.inner().clone(), move |s| s.update_book(id, &fields)).await
}

#[tauri::command]
pub async fn shelf_trash(app: tauri::AppHandle, state: St<'_>, ids: Vec<i64>) -> Result<Option<i64>, String> {
    mutate(app, state.inner().clone(), move |s| s.trash(&ids)).await
}

#[tauri::command]
pub async fn shelf_restore(app: tauri::AppHandle, state: St<'_>, ids: Vec<i64>) -> Result<Option<i64>, String> {
    mutate(app, state.inner().clone(), move |s| s.restore(&ids)).await
}

/// Largest image accepted as a new cover.
const MAX_COVER: u64 = 40 << 20;

/// Edit one book (F-203 inspector): `fields` as for [`shelf_update`], plus an
/// optional new cover image file (`cover`: absolute path, JPEG/PNG/GIF/WebP).
/// One undo group; all-or-nothing. Returns the group or null if nothing changed.
#[tauri::command]
pub async fn shelf_edit(app: tauri::AppHandle, state: St<'_>, id: i64, fields: serde_json::Map<String, serde_json::Value>, cover: Option<String>) -> Result<Option<i64>, String> {
    mutate(app, state.inner().clone(), move |s| {
        let img = match cover {
            Some(p) => {
                let p = expand_home(&p);
                let len = std::fs::metadata(&p).map_err(|x| anyhow::anyhow!("{}: {x}", p.display()))?.len();
                anyhow::ensure!(len <= MAX_COVER, "image too large ({} MB)", len >> 20);
                Some(std::fs::read(&p)?)
            }
            None => None,
        };
        s.update_book_cover(id, &fields, img.as_deref())
    })
    .await
}

/// Preview of a picked cover image for the edit form, before saving: the
/// image as the library would store it (same checks as [`shelf_edit`]),
/// scaled down, as a `data:image/jpeg` URL.
#[tauri::command]
pub async fn shelf_cover_preview(path: String) -> Result<String, String> {
    blocking(move || {
        let p = expand_home(&path);
        let len = std::fs::metadata(&p).map_err(|x| format!("{}: {x}", p.display()))?.len();
        if len > MAX_COVER {
            return Err(format!("image too large ({} MB)", len >> 20));
        }
        let bytes = std::fs::read(&p).map_err(|x| format!("{}: {x}", p.display()))?;
        let (jpg, w, h) = bs_library::import::cover_jpeg(&bytes).ok_or("not a supported image (JPEG, PNG, GIF or WebP)")?;
        let jpg = if w > 360 || h > 540 {
            let img = image::load_from_memory(&jpg).map_err(|x| x.to_string())?.thumbnail(360, 540).to_rgb8();
            let mut out = Vec::new();
            image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, 85).encode_image(&img).map_err(|x| x.to_string())?;
            out
        } else {
            jpg
        };
        Ok(format!("data:image/jpeg;base64,{}", crate::inbox::b64(&jpg)))
    })
    .await
}

/// Batch edit (F-203): `{set: {field: value}, add_tags, remove_tags, series: {name, start, step}}`
/// over `ids` (series index increments in `ids` order). One undo group; all-or-nothing.
#[tauri::command]
pub async fn shelf_batch(app: tauri::AppHandle, state: St<'_>, ids: Vec<i64>, edit: bs_library::edit::Batch) -> Result<Option<i64>, String> {
    mutate(app, state.inner().clone(), move |s| s.batch_edit(&ids, &edit)).await
}

/// Books in the trash, newest first: `[{id, title, authors, deleted_at, formats, size}]`.
#[tauri::command]
pub async fn shelf_trash_list(state: St<'_>) -> Result<Vec<bs_library::edit::TrashEntry>, String> {
    let st = state.inner().clone();
    blocking(move || active(&st)?.trash_entries().map_err(e)).await
}

/// Permanently delete the trash (not undoable).
#[tauri::command]
pub async fn shelf_trash_empty(app: tauri::AppHandle, state: St<'_>) -> Result<usize, String> {
    mutate(app, state.inner().clone(), |s| s.empty_trash()).await
}

#[tauri::command]
pub async fn shelf_undo(app: tauri::AppHandle, state: St<'_>) -> Result<Option<bs_library::edit::UndoInfo>, String> {
    mutate(app, state.inner().clone(), |s| s.undo()).await
}

#[tauri::command]
pub async fn shelf_redo(app: tauri::AppHandle, state: St<'_>) -> Result<Option<bs_library::edit::UndoInfo>, String> {
    mutate(app, state.inner().clone(), |s| s.redo()).await
}

#[tauri::command]
pub async fn shelf_history(state: St<'_>) -> Result<bs_library::edit::History, String> {
    let st = state.inner().clone();
    blocking(move || active(&st)?.history().map_err(e)).await
}

/// 整理文件名: rename book folders/files to the current metadata (all books,
/// or `ids`). Undoable. Returns the number of books renamed.
#[tauri::command]
pub async fn shelf_tidy(app: tauri::AppHandle, state: St<'_>, ids: Option<Vec<i64>>) -> Result<usize, String> {
    mutate(app, state.inner().clone(), move |s| s.tidy(ids.as_deref())).await
}
