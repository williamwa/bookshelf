//! Attach a Calibre library **read-only** and build an in-memory index that
//! drives the cover wall, sorting and instant search.
//!
//! Design notes (see docs/M0-REPORT.md and [`attach`]):
//! * Use [`attach::Attached::attach`] to decide *which* database to read (the
//!   library's own `metadata.db`, read-only, or a recovered snapshot when a
//!   direct read could touch the library directory), then
//!   [`Library::open_attached`]. Never `immutable=1`: Calibre may be writing.
//! * Each table is read on its own connection in parallel; results are stitched
//!   into a struct-of-arrays index keyed by a dense `u32` row number.
//! * Long text (comments, `comments`-type custom columns, annotations) is *not*
//!   loaded at startup; it is fetched lazily per book.
//! * Search is a substring scan over one lowercase haystack arena (memchr's
//!   SIMD `memmem`), which is the same semantics as Calibre's default search.

use anyhow::{Context, Result};
use rusqlite::Connection;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

/// Append-only string arena: one allocation instead of N small Strings.
#[derive(Default)]
pub struct StrCol {
    buf: String,
    ends: Vec<u32>,
}

impl StrCol {
    pub fn with_capacity(n: usize, bytes: usize) -> Self {
        Self { buf: String::with_capacity(bytes), ends: Vec::with_capacity(n) }
    }
    pub fn push(&mut self, s: &str) {
        self.buf.push_str(s);
        self.ends.push(self.buf.len() as u32);
    }
    pub fn get(&self, i: usize) -> &str {
        let start = if i == 0 { 0 } else { self.ends[i - 1] as usize };
        &self.buf[start..self.ends[i] as usize]
    }
    pub fn len(&self) -> usize {
        self.ends.len()
    }
    pub fn is_empty(&self) -> bool {
        self.ends.is_empty()
    }
    pub fn heap_bytes(&self) -> usize {
        self.buf.capacity() + self.ends.capacity() * 4
    }
}

/// Compressed-sparse-row many-to-many link (book row -> item ids).
#[derive(Default)]
pub struct Links {
    offs: Vec<u32>,
    items: Vec<u32>,
}

impl Links {
    fn build(n_books: usize, pairs: &[(u32, u32)]) -> Self {
        // pairs are (book_row, item_idx) in link-id order; preserve that order.
        let mut counts = vec![0u32; n_books + 1];
        for &(b, _) in pairs {
            counts[b as usize + 1] += 1;
        }
        for i in 1..counts.len() {
            counts[i] += counts[i - 1];
        }
        let mut fill = counts.clone();
        let mut items = vec![0u32; pairs.len()];
        for &(b, it) in pairs {
            let slot = &mut fill[b as usize];
            items[*slot as usize] = it;
            *slot += 1;
        }
        Self { offs: counts, items }
    }
    pub fn of(&self, row: usize) -> &[u32] {
        &self.items[self.offs[row] as usize..self.offs[row + 1] as usize]
    }
    pub fn heap_bytes(&self) -> usize {
        (self.offs.capacity() + self.items.capacity()) * 4
    }
}

/// A Calibre lookup table (authors, tags, ...). `name` and optional `sort`.
#[derive(Default)]
pub struct Dict {
    pub ids: Vec<i64>,
    pub name: StrCol,
    pub sort: StrCol,
}

/// Generic custom-column values: (book row, display value), sorted by row.
pub struct CustomCol {
    pub label: String,
    pub datatype: String,
    pub is_multiple: bool,
    pub values: Vec<(u32, String)>,
}

pub const NONE: u32 = u32::MAX;

pub struct Library {
    pub root: PathBuf,
    /// The database the index was read from (see [`attach::Attached::db`]).
    pub db: PathBuf,
    // books, struct-of-arrays, row = position in `ids` (ascending id)
    pub ids: Vec<i64>,
    pub title: StrCol,
    pub sort: StrCol,
    pub author_sort: StrCol,
    pub path: StrCol,
    pub uuid: StrCol,
    pub timestamp: Vec<i64>,
    pub pubdate: Vec<i64>,
    pub last_modified: Vec<i64>,
    pub series_index: Vec<f64>,
    pub has_cover: Vec<bool>,
    pub series: Vec<u32>,
    pub publisher: Vec<u32>,
    pub rating: Vec<u8>,
    pub authors: Links,
    pub tags: Links,
    pub languages: Links,
    pub formats: Vec<u16>, // bitmask over `format_names`
    pub format_names: Vec<String>,
    pub identifiers: Vec<(u32, String, String)>,
    pub dict_authors: Dict,
    pub dict_tags: Dict,
    pub dict_series: Dict,
    pub dict_publishers: Dict,
    pub dict_languages: Dict,
    pub custom: Vec<CustomCol>,
    /// lowercase "title\x1fauthors\x1ftags\x1fseries\x1fpublisher" per book
    pub haystack: StrCol,
    pub timings: LoadTimings,
    /// Set for a plain-folder library ([`folder`]); `None` for Calibre.
    pub folder: Option<folder::FolderData>,
}

