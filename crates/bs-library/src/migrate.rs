//! Calibre → Bookshelf migration (M2 slice 3, F-202).
//!
//! * The Calibre library is only ever read: `metadata.db` is opened through
//!   [`bs_calibre::attach::Attached`] (read-only, or a snapshot in our own
//!   `.bookshelf/migrate/` when Calibre left it in WAL mode / with a hot
//!   journal) and book files are cloned/copied out. Nothing is created,
//!   modified or locked inside the source folder.
//! * A migration is a `job` of kind `migrate` with one `job_item` per Calibre
//!   book, so it is resumable after a crash exactly like an import: a new
//!   book goes through the same staging protocol (`staging/` → `.import`
//!   marker → rename into `books/` → one DB transaction), an updated book
//!   gets its new files under fresh names first and the DB switch last.
//! * Re-runs are incremental: `calibre_source` remembers (library uuid,
//!   book uuid, `last_modified`). Unchanged books are skipped, changed ones
//!   updated in place, books gone from Calibre are reported, never deleted.
//!   A book edited in Bookshelf after its migration is not overwritten (it
//!   is reported as a conflict).
//! * Custom columns → `custom_field`/`custom_value` (all Calibre datatypes;
//!   composite columns are template-computed in Calibre and are skipped with
//!   a report entry). Saved searches and virtual libraries → smart shelves
//!   (`shelf.kind='smart'`, `shelf.query` = the expression translated by
//!   [`bs_calibre::calibre_query`], Calibre original and origin in
//!   `calibre_shelf`). Highlights, bookmarks and last-read positions →
//!   `calibre_annotation` in the app's reading-data shape; the app merges
//!   them into `userdata.db` (which lives outside the library).
//! * [`MigrateReport`] (JSON + text summary) carries per-field counts, the
//!   field-coverage verification ([`Library::verify_migration`]: source vs.
//!   target, book by book, field by field), skipped items and warnings.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use anyhow::{bail, Context, Result};
use rayon::prelude::*;
use rusqlite::types::Value as SqlValue;
use rusqlite::{params, Connection, OptionalExtension, Transaction};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::cleanup::{DupIndex, DupInput};
use crate::import::{cover_jpeg, title_sort, Progress};
use crate::fsx::prof;
use crate::{fsx, now_ms, opf, sanitize, short_id, Library, BOOKS, IMPORT_MARKER, META_DIR};

pub const JOB_KIND: &str = "migrate";
/// Calibre's "no date" (year 101).
const UNDEFINED_YEAR: i64 = 101;
/// Mismatch samples kept in a report.
const MAX_SAMPLES: usize = 200;

// ------------------------------------------------------------------ time

fn days_from_civil(y: i64, m: i64, d: i64) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = y - era * 400;
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146097 + doe - 719468
}

/// Calibre `YYYY-MM-DD HH:MM:SS[.ffffff][+HH:MM]` (or ISO `T`/`Z`) → unix ms.
pub fn calibre_ts_ms(s: &str) -> Option<i64> {
    let b = s.trim().as_bytes();
    if b.len() < 19 {
        return None;
    }
    let num = |r: std::ops::Range<usize>| -> Option<i64> {
        let mut v = 0i64;
        for &c in &b[r] {
            if !c.is_ascii_digit() {
                return None;
            }
            v = v * 10 + (c - b'0') as i64;
        }
        Some(v)
    };
    let (y, mo, d, h, mi, se) = (
        num(0..4)?,
        num(5..7)?,
        num(8..10)?,
        num(11..13)?,
        num(14..16)?,
        num(17..19)?,
    );
    let mut ms = 0i64;
    let mut i = 19;
    if i < b.len() && b[i] == b'.' {
        i += 1;
        let mut k = 0;
        while i < b.len() && b[i].is_ascii_digit() {
            if k < 3 {
                ms = ms * 10 + (b[i] - b'0') as i64;
                k += 1;
            }
            i += 1;
        }
        while k < 3 {
            ms *= 10;
            k += 1;
        }
    }
    let mut off = 0i64;
    if i + 6 <= b.len() && (b[i] == b'+' || b[i] == b'-') {
        let sign = if b[i] == b'-' { -1 } else { 1 };
        off = sign * (num(i + 1..i + 3)? * 3600 + num(i + 4..i + 6)? * 60);
    }
    let secs = days_from_civil(y, mo, d) * 86400 + h * 3600 + mi * 60 + se - off;
    Some(secs * 1000 + ms)
}

/// Calibre pubdate → our `book.pubdate` (Calibre style) or None for "undefined".
fn norm_pubdate(s: Option<&str>) -> Option<String> {
    let s = s?.trim();
    let y: i64 = s.get(0..4)?.parse().ok()?;
    if y <= UNDEFINED_YEAR {
        return None;
    }
    Some(s.to_string())
}

// ------------------------------------------------------------------ Calibre side

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct CalColumn {
    pub id: i64,
    pub label: String,
    pub name: String,
    pub datatype: String,
    pub is_multiple: bool,
    pub normalized: bool,
    pub display: Value,
}

impl CalColumn {
    /// Bookshelf `custom_field.type`, or None for columns we do not migrate.
    fn field_type(&self) -> Option<&'static str> {
        Some(match self.datatype.as_str() {
            "bool" => "bool",
            "int" => "int",
            "float" => "float",
            "datetime" => "date",
            "rating" => "rating",
            "comments" => "comments",
            "enumeration" => "enum",
            "series" => "series",
            "text" if self.is_multiple => "multi",
            "text" => "text",
            _ => return None, // composite (template), unknown future types
        })
    }
}

/// One custom value as stored (`custom_value` columns).
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct CVal {
    pub text: Option<String>,
    pub int: Option<i64>,
    pub real: Option<f64>,
}

#[derive(Clone, Debug, Default)]
pub struct CalBook {
    pub id: i64,
    pub uuid: String,
    pub title: String,
    pub sort: String,
    pub author_sort: String,
    pub timestamp: Option<String>,
    pub pubdate: Option<String>,
    pub last_modified: String,
    pub series_index: f64,
    pub path: String,
    pub has_cover: bool,
    /// (name, sort, link)
    pub authors: Vec<(String, String, String)>,
    pub series: Option<String>,
    pub tags: Vec<String>,
    pub publisher: Option<String>,
    pub languages: Vec<String>,
    pub rating: i64,
    pub identifiers: Vec<(String, String)>,
    pub comments: Option<String>,
    /// (FORMAT, file stem in the book folder)
    pub formats: Vec<(String, String)>,
    /// column id → values (several for multi-valued columns)
    pub custom: BTreeMap<i64, Vec<CVal>>,
    pub anns: Vec<MappedAnn>,
    /// annotations we could not map: (format/type, count)
    pub ann_skipped: Vec<String>,
}

