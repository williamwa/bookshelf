//! Shelves (F-207): ordered manual lists and smart shelves (a saved query in
//! the search language, [`bs_calibre::query`]), plus the built-ins
//! ([`bs_library::shelves::BUILTINS`]: recently added, reading, unread, no
//! cover, missing metadata).
//!
//! Storage: a Bookshelf library keeps its shelves in its own `library.db`
//! ([`bs_library::shelves`]); Calibre libraries and folders are read-only, so
//! theirs live in the app's `userdata.db` (tables `shelves`/`shelf_books`,
//! keyed by registry id + book key — uuid, or `id:<n>`).
//!
//! The UI addresses books by row id (`lib.ids[r]`). Counts and smart-shelf
//! membership are evaluated against the in-memory index of the active
//! library; `lib_window` takes `filter = "shelf:<id>"` ([`selection`]).
//!
//! Event: `shelves-changed` after every edit.

use super::{bookshelf, search, AppState, Loaded};
use bs_calibre::query::{self, Ctx, Query, ReadState};
use bs_calibre::search::{rank, NO};
use bs_calibre::Library;
use rusqlite::{params, Connection, OptionalExtension};
use serde::Serialize;
use std::collections::{HashMap, HashSet};
use std::hash::{Hash, Hasher};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use tauri::Emitter;

type St<'a> = tauri::State<'a, Arc<AppState>>;

#[derive(Serialize, Clone, Debug)]
pub struct ShelfDto {
    id: i64,
    name: String,
    /// "manual" | "smart"
    kind: String,
    query: Option<String>,
    builtin: Option<String>,
    /// Books of the active library on the shelf.
    count: usize,
    /// Smart shelf whose query no longer parses.
    error: Option<String>,
    /// Migrated from Calibre: original expression and conversion notes.
    calibre: Option<bs_library::shelves::CalibreOrigin>,
}

/// Members of a manual list, in list order.
enum Members {
    /// Bookshelf library: book ids (= row ids).
    Ids(Vec<i64>),
    /// Read-only library: book keys.
    Keys(Vec<String>),
}

impl Members {
    fn rows(&self, lib: &Library) -> Vec<u32> {
        match self {
            Members::Ids(v) => v.iter().filter_map(|id| lib.ids.binary_search(id).ok().map(|r| r as u32)).collect(),
            Members::Keys(v) => {
                let m = key_rows(lib);
                v.iter().filter_map(|k| m.get(k.as_str()).copied()).collect()
            }
        }
    }
    fn fp(&self) -> u64 {
        let mut h = std::collections::hash_map::DefaultHasher::new();
        match self {
            Members::Ids(v) => v.hash(&mut h),
            Members::Keys(v) => v.hash(&mut h),
        }
        h.finish()
    }
}

fn key_rows(lib: &Library) -> HashMap<String, u32> {
    (0..lib.len()).map(|r| (query::book_key(lib, r), r as u32)).collect()
}

struct Raw {
    id: i64,
    name: String,
    kind: String,
    query: Option<String>,
    builtin: Option<String>,
    calibre: Option<bs_library::shelves::CalibreOrigin>,
}

enum Backend {
    Shelf(Arc<bs_library::Library>),
    Ud(String),
}

fn backend(st: &AppState) -> Result<Backend, String> {
    let entry = st.active.lock().unwrap().entry.clone().ok_or("E:NO_LIBRARY")?;
    if entry.kind == "bookshelf" {
        Ok(Backend::Shelf(bookshelf::active(st)?))
    } else if entry.id.is_empty() {
        Err("E:NO_LIBRARY".into())
    } else {
        Ok(Backend::Ud(entry.id))
    }
}

fn ae(x: anyhow::Error) -> String {
    format!("{x:#}")
}

// ---------------------------------------------------------------- userdata storage

const UD_SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS shelves(
  id INTEGER PRIMARY KEY AUTOINCREMENT, lib TEXT NOT NULL,
  name TEXT NOT NULL, kind TEXT NOT NULL, query TEXT, position INTEGER NOT NULL DEFAULT 0,
  builtin TEXT, deleted INTEGER NOT NULL DEFAULT 0, updated INTEGER NOT NULL);
