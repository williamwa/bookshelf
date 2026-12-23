//! Shelfmere's own reading data: progress, reading status, highlights, notes
//! and bookmarks. One SQLite file in the data dir (`<data>/userdata.db`),
//! never inside a library — attached libraries stay strictly read-only.
//!
//! A book is keyed by `(lib, book)`: the registry id of its library and the
//! book's uuid (Calibre's `books.uuid`; for folders a stable id derived from
//! the relative path). Numeric ids are only a hint (`bid`) because they are
//! per-library and can be reused. Title/authors are snapshotted so notes stay
//! readable when the library is not the active one (or is gone).

use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use std::path::Path;
use std::sync::Mutex;

pub struct Store {
    db: Mutex<Connection>,
}

/// Chapter rules a TXT book was split with: rule-set version
/// (`bs_text::chapters::RULES_VERSION` at the time) and the rule chosen
/// (`auto` = built-in detection; room for a user-chosen rule).
#[derive(Clone, Debug, Serialize, PartialEq)]
pub struct TxtSplit {
    pub version: u32,
    pub rule: String,
    pub at: i64,
}

/// Identity + display snapshot of a book in some library.
#[derive(Clone, Debug)]
pub struct BookRef {
    pub lib: String,
    pub book: String,
    pub bid: i64,
    pub title: String,
    pub authors: String,
}

/// One annotation. `kind` is `"hl"` (highlight, optionally with a note) or
/// `"bookmark"`. `cfi` is the location (EPUB CFI, or `page:N` for PDF);
/// `pos` orders annotations within the book.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct Ann {
    pub id: String,
    #[serde(default = "hl")]
    pub kind: String,
    #[serde(default)]
    pub cfi: String,
    #[serde(default)]
    pub color: Option<String>,
    #[serde(default)]
    pub text: String,
    #[serde(default)]
    pub note: String,
    #[serde(default)]
    pub chapter: String,
    #[serde(default)]
    pub pos: f64,
    #[serde(default)]
    pub fraction: Option<f64>,
    /// Engine-specific data (e.g. foliate's section index), opaque here.
    #[serde(default)]
    pub extra: Option<serde_json::Value>,
    /// Unix ms; filled by the store when 0.
    #[serde(default)]
    pub created: i64,
    #[serde(default)]
    pub updated: i64,
}

fn hl() -> String {
    "hl".into()
}

#[derive(Clone, Debug, Default, Serialize, PartialEq)]
pub struct Reading {
    pub cfi: Option<String>,
    pub fraction: Option<f64>,
    /// `"want" | "reading" | "done"`, or none.
    pub status: Option<String>,
    pub opened: Option<i64>,
    pub updated: Option<i64>,
}

#[derive(Clone, Debug, Serialize)]
pub struct Counts {
    pub hl: usize,
    pub note: usize,
    pub bookmark: usize,
}

/// A row of the reading table with the book snapshot.
#[derive(Clone, Debug, Serialize)]
pub struct ReadingRow {
    pub lib: String,
    pub book: String,
    pub bid: i64,
    pub title: String,
    pub authors: String,
    /// Highlights (with or without a note).
    pub hls: i64,
    #[serde(flatten)]
    pub r: Reading,
}

/// An annotation with its book (for the library-wide notes page).
#[derive(Clone, Debug, Serialize)]
pub struct NoteRow {
    pub lib: String,
    pub book: String,
    pub bid: i64,
    pub title: String,
    pub authors: String,
    #[serde(flatten)]
    pub ann: Ann,
}

/// Home page reading statistics.
#[derive(Clone, Debug, Serialize, PartialEq)]
pub struct Stats {
    /// Minutes read per day, 6 days ago … today (local days).
    pub week: [i64; 7],
    /// Consecutive reading days ending today (or yesterday).
    pub streak: i64,
    pub finished_year: i64,
    pub finished_total: i64,
    pub reading: i64,
    pub minutes_year: i64,
}

pub fn now_ms() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as i64).unwrap_or(0)
}

const SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS books(
  lib TEXT NOT NULL, book TEXT NOT NULL, bid INTEGER NOT NULL DEFAULT 0,
  title TEXT NOT NULL DEFAULT '', authors TEXT NOT NULL DEFAULT '',
  cfi TEXT, fraction REAL, status TEXT, opened INTEGER, updated INTEGER,
  PRIMARY KEY(lib, book));