#[derive(Default, Debug, Clone, serde::Serialize)]
pub struct LoadTimings {
    pub open_ms: f64,
    pub prefetch_ms: f64,
    pub read_ms: f64,
    pub assemble_ms: f64,
    pub haystack_ms: f64,
    pub total_ms: f64,
    /// per-query wall time on its own connection (they run concurrently)
    pub per_query_ms: Vec<(String, f64)>,
}

fn ms(d: Duration) -> f64 {
    d.as_secs_f64() * 1000.0
}

/// Parse Calibre's "YYYY-MM-DD HH:MM:SS[.ffffff]+00:00" into a sortable i64
/// (seconds since 0000-01-01, proleptic, good enough for ordering).
pub fn parse_ts(s: &str) -> i64 {
    let b = s.as_bytes();
    if b.len() < 19 {
        return i64::MIN;
    }
    let n = |r: std::ops::Range<usize>| -> i64 {
        b[r].iter().fold(0i64, |a, &c| a * 10 + (c.wrapping_sub(b'0') as i64 % 10))
    };
    let (y, mo, d, h, mi, se) = (n(0..4), n(5..7), n(8..10), n(11..13), n(14..16), n(17..19));
    ((((y * 12 + mo) * 31 + d) * 24 + h) * 60 + mi) * 60 + se
}

pub use attach::open_ro;

struct BookRows {
    ids: Vec<i64>,
    title: StrCol,
    sort: StrCol,
    author_sort: StrCol,
    path: StrCol,
    uuid: StrCol,
    timestamp: Vec<i64>,
    pubdate: Vec<i64>,
    last_modified: Vec<i64>,
    series_index: Vec<f64>,
    has_cover: Vec<bool>,
}

fn read_books(c: &Connection) -> Result<BookRows> {
    let n: usize = c.query_row("SELECT count(*) FROM books", [], |r| r.get::<_, i64>(0))? as usize;
    let mut out = BookRows {
        ids: Vec::with_capacity(n),
        title: StrCol::with_capacity(n, n * 32),
        sort: StrCol::with_capacity(n, n * 32),
        author_sort: StrCol::with_capacity(n, n * 20),
        path: StrCol::with_capacity(n, n * 60),
        uuid: StrCol::with_capacity(n, n * 36),
        timestamp: Vec::with_capacity(n),
        pubdate: Vec::with_capacity(n),
        last_modified: Vec::with_capacity(n),
        series_index: Vec::with_capacity(n),
        has_cover: Vec::with_capacity(n),
    };
    let mut st = c.prepare(
        "SELECT id,title,sort,author_sort,path,uuid,timestamp,pubdate,last_modified,series_index,has_cover \
         FROM books ORDER BY id",
    )?;
    let mut rows = st.query([])?;
    while let Some(r) = rows.next()? {
        out.ids.push(r.get(0)?);
        let s = |i| -> rusqlite::Result<String> { Ok(r.get::<_, Option<String>>(i)?.unwrap_or_default()) };
        out.title.push(&s(1)?);
        out.sort.push(&s(2)?);
        out.author_sort.push(&s(3)?);
        out.path.push(&s(4)?);
        out.uuid.push(&s(5)?);
        out.timestamp.push(parse_ts(&s(6)?));
        out.pubdate.push(parse_ts(&s(7)?));
        out.last_modified.push(parse_ts(&s(8)?));
        out.series_index.push(r.get::<_, Option<f64>>(9)?.unwrap_or(1.0));
        out.has_cover.push(r.get::<_, Option<bool>>(10)?.unwrap_or(false));
    }
    Ok(out)
}

