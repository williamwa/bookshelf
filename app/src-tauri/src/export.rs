//! F-306 notes export (the myatoms fallback of ADR-0018): Markdown and the
//! stable JSON schema `bookshelf.notes/1` rendered by `bs_send::notes`.
//! The notes screen sends the keys of the notes to export; the text comes
//! back for preview / copy / `save_text`.

use super::bookshelf::{blocking, St};
use super::AppState;
use bs_send::notes::{self, BookNotes, Highlight};
use serde::Deserialize;
use std::collections::{HashMap, HashSet};

#[derive(Deserialize)]
pub struct NoteKey {
    lib: String,
    book: String,
    id: String,
}

fn current_lib(st: &AppState) -> Option<String> {
    st.active.lock().unwrap().entry.as_ref().map(|e| e.id.clone()).filter(|s| !s.is_empty())
}

/// Render the notes `keys` (in that order, grouped by book) as `format` ("md" | "json").
#[tauri::command]
pub async fn notes_export(state: St<'_>, format: String, keys: Vec<NoteKey>, options: notes::Options) -> Result<String, String> {
    let st = state.inner().clone();
    blocking(move || {
        let ex = notes::exporter(&format).ok_or_else(|| format!("E:EXPORT_FORMAT_UNSUPPORTED|{}", serde_json::json!({"fmt": format})))?;
        let want: HashMap<(&str, &str, &str), usize> = keys.iter().enumerate().map(|(i, k)| ((k.lib.as_str(), k.book.as_str(), k.id.as_str()), i)).collect();
        let libs: HashSet<&str> = keys.iter().map(|k| k.lib.as_str()).collect();
        let cur = current_lib(&st);
        let mut rows = Vec::new();
        for l in libs {
            rows.extend(st.ud().notes(Some(l))?.into_iter().filter(|r| want.contains_key(&(r.lib.as_str(), r.book.as_str(), r.ann.id.as_str()))));
        }
        rows.sort_by_key(|r| want[&(r.lib.as_str(), r.book.as_str(), r.ann.id.as_str())]);
        // ISBNs from the active library's index (other libraries aren't loaded)
        let index = if rows.iter().any(|r| Some(&r.lib) == cur.as_ref()) { st.wait_lib().ok().map(|l| l.lib.clone()) } else { None };
        let by_uuid: HashMap<&str, usize> = index.as_deref().map(|l| (0..l.len()).map(|r| (l.uuid.get(r), r)).collect()).unwrap_or_default();
        let mut books: Vec<BookNotes> = Vec::new();
        let mut at: HashMap<(String, String), usize> = HashMap::new();
        for r in rows {
            let i = *at.entry((r.lib.clone(), r.book.clone())).or_insert_with(|| {
                let isbn = (Some(&r.lib) == cur.as_ref()).then(|| by_uuid.get(r.book.as_str())).flatten().and_then(|&row| index.as_deref().and_then(|l| crate::kindle::isbn(l, row)));
                books.push(BookNotes {
                    id: r.book.clone(),
                    library: r.lib.clone(),
                    local_id: r.bid,
                    title: r.title.clone(),
                    authors: r.authors.split(" & ").map(str::trim).filter(|s| !s.is_empty()).map(str::to_string).collect(),
                    isbn,
                    highlights: vec![],
                });
                books.len() - 1
            });
            let a = r.ann;
            books[i].highlights.push(Highlight { id: a.id, text: a.text, note: a.note, color: a.color, chapter: a.chapter, cfi: a.cfi, fraction: a.fraction, created: a.created, updated: a.updated });
        }
        ex.render(&books, &options, super::now_ms() as i64).map_err(|e| e.to_string())
    })
    .await
}