CREATE TABLE IF NOT EXISTS anns(
  id TEXT NOT NULL, lib TEXT NOT NULL, book TEXT NOT NULL,
  kind TEXT NOT NULL, cfi TEXT NOT NULL DEFAULT '', color TEXT,
  text TEXT NOT NULL DEFAULT '', note TEXT NOT NULL DEFAULT '', chapter TEXT NOT NULL DEFAULT '',
  pos REAL NOT NULL DEFAULT 0, fraction REAL, extra TEXT,
  created INTEGER NOT NULL, updated INTEGER NOT NULL,
  PRIMARY KEY(lib, book, id));
CREATE INDEX IF NOT EXISTS anns_time ON anns(created);
CREATE TABLE IF NOT EXISTS read_log(
  minute INTEGER NOT NULL, lib TEXT NOT NULL, book TEXT NOT NULL,
  PRIMARY KEY(minute, lib, book));
CREATE TABLE IF NOT EXISTS finished(
  lib TEXT NOT NULL, book TEXT NOT NULL, at INTEGER NOT NULL,
  PRIMARY KEY(lib, book));
CREATE TABLE IF NOT EXISTS txt_split(
  lib TEXT NOT NULL, book TEXT NOT NULL, version INTEGER NOT NULL,
  rule TEXT NOT NULL DEFAULT 'auto', at INTEGER NOT NULL,
  PRIMARY KEY(lib, book));
PRAGMA user_version = 1;
";

const ANN_COLS: &str = "id, kind, cfi, color, text, note, chapter, pos, fraction, extra, created, updated";

fn ann_of(r: &rusqlite::Row, o: usize) -> rusqlite::Result<Ann> {
    let extra: Option<String> = r.get(o + 9)?;
    Ok(Ann {
        id: r.get(o)?,
        kind: r.get(o + 1)?,
        cfi: r.get(o + 2)?,
        color: r.get(o + 3)?,
        text: r.get(o + 4)?,
        note: r.get(o + 5)?,
        chapter: r.get(o + 6)?,
        pos: r.get(o + 7)?,
        fraction: r.get(o + 8)?,
        extra: extra.and_then(|s| serde_json::from_str(&s).ok()),
        created: r.get(o + 10)?,
        updated: r.get(o + 11)?,
    })
}

fn reading_of(r: &rusqlite::Row, o: usize) -> rusqlite::Result<Reading> {
    Ok(Reading { cfi: r.get(o)?, fraction: r.get(o + 1)?, status: r.get(o + 2)?, opened: r.get(o + 3)?, updated: r.get(o + 4)? })
}

type R<T> = Result<T, String>;

fn e(x: rusqlite::Error) -> String {
    format!("E:USERDATA|{}", serde_json::json!({"error": x.to_string()}))
}

impl Store {
    pub fn open(path: &Path) -> R<Self> {
        if let Some(d) = path.parent() {
            std::fs::create_dir_all(d).map_err(|x| format!("{}: {x}", d.display()))?;
        }
        let c = Connection::open(path).map_err(e)?;
        c.pragma_update(None, "journal_mode", "WAL").map_err(e)?;
        c.pragma_update(None, "synchronous", "NORMAL").map_err(e)?;
        c.busy_timeout(std::time::Duration::from_secs(3)).map_err(e)?;
        c.execute_batch(SCHEMA).map_err(e)?;
        Ok(Self { db: Mutex::new(c) })
    }

    pub fn memory() -> Self {
        let c = Connection::open_in_memory().unwrap();
        c.execute_batch(SCHEMA).unwrap();
        Self { db: Mutex::new(c) }
    }

    /// The connection, for sibling modules that keep their own tables in
    /// this file (`shelves`: lists and smart shelves of read-only libraries).
    pub fn with<T>(&self, f: impl FnOnce(&mut Connection) -> rusqlite::Result<T>) -> R<T> {
        f(&mut self.db.lock().unwrap()).map_err(e)
    }

    /// Insert the book row if missing and refresh its snapshot.
    fn touch_book(c: &Connection, b: &BookRef) -> R<()> {
        c.execute(
            "INSERT INTO books(lib, book, bid, title, authors) VALUES(?1,?2,?3,?4,?5)
             ON CONFLICT(lib, book) DO UPDATE SET bid=?3, title=?4, authors=?5",
            params![b.lib, b.book, b.bid, b.title, b.authors],
        )
        .map_err(e)?;
        Ok(())
    }