fn read_dict(c: &Connection, sql: &str, has_sort: bool) -> Result<Dict> {
    let mut d = Dict::default();
    let mut st = c.prepare(sql)?;
    let mut rows = st.query([])?;
    while let Some(r) = rows.next()? {
        d.ids.push(r.get(0)?);
        d.name.push(&r.get::<_, Option<String>>(1)?.unwrap_or_default());
        if has_sort {
            d.sort.push(&r.get::<_, Option<String>>(2)?.unwrap_or_default());
        }
    }
    Ok(d)
}

fn read_pairs(c: &Connection, sql: &str) -> Result<Vec<(i64, i64)>> {
    let mut st = c.prepare(sql)?;
    let v = st.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(v)
}

fn read_str_pairs(c: &Connection, sql: &str) -> Result<Vec<(i64, String)>> {
    let mut st = c.prepare(sql)?;
    let v = st
        .query_map([], |r| {
            let v: rusqlite::types::Value = r.get(1)?;
            let s = match v {
                rusqlite::types::Value::Null => String::new(),
                rusqlite::types::Value::Integer(i) => i.to_string(),
                rusqlite::types::Value::Real(f) => f.to_string(),
                rusqlite::types::Value::Text(t) => t,
                rusqlite::types::Value::Blob(_) => String::new(),
            };
            Ok((r.get(0)?, s))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(v)
}

enum Part {
    Books(BookRows),
    Dict(&'static str, Dict),
    Pairs(&'static str, Vec<(i64, i64)>),
    Data(Vec<(i64, String)>),
    Ident(Vec<(i64, String, String)>),
    Custom(Vec<CustomCol>, Vec<(String, f64)>),
}

impl Library {
    pub fn len(&self) -> usize {
        self.ids.len()
    }
    pub fn is_empty(&self) -> bool {
        self.ids.is_empty()
    }

    /// Open `root/metadata.db` read-only (direct, no snapshot fallback) and
    /// build the full in-memory index. Benches use this; the app uses
    /// [`Library::open_attached`].
    pub fn open(root: &Path) -> Result<Self> {
        Self::load(root, &root.join("metadata.db"))
    }

    pub fn open_attached(a: &attach::Attached) -> Result<Self> {
        Self::load(&a.root, &a.db)
    }

    /// Build the index from database `db`; book folders resolve under `root`.
    pub fn load(root: &Path, db: &Path) -> Result<Self> {
        let t0 = Instant::now();
        let db = db.to_path_buf();
        // Probe once so errors (missing file, not a Calibre db) surface cleanly.
        let probe = open_ro(&db)?;
        let uv: i64 = probe.query_row("PRAGMA user_version", [], |r| r.get(0))?;
        anyhow::ensure!(uv >= 20, "unexpected Calibre user_version {uv}");
        let customs: Vec<(i64, String, String, bool, bool)> = {
            let mut st = probe.prepare(
                "SELECT id,label,datatype,is_multiple,normalized FROM custom_columns \
                 WHERE mark_for_delete=0 ORDER BY id",
            )?;
            let v = st
                .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)))?
                .collect::<rusqlite::Result<Vec<_>>>()?;
            v
        };
        let open_ms = ms(t0.elapsed());

        type Job = (&'static str, Box<dyn FnOnce(&Connection) -> Result<Part> + Send>);
        let mut jobs: Vec<Job> = vec![
            ("books", Box::new(|c| Ok(Part::Books(read_books(c)?)))),
            ("authors", Box::new(|c| Ok(Part::Dict("authors", read_dict(c, "SELECT id,name,sort FROM authors", true)?)))),
            ("tags", Box::new(|c| Ok(Part::Dict("tags", read_dict(c, "SELECT id,name FROM tags", false)?)))),
            ("series", Box::new(|c| Ok(Part::Dict("series", read_dict(c, "SELECT id,name,sort FROM series", true)?)))),
            ("publishers", Box::new(|c| Ok(Part::Dict("publishers", read_dict(c, "SELECT id,name,sort FROM publishers", true)?)))),
            ("languages", Box::new(|c| Ok(Part::Dict("languages", read_dict(c, "SELECT id,lang_code FROM languages", false)?)))),
            ("l_authors", Box::new(|c| Ok(Part::Pairs("l_authors", read_pairs(c, "SELECT book,author FROM books_authors_link ORDER BY id")?)))),
            ("l_tags", Box::new(|c| Ok(Part::Pairs("l_tags", read_pairs(c, "SELECT book,tag FROM books_tags_link ORDER BY id")?)))),
            ("l_series", Box::new(|c| Ok(Part::Pairs("l_series", read_pairs(c, "SELECT book,series FROM books_series_link")?)))),
            ("l_publishers", Box::new(|c| Ok(Part::Pairs("l_publishers", read_pairs(c, "SELECT book,publisher FROM books_publishers_link")?)))),
            ("l_languages", Box::new(|c| Ok(Part::Pairs("l_languages", read_pairs(c, "SELECT book,lang_code FROM books_languages_link ORDER BY item_order")?)))),
            ("l_ratings", Box::new(|c| Ok(Part::Pairs("l_ratings", read_pairs(c, "SELECT l.book,r.rating FROM books_ratings_link l JOIN ratings r ON r.id=l.rating")?)))),
            ("data", Box::new(|c| Ok(Part::Data(read_str_pairs(c, "SELECT book,format FROM data")?)))),
            ("identifiers", Box::new(|c| {
                let mut st = c.prepare("SELECT book,type,val FROM identifiers")?;
                let v = st.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?.collect::<rusqlite::Result<Vec<_>>>()?;
                Ok(Part::Ident(v))
            })),
        ];
        // Custom columns: one job for all of them (they're small), skipping long text.
        let customs_job = customs.clone();
        jobs.push(("custom", Box::new(move |c| {
            let mut cols = Vec::new();
            let mut per = Vec::new();
            for (id, label, dt, multi, norm) in customs_job {
                if dt == "comments" || dt == "composite" {
                    continue; // lazy / computed
                }
                let t = Instant::now();
                let sql = if norm {
                    format!(
                        "SELECT l.book, v.value FROM books_custom_column_{id}_link l \
                         JOIN custom_column_{id} v ON v.id=l.value ORDER BY l.book, l.id"
                    )
                } else {
                    format!("SELECT book, value FROM custom_column_{id} ORDER BY book")
                };
                let raw = read_str_pairs(c, &sql)?;
                cols.push(CustomCol {
                    label: label.clone(),
                    datatype: dt,
                    is_multiple: multi,
                    values: raw.into_iter().map(|(b, v)| (b as u32, v)).collect(), // book id for now
                });
                per.push((format!("cc:{label}"), ms(t.elapsed())));
            }
            Ok(Part::Custom(cols, per))
        })));

        // Cold-start fix: SQLite's scattered 4 KiB page reads across 15 threads
        // are I/O-latency bound on a cold cache. Streaming the file once in big
        // sequential chunks first (BS_PREFETCH=1, default) warms the OS cache.
        let t_pf = Instant::now();
        if std::env::var("BS_PREFETCH").map(|v| v != "0").unwrap_or(true) {
            prefetch(&db, 4);
        }
        let prefetch_ms = ms(t_pf.elapsed());
        let t_read = Instant::now();
        let results: Vec<(String, f64, Result<Part>)> = std::thread::scope(|s| {
            let handles: Vec<_> = jobs
                .into_iter()
                .map(|(name, job)| {
                    let db = db.clone();
                    s.spawn(move || {
                        let t = Instant::now();
                        let r = open_ro(&db).and_then(|c| job(&c));
                        (name.to_string(), ms(t.elapsed()), r)
                    })
                })
                .collect();
            handles.into_iter().map(|h| h.join().expect("loader thread panicked")).collect()
        });
        let read_ms = ms(t_read.elapsed());

        let t_asm = Instant::now();
        let mut per_query_ms = Vec::new();
        let mut books = None;
        let mut dicts: HashMap<&str, Dict> = HashMap::new();
        let mut pairs: HashMap<&str, Vec<(i64, i64)>> = HashMap::new();
        let mut data = Vec::new();
        let mut idents = Vec::new();
        let mut custom = Vec::new();
        for (name, t, r) in results {
            per_query_ms.push((name.clone(), t));
            match r.with_context(|| format!("loading {name}"))? {
                Part::Books(b) => books = Some(b),
                Part::Dict(k, d) => {
                    dicts.insert(k, d);
                }
                Part::Pairs(k, p) => {
                    pairs.insert(k, p);
                }
                Part::Data(v) => data = v,
                Part::Ident(v) => idents = v,
                Part::Custom(c, per) => {
                    custom = c;
                    per_query_ms.extend(per);
                }
            }
        }
        let b = books.context("books missing")?;
        let n = b.ids.len();
        // book id -> row. ids are ascending; use a dense table when compact.
        let max_id = b.ids.last().copied().unwrap_or(0).max(0) as usize;
        let mut row_of = vec![NONE; max_id + 1];
        for (row, &id) in b.ids.iter().enumerate() {
            row_of[id as usize] = row as u32;
        }
        let row = |id: i64| -> u32 { row_of.get(id as usize).copied().unwrap_or(NONE) };
        let mut take = |k: &str| dicts.remove(k).unwrap_or_default();
        let (da, dt, ds, dp, dl) = (take("authors"), take("tags"), take("series"), take("publishers"), take("languages"));
        let idx_of = |d: &Dict| -> HashMap<i64, u32> { d.ids.iter().enumerate().map(|(i, &id)| (id, i as u32)).collect() };
        let (ia, it, is, ip, il) = (idx_of(&da), idx_of(&dt), idx_of(&ds), idx_of(&dp), idx_of(&dl));
        let mk_links = |k: &str, m: &HashMap<i64, u32>| -> Links {
            let p: Vec<(u32, u32)> = pairs
                .get(k)
                .map(|v| {
                    v.iter()
                        .filter_map(|&(bk, x)| {
                            let r = row(bk);
                            let i = *m.get(&x)?;
                            (r != NONE).then_some((r, i))
                        })
                        .collect()
                })
                .unwrap_or_default();
            Links::build(n, &p)
        };
        let authors = mk_links("l_authors", &ia);
        let tags = mk_links("l_tags", &it);
        let languages = mk_links("l_languages", &il);
        let single = |k: &str, m: &HashMap<i64, u32>| -> Vec<u32> {
            let mut v = vec![NONE; n];
            for &(bk, x) in pairs.get(k).map(|v| v.as_slice()).unwrap_or(&[]) {
                let r = row(bk);
                if r != NONE {
                    if let Some(&i) = m.get(&x) {
                        v[r as usize] = i;
                    }
                }
            }
            v
        };
        let series = single("l_series", &is);
        let publisher = single("l_publishers", &ip);
        let mut rating = vec![0u8; n];
        for &(bk, r) in pairs.get("l_ratings").map(|v| v.as_slice()).unwrap_or(&[]) {
            let rr = row(bk);
            if rr != NONE {
                rating[rr as usize] = r.clamp(0, 10) as u8;
            }
        }
        let mut format_names: Vec<String> = Vec::new();
        let mut formats = vec![0u16; n];
        for (bk, f) in data {
            let r = row(bk);
            if r == NONE {
                continue;
            }
            let fi = match format_names.iter().position(|x| x.eq_ignore_ascii_case(&f)) {
                Some(i) => i,
                None => {
                    format_names.push(f.to_ascii_uppercase());
                    format_names.len() - 1
                }
            };
            if fi < 16 {
                formats[r as usize] |= 1 << fi;
            }
        }
        let identifiers = idents
            .into_iter()
            .filter_map(|(bk, t, v): (i64, String, String)| {
                let r = row(bk);
                (r != NONE).then_some((r, t, v))
            })
            .collect();
        for c in &mut custom {
            for v in &mut c.values {
                v.0 = row(v.0 as i64);
            }
            c.values.retain(|v| v.0 != NONE);
        }
        let assemble_ms = ms(t_asm.elapsed());

        let mut lib = Library {
            root: root.to_path_buf(),
            db: db.clone(),
            ids: b.ids,
            title: b.title,
            sort: b.sort,
            author_sort: b.author_sort,
            path: b.path,
            uuid: b.uuid,
            timestamp: b.timestamp,
            pubdate: b.pubdate,
            last_modified: b.last_modified,
            series_index: b.series_index,
            has_cover: b.has_cover,
            series,
            publisher,
            rating,
            authors,
            tags,
            languages,
            formats,
            format_names,
            identifiers,
            dict_authors: da,
            dict_tags: dt,
            dict_series: ds,
            dict_publishers: dp,
            dict_languages: dl,
            custom,
            haystack: StrCol::default(),
            timings: LoadTimings::default(),
            folder: None,
        };
        let t_h = Instant::now();
        lib.build_haystack();
        let haystack_ms = ms(t_h.elapsed());
        lib.timings = LoadTimings { open_ms, prefetch_ms, read_ms, assemble_ms, haystack_ms, total_ms: ms(t0.elapsed()), per_query_ms };
        Ok(lib)
    }

    fn build_haystack(&mut self) {
        let n = self.len();
        let mut h = StrCol::with_capacity(n, n * 96);
        let mut tmp = String::with_capacity(256);
        for r in 0..n {
            tmp.clear();
            tmp.push_str(self.title.get(r));
            tmp.push('\u{1f}');
            for &a in self.authors.of(r) {
                tmp.push_str(self.dict_authors.name.get(a as usize));
                tmp.push('\u{1f}');
            }
            for &t in self.tags.of(r) {
                tmp.push_str(self.dict_tags.name.get(t as usize));
                tmp.push('\u{1f}');
            }
            if self.series[r] != NONE {
                tmp.push_str(self.dict_series.name.get(self.series[r] as usize));
                tmp.push('\u{1f}');
            }
            if self.publisher[r] != NONE {
                tmp.push_str(self.dict_publishers.name.get(self.publisher[r] as usize));
            }
            h.push(&fold(&tmp));
            // record separator so a match can never span two books
            h.buf.push('\u{1e}');
            *h.ends.last_mut().unwrap() += 1;
        }
        self.haystack = h;
    }

    /// Case-insensitive substring search over title/authors/tags/series/publisher.
    /// Multiple whitespace-separated terms are ANDed. Returns matching rows in
    /// row order (caller applies the current sort permutation).
    pub fn search(&self, q: &str) -> Vec<u32> {
        let terms: Vec<String> = q.split_whitespace().map(fold).filter(|t| !t.is_empty()).collect();
        if terms.is_empty() {
            return (0..self.len() as u32).collect();
        }
        // Scan the whole arena with the (usually most selective) longest term,
        // then verify the remaining terms per candidate book.
        let mut order: Vec<&String> = terms.iter().collect();
        order.sort_by_key(|t| std::cmp::Reverse(t.len()));
        let first = memchr::memmem::Finder::new(order[0].as_bytes());
        let rest: Vec<_> = order[1..].iter().map(|t| memchr::memmem::Finder::new(t.as_bytes())).collect();
        let buf = self.haystack.buf.as_bytes();
        let ends = &self.haystack.ends;
        let mut out = Vec::new();
        let mut pos = 0usize;
        while let Some(off) = first.find(&buf[pos..]) {
            let at = pos + off;
            // row whose end is > at
            let r = ends.partition_point(|&e| (e as usize) <= at);
            let start = if r == 0 { 0 } else { ends[r - 1] as usize };
            let end = ends[r] as usize;
            let hay = &buf[start..end];
            if rest.iter().all(|f| f.find(hay).is_some()) {
                out.push(r as u32);
            }
            pos = end; // skip to next book
            if pos >= buf.len() {
                break;
            }
        }
        out
    }

    /// The searchable text of one row (folded), fields separated by spaces.
    pub fn haystack_text(&self, row: usize) -> String {
        self.haystack.get(row).trim_end_matches('\u{1e}').replace('\u{1f}', " ")
    }

    /// Lazy per-book long text (not part of the startup index).
    pub fn comments(&self, row: usize) -> Result<Option<String>> {
        if let Some(f) = &self.folder {
            return Ok(f.comments[row].clone());
        }
        let c = open_ro(&self.db)?;
        Ok(c
            .query_row("SELECT text FROM comments WHERE book=?", [self.ids[row]], |r| r.get(0))
            .ok())
    }

    /// Format files of one book from Calibre's `data` table:
    /// (FORMAT, absolute path, uncompressed size). Lazy, not part of the index.
    pub fn format_files(&self, row: usize) -> Result<Vec<(String, PathBuf, u64)>> {
        if let Some(f) = &self.folder {
            return Ok(f.files[row].clone());
        }
        let c = open_ro(&self.db)?;
        let mut st = c.prepare("SELECT format, name, uncompressed_size FROM data WHERE book=? ORDER BY format")?;
        let dir = self.root.join(self.path.get(row));
        let v = st
            .query_map([self.ids[row]], |r| {
                let f: String = r.get(0)?;
                let n: String = r.get(1)?;
                let sz: i64 = r.get(2).unwrap_or(0);
                Ok((f.to_uppercase(), dir.join(format!("{n}.{}", f.to_lowercase())), sz.max(0) as u64))
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(v)
    }

    /// Raw Calibre date strings (timestamp, pubdate, last_modified) for display.
    pub fn raw_dates(&self, row: usize) -> Result<(String, String, String)> {
        if let Some(f) = &self.folder {
            return Ok(f.dates[row].clone());
        }
        let c = open_ro(&self.db)?;
        Ok(c.query_row("SELECT timestamp, pubdate, last_modified FROM books WHERE id=?", [self.ids[row]], |r| {
            Ok((r.get(0).unwrap_or_default(), r.get(1).unwrap_or_default(), r.get(2).unwrap_or_default()))
        })?)
    }

    pub fn cover_path(&self, row: usize) -> Option<PathBuf> {
        if let Some(f) = &self.folder {
            return self.has_cover[row].then(|| f.covers[row].clone()).flatten();
        }
        self.has_cover[row].then(|| self.root.join(self.path.get(row)).join("cover.jpg"))
    }

    /// Approximate heap usage of the index (excludes allocator overhead).
    pub fn heap_bytes(&self) -> usize {
        let sc = [&self.title, &self.sort, &self.author_sort, &self.path, &self.uuid, &self.haystack];
        let dicts = [&self.dict_authors, &self.dict_tags, &self.dict_series, &self.dict_publishers, &self.dict_languages];
        sc.iter().map(|c| c.heap_bytes()).sum::<usize>()
            + dicts.iter().map(|d| d.name.heap_bytes() + d.sort.heap_bytes() + d.ids.capacity() * 8).sum::<usize>()
            + self.ids.capacity() * 8 * 4
            + self.series_index.capacity() * 8
            + self.len() * (4 + 4 + 1 + 1 + 2)
            + self.authors.heap_bytes()
            + self.tags.heap_bytes()
            + self.languages.heap_bytes()
            + self.identifiers.iter().map(|(_, a, b)| 4 + 48 + a.len() + b.len()).sum::<usize>()
            + self.custom.iter().map(|c| c.values.iter().map(|(_, v)| 28 + v.len()).sum::<usize>()).sum::<usize>()
    }
}

/// Read `path` sequentially in `parts` parallel ranges with large buffers so
/// that the subsequent random page reads by SQLite hit the OS cache.
pub fn prefetch(path: &Path, parts: usize) {
    use std::io::{Read, Seek, SeekFrom};
    let Ok(len) = std::fs::metadata(path).map(|m| m.len()) else { return };
    let chunk = len.div_ceil(parts as u64);
    std::thread::scope(|s| {
        for i in 0..parts as u64 {
            s.spawn(move || {
                let Ok(mut f) = std::fs::File::open(path) else { return };
                let (mut at, end) = (i * chunk, ((i + 1) * chunk).min(len));
                if f.seek(SeekFrom::Start(at)).is_err() {
                    return;
                }
                let mut buf = vec![0u8; 4 << 20];
                while at < end {
                    let want = ((end - at) as usize).min(buf.len());
                    match f.read(&mut buf[..want]) {
                        Ok(0) | Err(_) => break,
                        Ok(n) => at += n as u64,
                    }
                }
            });
        }
    });
}

/// Case folding used for both haystack and query. Lowercase is enough for
/// Latin; CJK has no case. (Full-width/half-width and Traditional/Simplified
/// folding is an M1 item.)
pub fn fold(s: &str) -> String {
    if s.is_ascii() {
        s.to_ascii_lowercase()
    } else {
        s.to_lowercase()
    }
}

pub mod attach;
pub mod builder;
pub mod folder;
pub mod sort;

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn ts_order() {
        assert!(parse_ts("2020-01-02 00:00:00+00:00") > parse_ts("2020-01-01 23:59:59+00:00"));
        assert_eq!(parse_ts("bad"), i64::MIN);
    }
    #[test]
    fn links_csr() {
        let l = Links::build(3, &[(0, 5), (2, 1), (0, 7)]);
        assert_eq!(l.of(0), &[5, 7]);
        assert_eq!(l.of(1), &[] as &[u32]);
        assert_eq!(l.of(2), &[1]);
    }
}
