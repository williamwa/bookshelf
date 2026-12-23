//! TXT books in the reader (F-209): the `bookfile://` protocol serves a TXT
//! as an EPUB built in memory by `bs-text` (encoding detected, chapters as
//! spine items + TOC). The conversion is deterministic, so CFIs stay valid;
//! the last few conversions are cached (reopening, reader reloads).
//!
//! CFIs only stay valid while the chapter rules do, so the rule version a
//! book was first split with is recorded per book in `userdata.db`
//! ([`crate::userdata::TxtSplit`]) and reused; when the built-in rules have
//! moved on, the book detail offers a re-split ([`txt_resplit`]).

use std::path::Path;
use std::sync::{Arc, Mutex};

use bs_text::chapters::{effective_rules, RULES_VERSION};
use serde::Serialize;

use super::AppState;

type Key = (std::path::PathBuf, u64, std::time::SystemTime, u32);

static CACHE: Mutex<Vec<(Key, Arc<Vec<u8>>)>> = Mutex::new(Vec::new());
const KEEP: usize = 3;

pub fn epub(lib: &bs_calibre::Library, row: usize, path: &Path, rules: u32) -> Result<Vec<u8>, String> {
    let m = std::fs::metadata(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let key: Key = (path.to_path_buf(), m.len(), m.modified().unwrap_or(std::time::UNIX_EPOCH), effective_rules(rules));
    if let Some((_, b)) = CACHE.lock().unwrap().iter().find(|(k, _)| *k == key) {
        return Ok(b.as_ref().clone());
    }
    let book = bs_text::Book::open_with(path, rules).map_err(|e| format!("{e:#}"))?;
    let title = lib.title.get(row).to_string();
    let authors: Vec<String> = lib.authors.of(row).iter().map(|&i| lib.dict_authors.name.get(i as usize).to_string()).collect();
    let id = lib.uuid.get(row).to_string();
    let b = book.to_epub(&title, &authors, &id).map_err(|e| format!("{e:#}"))?;
    let mut c = CACHE.lock().unwrap();
    c.retain(|(k, _)| k.0 != key.0);
    c.push((key, Arc::new(b.clone())));
    if c.len() > KEEP {
        c.remove(0);
    }
    Ok(b)
}

/// The rule version to split book `id` of the active library with; the
/// first split records the current rules.
pub fn rules_for(st: &AppState, id: i64) -> u32 {
    match crate::reading::book_ref(st, id).and_then(|b| st.ud().txt_split_first(&b, RULES_VERSION, "auto")) {
        Ok(s) => s.version,
        Err(_) => RULES_VERSION, // no library id / userdata unavailable: split, just don't record
    }
}

#[derive(Serialize)]
pub struct TxtRules {
    /// rule-set version the book was split with
    version: u32,
    /// `auto`, or a user-chosen rule
    rule: String,
    /// the built-in rules' version now
    current: u32,
    /// the split is behind the built-in rules (offer a re-split)
    stale: bool,
}

fn rules_of(s: crate::userdata::TxtSplit) -> TxtRules {
    TxtRules { stale: s.version < RULES_VERSION, version: s.version, rule: s.rule, current: RULES_VERSION }
}

type St<'a> = tauri::State<'a, Arc<AppState>>;

/// The chapter rules a TXT book of the active library was split with
/// (`null` before its first split).
#[tauri::command]
pub async fn txt_rules(state: St<'_>, id: i64) -> Result<Option<TxtRules>, String> {
    let st = state.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        let b = crate::reading::book_ref(&st, id)?;
        Ok(st.ud().txt_split(&b.lib, &b.book)?.map(rules_of))
    })
    .await
    .map_err(|e| e.to_string())?
}

/// Re-split a TXT book with the current built-in rules (keeps its rule
/// choice). Reading positions and highlights may land a little off after.
#[tauri::command]
pub async fn txt_resplit(state: St<'_>, id: i64) -> Result<TxtRules, String> {
    let st = state.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        let b = crate::reading::book_ref(&st, id)?;
        let rule = st.ud().txt_split(&b.lib, &b.book)?.map(|s| s.rule).unwrap_or_else(|| "auto".into());
        st.ud().set_txt_split(&b, RULES_VERSION, &rule)?;
        CACHE.lock().unwrap().clear();
        Ok(rules_of(st.ud().txt_split(&b.lib, &b.book)?.ok_or("E:NO_BOOK")?))
    })
    .await
    .map_err(|e| e.to_string())?
}