impl CalBook {
    pub fn key(&self) -> String {
        if self.uuid.is_empty() {
            format!("id:{}", self.id)
        } else {
            self.uuid.clone()
        }
    }
    fn file_path(&self, root: &Path, fmt: &str, stem: &str) -> PathBuf {
        root.join(&self.path)
            .join(format!("{stem}.{}", fmt.to_lowercase()))
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct MappedAnn {
    pub id: String,
    /// 'hl' | 'bookmark' | 'progress'
    pub kind: String,
    /// The app's `userdata::Ann` shape (or `{cfi, fraction, epoch}` for progress).
    pub data: Value,
}

pub struct Source {
    pub root: PathBuf,
    pub att: bs_calibre::attach::Attached,
    pub columns: Vec<CalColumn>,
    pub books: Vec<CalBook>,
    pub saved_searches: Vec<(String, String)>,
    pub virtual_libraries: Vec<(String, String)>,
}

fn table_exists(c: &Connection, name: &str) -> bool {
    c.query_row(
        "SELECT 1 FROM sqlite_master WHERE type='table' AND name=?",
        [name],
        |_| Ok(()),
    )
    .optional()
    .ok()
    .flatten()
    .is_some()
}

fn sql_to_cval(v: SqlValue, datatype: &str) -> Option<CVal> {
    let mut o = CVal::default();
    match (datatype, v) {
        (_, SqlValue::Null) => return None,
        ("bool", SqlValue::Integer(i)) => o.int = Some((i != 0) as i64),
        ("int" | "rating", SqlValue::Integer(i)) => o.int = Some(i),
        ("int" | "rating", SqlValue::Real(r)) => o.int = Some(r as i64),
        ("int" | "rating" | "bool", SqlValue::Text(t)) => {
            o.int = Some(t.trim().parse::<f64>().ok()? as i64)
        }
        ("float", SqlValue::Integer(i)) => o.real = Some(i as f64),
        ("float", SqlValue::Real(r)) => o.real = Some(r),
        ("float", SqlValue::Text(t)) => o.real = Some(t.trim().parse().ok()?),
        (_, SqlValue::Text(t)) => o.text = Some(t),
        (_, SqlValue::Integer(i)) => o.text = Some(i.to_string()),
        (_, SqlValue::Real(r)) => o.text = Some(r.to_string()),
        (_, SqlValue::Blob(_)) => return None,
    }
    Some(o)
}

fn json_pref(c: &Connection, key: &str) -> Vec<(String, String)> {
    let Ok(Some(s)) = c
        .query_row("SELECT val FROM preferences WHERE key=?", [key], |r| {
            r.get::<_, String>(0)
        })
        .optional()
    else {
        return vec![];
    };
    let Ok(Value::Object(m)) = serde_json::from_str::<Value>(&s) else {
        return vec![];
    };
    let mut v: Vec<(String, String)> = m
        .into_iter()
        .filter_map(|(k, v)| v.as_str().map(|q| (k, q.to_string())))
        .collect();
    v.sort();
    v
}

/// Read a whole Calibre library (metadata only; files are not opened).
/// `data_dir` receives the snapshot if one is needed; it must be outside `root`.
pub fn read_source(root: &Path, data_dir: &Path) -> Result<Source> {
    let att = bs_calibre::attach::Attached::attach(root, data_dir)?;
    let c = att.connect()?;
    let columns: Vec<CalColumn> = {
        let mut s = c.prepare("SELECT id, label, name, datatype, is_multiple, normalized, display FROM custom_columns WHERE mark_for_delete=0 ORDER BY id")?;
        let v = s
            .query_map([], |r| {
                Ok(CalColumn {
                    id: r.get(0)?,
                    label: r.get(1)?,
                    name: r.get(2)?,
                    datatype: r.get(3)?,
                    is_multiple: r.get::<_, i64>(4)? != 0,
                    normalized: r.get::<_, i64>(5)? != 0,
                    display: r
                        .get::<_, Option<String>>(6)?
                        .and_then(|s| serde_json::from_str(&s).ok())
                        .unwrap_or(Value::Null),
                })
            })?
            .collect::<rusqlite::Result<_>>()?;
        v
    };
    let mut books: Vec<CalBook> = Vec::new();
    let mut pos: HashMap<i64, usize> = HashMap::new();
    {
        let mut s = c.prepare(
            "SELECT id, title, sort, author_sort, timestamp, pubdate, last_modified, series_index, path, uuid, has_cover FROM books ORDER BY id",
        )?;
        let mut rows = s.query([])?;
        while let Some(r) = rows.next()? {
            let id: i64 = r.get(0)?;
            let title: String = r.get::<_, Option<String>>(1)?.unwrap_or_default();
            pos.insert(id, books.len());
            books.push(CalBook {
                id,
                sort: r
                    .get::<_, Option<String>>(2)?
                    .unwrap_or_else(|| title_sort(&title)),
                title,
                author_sort: r.get::<_, Option<String>>(3)?.unwrap_or_default(),
                timestamp: r.get(4)?,
                pubdate: r.get(5)?,
                last_modified: r.get::<_, Option<String>>(6)?.unwrap_or_default(),
                series_index: r.get::<_, Option<f64>>(7)?.unwrap_or(1.0),
                path: r.get::<_, Option<String>>(8)?.unwrap_or_default(),
                uuid: r.get::<_, Option<String>>(9)?.unwrap_or_default(),
                has_cover: r.get::<_, Option<bool>>(10)?.unwrap_or(false),
                ..Default::default()
            });
        }
    }
    let each = |sql: &str,
                f: &mut dyn FnMut(&mut CalBook, &rusqlite::Row) -> rusqlite::Result<()>,
                books: &mut Vec<CalBook>|
     -> Result<()> {
        let mut s = c.prepare(sql)?;
        let mut rows = s.query([])?;
        while let Some(r) = rows.next()? {
            if let Some(&i) = pos.get(&r.get::<_, i64>(0)?) {
                f(&mut books[i], r)?;
            }
        }
        Ok(())
    };
    let s = |r: &rusqlite::Row, i| -> rusqlite::Result<String> {
        Ok(r.get::<_, Option<String>>(i)?.unwrap_or_default())
    };
    each(
        "SELECT l.book, a.name, a.sort, a.link FROM books_authors_link l JOIN authors a ON a.id=l.author ORDER BY l.book, l.id",
        &mut |b, r| {
            b.authors.push((s(r, 1)?, s(r, 2)?, s(r, 3)?));
            Ok(())
        },
        &mut books,
    )?;
    each(
        "SELECT l.book, t.name FROM books_tags_link l JOIN tags t ON t.id=l.tag ORDER BY l.book, l.id",
        &mut |b, r| {
            b.tags.push(s(r, 1)?);
            Ok(())
        },
        &mut books,
    )?;
    each(
        "SELECT l.book, x.name FROM books_series_link l JOIN series x ON x.id=l.series ORDER BY l.book, l.id",
        &mut |b, r| {
            b.series.get_or_insert(s(r, 1)?);
            Ok(())
        },
        &mut books,
    )?;
    each(
        "SELECT l.book, p.name FROM books_publishers_link l JOIN publishers p ON p.id=l.publisher ORDER BY l.book, l.id",
        &mut |b, r| {
            b.publisher.get_or_insert(s(r, 1)?);
            Ok(())
        },
        &mut books,
    )?;
    each(
        "SELECT l.book, g.lang_code FROM books_languages_link l JOIN languages g ON g.id=l.lang_code ORDER BY l.book, l.item_order, l.id",
        &mut |b, r| {
            b.languages.push(s(r, 1)?);
            Ok(())
        },
        &mut books,
    )?;
    each(
        "SELECT l.book, x.rating FROM books_ratings_link l JOIN ratings x ON x.id=l.rating",
        &mut |b, r| {
            b.rating = r.get::<_, Option<i64>>(1)?.unwrap_or(0).clamp(0, 10);
            Ok(())
        },
        &mut books,
    )?;
    each(
        "SELECT book, type, val FROM identifiers ORDER BY book, type",
        &mut |b, r| {
            b.identifiers.push((s(r, 1)?, s(r, 2)?));
            Ok(())
        },
        &mut books,
    )?;
    each(
        "SELECT book, text FROM comments",
        &mut |b, r| {
            b.comments = r
                .get::<_, Option<String>>(1)?
                .filter(|t| !t.trim().is_empty());
            Ok(())
        },
        &mut books,
    )?;
    each(
        "SELECT book, format, name FROM data ORDER BY book, id",
        &mut |b, r| {
            b.formats.push((s(r, 1)?.to_uppercase(), s(r, 2)?));
            Ok(())
        },
        &mut books,
    )?;
    for col in &columns {
        if col.field_type().is_none() {
            continue;
        }
        let dt = col.datatype.clone();
        let cid = col.id;
        let link = format!("books_custom_column_{cid}_link");
        let normalized = table_exists(&c, &link);
        if !table_exists(&c, &format!("custom_column_{cid}")) {
            continue;
        }
        let sql = if normalized {
            let extra = if dt == "series" { "l.extra" } else { "NULL" };
            format!("SELECT l.book, v.value, {extra} FROM {link} l JOIN custom_column_{cid} v ON v.id=l.value ORDER BY l.book, l.id")
        } else {
            format!("SELECT book, value, NULL FROM custom_column_{cid} ORDER BY book")
        };
        each(
            &sql,
            &mut |b, r| {
                if let Some(mut v) = sql_to_cval(r.get(1)?, &dt) {
                    if dt == "series" {
                        v.real = Some(r.get::<_, Option<f64>>(2)?.unwrap_or(1.0));
                    }
                    b.custom.entry(cid).or_default().push(v);
                }
                Ok(())
            },
            &mut books,
        )?;
    }
    // reading data
    if table_exists(&c, "annotations") {
        each(
            "SELECT book, format, annot_type, annot_data, timestamp, user_type, user FROM annotations ORDER BY book, timestamp",
            &mut |b, r| {
                let fmt = s(r, 1)?.to_uppercase();
                let typ = s(r, 2)?;
                let data: Value = serde_json::from_str(&s(r, 3)?).unwrap_or(Value::Null);
                let ts: Option<f64> = r.get(4).ok();
                match map_annotation(&fmt, &typ, &data, ts) {
                    Ok(Some(a)) => {
                        if !b.anns.iter().any(|x| x.id == a.id) {
                            b.anns.push(a)
                        }
                    }
                    Ok(None) => {}
                    Err(why) => b.ann_skipped.push(why),
                }
                Ok(())
            },
            &mut books,
        )?;
    }
    if table_exists(&c, "last_read_positions") {
        each(
            "SELECT book, format, cfi, epoch, pos_frac FROM last_read_positions ORDER BY book, epoch",
            &mut |b, r| {
                let fmt = s(r, 1)?.to_uppercase();
                if !cfi_format(&fmt) {
                    b.ann_skipped.push(format!("E:CAL_POSITION_UNMAPPED|{}", json!({ "fmt": fmt })));
                    return Ok(());
                }
                let Some(cfi) = map_position_cfi(&s(r, 2)?) else {
                    b.ann_skipped.push("E:CAL_POSITION_UNREADABLE".into());
                    return Ok(());
                };
                let epoch: f64 = r.get::<_, Option<f64>>(3)?.unwrap_or(0.0);
                let frac: f64 = r.get::<_, Option<f64>>(4)?.unwrap_or(0.0).clamp(0.0, 1.0);
                // keep the most recent one (rows come in epoch order)
                b.anns.retain(|a| a.kind != "progress");
                b.anns.push(MappedAnn { id: "progress".into(), kind: "progress".into(), data: json!({ "cfi": cfi, "fraction": frac, "epoch": epoch }) });
                Ok(())
            },
            &mut books,
        )?;
    }
    let saved_searches = json_pref(&c, "saved_searches");
    let virtual_libraries = json_pref(&c, "virtual_libraries");
    Ok(Source {
        root: root.to_path_buf(),
        att,
        columns,
        books,
        saved_searches,
        virtual_libraries,
    })
}

// ------------------------------------------------------------------ annotations

/// `/2/4/6/1:5` → steps `["/2","/4","/6","/1:5"]`.
fn cfi_steps(p: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for part in p.split('/').skip(1) {
        out.push(format!("/{part}"));
    }
    out
}

/// Calibre's document-relative CFI starts at the `<html>` element (`/2`);
/// an EPUB CFI after `!` starts at its children.
fn doc_steps(p: &str) -> Option<Vec<String>> {
    let p = p.trim();
    if !p.starts_with('/') {
        return None;
    }
    let mut s = cfi_steps(p);
    if s.len() < 2 {
        return None;
    }
    s.remove(0);
    Some(s)
}

/// Calibre highlight (start/end document CFIs + spine index) → the range
/// CFI foliate produces: `epubcfi(/6/<spine>!<parent>,<start>,<end>)`.
pub fn highlight_cfi(spine_index: i64, start: &str, end: &str) -> Option<String> {
    let (a, b) = (doc_steps(start)?, doc_steps(end)?);
    let mut i = 0;
    while i + 1 < a.len() && i + 1 < b.len() && a[i] == b[i] {
        i += 1;
    }
    Some(format!(
        "epubcfi(/6/{}!{},{},{})",
        (spine_index + 1) * 2,
        a[..i].concat(),
        a[i..].concat(),
        b[i..].concat()
    ))
}

/// Calibre last-read / bookmark position `epubcfi(/N/2/4/…)` →
/// `epubcfi(/6/N!/4/…)`.
pub fn map_position_cfi(cfi: &str) -> Option<String> {
    let inner = cfi.trim().strip_prefix("epubcfi(")?.strip_suffix(')')?;
    if inner.contains('!') {
        return Some(cfi.trim().to_string()); // already a package CFI
    }
    let s = cfi_steps(inner);
    if s.len() < 3 {
        return None;
    }
    Some(format!("epubcfi(/6{}!{})", s[0], s[2..].concat()))
}

fn iso_or(ts: Option<&str>, fallback: Option<f64>) -> i64 {
    ts.and_then(calibre_ts_ms)
        .or_else(|| fallback.map(|s| (s * 1000.0) as i64))
        .unwrap_or(0)
}

/// Formats whose Calibre positions are CFIs into the book file itself (the
/// viewer renders EPUBs with their own spine), so they map to the reader.
fn cfi_format(fmt: &str) -> bool {
    matches!(fmt, "EPUB" | "KEPUB")
}

/// One Calibre `annotations` row → our shape. `Ok(None)` = deliberately
/// ignored (removed annotations); `Err(reason)` = cannot be imported (an
/// `E:CODE` reason).
///
/// Positions are only trusted for EPUB/KEPUB. For every other format the
/// Calibre viewer shows a copy it converted itself (PDF via pdftohtml,
/// MOBI/AZW3/FB2/… through its conversion pipeline), so `spine_index` and
/// the CFIs point into that copy, not into the file foliate or pdf.js
/// opens: spine items, element structure and page numbers all differ. Such
/// highlights (and EPUB ones whose CFI cannot be read) are imported as
/// *unlocated* notes, like Kobo highlights that could not be located:
/// `cfi = ""`, id `calibre-<uuid>`, no `extra.index` (so the reader never
/// tries to draw them), the text, note, colour and chapter label kept.
/// Bookmarks and last-read positions carry nothing but a position, so an
/// unmappable one is skipped and reported.
pub fn map_annotation(
    fmt: &str,
    typ: &str,
    d: &Value,
    ts: Option<f64>,
) -> std::result::Result<Option<MappedAnn>, String> {
    if d.get("removed").and_then(Value::as_bool) == Some(true) {
        return Ok(None);
    }
    let located_fmt = cfi_format(fmt);
    let created = iso_or(d.get("timestamp").and_then(Value::as_str), ts);
    let chapter = d
        .get("toc_family_titles")
        .and_then(Value::as_array)
        .and_then(|a| a.last())
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    match typ {
        "highlight" => {
            let si = d.get("spine_index").and_then(Value::as_i64);
            let (s, e) = (
                d.get("start_cfi").and_then(Value::as_str).unwrap_or(""),
                d.get("end_cfi").and_then(Value::as_str).unwrap_or(""),
            );
            let which = d
                .pointer("/style/which")
                .and_then(Value::as_str)
                .unwrap_or("yellow");
            let color = match which {
                "yellow" | "green" | "blue" | "red" | "purple" | "pink" | "orange" => which,
                _ => "yellow",
            };
            let text = d
                .get("highlighted_text")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            let note = d
                .get("notes")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            let uuid = d.get("uuid").and_then(Value::as_str).filter(|u| !u.is_empty());
            let located = if located_fmt { si.filter(|&i| i >= 0).and_then(|i| Some((i, highlight_cfi(i, s, e)?))) } else { None };
            if let Some((si, cfi)) = located {
                let mut extra = json!({ "index": si, "source": "calibre" });
                if let Some(u) = uuid {
                    extra["calibre_uuid"] = json!(u);
                }
                return Ok(Some(MappedAnn {
                    id: cfi.clone(),
                    kind: "hl".into(),
                    data: json!({ "id": cfi, "kind": "hl", "cfi": cfi, "color": color, "text": text, "note": note, "chapter": chapter,
                                  "pos": si as f64 * 1e8, "fraction": null, "extra": extra, "created": created, "updated": created }),
                }));
            }
            // unlocated: keep what the user wrote, without a position
            if text.trim().is_empty() && note.trim().is_empty() {
                return Err(format!("E:CAL_HL_EMPTY|{}", json!({ "fmt": fmt })));
            }
            let id = match uuid {
                Some(u) => format!("calibre-{u}"),
                None => format!("calibre-{}", fsx::hex(&sha2_short(&format!("{fmt}\n{s}\n{e}\n{text}\n{note}")))),
            };
            let mut extra = json!({ "source": "calibre", "format": fmt });
            if let Some(u) = uuid {
                extra["calibre_uuid"] = json!(u);
            }
            // order only (Calibre's spine of its own copy follows the reading order); never a location
            let pos = si.filter(|&i| i >= 0).map_or(0.0, |i| i as f64 * 1e8);
            Ok(Some(MappedAnn {
                id: id.clone(),
                kind: "hl".into(),
                data: json!({ "id": id, "kind": "hl", "cfi": "", "color": color, "text": text, "note": note, "chapter": chapter,
                              "pos": pos, "fraction": null, "extra": extra, "created": created, "updated": created }),
            }))
        }
        "bookmark" => {
            if !located_fmt {
                return Err(format!("E:CAL_BOOKMARK_UNMAPPED|{}", json!({ "fmt": fmt })));
            }
            let pos = d.get("pos").and_then(Value::as_str).unwrap_or("");
            if d.get("pos_type")
                .and_then(Value::as_str)
                .is_some_and(|t| t != "epubcfi")
            {
                return Err("E:CAL_BOOKMARK_UNREADABLE".into());
            }
            let cfi = map_position_cfi(pos).ok_or("E:CAL_BOOKMARK_UNREADABLE")?;
            let title = d
                .get("title")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            let id = format!("calibre-bm-{}", fsx::hex(&sha2_short(&cfi)));
            Ok(Some(MappedAnn {
                id: id.clone(),
                kind: "bookmark".into(),
                data: json!({ "id": id, "kind": "bookmark", "cfi": cfi, "color": null, "text": "", "note": title, "chapter": if chapter.is_empty() { title } else { chapter },
                              "pos": 0.0, "fraction": null, "extra": { "source": "calibre" }, "created": created, "updated": created }),
            }))
        }
        other => Err(format!("E:CAL_ANN_TYPE|{}", json!({ "type": other }))),
    }
}

fn sha2_short(s: &str) -> Vec<u8> {
    use sha2::Digest;
    sha2::Sha256::digest(s.as_bytes())[..8].to_vec()
}

/// A mapped Calibre annotation waiting to be merged into the app's userdata.
#[derive(Clone, Debug, Serialize)]
pub struct PendingAnn {
    pub book_id: i64,
    pub ann_id: String,
    pub book_uuid: String,
    pub title: String,
    pub authors: String,
    /// 'hl' | 'bookmark' (data = userdata `Ann`) or 'progress' (data = {cfi, fraction, epoch})
    pub kind: String,
    pub data: Value,
}

// ------------------------------------------------------------------ plan / preview

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct DeletedBook {
    pub book_id: i64,
    pub calibre_uuid: String,
    pub title: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ColumnReport {
    pub label: String,
    pub name: String,
    pub datatype: String,
    /// target `custom_field.key`, when migrated
    pub field: Option<String>,
    pub status: String,
    pub reason: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ShelfReport {
    pub name: String,
    pub kind: String,
    pub query: String,
    /// 'created' | 'updated' | 'unchanged'
    pub status: String,
    /// The query in our language (`bs_calibre::calibre_query`).
    #[serde(default)]
    pub converted: String,
    /// "part: E:CQ_…" (reason code) for each dropped or approximated part.
    #[serde(default)]
    pub notes: Vec<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct MigratePreview {
    pub source: PathBuf,
    pub library_uuid: String,
    /// "direct" or "snapshot: <reason>"
    pub access: String,
    pub books: usize,
    pub new: usize,
    pub changed: usize,
    pub unchanged: usize,
    /// changed in Calibre but edited in Bookshelf (or trashed) since: kept as is
    pub conflicts: usize,
    /// new books (counted in `new`) that are already in this library (same
    /// uuid, ISBN, or title + authors): skipped unless imported anyway
    #[serde(default)]
    pub duplicates: usize,
    /// Calibre books that look like the same book as another Calibre book of
    /// this library (same ISBN, or title + authors): all imported, listed only
    #[serde(default)]
    pub self_duplicates: Vec<SelfDupGroup>,
    pub deleted: Vec<DeletedBook>,
    pub formats: usize,
    pub missing_files: usize,
    /// bytes of the files of new/changed books
    pub bytes: u64,
    pub custom_columns: Vec<ColumnReport>,
    pub saved_searches: usize,
    pub virtual_libraries: usize,
    pub annotations: usize,
    pub clone_supported: bool,
    pub free_bytes: Option<u64>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
enum Action {
    New,
    Update,
    Unchanged,
    Conflict,
    /// a new book already in the library (not imported)
    Duplicate,
}

/// Options of a migration plan.
#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize)]
pub struct MigrateOptions {
    /// Import Calibre books that are already in the library (same uuid,
    /// ISBN, or title + authors) instead of skipping them.
    pub import_duplicates: bool,
}

/// The existing book a new Calibre book duplicates.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct DupOf {
    pub book_id: i64,
    pub title: String,
    /// "uuid" | "isbn" | "title_authors"
    pub why: String,
}

/// The live books of the target library, for duplicate detection
/// ([`crate::cleanup::DupIndex`], plus the book uuid).
struct Existing {
    uuids: HashMap<String, i64>,
    inputs: Vec<DupInput>,
}

impl Existing {
    fn load(lib: &Library) -> Result<Self> {
        let inputs = lib.dup_inputs()?;
        let c = lib.conn();
        let uuids = c
            .prepare("SELECT uuid, id FROM book WHERE deleted=0")?
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
            .collect::<rusqlite::Result<_>>()?;
        Ok(Existing { uuids, inputs })
    }

    fn finder(&self) -> impl Fn(&CalBook) -> Option<DupOf> + '_ {
        let ix = DupIndex::new(&self.inputs);
        let titles: HashMap<i64, &str> = self.inputs.iter().map(|d| (d.id, d.title.as_str())).collect();
        move |b: &CalBook| {
            let hit = match self.uuids.get(&b.uuid).filter(|_| !b.uuid.is_empty()) {
                Some(&id) => Some((id, "uuid")),
                None => ix.find(&cal_dup_input(b)),
            };
            hit.map(|(id, why)| DupOf { book_id: id, title: titles.get(&id).unwrap_or(&"").to_string(), why: why.into() })
        }
    }
}

fn cal_dup_input(b: &CalBook) -> DupInput {
    DupInput {
        id: 0,
        title: b.title.clone(),
        authors: b.authors.iter().map(|a| a.0.clone()).collect(),
        isbns: b
            .identifiers
            .iter()
            .filter(|(t, _)| matches!(t.to_lowercase().as_str(), "isbn" | "isbn13" | "isbn10"))
            .map(|(_, v)| v.chars().filter(|c| c.is_ascii_alphanumeric()).collect::<String>().to_uppercase())
            .collect(),
        series: b.series.iter().map(|s| (s.clone(), b.series_index)).collect(),
    }
}

/// One Calibre book of a [`SelfDupGroup`].
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct SelfDupBook {
    pub calibre_id: i64,
    pub title: String,
    pub authors: Vec<String>,
    /// Calibre formats ("EPUB", "PDF", …)
    pub formats: Vec<String>,
}

/// Calibre books of the source library that look like the same book
/// ([`DupIndex::groups`]: same ISBN, or the same title key with matching
/// authors). Not merged and not skipped (separate editions are often kept on
/// purpose): every one is imported, the group is only reported.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct SelfDupGroup {
    pub books: Vec<SelfDupBook>,
    /// "isbn" | "title_authors"
    pub why: Vec<String>,
}

/// Probable duplicates within the Calibre library itself (hash grouping, linear).
pub fn self_duplicates(books: &[CalBook]) -> Vec<SelfDupGroup> {
    let inputs: Vec<DupInput> = books.iter().enumerate().map(|(i, b)| DupInput { id: i as i64, ..cal_dup_input(b) }).collect();
    DupIndex::new(&inputs)
        .groups()
        .into_iter()
        .map(|g| SelfDupGroup {
            books: g
                .ids
                .iter()
                .map(|&i| {
                    let b = &books[i as usize];
                    SelfDupBook { calibre_id: b.id, title: b.title.clone(), authors: b.authors.iter().map(|a| a.0.clone()).collect(), formats: b.formats.iter().map(|f| f.0.clone()).collect() }
                })
                .collect(),
            why: g.why.iter().map(|w| w.to_string()).collect(),
        })
        .collect()
}

#[derive(Debug, Serialize, Deserialize)]
struct ItemPayload {
    cid: i64,
    key: String,
    title: String,
    lm: String,
    action: Action,
    book_id: Option<i64>,
}

#[derive(Debug, Serialize, Deserialize)]
struct JobPayload {
    source: PathBuf,
    data_dir: PathBuf,
    library_uuid: String,
    access: String,
    started_at: i64,
    deleted: Vec<DeletedBook>,
    columns: Vec<ColumnReport>,
    /// Calibre column id → custom_field id
    fields: BTreeMap<i64, i64>,
    shelves: Vec<ShelfReport>,
    /// probable duplicates within the Calibre library, found when planning
    #[serde(default)]
    self_dups: Vec<SelfDupGroup>,
}

struct Known {
    book_id: i64,
    lm: String,
    deleted: bool,
    edited_after: bool,
}

fn known_books(c: &Connection, lib_uuid: &str) -> Result<HashMap<String, Known>> {
    let mut s = c.prepare(
        "SELECT cs.calibre_uuid, cs.book_id, cs.last_modified, b.deleted, b.modified_at > cs.migrated_at, b.title
         FROM calibre_source cs JOIN book b ON b.id=cs.book_id WHERE cs.library_uuid=?",
    )?;
    let v = s
        .query_map([lib_uuid], |r| {
            Ok((
                r.get::<_, String>(0)?,
                Known {
                    book_id: r.get(1)?,
                    lm: r.get(2)?,
                    deleted: r.get::<_, i64>(3)? != 0,
                    edited_after: r.get(4)?,
                },
            ))
        })?
        .collect::<rusqlite::Result<HashMap<_, _>>>()?;
    Ok(v)
}

fn classify(b: &CalBook, known: &HashMap<String, Known>) -> (Action, Option<i64>) {
    match known.get(&b.key()) {
        None => (Action::New, None),
        Some(k) if k.lm == b.last_modified => (Action::Unchanged, Some(k.book_id)),
        Some(k) if k.deleted || k.edited_after => (Action::Conflict, Some(k.book_id)),
        Some(k) => (Action::Update, Some(k.book_id)),
    }
}

fn deleted_books(c: &Connection, lib_uuid: &str, src: &Source) -> Result<Vec<DeletedBook>> {
    let present: HashSet<String> = src.books.iter().map(|b| b.key()).collect();
    let mut s = c.prepare("SELECT cs.book_id, cs.calibre_uuid, b.title FROM calibre_source cs JOIN book b ON b.id=cs.book_id WHERE cs.library_uuid=? ORDER BY cs.book_id")?;
    let v: Vec<DeletedBook> = s
        .query_map([lib_uuid], |r| {
            Ok(DeletedBook {
                book_id: r.get(0)?,
                calibre_uuid: r.get(1)?,
                title: r.get(2)?,
            })
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?
        .into_iter()
        .filter(|d| !present.contains(&d.calibre_uuid))
        .collect();
    Ok(v)
}

fn access_str(a: &bs_calibre::attach::Access) -> String {
    match a {
        bs_calibre::attach::Access::Direct => "direct".into(),
        bs_calibre::attach::Access::Snapshot { reason } => format!("snapshot: {reason}"),
    }
}

/// Refuse nesting: the target must not live inside the source or vice versa.
fn check_paths(src: &Path, target: &Path) -> Result<()> {
    let s = src
        .canonicalize()
        .with_context(|| format!("{}", src.display()))?;
    let t = target
        .canonicalize()
        .with_context(|| format!("{}", target.display()))?;
    if t.starts_with(&s) {
        bail!("the Bookshelf library must not be inside the Calibre library");
    }
    if s.starts_with(&t) {
        bail!("the Calibre library must not be inside the Bookshelf library");
    }
    anyhow::ensure!(
        s.join("metadata.db").is_file(),
        "{} is not a Calibre library (no metadata.db)",
        s.display()
    );
    Ok(())
}

// ------------------------------------------------------------------ report

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct FieldCoverage {
    /// (book, field) pairs where source or target has a value
    pub checked: usize,
    pub matched: usize,
    /// books whose source has a value for this field
    pub in_source: usize,
    /// books whose migrated copy has a value for this field
    pub in_target: usize,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Mismatch {
    pub calibre_id: i64,
    pub title: String,
    pub field: String,
    pub source: String,
    pub target: String,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Coverage {
    pub books_in_source: usize,
    pub books_migrated: usize,
    pub checked: usize,
    pub matched: usize,
    /// matched / checked × 100 (100 when nothing to check)
    pub percent: f64,
    pub fields: BTreeMap<String, FieldCoverage>,
    pub mismatches: Vec<Mismatch>,
    pub mismatch_count: usize,
    /// source formats whose file is missing on disk (cannot be migrated)
    pub missing_source_files: usize,
    /// source books not checked: skipped as already in the library
    #[serde(default)]
    pub duplicates_skipped: usize,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Skip {
    pub what: String,
    pub reason: String,
}

/// A Calibre book not migrated because the library already has it.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct DupSkip {
    pub calibre_id: i64,
    pub title: String,
    /// the existing Bookshelf book
    pub book_id: i64,
    pub book_title: String,
    /// "uuid" | "isbn" | "title_authors"
    pub why: String,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct AnnCounts {
    pub highlights: usize,
    pub bookmarks: usize,
    pub positions: usize,
    pub skipped: usize,
    /// waiting to be merged into the app's reading data
    pub pending: usize,
    /// highlights + bookmarks imported (`located + unlocated`)
    #[serde(default)]
    pub imported: usize,
    /// … with a position the reader can jump to
    #[serde(default)]
    pub located: usize,
    /// … without one (highlights from PDF/AZW3/MOBI/…: shown in Notes and exports only)
    #[serde(default)]
    pub unlocated: usize,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct MigrateReport {
    pub job_id: i64,
    pub state: String,
    pub source: PathBuf,
    pub target: PathBuf,
    pub library_uuid: String,
    pub access: String,
    pub started_at: i64,
    pub finished_at: i64,
    pub books_in_source: usize,
    pub new: usize,
    pub updated: usize,
    pub unchanged: usize,
    pub conflicts: usize,
    pub failed: usize,
    pub deleted_in_source: Vec<DeletedBook>,
    /// all books of this Calibre library now in the Bookshelf library
    pub migrated_total: usize,
    pub files: usize,
    pub bytes: u64,
    pub covers: usize,
    pub custom_columns: Vec<ColumnReport>,
    pub shelves: Vec<ShelfReport>,
    pub annotations: AnnCounts,
    pub coverage: Coverage,
    pub skipped: Vec<Skip>,
    /// new books skipped because they are already in the library
    #[serde(default)]
    pub duplicates: Vec<DupSkip>,
    /// Calibre books that look like the same book as another one of the
    /// same Calibre library (all imported; for the user to review)
    #[serde(default)]
    pub self_duplicates: Vec<SelfDupGroup>,
    pub warnings: Vec<String>,
}

impl MigrateReport {
    /// Human-readable summary in English (saved in .bookshelf/reports, printed by the CLI); the app renders
    /// the same content in the UI language from the report itself (MigratePanel.jsx `fullReport`).
    pub fn summary(&self) -> String {
        use std::fmt::Write as _;
        let mut s = String::new();
        let _ = writeln!(s, "Calibre → Bookshelf migration report");
        let _ = writeln!(s, "Source: {} ({})", self.source.display(), self.access);
        let _ = writeln!(s, "Target: {}", self.target.display());
        let _ = writeln!(s, "State: {}", self.state);
        let _ = writeln!(
            s,
            "Books: {} in source; {} new, {} updated, {} unchanged, {} conflicts not overwritten, {} failed; {} deleted in Calibre (kept)",
            self.books_in_source,
            self.new,
            self.updated,
            self.unchanged,
            self.conflicts,
            self.failed,
            self.deleted_in_source.len()
        );
        let _ = writeln!(
            s,
            "Files: {}, {:.1} MB; covers {}",
            self.files,
            self.bytes as f64 / 1e6,
            self.covers
        );
        let c = &self.coverage;
        let _ = writeln!(
            s,
            "Field coverage: {:.2}% ({}/{} match, {} books migrated)",
            c.percent, c.matched, c.checked, c.books_migrated
        );
        for (f, v) in &c.fields {
            let pct = if v.checked == 0 {
                100.0
            } else {
                v.matched as f64 * 100.0 / v.checked as f64
            };
            let _ = writeln!(
                s,
                "  {f:<24} source {:>6}  target {:>6}  match {:>6}/{:<6} {pct:6.2}%",
                v.in_source, v.in_target, v.matched, v.checked
            );
        }
        if c.missing_source_files > 0 {
            let _ = writeln!(s, "Files missing in source: {}", c.missing_source_files);
        }
        let migrated = self
            .custom_columns
            .iter()
            .filter(|x| x.status == "migrated")
            .count();
        let _ = writeln!(
            s,
            "Custom columns: {migrated}/{} migrated",
            self.custom_columns.len()
        );
        for col in self
            .custom_columns
            .iter()
            .filter(|x| x.status != "migrated")
        {
            let _ = writeln!(
                s,
                "  skipped #{} ({}, {}): {}",
                col.label,
                col.name,
                col.datatype,
                col.reason.as_deref().unwrap_or("")
            );
        }
        let _ = writeln!(
            s,
            "Smart shelves: {} (saved searches / virtual libraries)",
            self.shelves.len()
        );
        let a = &self.annotations;
        let _ = writeln!(
            s,
            "Reading data: {} highlights, {} bookmarks, {} positions, {} unmappable",
            a.highlights, a.bookmarks, a.positions, a.skipped
        );
        let _ = writeln!(
            s,
            "  annotations imported: {} ({} located, {} without a position: shown in Notes, no jump target)",
            a.imported, a.located, a.unlocated
        );
        if !self.duplicates.is_empty() {
            let _ = writeln!(
                s,
                "Already in the library, not imported ({}):",
                self.duplicates.len()
            );
            for d in self.duplicates.iter().take(50) {
                let _ = writeln!(
                    s,
                    "  #{} {} = book {} {} (same {})",
                    d.calibre_id,
                    d.title,
                    d.book_id,
                    d.book_title,
                    d.why.replace('_', " + ")
                );
            }
        }
        let _ = writeln!(
            s,
            "Probable duplicates within the Calibre library: {} groups, {} books (all imported)",
            self.self_duplicates.len(),
            self.self_duplicates.iter().map(|g| g.books.len()).sum::<usize>()
        );
        for g in self.self_duplicates.iter().take(50) {
            let books: Vec<String> = g.books.iter().map(|b| format!("#{} {} [{}]", b.calibre_id, b.title, b.formats.join(", "))).collect();
            let _ = writeln!(s, "  same {}: {}", g.why.iter().map(|w| w.replace('_', " + ")).collect::<Vec<_>>().join(" / "), books.join("; "));
        }
        if !self.skipped.is_empty() {
            let _ = writeln!(s, "Skipped items ({}):", self.skipped.len());
            for k in self.skipped.iter().take(50) {
                let _ = writeln!(s, "  {}: {}", k.what, k.reason);
            }
        }
        if !self.warnings.is_empty() {
            let _ = writeln!(s, "Warnings ({}):", self.warnings.len());
            for w in self.warnings.iter().take(50) {
                let _ = writeln!(s, "  {w}");
            }
        }
        if !c.mismatches.is_empty() {
            let _ = writeln!(s, "Mismatch samples ({} in total):", c.mismatch_count);
            for m in c.mismatches.iter().take(20) {
                let _ = writeln!(
                    s,
                    "  #{} {}: {} source={} target={}",
                    m.calibre_id, m.title, m.field, m.source, m.target
                );
            }
        }
        s
    }
}

#[derive(Debug, Serialize, Deserialize, Default)]
struct ItemResult {
    action: Option<Action>,
    #[serde(default)]
    warnings: Vec<String>,
    #[serde(default)]
    files: usize,
    #[serde(default)]
    bytes: u64,
}

// ------------------------------------------------------------------ write helpers

fn set_authors_full(
    tx: &Transaction,
    id: i64,
    authors: &[(String, String, String)],
    device: &str,
    now: i64,
) -> Result<()> {
    tx.execute(
        "DELETE FROM book_author WHERE book_id=? AND role='aut'",
        [id],
    )?;
    let mut seen: HashSet<String> = HashSet::new();
    for (name, sort, link) in authors {
        let name = name.trim();
        if name.is_empty() || !seen.insert(name.to_string()) {
            continue;
        }
        let sort = if sort.trim().is_empty() {
            bs_calibre::folder::author_sort(name)
        } else {
            sort.clone()
        };
        let link = Some(link.as_str()).filter(|l| !l.trim().is_empty());
        let aid: Option<i64> = tx
            .query_row("SELECT id FROM author WHERE name=?", [name], |r| r.get(0))
            .optional()?;
        let aid = match aid {
            Some(a) => {
                tx.execute(
                    "UPDATE author SET sort_name=?2, link=COALESCE(?3, link), updated_at=?4 WHERE id=?1 AND (sort_name<>?2 OR (?3 IS NOT NULL AND link IS NOT ?3))",
                    params![a, sort, link, now],
                )?;
                a
            }
            None => {
                tx.execute(
                    "INSERT INTO author(uuid, name, sort_name, link, updated_at, origin_device) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                    params![crate::new_uuid(), name, sort, link, now, device],
                )?;
                tx.last_insert_rowid()
            }
        };
        let pos = seen.len() as i64 - 1;
        tx.execute("INSERT OR IGNORE INTO book_author(book_id, author_id, role, position) VALUES (?1, ?2, 'aut', ?3)", params![id, aid, pos])?;
    }
    Ok(())
}

fn set_custom(tx: &Transaction, id: i64, b: &CalBook, fields: &BTreeMap<i64, i64>) -> Result<()> {
    for fid in fields.values() {
        tx.execute(
            "DELETE FROM custom_value WHERE book_id=? AND field_id=?",
            params![id, fid],
        )?;
    }
    let mut ins = tx.prepare_cached("INSERT OR REPLACE INTO custom_value(book_id, field_id, position, value_text, value_int, value_real) VALUES (?1, ?2, ?3, ?4, ?5, ?6)")?;
    for (cid, vals) in &b.custom {
        let Some(fid) = fields.get(cid) else { continue };
        for (i, v) in vals.iter().enumerate() {
            ins.execute(params![id, fid, i as i64, v.text, v.int, v.real])?;
        }
    }
    Ok(())
}

fn set_anns(tx: &Transaction, id: i64, b: &CalBook) -> Result<()> {
    let mut ins = tx.prepare_cached(
        "INSERT INTO calibre_annotation(book_id, ann_id, kind, data, imported_at) VALUES (?1, ?2, ?3, ?4, NULL)
         ON CONFLICT(book_id, ann_id) DO UPDATE SET kind=excluded.kind, data=excluded.data, imported_at=NULL WHERE data<>excluded.data",
    )?;
    for a in &b.anns {
        ins.execute(params![id, a.id, a.kind, a.data.to_string()])?;
    }
    Ok(())
}

/// Book columns + every link table from the Calibre record.
fn write_meta(
    tx: &Transaction,
    id: i64,
    b: &CalBook,
    fields: &BTreeMap<i64, i64>,
    device: &str,
    now: i64,
) -> Result<()> {
    let added = b
        .timestamp
        .as_deref()
        .and_then(calibre_ts_ms)
        .unwrap_or(now);
    let modified = calibre_ts_ms(&b.last_modified).unwrap_or(now);
    tx.execute(
        "UPDATE book SET title=?2, title_sort=?3, author_sort=?4, description=?5, publisher=?6, pubdate=?7, rating=?8,
                         added_at=?9, modified_at=?10, updated_at=?11 WHERE id=?1",
        params![id, b.title, b.sort, b.author_sort, b.comments, b.publisher, norm_pubdate(b.pubdate.as_deref()), b.rating, added, modified, now],
    )?;
    set_authors_full(tx, id, &b.authors, device, now)?;
    let series: Vec<(String, f64)> = b
        .series
        .iter()
        .map(|s| (s.clone(), b.series_index))
        .collect();
    crate::edit::set_series(tx, id, &series, device, now)?;
    crate::edit::set_tags(tx, id, &b.tags, device, now)?;
    crate::edit::set_languages(tx, id, &b.languages)?;
    crate::edit::set_identifiers(tx, id, &b.identifiers)?;
    set_custom(tx, id, b, fields)?;
    set_anns(tx, id, b)?;
    Ok(())
}

fn upsert_source(tx: &Transaction, id: i64, lib_uuid: &str, b: &CalBook, now: i64) -> Result<()> {
    tx.execute(
        "INSERT INTO calibre_source(book_id, library_uuid, calibre_id, calibre_uuid, last_modified, migrated_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6)
         ON CONFLICT(book_id) DO UPDATE SET calibre_id=?3, last_modified=?5, migrated_at=?6",
        params![id, lib_uuid, b.id, b.key(), b.last_modified, now],
    )?;
    Ok(())
}

fn book_full_of(b: &CalBook, uuid: &str, short: &str, rel: &str) -> opf::BookFull {
    opf::BookFull {
        uuid: uuid.to_string(),
        short_id: short.to_string(),
        path: rel.to_string(),
        title: b.title.clone(),
        title_sort: b.sort.clone(),
        author_sort: b.author_sort.clone(),
        authors: b
            .authors
            .iter()
            .map(|a| (a.0.clone(), a.1.clone()))
            .collect(),
        series: b
            .series
            .iter()
            .map(|s| (s.clone(), b.series_index))
            .collect(),
        tags: b.tags.clone(),
        languages: b.languages.clone(),
        identifiers: b.identifiers.clone(),
        publisher: b.publisher.clone(),
        pubdate: norm_pubdate(b.pubdate.as_deref()),
        description: b.comments.clone(),
        rating: b.rating,
        added_at: b
            .timestamp
            .as_deref()
            .and_then(calibre_ts_ms)
            .unwrap_or_else(now_ms),
        modified_at: calibre_ts_ms(&b.last_modified).unwrap_or_else(now_ms),
        ..Default::default()
    }
}

/// Next file name in a book dir that is not in `taken` (case-insensitive).
fn free_name(dir: &str, stem: &str, ext: &str, taken: &[String]) -> String {
    let mut n = sanitize::book_file(dir, stem, ext);
    let mut k = 2;
    let bad = |n: &str| {
        taken.iter().any(|x| x.eq_ignore_ascii_case(n))
            || n.eq_ignore_ascii_case("cover.jpg")
            || n.eq_ignore_ascii_case("metadata.opf")
    };
    while bad(&n) {
        n = sanitize::book_file(dir, &format!("{stem} ({k})"), ext);
        k += 1;
    }
    n
}

struct Ctx<'a> {
    job: i64,
    src: &'a Source,
    pay: &'a JobPayload,
}

/// New books per worker that share one durability barrier (import too).
pub(crate) const NEW_BATCH: usize = 16;

/// A new book moved into `books/` (marker still in place), not committed yet.
struct StagedNew {
    uuid: String,
    short: String,
    rel: String,
    target: PathBuf,
    copied: Vec<(String, PathBuf, u64, String, i64)>, // (FORMAT, staged, size, sha, mtime ms)
    fnames: Vec<String>,
    cover: Option<(u32, u32)>,
    warnings: Vec<String>,
}

// ------------------------------------------------------------------ Library API

impl Library {
    fn migrate_data_dir(&self) -> PathBuf {
        self.root().join(META_DIR).join("migrate")
    }

    /// What migrating `src` into this library would do. Never writes to
    /// the library (a snapshot of a WAL-mode `metadata.db` may be made in
    /// `.bookshelf/migrate/`).
    pub fn migrate_preview(&self, src: &Path) -> Result<MigratePreview> {
        check_paths(src, self.root())?;
        let source = read_source(src, &self.migrate_data_dir())?;
        let lib_uuid = source.att.library_uuid.clone();
        let existing = Existing::load(self)?;
        let dup_of = existing.finder();
        let c = self.conn();
        let known = known_books(&c, &lib_uuid)?;
        let deleted = deleted_books(&c, &lib_uuid, &source)?;
        drop(c);
        let (
            mut new,
            mut changed,
            mut unchanged,
            mut conflicts,
            mut formats,
            mut missing,
            mut bytes,
            mut anns,
        ) = (0, 0, 0, 0, 0, 0, 0u64, 0);
        let mut duplicates = 0;
        for b in &source.books {
            let (a, _) = classify(b, &known);
            match a {
                Action::New => new += 1,
                Action::Update => changed += 1,
                Action::Unchanged => unchanged += 1,
                Action::Conflict | Action::Duplicate => conflicts += 1,
            }
            if a == Action::New && dup_of(b).is_some() {
                duplicates += 1;
            }
            formats += b.formats.len();
            anns += b.anns.len();
            if matches!(a, Action::New | Action::Update) {
                for (f, stem) in &b.formats {
                    match std::fs::metadata(b.file_path(src, f, stem)) {
                        Ok(m) => bytes += m.len(),
                        Err(_) => missing += 1,
                    }
                }
            }
        }
        Ok(MigratePreview {
            source: src.to_path_buf(),
            library_uuid: lib_uuid,
            access: access_str(&source.att.access),
            books: source.books.len(),
            new,
            changed,
            unchanged,
            conflicts,
            duplicates,
            self_duplicates: self_duplicates(&source.books),
            deleted,
            formats,
            missing_files: missing,
            bytes,
            custom_columns: source.columns.iter().map(column_plan).collect(),
            saved_searches: source.saved_searches.len(),
            virtual_libraries: source.virtual_libraries.len(),
            annotations: anns,
            clone_supported: fsx::same_volume(src, self.root()),
            free_bytes: fsx::free_space(self.root()),
        })
    }

    /// An unfinished migration job from `src` (to resume instead of re-planning).
    pub fn unfinished_migration(&self, src: &Path) -> Result<Option<i64>> {
        let want = src.canonicalize().unwrap_or_else(|_| src.to_path_buf());
        let c = self.conn();
        let mut s = c.prepare("SELECT id, payload FROM job WHERE kind='migrate' AND state IN ('queued','running') ORDER BY id DESC")?;
        let rows: Vec<(i64, String)> = s
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
            .collect::<rusqlite::Result<_>>()?;
        for (id, p) in rows {
            if serde_json::from_str::<JobPayload>(&p).is_ok_and(|p| p.source == want) {
                return Ok(Some(id));
            }
        }
        Ok(None)
    }

    /// Unfinished migration jobs (any source).
    pub fn resumable_migrations(&self) -> Result<Vec<i64>> {
        let c = self.conn();
        let mut s = c.prepare(
            "SELECT id FROM job WHERE kind='migrate' AND state IN ('queued','running') ORDER BY id",
        )?;
        let v = s
            .query_map([], |r| r.get(0))?
            .collect::<rusqlite::Result<_>>()?;
        Ok(v)
    }

    /// Plan a migration: custom fields and smart shelves are created/updated
    /// right away (cheap, one transaction); every Calibre book becomes a job
    /// item (`pending`, or `skipped` when unchanged / in conflict).
    pub fn create_migrate_job(&self, src: &Path) -> Result<i64> {
        self.create_migrate_job_with(src, MigrateOptions::default())
    }

    /// [`Self::create_migrate_job`] with options. A new Calibre book already
    /// in this library (same uuid, else ISBN, else title + authors) becomes a
    /// `skipped` item with action `duplicate` and the matched book, unless
    /// `opts.import_duplicates`.
    pub fn create_migrate_job_with(&self, src: &Path, opts: MigrateOptions) -> Result<i64> {
        check_paths(src, self.root())?;
        let src = src.canonicalize()?;
        let data_dir = self.migrate_data_dir();
        let source = read_source(&src, &data_dir)?;
        let lib_uuid = source.att.library_uuid.clone();
        let existing = if opts.import_duplicates {
            None
        } else {
            Some(Existing::load(self)?)
        };
        let dup_of = existing.as_ref().map(|e| e.finder());
        let now = now_ms();
        let device = self.device().to_string();
        let mut c = self.conn();
        let tx = c.transaction()?;
        let known = known_books(&tx, &lib_uuid)?;
        let deleted = deleted_books(&tx, &lib_uuid, &source)?;
        // custom columns → fields
        let mut columns = Vec::new();
        let mut fields = BTreeMap::new();
        for col in &source.columns {
            let mut rep = column_plan(col);
            if let Some(ty) = col.field_type() {
                let fid = upsert_field(&tx, col, ty, &lib_uuid, &device, now)?;
                rep.field = Some(tx.query_row(
                    "SELECT key FROM custom_field WHERE id=?",
                    [fid],
                    |r| r.get(0),
                )?);
                fields.insert(col.id, fid);
            }
            columns.push(rep);
        }
        // saved searches / virtual libraries → smart shelves, queries
        // translated to our language (the original stays in calibre_shelf)
        let mut shelves = Vec::new();
        let custom: Vec<(String, String)> = source.columns.iter().zip(&columns).filter_map(|(c, r)| Some((c.label.clone(), r.field.clone()?))).collect();
        let ctx = bs_calibre::calibre_query::ConvertCtx { searches: &source.saved_searches, vls: &source.virtual_libraries, custom: Some(&custom) };
        for (kind, list) in [
            ("saved_search", &source.saved_searches),
            ("virtual_library", &source.virtual_libraries),
        ] {
            for (name, query) in list {
                let conv = bs_calibre::calibre_query::convert(query, ctx);
                let status = upsert_shelf(&tx, &lib_uuid, kind, name, query, &conv.query, &device, now)?;
                shelves.push(ShelfReport {
                    name: name.clone(),
                    kind: kind.into(),
                    query: query.clone(),
                    status,
                    converted: conv.query.clone(),
                    notes: conv.unsupported.iter().chain(&conv.approx).map(|i| format!("{}: {}", i.part, i.reason)).collect(),
                });
            }
        }
        let pay = JobPayload {
            source: src.clone(),
            data_dir,
            library_uuid: lib_uuid,
            access: access_str(&source.att.access),
            started_at: now,
            deleted,
            columns,
            fields,
            shelves,
            self_dups: self_duplicates(&source.books),
        };
        tx.execute(
            "INSERT INTO job(uuid, kind, payload, state, total, created_at, updated_at) VALUES (?1, 'migrate', ?2, 'queued', ?3, ?4, ?4)",
            params![crate::new_uuid(), serde_json::to_string(&pay)?, source.books.len() as i64, now],
        )?;
        let job = tx.last_insert_rowid();
        let mut done = 0;
        {
            let mut ins = tx.prepare("INSERT INTO job_item(job_id, idx, payload, state, book_id, message) VALUES (?1, ?2, ?3, ?4, ?5, ?6)")?;
            for (i, b) in source.books.iter().enumerate() {
                let (mut action, book_id) = classify(b, &known);
                let dup = match (&dup_of, action) {
                    (Some(f), Action::New) => f(b),
                    _ => None,
                };
                if dup.is_some() {
                    action = Action::Duplicate;
                }
                let item = ItemPayload {
                    cid: b.id,
                    key: b.key(),
                    title: b.title.clone(),
                    lm: b.last_modified.clone(),
                    action,
                    book_id,
                };
                let (state, msg) = match action {
                    Action::New | Action::Update => ("pending", None),
                    Action::Unchanged => ("skipped", Some(json!({ "action": "unchanged" }).to_string())),
                    Action::Duplicate => ("skipped", Some(json!({ "action": "duplicate", "duplicate_of": dup }).to_string())),
                    Action::Conflict => (
                        "skipped",
                        Some(json!({ "action": "conflict", "warnings": ["changed in Calibre, but edited or trashed in Bookshelf since the last migration; kept the Bookshelf version"] }).to_string()),
                    ),
                };
                if state == "skipped" {
                    done += 1;
                }
                ins.execute(params![
                    job,
                    i as i64,
                    serde_json::to_string(&item)?,
                    state,
                    book_id,
                    msg
                ])?;
            }
        }
        tx.execute("UPDATE job SET done=? WHERE id=?", params![done, job])?;
        tx.commit()?;
        Ok(job)
    }

    pub(crate) fn run_migrate_inner(
        &self,
        job: i64,
        threads: usize,
        cancel: &AtomicBool,
        progress: &(dyn Fn(&Progress) + Sync),
    ) -> Result<Progress> {
        let (pay, items, counts) = {
            let c = self.conn();
            c.execute(
                "UPDATE job SET state='running', updated_at=? WHERE id=?",
                params![now_ms(), job],
            )?;
            let pay: JobPayload = serde_json::from_str(&c.query_row(
                "SELECT payload FROM job WHERE id=?",
                [job],
                |r| r.get::<_, String>(0),
            )?)?;
            let mut s = c.prepare(
                "SELECT idx, payload FROM job_item WHERE job_id=? AND state='pending' ORDER BY idx",
            )?;
            let items: Vec<(i64, ItemPayload)> = s
                .query_map([job], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?)))?
                .collect::<rusqlite::Result<Vec<_>>>()?
                .into_iter()
                .filter_map(|(i, p)| serde_json::from_str(&p).ok().map(|p| (i, p)))
                .collect();
            let mut counts = [0usize; 4]; // done, skipped, failed, total
            let mut s =
                c.prepare("SELECT state, count(*) FROM job_item WHERE job_id=? GROUP BY state")?;
            for r in s.query_map([job], |r| {
                Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)? as usize))
            })? {
                let (st, n) = r?;
                match st.as_str() {
                    "done" => counts[0] += n,
                    "skipped" | "duplicate" => counts[1] += n,
                    "failed" => counts[2] += n,
                    _ => {}
                }
                counts[3] += n;
            }
            (pay, items, counts)
        };
        let migrated = AtomicUsize::new(counts[0]);
        let skipped = AtomicUsize::new(counts[1]);
        let failed = AtomicUsize::new(counts[2]);
        let done = AtomicUsize::new(counts[0] + counts[1] + counts[2]);
        let total = counts[3];
        let snap = |current: &str, state: &str| Progress {
            job_id: job,
            total,
            done: done.load(Ordering::SeqCst),
            imported: migrated.load(Ordering::SeqCst),
            duplicates: skipped.load(Ordering::SeqCst),
            failed: failed.load(Ordering::SeqCst),
            current: current.to_string(),
            state: state.into(),
        };
        progress(&snap("", "running"));
        if !items.is_empty() {
            let t = prof::start();
            let src = read_source(&pay.source, &pay.data_dir)
                .with_context(|| format!("read Calibre library {}", pay.source.display()))?;
            if let Some(t) = t {
                eprintln!("migrate-profile read_source {:.2}s", t.elapsed().as_secs_f64());
            }
            anyhow::ensure!(
                src.att.library_uuid == pay.library_uuid,
                "{} is a different Calibre library now (uuid {} ≠ {})",
                pay.source.display(),
                src.att.library_uuid,
                pay.library_uuid
            );
            let by_key: HashMap<String, usize> = src
                .books
                .iter()
                .enumerate()
                .map(|(i, b)| (b.key(), i))
                .collect();
            let ctx = Ctx {
                job,
                src: &src,
                pay: &pay,
            };
            let pool = rayon::ThreadPoolBuilder::new()
                .num_threads(threads.max(1))
                .thread_name(|i| format!("bs-migrate-{i}"))
                .build()?;
            let finish = |idx: i64, it: &ItemPayload, r: Result<()>| {
                match r {
                    Ok(()) => migrated.fetch_add(1, Ordering::SeqCst),
                    Err(e) => {
                        let _ = self.finish_item(job, idx, "failed", it.book_id, Some(&json!({ "action": it.action, "error": format!("{e:#}") }).to_string()));
                        failed.fetch_add(1, Ordering::SeqCst)
                    }
                };
                done.fetch_add(1, Ordering::SeqCst);
                progress(&snap(&it.title, "running"));
            };
            pool.install(|| {
                // New books go in batches: each is staged and moved into
                // books/ (with its marker), then one durability barrier
                // covers the batch, then each book gets its own commit. A
                // full flush per book serialised the whole run on APFS.
                items.par_chunks(NEW_BATCH).for_each(|chunk| {
                    let mut staged: Vec<(i64, &ItemPayload, &CalBook, Result<StagedNew>)> = Vec::new();
                    for (idx, it) in chunk {
                        if cancel.load(Ordering::SeqCst) {
                            break;
                        }
                        let Some(&i) = by_key.get(&it.key) else {
                            let _ = self.finish_item(job, *idx, "skipped", it.book_id, Some(&json!({ "action": "gone", "warnings": ["deleted from Calibre before it was migrated"] }).to_string()));
                            skipped.fetch_add(1, Ordering::SeqCst);
                            done.fetch_add(1, Ordering::SeqCst);
                            continue;
                        };
                        let b = &src.books[i];
                        let update = match (it.action, it.book_id) {
                            (Action::Update, Some(id)) => self.book_exists(id).map(|e| e.then_some(id)),
                            _ => Ok(None),
                        };
                        match update {
                            Ok(Some(id)) => finish(*idx, it, self.update_book_from(&ctx, *idx, id, b)),
                            Err(e) => finish(*idx, it, Err(e)),
                            Ok(None) => staged.push((*idx, it, b, self.stage_new(&ctx, b))),
                        }
                    }
                    if staged.iter().any(|s| s.3.is_ok()) {
                        // files, covers, OPFs, markers and renames of the
                        // whole batch durable before any of its commits
                        if let Err(e) = fsx::barrier(&self.root().join(BOOKS)) {
                            for s in staged.iter_mut() {
                                if let Ok(n) = &s.3 {
                                    let _ = std::fs::remove_dir_all(&n.target);
                                    s.3 = Err(anyhow::anyhow!("{e:#}"));
                                }
                            }
                        }
                    }
                    for (idx, it, b, st) in staged {
                        let r = st.and_then(|n| self.commit_new(&ctx, idx, b, n));
                        finish(idx, it, r);
                    }
                })
            });
        }
        let state = if cancel.load(Ordering::SeqCst) {
            "cancelled"
        } else {
            "done"
        };
        {
            let c = self.conn();
            if state == "cancelled" {
                // cancelled migration items stay pending: a re-run resumes them
                c.execute(
                    "UPDATE job SET state='cancelled', updated_at=? WHERE id=?",
                    params![now_ms(), job],
                )?;
            } else {
                c.execute(
                    "UPDATE job SET state='done', updated_at=? WHERE id=?",
                    params![now_ms(), job],
                )?;
            }
        }
        let p = snap("", state);
        if prof::on() {
            eprintln!("migrate-profile {}", prof::take());
        }
        progress(&p);
        Ok(p)
    }

    /// A new book up to its rename into `books/` (still carrying its
    /// `.import` marker, so recovery drops it if the commit never happens).
    /// Its syncs are plain fsyncs: the caller runs [`fsx::barrier`] before
    /// [`Self::commit_new`].
    fn stage_new(&self, ctx: &Ctx, b: &CalBook) -> Result<StagedNew> {
        let stage = self.staging().join(crate::new_uuid());
        let r = fsx::deferred(|| self.stage_new_in(ctx, b, &stage));
        let _ = std::fs::remove_dir_all(&stage);
        r
    }

    fn book_exists(&self, id: i64) -> Result<bool> {
        Ok(self
            .conn()
            .query_row("SELECT 1 FROM book WHERE id=?", [id], |_| Ok(true))
            .optional()?
            .unwrap_or(false))
    }

    /// Keep the Calibre uuid as the book uuid when it is free (reading data
    /// keyed by it carries over); otherwise a fresh UUIDv7.
    fn identity_for(&self, b: &CalBook) -> Result<(String, String)> {
        if uuid::Uuid::parse_str(&b.uuid).is_ok() {
            let s = short_id(&b.uuid);
            let c = self.conn();
            let used: bool = c
                .query_row(
                    "SELECT 1 FROM book WHERE uuid=?1 OR short_id=?2",
                    params![b.uuid, s],
                    |_| Ok(true),
                )
                .optional()?
                .unwrap_or(false);
            drop(c);
            // (no scan of books/ here: O(n) per book. A stray dir with the
            // same short id is caught by the exact-path check in migrate_new.)
            if !used {
                return Ok((b.uuid.clone(), s));
            }
        }
        self.fresh_id()
    }

    fn stage_new_in(&self, ctx: &Ctx, b: &CalBook, stage: &Path) -> Result<StagedNew> {
        let src_root = &ctx.src.root;
        std::fs::create_dir_all(stage)?;
        let mut warnings = Vec::new();
        // 1) files: clone/copy into staging (.part → fsync → rename)
        let mut copied: Vec<(String, PathBuf, u64, String, i64)> = Vec::new(); // (FORMAT, staged, size, sha, mtime ms)
        for (i, (fmt, stem)) in b.formats.iter().enumerate() {
            let p = b.file_path(src_root, fmt, stem);
            let m = match std::fs::metadata(&p) {
                Ok(m) if m.is_file() => m,
                _ => {
                    warnings.push(format!("{fmt} file missing in Calibre: {}", p.display()));
                    continue;
                }
            };
            let ext = fmt.to_lowercase();
            let part = stage.join(format!("src-{i}.{ext}.part"));
            let t = prof::start();
            let (size, sha, _) =
                fsx::copy_into(&p, &part, None).with_context(|| format!("copy {}", p.display()))?;
            prof::end(prof::COPY, t);
            let fin = stage.join(format!("src-{i}.{ext}"));
            std::fs::rename(&part, &fin)?;
            let mtime = m
                .modified()
                .ok()
                .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                .map(|d| d.as_millis() as i64);
            copied.push((fmt.clone(), fin, size, sha, mtime.unwrap_or(0)));
        }
        // 2) cover
        let t = prof::start();
        let cover = if b.has_cover {
            self.read_cover(src_root, b, &mut warnings)
        } else {
            None
        };
        prof::end(prof::COVER_READ, t);
        if let Some((jpg, _, _)) = &cover {
            let t = prof::start();
            fsx::write_atomic(&stage.join("cover.jpg"), jpg)?;
            prof::end(prof::COVER_WRITE, t);
        }
        // 3) identity + names
        let t = prof::start();
        let (mut uuid, mut short) = self.identity_for(b)?;
        prof::end(prof::IDENTITY, t);
        let mut dir = sanitize::book_dir(&short, &b.title);
        if self.root().join(BOOKS).join(&dir).exists() {
            (uuid, short) = self.fresh_id()?;
            dir = sanitize::book_dir(&short, &b.title);
        }
        let names: Vec<String> = b.authors.iter().map(|a| a.0.clone()).collect();
        let stem = sanitize::book_file_stem(&b.title, &names);
        let mut fnames: Vec<String> = Vec::new();
        for (fmt, staged, ..) in &copied {
            let n = free_name(&dir, &stem, &fmt.to_lowercase(), &fnames);
            std::fs::rename(staged, stage.join(&n))?;
            fnames.push(n);
        }
        let rel = format!("{BOOKS}/{dir}");
        let mut full = book_full_of(b, &uuid, &short, &rel);
        full.has_cover = cover.is_some();
        full.files = copied
            .iter()
            .zip(&fnames)
            .map(|((fmt, _, size, sha, _), n)| opf::FileRec {
                format: fmt.clone(),
                name: n.clone(),
                size: *size as i64,
                sha256: sha.clone(),
                role: "original".into(),
            })
            .collect();
        let t = prof::start();
        opf::write(stage, &full)?;
        prof::end(prof::OPF_WRITE, t);
        let t = prof::start();
        fsx::write_atomic(&stage.join(IMPORT_MARKER), uuid.as_bytes())?;
        prof::end(prof::MARKER, t);
        let t = prof::start();
        fsx::fsync_dir(stage);
        prof::end(prof::FSYNC_STAGE, t);
        // 4) into books/; after the barrier the DB commit makes it real
        let t = prof::start();
        let target = self.root().join(&rel);
        anyhow::ensure!(!target.exists(), "{} exists", target.display());
        std::fs::rename(stage, &target)
            .with_context(|| format!("move into {}", target.display()))?;
        prof::end(prof::RENAME_BOOKS, t);
        Ok(StagedNew {
            uuid,
            short,
            rel,
            target,
            copied,
            fnames,
            cover: cover.map(|(_, w, h)| (w, h)),
            warnings,
        })
    }

    /// Commit one staged new book (its own transaction, with its job_item).
    fn commit_new(&self, ctx: &Ctx, idx: i64, b: &CalBook, n: StagedNew) -> Result<()> {
        let device = self.device().to_string();
        let committed = (|| -> Result<()> {
            let t = prof::start();
            let mut c = self.conn();
            prof::end(prof::DB_WAIT, t);
            let t = prof::start();
            let tx = c.transaction()?;
            self.insert_new(&tx, ctx, idx, b, &n, &device)?;
            tx.commit()?;
            prof::end(prof::DB_TX, t);
            Ok(())
        })();
        match &committed {
            Ok(()) => {
                let _ = std::fs::remove_file(n.target.join(IMPORT_MARKER));
            }
            Err(_) => {
                let _ = std::fs::remove_dir_all(&n.target);
            }
        }
        committed
    }

    fn insert_new(&self, tx: &Transaction, ctx: &Ctx, idx: i64, b: &CalBook, n: &StagedNew, device: &str) -> Result<()> {
        let StagedNew { uuid, short, rel, copied, fnames, cover, warnings, .. } = n;
        let src_root = &ctx.src.root;
        let now = now_ms();
        let res = ItemResult {
            action: Some(Action::New),
            warnings: warnings.clone(),
            files: copied.len(),
            bytes: copied.iter().map(|c| c.2).sum(),
        };
        tx.execute(
            "INSERT INTO book(uuid, short_id, path, title, title_sort, author_sort, added_at, modified_at, updated_at, origin_device)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?7, ?7, ?8)",
            params![uuid, short, rel, b.title, b.sort, b.author_sort, now, device],
        )?;
        let id = tx.last_insert_rowid();
        write_meta(tx, id, b, &ctx.pay.fields, &device, now)?;
        for ((fmt, _, size, sha, mtime), n) in copied.iter().zip(fnames) {
            let srcp = b.file_path(
                src_root,
                fmt,
                &b.formats
                    .iter()
                    .find(|f| &f.0 == fmt)
                    .map(|f| f.1.clone())
                    .unwrap_or_default(),
            );
            tx.execute(
                "INSERT INTO file(uuid, book_id, format, name, size, sha256, mtime, role, source_path, updated_at, origin_device)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, 'original', ?8, ?9, ?10)",
                params![crate::new_uuid(), id, fmt, n, *size as i64, sha, mtime, srcp.to_string_lossy(), now, device],
            )?;
        }
        if let Some((w, h)) = &cover {
            tx.execute("INSERT INTO cover(book_id, name, w, h, source, updated_at) VALUES (?1, 'cover.jpg', ?2, ?3, 'calibre', ?4)", params![id, w, h, now])?;
        }
        upsert_source(tx, id, &ctx.pay.library_uuid, b, now)?;
        tx.execute(
            "UPDATE job_item SET state='done', book_id=?, message=? WHERE job_id=? AND idx=?",
            params![id, serde_json::to_string(&res)?, ctx.job, idx],
        )?;
        tx.execute(
            "UPDATE job SET done=done+1, updated_at=? WHERE id=?",
            params![now_ms(), ctx.job],
        )?;
        Ok(())
    }

    fn read_cover(
        &self,
        src_root: &Path,
        b: &CalBook,
        warnings: &mut Vec<String>,
    ) -> Option<(Vec<u8>, u32, u32)> {
        let p = src_root.join(&b.path).join("cover.jpg");
        match std::fs::read(&p) {
            Ok(bytes) => {
                let c = cover_jpeg(&bytes);
                if c.is_none() {
                    warnings.push(format!("unreadable cover {}", p.display()));
                }
                c
            }
            Err(_) => {
                warnings.push(format!("cover missing in Calibre: {}", p.display()));
                None
            }
        }
    }

    /// Changed in Calibre since the last migration: metadata is replaced;
    /// new or resized formats are copied in under fresh names (the old file
    /// row is retired after the DB switch); the cover is refreshed.
    fn update_book_from(&self, ctx: &Ctx, idx: i64, id: i64, b: &CalBook) -> Result<()> {
        let src_root = &ctx.src.root;
        let dir_rel: String =
            self.conn()
                .query_row("SELECT path FROM book WHERE id=?", [id], |r| r.get(0))?;
        let dir = self.root().join(&dir_rel);
        let dir_name = dir_rel.rsplit('/').next().unwrap_or(&dir_rel).to_string();
        let have: Vec<(i64, String, String, i64)> = {
            let c = self.conn();
            let mut s =
                c.prepare("SELECT id, format, name, size FROM file WHERE book_id=? AND deleted=0")?;
            let v = s
                .query_map([id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))?
                .collect::<rusqlite::Result<_>>()?;
            v
        };
        let mut warnings = Vec::new();
        let names: Vec<String> = b.authors.iter().map(|a| a.0.clone()).collect();
        let stem = sanitize::book_file_stem(&b.title, &names);
        let mut taken: Vec<String> = have.iter().map(|h| h.2.clone()).collect();
        let stage = self.staging().join(crate::new_uuid());
        std::fs::create_dir_all(&stage)?;
        let mut added: Vec<(String, String, u64, String, i64, PathBuf)> = Vec::new(); // fmt, name, size, sha, mtime, src
        let mut retire: Vec<(i64, String)> = Vec::new();
        let r = (|| -> Result<()> {
            for (fmt, fstem) in &b.formats {
                let p = b.file_path(src_root, fmt, fstem);
                let Ok(m) = std::fs::metadata(&p) else {
                    warnings.push(format!("{fmt} file missing in Calibre: {}", p.display()));
                    continue;
                };
                let old = have.iter().find(|h| &h.1 == fmt);
                if old.is_some_and(|h| h.3 as u64 == m.len()) {
                    continue; // same format, same size: unchanged
                }
                let ext = fmt.to_lowercase();
                let part = stage.join(format!("{ext}.part"));
                let (size, sha, _) = fsx::copy_into(&p, &part, None)?;
                let name = free_name(&dir_name, &stem, &ext, &taken);
                taken.push(name.clone());
                // complete file into the book dir under a name the DB does not
                // reference yet: a crash here leaves only an unused file
                std::fs::rename(&part, dir.join(&name))?;
                let mtime = m
                    .modified()
                    .ok()
                    .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                    .map(|d| d.as_millis() as i64)
                    .unwrap_or(0);
                added.push((fmt.clone(), name, size, sha, mtime, p));
                if let Some(h) = old {
                    retire.push((h.0, h.2.clone()));
                }
            }
            for h in &have {
                if !b.formats.iter().any(|f| f.0 == h.1) {
                    warnings.push(format!("{} no longer in Calibre; kept in Bookshelf", h.1));
                }
            }
            fsx::fsync_dir(&dir);
            Ok(())
        })();
        let _ = std::fs::remove_dir_all(&stage);
        r?;
        let cover = if b.has_cover {
            self.read_cover(src_root, b, &mut warnings)
        } else {
            None
        };
        if let Some((jpg, _, _)) = &cover {
            fsx::write_atomic(&dir.join("cover.jpg"), jpg)?;
        }
        let now = now_ms();
        let device = self.device().to_string();
        let res = ItemResult {
            action: Some(Action::Update),
            warnings,
            files: added.len(),
            bytes: added.iter().map(|a| a.2).sum(),
        };
        {
            let mut c = self.conn();
            let tx = c.transaction()?;
            write_meta(&tx, id, b, &ctx.pay.fields, &device, now)?;
            for (fid, _) in &retire {
                tx.execute(
                    "UPDATE file SET deleted=1, updated_at=? WHERE id=?",
                    params![now, fid],
                )?;
            }
            for (fmt, name, size, sha, mtime, p) in &added {
                tx.execute(
                    "INSERT INTO file(uuid, book_id, format, name, size, sha256, mtime, role, source_path, updated_at, origin_device)
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, 'original', ?8, ?9, ?10)",
                    params![crate::new_uuid(), id, fmt, name, *size as i64, sha, mtime, p.to_string_lossy(), now, device],
                )?;
            }
            if let Some((_, w, h)) = &cover {
                tx.execute(
                    "INSERT INTO cover(book_id, name, w, h, source, updated_at) VALUES (?1, 'cover.jpg', ?2, ?3, 'calibre', ?4)
                     ON CONFLICT(book_id) DO UPDATE SET w=?2, h=?3, source='calibre', sha256=NULL, updated_at=?4",
                    params![id, w, h, now],
                )?;
            }
            upsert_source(&tx, id, &ctx.pay.library_uuid, b, now)?;
            tx.execute(
                "UPDATE job_item SET state='done', book_id=?, message=? WHERE job_id=? AND idx=?",
                params![id, serde_json::to_string(&res)?, ctx.job, idx],
            )?;
            tx.execute(
                "UPDATE job SET done=done+1, updated_at=? WHERE id=?",
                params![now_ms(), ctx.job],
            )?;
            tx.commit()?;
        }
        for (_, name) in &retire {
            let _ = std::fs::remove_file(dir.join(name));
        }
        if let Ok(full) = self.book(id) {
            let _ = opf::write(&dir, &full);
        }
        Ok(())
    }

    /// Plan + run + report in one go (CLI, tests). Resumes an unfinished
    /// migration of the same source instead of planning a new one.
    pub fn migrate(
        &self,
        src: &Path,
        threads: usize,
        progress: &(dyn Fn(&Progress) + Sync),
    ) -> Result<MigrateReport> {
        self.migrate_with(src, threads, MigrateOptions::default(), progress)
    }

    /// [`Self::migrate`] with options (used when a new job is planned).
    pub fn migrate_with(
        &self,
        src: &Path,
        threads: usize,
        opts: MigrateOptions,
        progress: &(dyn Fn(&Progress) + Sync),
    ) -> Result<MigrateReport> {
        let job = match self.unfinished_migration(src)? {
            Some(j) => j,
            None => self.create_migrate_job_with(src, opts)?,
        };
        self.run_job(job, threads, progress)?;
        self.migrate_report(job)
    }

    /// Report of a migration job: counts from its items, the field-coverage
    /// verification against the source, skipped items and warnings. Also
    /// written to `.bookshelf/reports/migrate-<job>.{json,txt}`.
    pub fn migrate_report(&self, job: i64) -> Result<MigrateReport> {
        let (pay, state, updated): (JobPayload, String, i64) = {
            let c = self.conn();
            let (p, s, u): (String, String, i64) = c.query_row(
                "SELECT payload, state, updated_at FROM job WHERE id=? AND kind='migrate'",
                [job],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )?;
            (serde_json::from_str(&p)?, s, u)
        };
        let mut rep = MigrateReport {
            job_id: job,
            state,
            source: pay.source.clone(),
            target: self.root().to_path_buf(),
            library_uuid: pay.library_uuid.clone(),
            access: pay.access.clone(),
            started_at: pay.started_at,
            finished_at: updated,
            deleted_in_source: pay.deleted.clone(),
            custom_columns: pay.columns.clone(),
            shelves: pay.shelves.clone(),
            self_duplicates: pay.self_dups.clone(),
            ..Default::default()
        };
        for col in pay.columns.iter().filter(|c| c.status != "migrated") {
            rep.skipped.push(Skip {
                what: format!("custom column #{} ({})", col.label, col.name),
                reason: col.reason.clone().unwrap_or_default(),
            });
        }
        let mut dup_keys = HashSet::new();
        {
            let c = self.conn();
            let mut s = c.prepare(
                "SELECT state, message, payload FROM job_item WHERE job_id=? ORDER BY idx",
            )?;
            let rows: Vec<(String, Option<String>, String)> = s
                .query_map([job], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
                .collect::<rusqlite::Result<_>>()?;
            rep.books_in_source = rows.len();
            for (st, msg, p) in rows {
                let dup = || -> Option<DupSkip> {
                    let it = serde_json::from_str::<ItemPayload>(&p).ok()?;
                    let m: Value = serde_json::from_str(msg.as_deref()?).ok()?;
                    let d: DupOf = serde_json::from_value(m.get("duplicate_of")?.clone()).ok()?;
                    Some(DupSkip { calibre_id: it.cid, title: it.title, book_id: d.book_id, book_title: d.title, why: d.why })
                };
                let item: Option<ItemPayload> = serde_json::from_str(&p).ok();
                let title = item
                    .as_ref()
                    .map(|i| format!("#{} {}", i.cid, i.title))
                    .unwrap_or_default();
                let m: Value = msg
                    .as_deref()
                    .and_then(|m| serde_json::from_str(m).ok())
                    .unwrap_or(Value::Null);
                let action = m.get("action").and_then(Value::as_str).unwrap_or("");
                match (st.as_str(), action) {
                    ("done", "new") => rep.new += 1,
                    ("done", _) => rep.updated += 1,
                    ("skipped", "unchanged") => rep.unchanged += 1,
                    ("skipped", "conflict") => rep.conflicts += 1,
                    ("skipped", "duplicate") => {
                        dup_keys.extend(item.as_ref().map(|i| i.key.clone()));
                        rep.duplicates.extend(dup());
                    }
                    ("failed", _) => {
                        rep.failed += 1;
                        rep.skipped.push(Skip {
                            what: title.clone(),
                            reason: m
                                .get("error")
                                .and_then(Value::as_str)
                                .unwrap_or("failed")
                                .to_string(),
                        });
                    }
                    ("pending", _) => rep.skipped.push(Skip {
                        what: title.clone(),
                        reason: "not migrated yet (job interrupted or cancelled)".into(),
                    }),
                    _ => {}
                }
                for w in m
                    .get("warnings")
                    .and_then(Value::as_array)
                    .into_iter()
                    .flatten()
                    .filter_map(Value::as_str)
                {
                    rep.warnings.push(format!("{title}: {w}"));
                }
            }
            for d in &pay.deleted {
                rep.warnings.push(format!(
                    "deleted in Calibre, kept in Bookshelf: {} (book {})",
                    d.title, d.book_id
                ));
            }
            let (n, files, bytes, covers): (i64, i64, i64, i64) = c.query_row(
                "SELECT count(DISTINCT cs.book_id), count(f.id), COALESCE(sum(f.size),0), (SELECT count(*) FROM cover cv JOIN calibre_source x ON x.book_id=cv.book_id WHERE x.library_uuid=?1)
                 FROM calibre_source cs LEFT JOIN file f ON f.book_id=cs.book_id AND f.deleted=0 WHERE cs.library_uuid=?1",
                [&pay.library_uuid],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
            )?;
            rep.migrated_total = n as usize;
            rep.files = files as usize;
            rep.bytes = bytes as u64;
            rep.covers = covers as usize;
            let mut s = c.prepare(
                "SELECT ca.kind, count(*), sum(ca.imported_at IS NULL), sum(COALESCE(json_extract(ca.data, '$.cfi'), '') <> '')
                 FROM calibre_annotation ca JOIN calibre_source cs ON cs.book_id=ca.book_id
                 WHERE cs.library_uuid=? GROUP BY ca.kind",
            )?;
            for r in s.query_map([&pay.library_uuid], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, i64>(1)? as usize,
                    r.get::<_, i64>(2)? as usize,
                    r.get::<_, i64>(3)? as usize,
                ))
            })? {
                let (k, n, p, located) = r?;
                let a = &mut rep.annotations;
                match k.as_str() {
                    "hl" | "bookmark" => {
                        if k == "hl" {
                            a.highlights = n
                        } else {
                            a.bookmarks = n
                        }
                        a.imported += n;
                        a.located += located;
                        a.unlocated += n - located;
                    }
                    _ => a.positions = n,
                }
                a.pending += p;
            }
        }
        match read_source(&pay.source, &pay.data_dir) {
            Ok(src) => {
                let mut reasons: BTreeMap<String, usize> = BTreeMap::new();
                for b in &src.books {
                    for r in &b.ann_skipped {
                        *reasons.entry(r.clone()).or_default() += 1;
                    }
                }
                rep.annotations.skipped = reasons.values().sum();
                for (r, n) in reasons {
                    rep.skipped.push(Skip {
                        what: format!("{n} annotation(s)"),
                        reason: r,
                    });
                }
                rep.coverage = self.verify_source(&src, &pay.fields, &dup_keys)?;
            }
            Err(e) => rep.warnings.push(format!(
                "coverage not verified: cannot read the Calibre library now: {e:#}"
            )),
        }
        let dir = self.root().join(META_DIR).join("reports");
        if std::fs::create_dir_all(&dir).is_ok() {
            let _ = fsx::write_atomic(
                &dir.join(format!("migrate-{job}.json")),
                serde_json::to_string_pretty(&rep)?.as_bytes(),
            );
            let _ = fsx::write_atomic(
                &dir.join(format!("migrate-{job}.txt")),
                rep.summary().as_bytes(),
            );
        }
        Ok(rep)
    }