    /// The stored snapshot of a book, if it has any reading data.
    pub fn books_any(&self, lib: &str, book: &str) -> R<Option<BookRef>> {
        let c = self.db.lock().unwrap();
        c.query_row("SELECT bid, title, authors FROM books WHERE lib=?1 AND book=?2", params![lib, book], |r| {
            Ok(BookRef { lib: lib.into(), book: book.into(), bid: r.get(0)?, title: r.get(1)?, authors: r.get(2)? })
        })
        .optional()
        .map_err(e)
    }

    pub fn reading(&self, b: &BookRef) -> R<Reading> {
        let c = self.db.lock().unwrap();
        Ok(c.query_row("SELECT cfi, fraction, status, opened, updated FROM books WHERE lib=?1 AND book=?2", params![b.lib, b.book], |r| reading_of(r, 0))
            .optional()
            .map_err(e)?
            .unwrap_or_default())
    }

    /// The chapter rules a TXT book was split with (F-209), if it has been.
    pub fn txt_split(&self, lib: &str, book: &str) -> R<Option<TxtSplit>> {
        let c = self.db.lock().unwrap();
        c.query_row("SELECT version, rule, at FROM txt_split WHERE lib=?1 AND book=?2", params![lib, book], |r| Ok(TxtSplit { version: r.get(0)?, rule: r.get(1)?, at: r.get(2)? }))
            .optional()
            .map_err(e)
    }

    /// The rules to split a TXT book with: the recorded ones, or — on its
    /// first split — `version`/`rule`, which are recorded.
    pub fn txt_split_first(&self, b: &BookRef, version: u32, rule: &str) -> R<TxtSplit> {
        {
            let c = self.db.lock().unwrap();
            c.execute("INSERT OR IGNORE INTO txt_split(lib, book, version, rule, at) VALUES(?1,?2,?3,?4,?5)", params![b.lib, b.book, version, rule, now_ms()]).map_err(e)?;
        }
        Ok(self.txt_split(&b.lib, &b.book)?.expect("just inserted"))
    }

    /// Re-split: record new rules for a TXT book.
    pub fn set_txt_split(&self, b: &BookRef, version: u32, rule: &str) -> R<()> {
        let c = self.db.lock().unwrap();
        c.execute(
            "INSERT INTO txt_split(lib, book, version, rule, at) VALUES(?1,?2,?3,?4,?5) ON CONFLICT(lib, book) DO UPDATE SET version=?3, rule=?4, at=?5",
            params![b.lib, b.book, version, rule, now_ms()],
        )
        .map_err(e)?;
        Ok(())
    }

    /// Record that the book was opened in the reader.
    pub fn opened(&self, b: &BookRef) -> R<()> {
        let c = self.db.lock().unwrap();
        Self::touch_book(&c, b)?;
        c.execute("UPDATE books SET opened=?3 WHERE lib=?1 AND book=?2", params![b.lib, b.book, now_ms()]).map_err(e)?;
        Ok(())
    }

    /// Save the reading position. A book with no status becomes "reading".
    pub fn progress(&self, b: &BookRef, cfi: &str, fraction: f64) -> R<()> {
        let c = self.db.lock().unwrap();
        Self::touch_book(&c, b)?;
        let f = fraction.clamp(0.0, 1.0);
        c.execute(
            "UPDATE books SET cfi=?3, fraction=?4, updated=?5, status=COALESCE(status, 'reading') WHERE lib=?1 AND book=?2",
            params![b.lib, b.book, cfi, f, now_ms()],
        )
        .map_err(e)?;
        // reading time: one row per (minute, book) with a position save
        c.execute("INSERT OR IGNORE INTO read_log(minute, lib, book) VALUES(?1, ?2, ?3)", params![now_ms() / 60_000, b.lib, b.book]).map_err(e)?;
        Ok(())
    }

    pub fn set_status(&self, b: &BookRef, status: Option<&str>) -> R<()> {
        if let Some(s) = status {
            if !matches!(s, "want" | "reading" | "done") {
                return Err(format!("E:BAD_STATUS|{}", serde_json::json!({"value": s})));
            }
        }
        let c = self.db.lock().unwrap();
        Self::touch_book(&c, b)?;
        c.execute("UPDATE books SET status=?3, updated=?4 WHERE lib=?1 AND book=?2", params![b.lib, b.book, status, now_ms()]).map_err(e)?;
        if status == Some("done") {
            c.execute("INSERT OR IGNORE INTO finished(lib, book, at) VALUES(?1, ?2, ?3)", params![b.lib, b.book, now_ms()]).map_err(e)?;
        } else {
            c.execute("DELETE FROM finished WHERE lib=?1 AND book=?2", params![b.lib, b.book]).map_err(e)?;
        }
        Ok(())
    }