CREATE INDEX IF NOT EXISTS shelves_lib ON shelves(lib, deleted, position);
CREATE TABLE IF NOT EXISTS shelf_books(
  shelf INTEGER NOT NULL, book TEXT NOT NULL, position INTEGER NOT NULL, added INTEGER NOT NULL,
  PRIMARY KEY(shelf, book));
CREATE INDEX IF NOT EXISTS shelf_books_pos ON shelf_books(shelf, position);
CREATE INDEX IF NOT EXISTS shelf_books_book ON shelf_books(book);
CREATE TABLE IF NOT EXISTS shelves_seeded(lib TEXT PRIMARY KEY);
";

static UD_READY: AtomicBool = AtomicBool::new(false);

/// Run `f` on userdata.db with the shelf tables in place and `lib` seeded
/// with the built-ins.
fn ud<T>(st: &AppState, lib: &str, f: impl FnOnce(&mut Connection) -> rusqlite::Result<T>) -> Result<T, String> {
    st.ud().with(|c| {
        if !UD_READY.load(Ordering::Acquire) {
            c.execute_batch(UD_SCHEMA)?;
            UD_READY.store(true, Ordering::Release);
        }
        let tx = c.transaction()?;
        if tx.query_row("SELECT 1 FROM shelves_seeded WHERE lib=?1", [lib], |_| Ok(())).optional()?.is_none() {
            let now = super::userdata::now_ms();
            let base: i64 = tx.query_row("SELECT COALESCE(MAX(position), -1) + 1 FROM shelves WHERE lib=?1 AND deleted=0", [lib], |r| r.get(0))?;
            for (i, (key, name, q)) in bs_library::shelves::BUILTINS.iter().enumerate() {
                tx.execute(
                    "INSERT INTO shelves(lib, name, kind, query, position, builtin, updated) VALUES(?1,?2,'smart',?3,?4,?5,?6)",
                    params![lib, name, q, base + i as i64, key, now],
                )?;
            }
            tx.execute("INSERT INTO shelves_seeded(lib) VALUES(?1)", [lib])?;
        }
        tx.commit()?;
        f(c)
    })
}

fn ud_kind(c: &Connection, lib: &str, id: i64) -> rusqlite::Result<Option<String>> {
    c.query_row("SELECT kind FROM shelves WHERE id=?1 AND lib=?2 AND deleted=0", params![id, lib], |r| r.get(0)).optional()
}

fn ud_list(st: &AppState, lib: &str) -> Result<Vec<(Raw, Option<Members>)>, String> {
    ud(st, lib, |c| {
        let mut s = c.prepare("SELECT id, name, kind, query, builtin FROM shelves WHERE lib=?1 AND deleted=0 ORDER BY position, id")?;
        let raws = s
            .query_map([lib], |r| Ok(Raw { id: r.get(0)?, name: r.get(1)?, kind: r.get(2)?, query: r.get(3)?, builtin: r.get(4)?, calibre: None }))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        let mut out = Vec::new();
        for raw in raws {
            let m = if raw.kind == "manual" { Some(Members::Keys(ud_members(c, raw.id)?)) } else { None };
            out.push((raw, m));
        }
        Ok(out)
    })
}

fn ud_members(c: &Connection, id: i64) -> rusqlite::Result<Vec<String>> {
    let mut s = c.prepare_cached("SELECT book FROM shelf_books WHERE shelf=?1 ORDER BY position, added")?;
    let v = s.query_map([id], |r| r.get(0))?.collect();
    v
}

// ---------------------------------------------------------------- shared helpers

fn load_shelves(st: &AppState) -> Result<Vec<(Raw, Option<Members>)>, String> {
    match backend(st)? {
        Backend::Ud(lib) => ud_list(st, &lib),
        Backend::Shelf(s) => {
            let v = s.shelves().map_err(ae)?;
            let mut out = Vec::new();
            for x in v {
                let m = if x.kind == "manual" { Some(Members::Ids(s.shelf_books(x.id).map_err(ae)?)) } else { None };
                out.push((Raw { id: x.id, name: x.name, kind: x.kind, query: x.query, builtin: x.builtin, calibre: x.calibre }, m));
            }
            Ok(out)
        }
    }
}

