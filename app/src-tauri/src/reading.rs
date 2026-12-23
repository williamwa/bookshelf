//! Tauri commands for reading data ([`crate::userdata`]).
//!
//! The UI addresses books of the active library by numeric id; these commands
//! resolve that to the stable `(library id, book uuid)` key. Notes of other
//! libraries are addressed by that key directly (`key`).

use super::{authors_of, AppState};
use crate::userdata::{Ann, BookRef, Counts, NoteRow, Reading, ReadingRow};
use bs_calibre::Library;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::sync::Arc;

type St<'a> = tauri::State<'a, Arc<AppState>>;

/// A book of any library, as stored.
#[derive(Deserialize)]
pub struct Key {
    lib: String,
    book: String,
}

fn current_lib_id(st: &AppState) -> Result<String, String> {
    st.active.lock().unwrap().entry.as_ref().map(|e| e.id.clone()).filter(|s| !s.is_empty()).ok_or_else(|| "E:NO_LIBRARY".to_string())
}

/// `(lib id, index)` of the active library; waits for the index.
fn active(st: &AppState) -> Result<(String, Arc<Library>), String> {
    let l = st.wait_lib()?;
    Ok((current_lib_id(st)?, l.lib.clone()))
}

pub(crate) fn book_ref(st: &AppState, id: i64) -> Result<BookRef, String> {
    let (lib_id, lib) = active(st)?;
    let r = lib.ids.binary_search(&id).map_err(|_| format!("no book {id}"))?;
    let uuid = lib.uuid.get(r);
    // a Calibre book without uuid (shouldn't happen) falls back to its id
    let book = if uuid.is_empty() { format!("id:{id}") } else { uuid.to_string() };
    Ok(BookRef { lib: lib_id, book, bid: id, title: lib.title.get(r).to_string(), authors: authors_of(&lib, r) })
}

/// Resolve stored `(bid, uuid)` pairs to current numeric ids of `lib`.
/// The id hint is checked first; uuid lookups only build a map on a miss.
struct Locator<'a> {
    lib: &'a Library,
    by_uuid: Option<HashMap<&'a str, i64>>,
}

impl<'a> Locator<'a> {
    fn new(lib: &'a Library) -> Self {
        Self { lib, by_uuid: None }
    }
    fn find(&mut self, bid: i64, book: &str) -> Option<i64> {
        if let Ok(r) = self.lib.ids.binary_search(&bid) {
            let u = self.lib.uuid.get(r);
            if u == book || (u.is_empty() && book == format!("id:{bid}")) {
                return Some(bid);
            }
        }
        let lib = self.lib;
        let m = self.by_uuid.get_or_insert_with(|| (0..lib.len()).map(|r| (lib.uuid.get(r), lib.ids[r])).collect());
        m.get(book).copied()
    }
}

#[derive(Serialize)]
pub struct BookReading {
    #[serde(flatten)]
    r: Reading,
    counts: Counts,
    anns: Vec<Ann>,
}

/// Reading state + annotations of a book of the active library. `touch`
/// records an open (the reader calls it once per open).
#[tauri::command]
pub async fn reading_get(state: St<'_>, id: i64, touch: bool) -> Result<BookReading, String> {
    let st = state.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        let b = book_ref(&st, id)?;
        if touch {
            st.ud().opened(&b)?;
        }
        Ok(BookReading { r: st.ud().reading(&b)?, counts: st.ud().counts(&b.lib, &b.book)?, anns: st.ud().anns(&b.lib, &b.book)? })
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
pub async fn reading_progress(state: St<'_>, id: i64, cfi: String, fraction: f64) -> Result<(), String> {
    let st = state.inner().clone();
    tauri::async_runtime::spawn_blocking(move || st.ud().progress(&book_ref(&st, id)?, &cfi, fraction)).await.map_err(|e| e.to_string())?
}

/// Home page statistics (see `userdata::Stats`).
#[tauri::command]
pub async fn reading_stats(state: St<'_>, tz: i64, year_start: i64) -> Result<crate::userdata::Stats, String> {
    let st = state.inner().clone();
    tauri::async_runtime::spawn_blocking(move || st.ud().stats(tz, year_start)).await.map_err(|e| e.to_string())?
}

#[tauri::command]
pub async fn reading_status(state: St<'_>, id: i64, status: Option<String>) -> Result<(), String> {
    let st = state.inner().clone();
    tauri::async_runtime::spawn_blocking(move || st.ud().set_status(&book_ref(&st, id)?, status.as_deref())).await.map_err(|e| e.to_string())?
}

/// The stored key of a book: numeric `id` (active library) or explicit `key`.
fn resolve(st: &AppState, id: Option<i64>, key: Option<Key>) -> Result<BookRef, String> {
    match (id, key) {
        (Some(id), _) => book_ref(st, id),
        (None, Some(k)) => Ok(BookRef { lib: k.lib, book: k.book, bid: 0, title: String::new(), authors: String::new() }),
        _ => Err("E:NO_BOOK".into()),
    }
}

/// Insert or update an annotation. For a `key`-addressed book (notes page,
/// any library) only existing books are updated and their snapshot is kept.
#[tauri::command]
pub async fn ann_put(state: St<'_>, id: Option<i64>, key: Option<Key>, ann: Ann) -> Result<Ann, String> {
    let st = state.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        let by_key = id.is_none();
        let mut b = resolve(&st, id, key)?;
        if by_key {
            let row = st.ud().books_any(&b.lib, &b.book)?.ok_or("E:NO_READING_DATA")?;
            b = row;
        }
        st.ud().put(&b, ann)
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
pub async fn ann_del(state: St<'_>, id: Option<i64>, key: Option<Key>, ann_id: String) -> Result<bool, String> {
    let st = state.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        let b = resolve(&st, id, key)?;
        st.ud().delete(&b.lib, &b.book, &ann_id)
    })
    .await
    .map_err(|e| e.to_string())?
}