    /// The latest migration job, if any.
    pub fn last_migration(&self) -> Result<Option<i64>> {
        Ok(self
            .conn()
            .query_row("SELECT max(id) FROM job WHERE kind='migrate'", [], |r| {
                r.get(0)
            })?)
    }

    /// Field-coverage verification: re-read `src` and compare every book,
    /// field by field, with its migrated copy (the ≥ 99 % criterion).
    pub fn verify_migration(&self, src: &Path) -> Result<Coverage> {
        let source = read_source(src, &self.migrate_data_dir())?;
        let c = self.conn();
        let mut fields = BTreeMap::new();
        for col in &source.columns {
            let key: Option<i64> = c
                .query_row(
                    "SELECT id FROM custom_field WHERE json_extract(config, '$.calibre.library')=?1 AND json_extract(config, '$.calibre.id')=?2 AND deleted=0",
                    params![source.att.library_uuid, col.id],
                    |r| r.get(0),
                )
                .optional()?;
            if let Some(k) = key {
                fields.insert(col.id, k);
            }
        }
        drop(c);
        let dups = self.duplicate_keys(&source.att.library_uuid)?;
        self.verify_source(&source, &fields, &dups)
    }

    /// Keys of the Calibre books the latest migration from `lib_uuid` skipped
    /// as already in the library (not counted as missing by the verification).
    fn duplicate_keys(&self, lib_uuid: &str) -> Result<HashSet<String>> {
        let c = self.conn();
        let jobs: Vec<(i64, String)> = c
            .prepare("SELECT id, payload FROM job WHERE kind='migrate' ORDER BY id DESC")?
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
            .collect::<rusqlite::Result<_>>()?;
        let Some(job) = jobs.into_iter().find(|(_, p)| serde_json::from_str::<JobPayload>(p).is_ok_and(|p| p.library_uuid == lib_uuid)).map(|j| j.0) else {
            return Ok(HashSet::new());
        };
        let keys = c
            .prepare("SELECT payload FROM job_item WHERE job_id=? AND state='skipped' AND json_extract(message, '$.action')='duplicate'")?
            .query_map([job], |r| r.get::<_, String>(0))?
            .filter_map(|p| serde_json::from_str::<ItemPayload>(&p.ok()?).ok().map(|i| i.key))
            .collect();
        Ok(keys)
    }