fn load_shelf(st: &AppState, id: i64) -> Result<(Raw, Option<Members>), String> {
    load_shelves(st)?.into_iter().find(|x| x.0.id == id).ok_or_else(|| "E:SHELF_NOT_FOUND".to_string())
}

fn parse_query(q: &str) -> Result<Query, String> {
    if q.trim().is_empty() {
        return Err("E:SHELF_NO_QUERY".into());
    }
    query::parse(q)
}

fn check_name(name: &str) -> Result<String, String> {
    let n = name.trim();
    if n.is_empty() {
        return Err("E:NAME_EMPTY".into());
    }
    Ok(n.chars().take(200).collect())
}

/// Row ids → member identities for the active library.
fn book_keys(lib: &Library, books: &[i64]) -> Vec<String> {
    books.iter().filter_map(|id| lib.ids.binary_search(id).ok()).map(|r| query::book_key(lib, r)).collect()
}

fn changed(app: &tauri::AppHandle) {
    let _ = app.emit("shelves-changed", ());
}

// ---------------------------------------------------------------- lib_window selection

/// A shelf as a `lib_window` filter.
pub struct Sel {
    /// View-cache key part (changes when the shelf's content may have).
    pub key: String,
    kind: SelKind,
}

enum SelKind {
    List(Members),
    Smart(Query, Option<HashMap<String, ReadState>>),
    /// Query that doesn't parse: nothing matches.
    Empty,
}

/// `filter = "shelf:<id>"` → the shelf's selection; `None` for other filters.
pub fn selection(st: &AppState, filter: Option<&str>) -> Result<Option<Sel>, String> {
    let Some(id) = filter.and_then(|f| f.strip_prefix("shelf:")) else { return Ok(None) };
    let id: i64 = id.parse().map_err(|_| "E:SHELF_NOT_FOUND".to_string())?;
    let (raw, members) = load_shelf(st, id)?;
    let mut key = format!("\u{0}shelf:{id}\u{0}");
    let kind = match members {
        Some(m) => {
            key += &format!("{:x}", m.fp());
            SelKind::List(m)
        }
        None => match parse_query(raw.query.as_deref().unwrap_or("")) {
            Ok(q) => {
                key += raw.query.as_deref().unwrap_or("");
                let reading = if q.needs_status() {
                    let m = search::reading_map(st)?;
                    key += &format!("\u{0}r{}", search::reading_fp(&m));
                    Some(m)
                } else {
                    None
                };
                if q.needs_time() {
                    key += &format!("\u{0}t{}", Ctx::now() / 60);
                }
                SelKind::Smart(q, reading)
            }
            Err(_) => SelKind::Empty,
        },
    };
    Ok(Some(Sel { key, kind }))
}

impl Sel {
    /// Is this a manual list (has its own order, sort `"list"`)?
    pub fn is_list(&self) -> bool {
        matches!(self.kind, SelKind::List(_))
    }

    /// Rows of the shelf that also match the search tiers `t`: in list order
    /// (`list_order`, manual lists) or ranked by `perm`.
    pub fn rows(&self, lib: &Library, perm: &Arc<Vec<u32>>, t: Option<Vec<u8>>, list_order: bool) -> Arc<Vec<u32>> {
        let n = lib.len();
        let mut t = t.unwrap_or_else(|| vec![0; n]);
        match &self.kind {
            SelKind::Empty => return Arc::new(Vec::new()),
            SelKind::Smart(q, reading) => {
                if let Some(m) = lib.query_tiers(q, &Ctx { now_unix: Ctx::now(), reading: reading.as_ref() }) {
                    for (x, y) in t.iter_mut().zip(m) {
                        if y == NO {
                            *x = NO;
                        }
                    }
                }
            }
            SelKind::List(m) => {
                let rows = m.rows(lib);
                if list_order {
                    // list order; within it, search matches by tier
                    let mut v: Vec<u32> = rows.into_iter().filter(|&r| t[r as usize] != NO).collect();
                    v.sort_by_key(|&r| t[r as usize]);
                    return Arc::new(v);
                }
                let mut on = vec![false; n];
                for r in rows {
                    on[r as usize] = true;
                }
                for (x, on) in t.iter_mut().zip(on) {
                    if !on {
                        *x = NO;
                    }
                }
            }
        }
        Arc::new(rank(perm, &t))
    }
}