    /// Reading statistics (home page). `tz`: local offset east of UTC in
    /// minutes; `year_start`: ms of local Jan 1st 00:00. Minutes read = minutes
    /// with at least one position save (page turns), so idle time doesn't count.
    pub fn stats(&self, tz: i64, year_start: i64) -> R<Stats> {
        Self::stats_at(&self.db.lock().unwrap(), tz, year_start, now_ms())
    }

    fn stats_at(c: &Connection, tz: i64, year_start: i64, now: i64) -> R<Stats> {
        let today = (now / 60_000 + tz).div_euclid(1440);
        let mut s = c.prepare_cached("SELECT (minute + ?1) / 1440 AS d, COUNT(DISTINCT minute) FROM read_log WHERE minute >= ?2 GROUP BY d ORDER BY d DESC").map_err(e)?;
        let since = (today - 400) * 1440 - tz;
        let days: Vec<(i64, i64)> = s.query_map(params![tz, since], |r| Ok((r.get(0)?, r.get(1)?))).map_err(e)?.collect::<Result<_, _>>().map_err(e)?;
        let mut week = [0i64; 7];
        for (d, m) in &days {
            let back = today - d;
            if (0..7).contains(&back) {
                week[6 - back as usize] = *m;
            }
        }
        // consecutive days up to today (or yesterday, if today has no reading yet)
        let mut streak = 0;
        let mut want = if days.first().is_some_and(|x| x.0 == today) { today } else { today - 1 };
        for (d, _) in &days {
            if *d > want {
                continue;
            }
            if *d != want {
                break;
            }
            streak += 1;
            want -= 1;
        }
        let q = |sql: &str, p: &[&dyn rusqlite::ToSql]| -> R<i64> { c.query_row(sql, p, |r| r.get(0)).map_err(e) };
        Ok(Stats {
            week,
            streak,
            finished_year: q("SELECT COUNT(*) FROM finished WHERE at >= ?1", &[&year_start])?,
            finished_total: q("SELECT COUNT(*) FROM books WHERE status='done'", &[])?,
            reading: q("SELECT COUNT(*) FROM books WHERE status='reading'", &[])?,
            minutes_year: q("SELECT COUNT(DISTINCT minute) FROM read_log WHERE minute*60000 >= ?1", &[&year_start])?,
        })
    }

    pub fn anns(&self, lib: &str, book: &str) -> R<Vec<Ann>> {
        let c = self.db.lock().unwrap();
        let mut s = c.prepare_cached(&format!("SELECT {ANN_COLS} FROM anns WHERE lib=?1 AND book=?2 ORDER BY pos, created")).map_err(e)?;
        let v = s.query_map(params![lib, book], |r| ann_of(r, 0)).map_err(e)?.collect::<Result<Vec<_>, _>>().map_err(e)?;
        Ok(v)
    }

    pub fn counts(&self, lib: &str, book: &str) -> R<Counts> {
        let c = self.db.lock().unwrap();
        c.query_row(
            "SELECT COALESCE(SUM(kind='hl'),0), COALESCE(SUM(kind='hl' AND note<>''),0), COALESCE(SUM(kind='bookmark'),0) FROM anns WHERE lib=?1 AND book=?2",
            params![lib, book],
            |r| Ok(Counts { hl: r.get::<_, i64>(0)? as usize, note: r.get::<_, i64>(1)? as usize, bookmark: r.get::<_, i64>(2)? as usize }),
        )
        .map_err(e)
    }

    /// Insert or update an annotation; returns it as stored.
    pub fn put(&self, b: &BookRef, mut a: Ann) -> R<Ann> {
        if a.id.is_empty() {
            return Err("E:ANN_NO_ID".into());
        }
        if !matches!(a.kind.as_str(), "hl" | "bookmark") {
            return Err(format!("E:ANN_KIND_UNKNOWN|{}", serde_json::json!({"kind": a.kind})));
        }
        let now = now_ms();
        let c = self.db.lock().unwrap();
        Self::touch_book(&c, b)?;
        let created: Option<i64> =
            c.query_row("SELECT created FROM anns WHERE lib=?1 AND book=?2 AND id=?3", params![b.lib, b.book, a.id], |r| r.get(0)).optional().map_err(e)?;
        a.created = created.unwrap_or(if a.created > 0 { a.created } else { now });
        a.updated = now;
        c.execute(
            &format!("INSERT OR REPLACE INTO anns(lib, book, {ANN_COLS}) VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14)"),
            params![
                b.lib,
                b.book,
                a.id,
                a.kind,
                a.cfi,
                a.color,
                a.text,
                a.note,
                a.chapter,
                a.pos,
                a.fraction,
                a.extra.as_ref().map(|x| x.to_string()),
                a.created,
                a.updated
            ],
        )
        .map_err(e)?;
        Ok(a)
    }

