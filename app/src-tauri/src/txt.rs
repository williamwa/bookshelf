//! TXT books in the reader (F-209): the `bookfile://` protocol serves a TXT
//! as an EPUB built in memory by `bs-text` (encoding detected, chapters as
//! spine items + TOC). The conversion is deterministic, so CFIs stay valid;
//! the last few conversions are cached (reopening, reader reloads).

use std::path::Path;
use std::sync::{Arc, Mutex};

type Key = (std::path::PathBuf, u64, std::time::SystemTime);

static CACHE: Mutex<Vec<(Key, Arc<Vec<u8>>)>> = Mutex::new(Vec::new());
const KEEP: usize = 3;

pub fn epub(lib: &bs_calibre::Library, row: usize, path: &Path) -> Result<Vec<u8>, String> {
    let m = std::fs::metadata(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let key: Key = (path.to_path_buf(), m.len(), m.modified().unwrap_or(std::time::UNIX_EPOCH));
    if let Some((_, b)) = CACHE.lock().unwrap().iter().find(|(k, _)| *k == key) {
        return Ok(b.as_ref().clone());
    }
    let book = bs_text::Book::open(path).map_err(|e| format!("{e:#}"))?;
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