// ---------------------------------------------------------------- commands

fn count(lib: &Library, raw: &Raw, m: &Option<Members>, reading: &HashMap<String, ReadState>) -> (usize, Option<String>) {
    match m {
        Some(m) => (m.rows(lib).iter().collect::<HashSet<_>>().len(), None),
        None => match parse_query(raw.query.as_deref().unwrap_or("")) {
            Ok(q) => (lib.query_rows(&q, &Ctx { now_unix: Ctx::now(), reading: Some(reading) }).len(), None),
            Err(e) => (0, Some(e)),
        },
    }
}

fn loaded(st: &AppState) -> Result<Arc<Loaded>, String> {
    st.wait_lib()
}

/// All shelves of the active library, in sidebar order, with counts.
#[tauri::command]
pub async fn shelves_list(state: St<'_>) -> Result<Vec<ShelfDto>, String> {
    let st = state.inner().clone();
    bookshelf::blocking(move || {
        let l = loaded(&st)?;
        let v = load_shelves(&st)?;
        let reading = search::reading_map(&st)?;
        Ok(v
            .into_iter()
            .map(|(raw, m)| {
                let (count, error) = count(&l.lib, &raw, &m, &reading);
                ShelfDto { id: raw.id, name: raw.name, kind: raw.kind, query: raw.query, builtin: raw.builtin, count, error, calibre: raw.calibre }
            })
            .collect())
    })
    .await
}

#[derive(Serialize)]
pub struct Preview {
    count: usize,
    error: Option<String>,
}

/// Live count for the query editor.
#[tauri::command]
pub async fn shelves_preview(state: St<'_>, query: String) -> Result<Preview, String> {
    let st = state.inner().clone();
    bookshelf::blocking(move || {
        let l = loaded(&st)?;
        let q = match parse_query(&query) {
            Ok(q) => q,
            Err(e) => return Ok(Preview { count: 0, error: Some(e) }),
        };
        let reading = if q.needs_status() { Some(search::reading_map(&st)?) } else { None };
        let n = l.lib.query_rows(&q, &Ctx { now_unix: Ctx::now(), reading: reading.as_ref() }).len();
        Ok(Preview { count: n, error: None })
    })
    .await
}

/// New shelf at the end of the sidebar; returns its id. `kind` = "manual" | "smart".
#[tauri::command]
pub async fn shelves_create(app: tauri::AppHandle, state: St<'_>, name: String, kind: String, query: Option<String>) -> Result<i64, String> {
    let st = state.inner().clone();
    let r = bookshelf::blocking(move || {
        let name = check_name(&name)?;
        let query = match kind.as_str() {
            "smart" => {
                let q = query.unwrap_or_default();
                parse_query(&q)?;
                Some(q.trim().to_string())
            }
            "manual" => None,
            _ => return Err(format!("E:SHELF_KIND_UNKNOWN|{}", serde_json::json!({"kind": kind}))),
        };
        match backend(&st)? {
            Backend::Shelf(s) => s.shelf_create(&name, &kind, query.as_deref()).map_err(ae),
            Backend::Ud(lib) => ud(&st, &lib, |c| {
                c.execute(
                    "INSERT INTO shelves(lib, name, kind, query, position, updated)
                     VALUES(?1,?2,?3,?4,(SELECT COALESCE(MAX(position), -1) + 1 FROM shelves WHERE lib=?1 AND deleted=0),?5)",
                    params![lib, name, kind, query, super::userdata::now_ms()],
                )?;
                Ok(c.last_insert_rowid())
            }),
        }
    })
    .await;
    if r.is_ok() {
        changed(&app);
    }
    r
}