    /// Import an annotation from a device (Kobo / Kindle) without touching
    /// what the user already has: a new id is inserted; an existing one only
    /// gets its note filled when the stored note is empty (a note added on the
    /// device after the highlight was imported). Returns 0 skipped, 1 added,
    /// 2 note filled — importing the same data again changes nothing.
    pub fn import_ann(&self, b: &BookRef, a: &Ann) -> R<u8> {
        if a.id.is_empty() || !matches!(a.kind.as_str(), "hl" | "bookmark") {
            return Err(format!("E:ANN_INVALID|{}", serde_json::json!({"id": a.id})));
        }
        let now = now_ms();
        let c = self.db.lock().unwrap();
        let note: Option<String> =
            c.query_row("SELECT note FROM anns WHERE lib=?1 AND book=?2 AND id=?3", params![b.lib, b.book, a.id], |r| r.get(0)).optional().map_err(e)?;
        match note {
            Some(n) if n.is_empty() && !a.note.is_empty() => {
                c.execute("UPDATE anns SET note=?4, updated=?5 WHERE lib=?1 AND book=?2 AND id=?3", params![b.lib, b.book, a.id, a.note, now]).map_err(e)?;
                Ok(2)
            }
            Some(_) => Ok(0),
            None => {
                Self::touch_book(&c, b)?;
                c.execute(
                    &format!("INSERT INTO anns(lib, book, {ANN_COLS}) VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14)"),
                    params![
                        b.lib,
                        b.book,
                        a.id,
                        a.kind,
                        a.cfi,
                        a.color,
                        a.text,
                        a.note,
                        a.chapter,
                        a.pos,
                        a.fraction,
                        a.extra.as_ref().map(|x| x.to_string()),
                        if a.created > 0 { a.created } else { now },
                        now
                    ],
                )
                .map_err(e)?;
                Ok(1)
            }
        }
    }

    /// A device annotation imported earlier without a position (`old` id,
    /// empty cfi) that can now be located: re-key it to `a.id` and give it
    /// `a`'s cfi and sort position; `a.extra` keys are added to its extra.
    /// What the user changed (note, colour, …) stays; an empty note is filled
    /// from `a` as in `import_ann`. Returns false — and
    /// changes nothing — when `old` is missing or already has a position, or
    /// an annotation with the new id exists.
    pub fn relocate_ann(&self, b: &BookRef, old: &str, a: &Ann) -> R<bool> {
        let c = self.db.lock().unwrap();
        let row: Option<(String, Option<String>)> =
            c.query_row("SELECT cfi, extra FROM anns WHERE lib=?1 AND book=?2 AND id=?3", params![b.lib, b.book, old], |r| Ok((r.get(0)?, r.get(1)?))).optional().map_err(e)?;
        let Some((cfi, extra)) = row else { return Ok(false) };
        let taken: bool = c.query_row("SELECT EXISTS(SELECT 1 FROM anns WHERE lib=?1 AND book=?2 AND id=?3)", params![b.lib, b.book, a.id], |r| r.get(0)).map_err(e)?;
        if !cfi.is_empty() || taken || a.cfi.is_empty() {
            return Ok(false);
        }
        let mut x = extra.and_then(|s| serde_json::from_str::<serde_json::Value>(&s).ok()).filter(|v| v.is_object()).unwrap_or_else(|| serde_json::json!({}));
        if let Some(add) = a.extra.as_ref().and_then(|v| v.as_object()) {
            for (k, v) in add {
                x[k] = v.clone();
            }
        }
        c.execute(
            "UPDATE anns SET id=?4, cfi=?5, pos=?6, extra=?7, updated=?8, note=CASE WHEN note='' THEN ?9 ELSE note END WHERE lib=?1 AND book=?2 AND id=?3",
            params![b.lib, b.book, old, a.id, a.cfi, a.pos, x.to_string(), now_ms(), a.note],
        )
        .map_err(e)?;
        Ok(true)
    }