    fn verify_source(&self, src: &Source, fields: &BTreeMap<i64, i64>, dups: &HashSet<String>) -> Result<Coverage> {
        let mut cov = Coverage {
            books_in_source: src.books.len(),
            ..Default::default()
        };
        let c = self.conn();
        let map: HashMap<String, i64> = c
            .prepare("SELECT calibre_uuid, book_id FROM calibre_source WHERE library_uuid=?")?
            .query_map([&src.att.library_uuid], |r| Ok((r.get(0)?, r.get(1)?)))?
            .collect::<rusqlite::Result<_>>()?;
        // custom values of all mapped books, in one query
        let mut custom: HashMap<(i64, i64), Vec<CVal>> = HashMap::new();
        {
            let mut s = c.prepare(
                "SELECT cv.book_id, cv.field_id, cv.value_text, cv.value_int, cv.value_real FROM custom_value cv
                 JOIN calibre_source cs ON cs.book_id=cv.book_id WHERE cs.library_uuid=? ORDER BY cv.book_id, cv.field_id, cv.position",
            )?;
            let mut rows = s.query([&src.att.library_uuid])?;
            while let Some(r) = rows.next()? {
                custom
                    .entry((r.get(0)?, r.get(1)?))
                    .or_default()
                    .push(CVal {
                        text: r.get(2)?,
                        int: r.get(3)?,
                        real: r.get(4)?,
                    });
            }
        }
        let col_by_id: HashMap<i64, &CalColumn> = src.columns.iter().map(|c| (c.id, c)).collect();
        let check =
            |cov: &mut Coverage, b: &CalBook, field: &str, s: String, t: String, eq: bool| {
                let f = cov.fields.entry(field.to_string()).or_default();
                let (hs, ht) = (!s.is_empty(), !t.is_empty());
                f.in_source += hs as usize;
                f.in_target += ht as usize;
                if !hs && !ht {
                    return;
                }
                f.checked += 1;
                if eq {
                    f.matched += 1;
                } else {
                    cov.mismatch_count += 1;
                    if cov.mismatches.len() < MAX_SAMPLES {
                        cov.mismatches.push(Mismatch {
                            calibre_id: b.id,
                            title: b.title.clone(),
                            field: field.into(),
                            source: s,
                            target: t,
                        });
                    }
                }
            };
        let fmt_list = |v: &[String]| v.join(" | ");
        for b in &src.books {
            if !map.contains_key(&b.key()) && dups.contains(&b.key()) {
                cov.duplicates_skipped += 1;
                continue;
            }
            let t = match map.get(&b.key()) {
                Some(&id) => crate::read_book(&c, id).ok(),
                None => None,
            };
            let tb = t.clone().unwrap_or_default();
            if t.is_some() {
                cov.books_migrated += 1;
            }
            let present = t.is_some();
            check(
                &mut cov,
                b,
                "book",
                "1".into(),
                if present { "1".into() } else { String::new() },
                present,
            );
            check(
                &mut cov,
                b,
                "title",
                b.title.clone(),
                tb.title.clone(),
                present && b.title == tb.title,
            );
            check(
                &mut cov,
                b,
                "title_sort",
                b.sort.clone(),
                tb.title_sort.clone(),
                present && b.sort == tb.title_sort,
            );
            let (sa, ta): (Vec<String>, Vec<String>) = (
                b.authors.iter().map(|a| a.0.trim().to_string()).collect(),
                tb.authors.iter().map(|a| a.0.clone()).collect(),
            );
            check(
                &mut cov,
                b,
                "authors",
                fmt_list(&sa),
                fmt_list(&ta),
                present && sa == ta,
            );
            let (ss, ts): (Vec<String>, Vec<String>) = (
                b.authors.iter().map(|a| a.1.clone()).collect(),
                tb.authors.iter().map(|a| a.1.clone()).collect(),
            );
            check(
                &mut cov,
                b,
                "author_sort_names",
                fmt_list(&ss),
                fmt_list(&ts),
                present && ss == ts,
            );
            check(
                &mut cov,
                b,
                "author_sort",
                b.author_sort.clone(),
                tb.author_sort.clone(),
                present && b.author_sort == tb.author_sort,
            );
            if b.authors.iter().any(|a| !a.2.trim().is_empty()) {
                let sl: Vec<String> = b.authors.iter().map(|a| a.2.clone()).collect();
                let tl: Vec<String> = if present {
                    tb.authors
                        .iter()
                        .map(|a| {
                            c.query_row(
                                "SELECT COALESCE(link,'') FROM author WHERE name=?",
                                [&a.0],
                                |r| r.get::<_, String>(0),
                            )
                            .unwrap_or_default()
                        })
                        .collect()
                } else {
                    vec![]
                };
                check(
                    &mut cov,
                    b,
                    "author_link",
                    fmt_list(&sl),
                    fmt_list(&tl),
                    present && sl == tl,
                );
            }
            let s_series = b
                .series
                .as_ref()
                .map(|s| format!("{s} [{}]", b.series_index))
                .unwrap_or_default();
            let t_series = tb
                .series
                .first()
                .map(|(s, i)| format!("{s} [{i}]"))
                .unwrap_or_default();
            let series_eq = match (&b.series, tb.series.first()) {
                (None, None) => true,
                (Some(s), Some((n, i))) => s.trim() == n && (b.series_index - i).abs() < 1e-9,
                _ => false,
            };
            check(
                &mut cov,
                b,
                "series",
                s_series,
                t_series,
                present && series_eq,
            );
            let mut st: Vec<String> = b
                .tags
                .iter()
                .map(|x| x.trim().to_string())
                .filter(|x| !x.is_empty())
                .collect();
            st.sort();
            st.dedup();
            let mut tt = tb.tags.clone();
            tt.sort();
            check(
                &mut cov,
                b,
                "tags",
                fmt_list(&st),
                fmt_list(&tt),
                present && st == tt,
            );
            let (sp, tp) = (
                b.publisher.clone().unwrap_or_default(),
                tb.publisher.clone().unwrap_or_default(),
            );
            check(
                &mut cov,
                b,
                "publisher",
                sp.clone(),
                tp.clone(),
                present && sp == tp,
            );
            let (sd, td) = (
                norm_pubdate(b.pubdate.as_deref()).unwrap_or_default(),
                tb.pubdate.clone().unwrap_or_default(),
            );
            check(
                &mut cov,
                b,
                "pubdate",
                sd.clone(),
                td.clone(),
                present && sd == td,
            );
            let sts = b.timestamp.as_deref().and_then(calibre_ts_ms);
            check(
                &mut cov,
                b,
                "timestamp",
                sts.map(|x| x.to_string()).unwrap_or_default(),
                if present {
                    tb.added_at.to_string()
                } else {
                    String::new()
                },
                present && sts.is_none_or(|x| x == tb.added_at),
            );
            let slm = calibre_ts_ms(&b.last_modified);
            check(
                &mut cov,
                b,
                "last_modified",
                slm.map(|x| x.to_string()).unwrap_or_default(),
                if present {
                    tb.modified_at.to_string()
                } else {
                    String::new()
                },
                present && slm.is_none_or(|x| x == tb.modified_at),
            );
            let mut sl: Vec<String> = Vec::new();
            for l in &b.languages {
                if !l.trim().is_empty() && !sl.contains(&l.trim().to_string()) {
                    sl.push(l.trim().to_string());
                }
            }
            check(
                &mut cov,
                b,
                "languages",
                fmt_list(&sl),
                fmt_list(&tb.languages),
                present && sl == tb.languages,
            );
            let (sr, tr) = (
                if b.rating > 0 {
                    b.rating.to_string()
                } else {
                    String::new()
                },
                if tb.rating > 0 {
                    tb.rating.to_string()
                } else {
                    String::new()
                },
            );
            check(
                &mut cov,
                b,
                "rating",
                sr.clone(),
                tr.clone(),
                present && sr == tr,
            );
            let mut si: Vec<String> = b
                .identifiers
                .iter()
                .filter(|(k, v)| !k.trim().is_empty() && !v.trim().is_empty())
                .map(|(k, v)| format!("{}:{}", k.trim().to_lowercase(), v.trim()))
                .collect();
            si.sort();
            si.dedup_by(|a, b| a.split(':').next() == b.split(':').next());
            let mut ti: Vec<String> = tb
                .identifiers
                .iter()
                .map(|(k, v)| format!("{k}:{v}"))
                .collect();
            ti.sort();
            check(
                &mut cov,
                b,
                "identifiers",
                fmt_list(&si),
                fmt_list(&ti),
                present && si == ti,
            );
            let (sc, tc) = (
                b.comments.clone().unwrap_or_default(),
                tb.description.clone().unwrap_or_default(),
            );
            check(
                &mut cov,
                b,
                "comments",
                short(&sc),
                short(&tc),
                present && sc == tc,
            );
            // cover: only when Calibre really has one
            let src_cover = b.has_cover && src.root.join(&b.path).join("cover.jpg").is_file();
            let tgt_cover =
                present && tb.has_cover && self.root().join(&tb.path).join("cover.jpg").is_file();
            if b.has_cover || tgt_cover {
                check(
                    &mut cov,
                    b,
                    "cover",
                    if src_cover {
                        "yes".into()
                    } else {
                        String::new()
                    },
                    if tgt_cover {
                        "yes".into()
                    } else {
                        String::new()
                    },
                    src_cover == tgt_cover,
                );
            }
            // formats: every source file that exists must be there with the same size
            for (fmt, stem) in &b.formats {
                let p = b.file_path(&src.root, fmt, stem);
                let Ok(m) = std::fs::metadata(&p) else {
                    cov.missing_source_files += 1;
                    continue;
                };
                let tf = tb.files.iter().find(|f| &f.format == fmt);
                let ok = tf.is_some_and(|f| {
                    f.size as u64 == m.len()
                        && self
                            .root()
                            .join(&tb.path)
                            .join(&f.name)
                            .metadata()
                            .is_ok_and(|x| x.len() == m.len())
                });
                check(
                    &mut cov,
                    b,
                    "formats",
                    format!("{fmt} {}", m.len()),
                    tf.map(|f| format!("{} {}", f.format, f.size))
                        .unwrap_or_default(),
                    ok,
                );
            }
            // custom columns
            for (cid, col) in &col_by_id {
                if col.field_type().is_none() {
                    continue;
                }
                let sv = b.custom.get(cid).cloned().unwrap_or_default();
                let tv = fields
                    .get(cid)
                    .and_then(|fid| custom.get(&(tb.id, *fid)))
                    .cloned()
                    .unwrap_or_default();
                let tv = if present { tv } else { vec![] };
                let show = |v: &[CVal]| {
                    v.iter()
                        .map(|x| {
                            format!(
                                "{}{}{}",
                                x.text.clone().unwrap_or_default(),
                                x.int.map(|i| i.to_string()).unwrap_or_default(),
                                x.real.map(|r| format!("[{r}]")).unwrap_or_default()
                            )
                        })
                        .collect::<Vec<_>>()
                        .join(" | ")
                };
                check(
                    &mut cov,
                    b,
                    &format!("#{}", col.label),
                    show(&sv),
                    show(&tv),
                    present && sv == tv,
                );
            }
            // reading data mapped from Calibre
            if !b.anns.is_empty() {
                let n: i64 = if present {
                    c.query_row(
                        "SELECT count(*) FROM calibre_annotation WHERE book_id=?",
                        [tb.id],
                        |r| r.get(0),
                    )
                    .unwrap_or(0)
                } else {
                    0
                };
                check(
                    &mut cov,
                    b,
                    "annotations",
                    b.anns.len().to_string(),
                    if n > 0 { n.to_string() } else { String::new() },
                    n as usize >= b.anns.len(),
                );
            }
        }
        cov.checked = cov.fields.values().map(|f| f.checked).sum();
        cov.matched = cov.fields.values().map(|f| f.matched).sum();
        cov.percent = if cov.checked == 0 {
            100.0
        } else {
            cov.matched as f64 * 100.0 / cov.checked as f64
        };
        Ok(cov)
    }