/// Rename and/or change the query of a smart shelf.
#[tauri::command]
pub async fn shelves_update(app: tauri::AppHandle, state: St<'_>, id: i64, name: Option<String>, query: Option<String>) -> Result<(), String> {
    let st = state.inner().clone();
    let r = bookshelf::blocking(move || {
        let name = name.map(|n| check_name(&n)).transpose()?;
        let query = query.map(|q| q.trim().to_string());
        if let Some(q) = &query {
            parse_query(q)?;
        }
        match backend(&st)? {
            Backend::Shelf(s) => s.shelf_update(id, name.as_deref(), query.as_deref()).map_err(ae),
            Backend::Ud(lib) => {
                let kind = ud(&st, &lib, |c| ud_kind(c, &lib, id))?.ok_or("E:SHELF_NOT_FOUND")?;
                if query.is_some() && kind != "smart" {
                    return Err("E:SHELF_NO_QUERY".into());
                }
                ud(&st, &lib, |c| {
                    let now = super::userdata::now_ms();
                    if let Some(n) = &name {
                        c.execute("UPDATE shelves SET name=?2, updated=?3 WHERE id=?1", params![id, n, now])?;
                    }
                    if let Some(q) = &query {
                        c.execute("UPDATE shelves SET query=?2, updated=?3 WHERE id=?1", params![id, q, now])?;
                    }
                    Ok(())
                })
            }
        }
    })
    .await;
    if r.is_ok() {
        changed(&app);
    }
    r
}

#[tauri::command]
pub async fn shelves_delete(app: tauri::AppHandle, state: St<'_>, id: i64) -> Result<(), String> {
    let st = state.inner().clone();
    let r = bookshelf::blocking(move || match backend(&st)? {
        Backend::Shelf(s) => s.shelf_delete(id).map_err(ae),
        Backend::Ud(lib) => ud(&st, &lib, |c| {
            let tx = c.transaction()?;
            let n = tx.execute("UPDATE shelves SET deleted=1, updated=?3 WHERE id=?1 AND lib=?2", params![id, lib, super::userdata::now_ms()])?;
            if n > 0 {
                tx.execute("DELETE FROM shelf_books WHERE shelf=?1", [id])?;
            }
            tx.commit()?;
            Ok(())
        }),
    })
    .await;
    if r.is_ok() {
        changed(&app);
    }
    r
}

/// Sidebar order: `ids` first in that order, the rest after.
#[tauri::command]
pub async fn shelves_order(app: tauri::AppHandle, state: St<'_>, ids: Vec<i64>) -> Result<(), String> {
    let st = state.inner().clone();
    let r = bookshelf::blocking(move || match backend(&st)? {
        Backend::Shelf(s) => s.shelves_order(&ids).map_err(ae),
        Backend::Ud(lib) => ud(&st, &lib, |c| {
            let tx = c.transaction()?;
            let all: Vec<i64> = {
                let mut s = tx.prepare("SELECT id FROM shelves WHERE lib=?1 AND deleted=0 ORDER BY position, id")?;
                let v = s.query_map([&lib], |r| r.get(0))?.collect::<rusqlite::Result<_>>()?;
                v
            };
            let rest = all.iter().filter(|x| !ids.contains(x));
            for (i, id) in ids.iter().filter(|x| all.contains(x)).chain(rest).enumerate() {
                tx.execute("UPDATE shelves SET position=?2 WHERE id=?1", params![id, i as i64])?;
            }
            tx.commit()?;
            Ok(())
        }),
    })
    .await;
    if r.is_ok() {
        changed(&app);
    }
    r
}

fn ud_manual(st: &AppState, lib: &str, id: i64) -> Result<(), String> {
    match ud(st, lib, |c| ud_kind(c, lib, id))?.as_deref() {
        Some("manual") => Ok(()),
        Some(_) => Err("E:SMART_SHELF_FIXED".into()),
        None => Err("E:SHELF_NOT_FOUND".into()),
    }
}