#[derive(Serialize)]
pub struct ReadingItem {
    /// Numeric id in the active library (`None`: not in it any more).
    id: Option<i64>,
    #[serde(flatten)]
    row: ReadingRow,
}

/// Books of the active library with reading data, most recent first.
#[tauri::command]
pub async fn reading_list(state: St<'_>) -> Result<Vec<ReadingItem>, String> {
    let st = state.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        let (lib_id, lib) = active(&st)?;
        let mut loc = Locator::new(&lib);
        Ok(st.ud().books(Some(&lib_id))?.into_iter().map(|row| ReadingItem { id: loc.find(row.bid, &row.book), row }).collect())
    })
    .await
    .map_err(|e| e.to_string())?
}

#[derive(Serialize)]
pub struct NoteItem {
    /// Numeric id when the book is in the active library (`id` is the annotation's).
    book_id: Option<i64>,
    lib_name: String,
    #[serde(flatten)]
    row: NoteRow,
}

/// Highlights and notes, newest first: of the active library, or of all
/// libraries (`all`), each with its library's display name.
#[tauri::command]
pub async fn notes_list(state: St<'_>, all: bool) -> Result<Vec<NoteItem>, String> {
    let st = state.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        let cur = current_lib_id(&st).ok();
        let names: HashMap<String, String> = st.registry.lock().unwrap().libs.iter().map(|e| (e.id.clone(), e.name.clone())).collect();
        let rows = st.ud().notes(if all { None } else { cur.as_deref() })?;
        // only wait for the index if some note belongs to the active library
        let lib = if rows.iter().any(|r| Some(&r.lib) == cur.as_ref()) { st.wait_lib().ok().map(|l| l.lib.clone()) } else { None };
        let mut loc = lib.as_deref().map(Locator::new);
        Ok(rows
            .into_iter()
            .map(|row| {
                let id = match (&mut loc, Some(&row.lib) == cur.as_ref()) {
                    (Some(l), true) => l.find(row.bid, &row.book),
                    _ => None,
                };
                NoteItem { book_id: id, lib_name: names.get(&row.lib).cloned().unwrap_or_default(), row }
            })
            .collect())
    })
    .await
    .map_err(|e| e.to_string())?
}

/// Write an export (Markdown/JSON) to a path the user picked in a save dialog.
#[tauri::command]
pub async fn save_text(state: St<'_>, path: String, text: String) -> Result<(), String> {
    let st = state.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        let p = std::path::PathBuf::from(&path);
        if !p.is_absolute() {
            return Err(format!("E:PATH_NOT_ABSOLUTE|{}", serde_json::json!({"path": path})));
        }
        // never write into a library (they are read-only to Shelfmere)
        let dir = p.parent().and_then(|d| d.canonicalize().ok()).ok_or_else(|| format!("E:DIR_MISSING|{}", serde_json::json!({"path": path})))?;
        if st.registry.lock().unwrap().libs.iter().any(|e| dir.starts_with(&e.path)) {
            return Err("E:NO_WRITE_IN_LIBRARY".into());
        }
        std::fs::write(&p, text).map_err(|e| format!("{path}: {e}"))
    })
    .await
    .map_err(|e| e.to_string())?
}
