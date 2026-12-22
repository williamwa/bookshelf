//! Row selection for `lib_window`: ranked instant search
//! ([`bs_calibre::search`]) plus the reading-status filter (want / reading /
//! done, from `userdata.db`).
//!
//! The status set is read on every `lib_window` call that carries a status
//! filter (one small SQLite query); its fingerprint is part of the view cache
//! key, so a status change made elsewhere shows up on the next window fetch.
//!
//! The search box accepts the boolean query language of
//! [`bs_calibre::query`] (`tag:科幻 AND NOT status:done`, `rating:4..5`, …);
//! a query that doesn't parse falls back to plain instant search.

use super::AppState;
use bs_calibre::query::{Ctx, ReadState};
use bs_calibre::Library;
use std::collections::{HashMap, HashSet};
use std::hash::{Hash, Hasher};
use std::sync::Arc;

pub const STATUSES: [&str; 3] = ["want", "reading", "done"];

/// Book keys (uuid, or `id:<n>` for a book without one — same rule as
/// `reading::book_ref`) of the active library with reading status `filter`.
/// `None` when `filter` is not a status (e.g. "all", "inbox").
pub fn status_set(st: &AppState, filter: Option<&str>) -> Result<Option<HashSet<String>>, String> {
    let Some(f) = filter.filter(|f| STATUSES.contains(f)) else { return Ok(None) };
    let lib = st.active.lock().unwrap().entry.as_ref().map(|e| e.id.clone()).unwrap_or_default();
    if lib.is_empty() {
        return Ok(Some(HashSet::new()));
    }
    let set = st.ud().books(Some(&lib))?.into_iter().filter(|b| b.r.status.as_deref() == Some(f)).map(|b| b.book).collect();
    Ok(Some(set))
}

/// Cache-key part for a filter: the filter name plus a hash of its book set.
pub fn filter_key(filter: Option<&str>, set: Option<&HashSet<String>>) -> String {
    let Some(set) = set else { return String::new() };
    let mut v: Vec<&String> = set.iter().collect();
    v.sort();
    let mut h = std::collections::hash_map::DefaultHasher::new();
    v.hash(&mut h);
    format!("\u{0}{}\u{0}{:x}", filter.unwrap_or(""), h.finish())
}

/// Reading state of every book of the active library with reading data
/// (book key → status/fraction), for `status:` queries.
pub fn reading_map(st: &AppState) -> Result<HashMap<String, ReadState>, String> {
    let lib = st.active.lock().unwrap().entry.as_ref().map(|e| e.id.clone()).unwrap_or_default();
    if lib.is_empty() {
        return Ok(HashMap::new());
    }
    Ok(st.ud().books(Some(&lib))?.into_iter().map(|b| (b.book, ReadState { status: b.r.status, fraction: b.r.fraction.unwrap_or(0.0) })).collect())
}

/// Cache-key part for a reading map.
pub fn reading_fp(m: &HashMap<String, ReadState>) -> String {
    let mut v: Vec<(&String, &ReadState)> = m.iter().collect();
    v.sort_by(|a, b| a.0.cmp(b.0));
    let mut h = std::collections::hash_map::DefaultHasher::new();
    for (k, r) in v {
        k.hash(&mut h);
        r.status.hash(&mut h);
        r.fraction.to_bits().hash(&mut h);
    }
    format!("{:x}", h.finish())
}

/// What evaluating a search-box query needs besides the index: reading
/// states (only for `status:`) and the cache-key part they imply.
#[derive(Default)]
pub struct QCtx {
    pub reading: Option<HashMap<String, ReadState>>,
    pub key: String,
}

pub fn qctx(st: &AppState, query: &str) -> Result<QCtx, String> {
    let Ok(q) = bs_calibre::query::parse(query) else { return Ok(QCtx::default()) };
    let mut c = QCtx::default();
    if q.needs_status() {
        let m = reading_map(st)?;
        c.key = format!("\u{0}r{}", reading_fp(&m));
        c.reading = Some(m);
    }
    if q.needs_time() {
        c.key += &format!("\u{0}t{}", Ctx::now() / 60);
    }
    Ok(c)
}

/// Search tiers for the search box (`None` = everything matches).
pub fn tiers(lib: &Library, query: &str, qc: &QCtx) -> Option<Vec<u8>> {
    lib.search_tiers_ctx(query, &Ctx { now_unix: Ctx::now(), reading: qc.reading.as_ref() })
}

/// Rows of `perm` matching `query` and the status set: tier 0 (word prefix)
/// first, then substring, then pinyin; stable by `perm` within a tier.
pub fn rows(lib: &Library, perm: &Arc<Vec<u32>>, query: &str, status: Option<&HashSet<String>>, qc: &QCtx) -> Arc<Vec<u32>> {
    let tiers = tiers(lib, query, qc);
    let Some(set) = status else {
        return match tiers {
            None => perm.clone(),
            Some(t) => Arc::new(bs_calibre::search::rank(perm, &t)),
        };
    };
    let in_set = |r: usize| {
        let u = lib.uuid.get(r);
        if u.is_empty() {
            set.contains(&format!("id:{}", lib.ids[r]))
        } else {
            set.contains(u)
        }
    };
    let mut t = tiers.unwrap_or_else(|| vec![0; lib.len()]);
    for (r, x) in t.iter_mut().enumerate() {
        if *x != bs_calibre::search::NO && !in_set(r) {
            *x = bs_calibre::search::NO;
        }
    }
    Arc::new(bs_calibre::search::rank(perm, &t))
}