/// Append books (row ids) to a manual list; returns how many were new.
#[tauri::command]
pub async fn shelves_add(app: tauri::AppHandle, state: St<'_>, id: i64, books: Vec<i64>) -> Result<usize, String> {
    let st = state.inner().clone();
    let r = bookshelf::blocking(move || match backend(&st)? {
        Backend::Shelf(s) => s.shelf_add(id, &books).map_err(ae),
        Backend::Ud(lib) => {
            ud_manual(&st, &lib, id)?;
            let keys = book_keys(&loaded(&st)?.lib, &books);
            ud(&st, &lib, |c| {
                let tx = c.transaction()?;
                let mut pos: i64 = tx.query_row("SELECT COALESCE(MAX(position), -1) + 1 FROM shelf_books WHERE shelf=?1", [id], |r| r.get(0))?;
                let now = super::userdata::now_ms();
                let mut n = 0;
                for k in &keys {
                    let added = tx.execute("INSERT OR IGNORE INTO shelf_books(shelf, book, position, added) VALUES(?1,?2,?3,?4)", params![id, k, pos, now])?;
                    n += added;
                    pos += added as i64;
                }
                tx.execute("UPDATE shelves SET updated=?2 WHERE id=?1", params![id, now])?;
                tx.commit()?;
                Ok(n)
            })
        }
    })
    .await;
    if r.is_ok() {
        changed(&app);
    }
    r
}

#[tauri::command]
pub async fn shelves_remove(app: tauri::AppHandle, state: St<'_>, id: i64, books: Vec<i64>) -> Result<usize, String> {
    let st = state.inner().clone();
    let r = bookshelf::blocking(move || match backend(&st)? {
        Backend::Shelf(s) => s.shelf_remove(id, &books).map_err(ae),
        Backend::Ud(lib) => {
            ud_manual(&st, &lib, id)?;
            let keys = book_keys(&loaded(&st)?.lib, &books);
            ud(&st, &lib, |c| {
                let tx = c.transaction()?;
                let mut n = 0;
                for k in &keys {
                    n += tx.execute("DELETE FROM shelf_books WHERE shelf=?1 AND book=?2", params![id, k])?;
                }
                tx.commit()?;
                Ok(n)
            })
        }
    })
    .await;
    if r.is_ok() {
        changed(&app);
    }
    r
}

/// New list order: `books` (row ids) first in that order, the rest after.
#[tauri::command]
pub async fn shelves_reorder(app: tauri::AppHandle, state: St<'_>, id: i64, books: Vec<i64>) -> Result<(), String> {
    let st = state.inner().clone();
    let r = bookshelf::blocking(move || match backend(&st)? {
        Backend::Shelf(s) => s.shelf_reorder(id, &books).map_err(ae),
        Backend::Ud(lib) => {
            ud_manual(&st, &lib, id)?;
            let keys = book_keys(&loaded(&st)?.lib, &books);
            ud(&st, &lib, |c| {
                let tx = c.transaction()?;
                let cur = ud_members(&tx, id)?;
                let rest = cur.iter().filter(|k| !keys.contains(k));
                for (i, k) in keys.iter().filter(|k| cur.contains(k)).chain(rest).enumerate() {
                    tx.execute("UPDATE shelf_books SET position=?3 WHERE shelf=?1 AND book=?2", params![id, k, i as i64])?;
                }
                tx.commit()?;
                Ok(())
            })
        }
    })
    .await;
    if r.is_ok() {
        changed(&app);
    }
    r
}

/// Manual lists containing the book (row id).
#[tauri::command]
pub async fn shelves_of_book(state: St<'_>, book: i64) -> Result<Vec<i64>, String> {
    let st = state.inner().clone();
    bookshelf::blocking(move || match backend(&st)? {
        Backend::Shelf(s) => s.book_shelves(book).map_err(ae),
        Backend::Ud(lib) => {
            let Some(key) = book_keys(&loaded(&st)?.lib, &[book]).pop() else { return Ok(Vec::new()) };
            ud(&st, &lib, |c| {
                let mut s = c.prepare(
                    "SELECT s.id FROM shelf_books b JOIN shelves s ON s.id=b.shelf WHERE s.lib=?1 AND s.deleted=0 AND b.book=?2 ORDER BY s.position",
                )?;
                let v = s.query_map(params![lib, key], |r| r.get(0))?.collect();
                v
            })
        }
    })
    .await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ud_schema_applies() {
        let c = Connection::open_in_memory().unwrap();
        c.execute_batch(UD_SCHEMA).unwrap();
        c.execute_batch(UD_SCHEMA).unwrap();
    }
}