    /// Mapped Calibre reading data not yet merged into the app's userdata.
    /// The app calls [`Self::mark_annotations_imported`] after writing them.
    pub fn pending_annotations(&self) -> Result<Vec<PendingAnn>> {
        let c = self.conn();
        let mut s = c.prepare(
            "SELECT ca.book_id, ca.ann_id, b.uuid, b.title,
                    (SELECT group_concat(name, ' & ') FROM (SELECT a.name FROM book_author ba JOIN author a ON a.id=ba.author_id
                      WHERE ba.book_id=b.id AND ba.role='aut' ORDER BY ba.position)),
                    ca.kind, ca.data
             FROM calibre_annotation ca JOIN book b ON b.id=ca.book_id
             WHERE ca.imported_at IS NULL AND b.deleted=0 ORDER BY ca.book_id",
        )?;
        let v = s
            .query_map([], |r| {
                Ok(PendingAnn {
                    book_id: r.get(0)?,
                    ann_id: r.get(1)?,
                    book_uuid: r.get(2)?,
                    title: r.get(3)?,
                    authors: r.get::<_, Option<String>>(4)?.unwrap_or_default(),
                    kind: r.get(5)?,
                    data: serde_json::from_str(&r.get::<_, String>(6)?).unwrap_or(Value::Null),
                })
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(v)
    }

    pub fn mark_annotations_imported(&self, keys: &[(i64, String)]) -> Result<()> {
        let mut c = self.conn();
        let tx = c.transaction()?;
        let now = now_ms();
        for (b, id) in keys {
            tx.execute(
                "UPDATE calibre_annotation SET imported_at=? WHERE book_id=? AND ann_id=?",
                params![now, b, id],
            )?;
        }
        tx.commit()?;
        Ok(())
    }

    /// Book uuids migrated from the Calibre library `library_uuid`
    /// (for carrying reading data the app kept for that Calibre library).
    pub fn migrated_uuids(&self, library_uuid: &str) -> Result<Vec<(String, String)>> {
        let c = self.conn();
        let mut s = c.prepare("SELECT cs.calibre_uuid, b.uuid FROM calibre_source cs JOIN book b ON b.id=cs.book_id WHERE cs.library_uuid=?")?;
        let v = s
            .query_map([library_uuid], |r| Ok((r.get(0)?, r.get(1)?)))?
            .collect::<rusqlite::Result<_>>()?;
        Ok(v)
    }
}

fn short(s: &str) -> String {
    if s.chars().count() > 80 {
        format!("{}…", s.chars().take(80).collect::<String>())
    } else {
        s.to_string()
    }
}

fn column_plan(col: &CalColumn) -> ColumnReport {
    let (status, reason) = match col.field_type() {
        Some(_) => ("migrated", None),
        None if col.datatype == "composite" => (
            "skipped",
            Some(format!(
                "composite column (computed by a Calibre template: {}); not stored data",
                col.display
                    .get("composite_template")
                    .and_then(Value::as_str)
                    .unwrap_or("?")
            )),
        ),
        None => (
            "skipped",
            Some(format!("unsupported Calibre datatype '{}'", col.datatype)),
        ),
    };
    ColumnReport {
        label: col.label.clone(),
        name: col.name.clone(),
        datatype: col.datatype.clone(),
        field: None,
        status: status.into(),
        reason,
    }
}

fn upsert_field(
    tx: &Transaction,
    col: &CalColumn,
    ty: &str,
    lib_uuid: &str,
    device: &str,
    now: i64,
) -> Result<i64> {
    let mut config = json!({
        "calibre": { "library": lib_uuid, "id": col.id, "label": col.label, "datatype": col.datatype, "is_multiple": col.is_multiple, "display": col.display }
    });
    if let Some(v) = col.display.get("enum_values") {
        config["enum_values"] = v.clone();
    }
    if let Some(v) = col.display.get("is_names") {
        config["is_names"] = v.clone();
    }
    // the same Calibre column migrated before
    let mine: Option<i64> = tx
        .query_row(
            "SELECT id FROM custom_field WHERE json_extract(config, '$.calibre.library')=?1 AND json_extract(config, '$.calibre.id')=?2 AND type=?3",
            params![lib_uuid, col.id, ty],
            |r| r.get(0),
        )
        .optional()?;
    if let Some(id) = mine {
        tx.execute(
            "UPDATE custom_field SET label=?2, config=?3, deleted=0, updated_at=?4 WHERE id=?1",
            params![id, col.name, config.to_string(), now],
        )?;
        return Ok(id);
    }
    // a free key: the Calibre label, suffixed when another field holds it
    let base = col.label.trim_start_matches('#').to_string();
    let mut key = base.clone();
    let mut k = 2;
    while tx
        .query_row("SELECT 1 FROM custom_field WHERE key=?", [&key], |_| Ok(()))
        .optional()?
        .is_some()
    {
        key = format!("{base}_{k}");
        k += 1;
    }
    tx.execute(
        "INSERT INTO custom_field(uuid, key, label, type, config, updated_at, origin_device) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
        params![crate::new_uuid(), key, col.name, ty, config.to_string(), now, device],
    )?;
    Ok(tx.last_insert_rowid())
}

/// `query` is the Calibre original (kept in calibre_shelf, compared on
/// re-runs); `ours` the translation stored on the shelf.
#[allow(clippy::too_many_arguments)]
fn upsert_shelf(
    tx: &Transaction,
    lib_uuid: &str,
    kind: &str,
    name: &str,
    query: &str,
    ours: &str,
    device: &str,
    now: i64,
) -> Result<String> {
    let have: Option<(i64, String)> = tx
        .query_row(
            "SELECT shelf_id, query FROM calibre_shelf WHERE library_uuid=? AND kind=? AND name=?",
            params![lib_uuid, kind, name],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?;
    match have {
        Some((id, q)) if q == query => {
            // shelves migrated before the converter existed hold the raw
            // Calibre text: translate them unless edited since
            if ours != query {
                tx.execute("UPDATE shelf SET query=?2, updated_at=?3 WHERE id=?1 AND query=?4", params![id, ours, now, query])?;
            }
            Ok("unchanged".into())
        }
        Some((id, _)) => {
            tx.execute(
                "UPDATE shelf SET query=?2, updated_at=?3 WHERE id=?1",
                params![id, ours, now],
            )?;
            tx.execute(
                "UPDATE calibre_shelf SET query=?2 WHERE shelf_id=?1",
                params![id, query],
            )?;
            Ok("updated".into())
        }
        None => {
            tx.execute(
                "INSERT INTO shelf(uuid, name, kind, query, updated_at, origin_device) VALUES (?1, ?2, 'smart', ?3, ?4, ?5)",
                params![crate::new_uuid(), name, ours, now, device],
            )?;
            let id = tx.last_insert_rowid();
            tx.execute("INSERT INTO calibre_shelf(shelf_id, library_uuid, kind, name, query) VALUES (?1, ?2, ?3, ?4, ?5)", params![id, lib_uuid, kind, name, query])?;
            Ok("created".into())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn timestamps() {
        assert_eq!(calibre_ts_ms("1970-01-01 00:00:00+00:00"), Some(0));
        assert_eq!(
            calibre_ts_ms("2020-01-02 03:04:05.678900+00:00"),
            Some(1577934245678)
        );
        assert_eq!(
            calibre_ts_ms("2020-01-02T03:04:05.678Z"),
            Some(1577934245678)
        );
        assert_eq!(
            calibre_ts_ms("2020-01-02 05:04:05+02:00"),
            Some(1577934245000)
        );
        assert_eq!(calibre_ts_ms("garbage"), None);
        assert_eq!(norm_pubdate(Some("0101-01-01 00:00:00+00:00")), None);
        assert_eq!(
            norm_pubdate(Some("1999-05-01 00:00:00+00:00")).as_deref(),
            Some("1999-05-01 00:00:00+00:00")
        );
    }

    #[test]
    fn cfis() {
        assert_eq!(
            highlight_cfi(1, "/2/4/2/1:0", "/2/4/2/1:9").unwrap(),
            "epubcfi(/6/4!/4/2,/1:0,/1:9)"
        );
        assert_eq!(
            highlight_cfi(0, "/2/4/2/1:3", "/2/4/6/1:2").unwrap(),
            "epubcfi(/6/2!/4,/2/1:3,/6/1:2)"
        );
        assert_eq!(
            map_position_cfi("epubcfi(/8/2/4/2:0)").unwrap(),
            "epubcfi(/6/8!/4/2:0)"
        );
        assert_eq!(
            map_position_cfi("epubcfi(/6/8!/4/2:0)").unwrap(),
            "epubcfi(/6/8!/4/2:0)"
        );
        assert!(map_position_cfi("nonsense").is_none());
        let d = json!({"type":"highlight","start_cfi":"/2/4/2/1:0","end_cfi":"/2/4/2/1:9","spine_index":1,"highlighted_text":"x","notes":"n","style":{"which":"green"},"timestamp":"2025-01-01T00:00:00.000Z"});
        let a = map_annotation("EPUB", "highlight", &d, None)
            .unwrap()
            .unwrap();
        assert_eq!(a.data["color"], "green");
        assert_eq!(a.data["note"], "n");
        assert_eq!(a.data["extra"]["index"], 1);
        // non-EPUB: the CFI points into Calibre's converted copy → unlocated note, never a guessed position
        let mut d2 = d.clone();
        d2["uuid"] = json!("u-1");
        let u = map_annotation("AZW3", "highlight", &d2, None).unwrap().unwrap();
        assert_eq!((u.id.as_str(), u.kind.as_str()), ("calibre-u-1", "hl"));
        assert_eq!(u.data["cfi"], "");
        assert_eq!((u.data["text"].as_str(), u.data["note"].as_str(), u.data["color"].as_str()), (Some("x"), Some("n"), Some("green")));
        assert!(u.data["extra"].get("index").is_none(), "{}", u.data);
        assert_eq!(u.data["extra"]["format"], "AZW3");
        // without a uuid the id is still stable
        let u1 = map_annotation("PDF", "highlight", &d, None).unwrap().unwrap();
        assert_eq!(u1.id, map_annotation("PDF", "highlight", &d, None).unwrap().unwrap().id);
        assert!(u1.id.starts_with("calibre-"));
        // EPUB with an unreadable CFI: unlocated too
        let bad = json!({"start_cfi":"junk","end_cfi":"","spine_index":0,"highlighted_text":"t"});
        assert_eq!(map_annotation("EPUB", "highlight", &bad, None).unwrap().unwrap().data["cfi"], "");
        // nothing to keep / bookmarks outside EPUB / unknown types
        assert!(map_annotation("PDF", "highlight", &json!({"start_cfi":"/2/4","highlighted_text":" "}), None).unwrap_err().starts_with("E:CAL_HL_EMPTY|"));
        let bm = json!({"type":"bookmark","title":"B","pos_type":"epubcfi","pos":"epubcfi(/8/2/4/2:0)"});
        assert_eq!(map_annotation("EPUB", "bookmark", &bm, None).unwrap().unwrap().data["cfi"], "epubcfi(/6/8!/4/2:0)");
        assert_eq!(map_annotation("PDF", "bookmark", &bm, None).unwrap_err(), r#"E:CAL_BOOKMARK_UNMAPPED|{"fmt":"PDF"}"#);
        assert!(map_annotation("EPUB", "other", &bm, None).unwrap_err().starts_with("E:CAL_ANN_TYPE|"));
        assert!(
            map_annotation("EPUB", "highlight", &json!({"removed": true}), None)
                .unwrap()
                .is_none()
        );
    }
}