    /// Carry a book's reading data to another key (Calibre → Shelfmere
    /// migration). Data already at the target wins: progress/status fill
    /// only empty fields, annotations with the same id are kept. Returns
    /// the number of annotations copied.
    pub fn copy_book(&self, from_lib: &str, from_book: &str, to: &BookRef) -> R<usize> {
        let c = self.db.lock().unwrap();
        let src = c
            .query_row("SELECT cfi, fraction, status, opened, updated FROM books WHERE lib=?1 AND book=?2", params![from_lib, from_book], |r| reading_of(r, 0))
            .optional()
            .map_err(e)?;
        let Some(src) = src else { return Ok(0) };
        Self::touch_book(&c, to)?;
        c.execute(
            "UPDATE books SET cfi=COALESCE(cfi, ?3), fraction=COALESCE(fraction, ?4), status=COALESCE(status, ?5), opened=COALESCE(opened, ?6), updated=COALESCE(updated, ?7)
             WHERE lib=?1 AND book=?2",
            params![to.lib, to.book, src.cfi, src.fraction, src.status, src.opened, src.updated],
        )
        .map_err(e)?;
        let n = c
            .execute(
                &format!("INSERT OR IGNORE INTO anns(lib, book, {ANN_COLS}) SELECT ?3, ?4, {ANN_COLS} FROM anns WHERE lib=?1 AND book=?2"),
                params![from_lib, from_book, to.lib, to.book],
            )
            .map_err(e)?;
        Ok(n)
    }

    pub fn delete(&self, lib: &str, book: &str, id: &str) -> R<bool> {
        let c = self.db.lock().unwrap();
        Ok(c.execute("DELETE FROM anns WHERE lib=?1 AND book=?2 AND id=?3", params![lib, book, id]).map_err(e)? > 0)
    }

    /// Books of one library (or all) with any reading data (opened, progress,
    /// status or annotations), most recently read first.
    pub fn books(&self, lib: Option<&str>) -> R<Vec<ReadingRow>> {
        let c = self.db.lock().unwrap();
        let mut s = c
            .prepare_cached(
                "SELECT lib, book, bid, title, authors,
                   (SELECT COUNT(*) FROM anns a WHERE a.lib=books.lib AND a.book=books.book AND a.kind='hl'),
                   cfi, fraction, status, opened, updated FROM books
                 WHERE (?1 IS NULL OR lib=?1)
                 ORDER BY COALESCE(MAX(COALESCE(opened,0), COALESCE(updated,0)), 0) DESC",
            )
            .map_err(e)?;
        let v = s
            .query_map(params![lib], |r| {
                Ok(ReadingRow { lib: r.get(0)?, book: r.get(1)?, bid: r.get(2)?, title: r.get(3)?, authors: r.get(4)?, hls: r.get(5)?, r: reading_of(r, 6)? })
            })
            .map_err(e)?
            .collect::<Result<Vec<_>, _>>()
            .map_err(e)?;
        Ok(v)
    }

    /// All highlights (not bookmarks) of one library or all, newest first.
    pub fn notes(&self, lib: Option<&str>) -> R<Vec<NoteRow>> {
        let c = self.db.lock().unwrap();
        let mut s = c
            .prepare_cached(&format!(
                "SELECT b.lib, b.book, b.bid, b.title, b.authors, {} FROM anns a JOIN books b ON a.lib=b.lib AND a.book=b.book
                 WHERE a.kind='hl' AND (?1 IS NULL OR a.lib=?1) ORDER BY a.created DESC",
                ANN_COLS.split(", ").map(|x| format!("a.{x}")).collect::<Vec<_>>().join(", ")
            ))
            .map_err(e)?;
        let v = s
            .query_map(params![lib], |r| {
                Ok(NoteRow { lib: r.get(0)?, book: r.get(1)?, bid: r.get(2)?, title: r.get(3)?, authors: r.get(4)?, ann: ann_of(r, 5)? })
            })
            .map_err(e)?
            .collect::<Result<Vec<_>, _>>()
            .map_err(e)?;
        Ok(v)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bk(lib: &str, book: &str) -> BookRef {
        BookRef { lib: lib.into(), book: book.into(), bid: 7, title: "三体".into(), authors: "刘慈欣".into() }
    }

    fn ann(id: &str, pos: f64) -> Ann {
        Ann {
            id: id.into(),
            kind: "hl".into(),
            cfi: id.into(),
            color: Some("yellow".into()),
            text: "给岁月以文明".into(),
            note: String::new(),
            chapter: "第 1 章".into(),
            pos,
            fraction: Some(0.1),
            extra: Some(serde_json::json!({"index": 3})),
            created: 0,
            updated: 0,
        }
    }

    #[test]
    fn txt_split_recorded_once() {
        let s = Store::memory();
        let b = bk("L1", "u1");
        assert_eq!(s.txt_split("L1", "u1").unwrap(), None);
        assert_eq!(s.txt_split_first(&b, 1, "auto").unwrap().version, 1);
        // later opens keep the first split's rules even when the built-in ones moved on
        assert_eq!(s.txt_split_first(&b, 2, "auto").unwrap().version, 1);
        s.set_txt_split(&b, 2, "auto").unwrap();
        let r = s.txt_split("L1", "u1").unwrap().unwrap();
        assert_eq!((r.version, r.rule.as_str()), (2, "auto"));
        assert_eq!(s.txt_split("L2", "u1").unwrap(), None, "per library");
    }

    #[test]
    fn import_is_idempotent() {
        let s = Store::memory();
        let b = bk("L1", "u1");
        let mut a = ann("kindle-1", 1.0);
        a.cfi = String::new();
        a.created = 1_700_000_000_000;
        assert_eq!(s.import_ann(&b, &a).unwrap(), 1);
        assert_eq!(s.import_ann(&b, &a).unwrap(), 0);
        // a note that appeared on the device later fills the empty note once
        a.note = "傲慢才是".into();
        assert_eq!(s.import_ann(&b, &a).unwrap(), 2);
        assert_eq!(s.import_ann(&b, &a).unwrap(), 0);
        // the user's own edit is never overwritten
        let mut mine = s.anns("L1", "u1").unwrap().remove(0);
        assert_eq!((mine.note.as_str(), mine.created), ("傲慢才是", 1_700_000_000_000));
        mine.note = "我的改写".into();
        s.put(&b, mine).unwrap();
        a.note = "device".into();
        assert_eq!(s.import_ann(&b, &a).unwrap(), 0);
        assert_eq!(s.anns("L1", "u1").unwrap()[0].note, "我的改写");
        a.kind = "x".into();
        assert!(s.import_ann(&b, &a).is_err());
    }

    #[test]
    fn roundtrip_and_isolation() {
        let s = Store::memory();
        let a = bk("L1", "u1");
        let b = bk("L2", "u1"); // same uuid, other library
        s.put(&a, ann("c2", 2.0)).unwrap();
        let first = s.put(&a, ann("c1", 1.0)).unwrap();
        assert!(first.created > 0);
        assert_eq!(s.anns("L1", "u1").unwrap().iter().map(|x| x.id.as_str()).collect::<Vec<_>>(), ["c1", "c2"]);
        assert!(s.anns("L2", "u1").unwrap().is_empty());
        // update keeps created, changes note
        std::thread::sleep(std::time::Duration::from_millis(2));
        let mut n = ann("c1", 1.0);
        n.note = "值得反复读".into();
        let up = s.put(&a, n).unwrap();
        assert_eq!(up.created, first.created);
        assert!(up.updated > first.created);
        let got = s.anns("L1", "u1").unwrap();
        assert_eq!(got[0].note, "值得反复读");
        assert_eq!(got[0].extra, Some(serde_json::json!({"index": 3})));
        let cnt = s.counts("L1", "u1").unwrap();
        assert_eq!((cnt.hl, cnt.note, cnt.bookmark), (2, 1, 0));
        assert!(s.delete("L1", "u1", "c2").unwrap());
        assert!(!s.delete("L1", "u1", "c2").unwrap());
        s.put(&b, Ann { kind: "bookmark".into(), ..ann("m1", 5.0) }).unwrap();
        assert_eq!(s.notes(Some("L1")).unwrap().len(), 1);
        assert_eq!(s.notes(None).unwrap().len(), 1, "bookmarks are not notes");
        assert_eq!(s.counts("L2", "u1").unwrap().bookmark, 1);
    }

    #[test]
    fn progress_and_status() {
        let s = Store::memory();
        let a = bk("L1", "u1");
        assert_eq!(s.reading(&a).unwrap(), Reading::default());
        s.opened(&a).unwrap();
        s.progress(&a, "epubcfi(/6/4)", 1.7).unwrap();
        let r = s.reading(&a).unwrap();
        assert_eq!(r.fraction, Some(1.0));
        assert_eq!(r.status.as_deref(), Some("reading"));
        s.set_status(&a, Some("done")).unwrap();
        s.progress(&a, "epubcfi(/6/6)", 0.5).unwrap();
        assert_eq!(s.reading(&a).unwrap().status.as_deref(), Some("done"), "progress keeps an explicit status");
        assert!(s.set_status(&a, Some("bogus")).is_err());
        s.set_status(&bk("L1", "u2"), Some("want")).unwrap();
        let rows = s.books(Some("L1")).unwrap();
        assert_eq!(rows.len(), 2);
        assert!(s.books(Some("L9")).unwrap().is_empty());
        // a book with only an annotation is listed (for note counts), unread
        s.put(&bk("L1", "u3"), ann("x", 0.0)).unwrap();
        let rows = s.books(Some("L1")).unwrap();
        let u3 = rows.iter().find(|r| r.book == "u3").unwrap();
        assert_eq!((u3.hls, u3.r.status.clone(), u3.r.opened), (1, None, None));
    }

    #[test]
    fn copy_book_keeps_target_data() {
        let s = Store::memory();
        let (cal, bs) = (bk("cal", "u1"), bk("bs-x", "n1"));
        s.progress(&cal, "epubcfi(/6/4)", 0.4).unwrap();
        s.put(&cal, ann("a", 1.0)).unwrap();
        s.put(&cal, ann("b", 2.0)).unwrap();
        let mut mine = ann("a", 1.0);
        mine.note = "kept".into();
        s.put(&bs, mine).unwrap();
        assert_eq!(s.copy_book("cal", "u1", &bs).unwrap(), 1, "only the missing annotation is copied");
        let got = s.anns("bs-x", "n1").unwrap();
        assert_eq!((got.len(), got[0].note.as_str()), (2, "kept"));
        assert_eq!(s.reading(&bs).unwrap().cfi.as_deref(), Some("epubcfi(/6/4)"));
        // existing progress at the target wins
        s.progress(&bs, "epubcfi(/6/8)", 0.8).unwrap();
        s.copy_book("cal", "u1", &bs).unwrap();
        assert_eq!(s.reading(&bs).unwrap().cfi.as_deref(), Some("epubcfi(/6/8)"));
        assert_eq!(s.copy_book("cal", "none", &bs).unwrap(), 0);
    }

    #[test]
    fn file_store_persists() {
        let dir = std::env::temp_dir().join(format!("bs-ud-test-{}", std::process::id()));
        let p = dir.join("userdata.db");
        {
            let s = Store::open(&p).unwrap();
            s.put(&bk("L", "u"), ann("a", 0.0)).unwrap();
            s.progress(&bk("L", "u"), "c", 0.25).unwrap();
        }
        let s = Store::open(&p).unwrap();
        assert_eq!(s.anns("L", "u").unwrap().len(), 1);
        assert_eq!(s.reading(&bk("L", "u")).unwrap().fraction, Some(0.25));
        drop(s);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn reading_stats() {
        let s = Store::memory();
        let c = s.db.lock().unwrap();
        let day = 1440 * 60_000i64;
        let now = 20_000 * day + 12 * 3_600_000; // noon UTC
        let m = |ms: i64| ms / 60_000;
        for (t, book) in [(now, "a"), (now - 60_000, "a"), (now - 60_000, "b"), (now - day, "a"), (now - 2 * day, "a"), (now - 4 * day, "a")] {
            c.execute("INSERT OR IGNORE INTO read_log(minute, lib, book) VALUES(?1,'L',?2)", params![m(t), book]).unwrap();
        }
        c.execute("INSERT INTO finished(lib, book, at) VALUES('L','a',?1)", [now - 3 * day]).unwrap();
        let st = Store::stats_at(&c, 0, now - 10 * day, now).unwrap();
        assert_eq!(st.week, [0, 0, 1, 0, 1, 1, 2]);
        assert_eq!(st.streak, 3);
        assert_eq!(st.finished_year, 1);
        assert_eq!(st.minutes_year, 5);
        // the next day, nothing read yet: the streak still counts up to yesterday
        let st = Store::stats_at(&c, 0, now - 10 * day, now + day).unwrap();
        assert_eq!((st.week[5], st.week[6]), (2, 0));
        assert_eq!(st.streak, 3);
        // UTC+14: 02:00 the next local day, both minutes fall on that local day
        let st = Store::stats_at(&c, 14 * 60, now - 10 * day, now).unwrap();
        assert_eq!(st.week[6], 2);
    }
}
