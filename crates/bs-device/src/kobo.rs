//! Kobo (F-301): `.kobo/version`, and the device database `.kobo/KoboReader.sqlite`
//! — books (`content`, ContentType 6) with reading progress, and highlights /
//! notes / dog-ears (`Bookmark`).
//!
//! The device database is never opened in place: it may be locked or have a
//! journal while the reader is connected. [`read_db`] copies it (and a `-wal`
//! if present) into a temp folder and reads the copy with `query_only`.
//! Columns that only some firmware versions have are looked up first and
//! read as NULL when missing.

use anyhow::{Context, Result};
use rusqlite::Connection;
use serde::Serialize;
use std::collections::HashSet;
use std::path::Path;

#[derive(Debug, Default, Clone, PartialEq)]
pub struct Version {
    pub serial: Option<String>,
    pub firmware: Option<String>,
    pub model: Option<String>,
}

/// `.kobo/version`: `serial,kernel,firmware,…,…,<model id>` (one line).
pub fn parse_version(s: &str) -> Version {
    let f: Vec<&str> = s.trim().split(',').map(str::trim).collect();
    let nz = |x: Option<&&str>| x.filter(|v| !v.is_empty()).map(|v| v.to_string());
    let model_id = f.last().and_then(|m| m.rsplit('-').next()).and_then(|t| t.trim_start_matches('0').parse::<u32>().ok());
    Version { serial: nz(f.first()), firmware: if f.len() >= 3 { nz(f.get(2)) } else { None }, model: model_id.and_then(model_name).map(String::from) }
}

/// Model from the last field of `.kobo/version`. Best effort: compiled from
/// public device lists, NOT verified on hardware — unknown ids fall back to "Kobo eReader".
fn model_name(id: u32) -> Option<&'static str> {
    Some(match id {
        310 | 320 => "Kobo Touch",
        330 => "Kobo Glo",
        340 => "Kobo Mini",
        350 => "Kobo Aura HD",
        360 => "Kobo Aura",
        370 => "Kobo Aura H2O",
        371 => "Kobo Glo HD",
        372 => "Kobo Touch 2.0",
        373 | 381 => "Kobo Aura ONE",
        374 => "Kobo Aura H2O Edition 2",
        375 => "Kobo Aura Edition 2",
        376 => "Kobo Clara HD",
        377 | 380 => "Kobo Forma",
        382 => "Kobo Nia",
        383 => "Kobo Sage",
        384 => "Kobo Libra H2O",
        386 => "Kobo Clara 2E",
        387 => "Kobo Elipsa",
        388 => "Kobo Libra 2",
        389 => "Kobo Elipsa 2E",
        390 => "Kobo Libra Colour",
        391 => "Kobo Clara BW",
        393 => "Kobo Clara Colour",
        _ => return None,
    })
}

/// A book row of the device database (`content` with ContentType 6).
#[derive(Debug, Clone, Default, Serialize, PartialEq)]
pub struct KoboBook {
    pub content_id: String,
    pub title: String,
    pub attribution: String,
    /// 0–100.
    pub percent: f64,
    /// 0 unread, 1 reading, 2 finished.
    pub read_status: i64,
    pub last_read: Option<String>,
    pub mime: Option<String>,
    pub size: Option<i64>,
}

/// A row of `Bookmark`.
#[derive(Debug, Clone, Default, Serialize, PartialEq)]
pub struct KoboBookmark {
    pub id: String,
    /// ContentID of the book (`content.ContentID` of the ContentType-6 row).
    pub volume_id: String,
    /// ContentID of the chapter.
    pub content_id: String,
    pub text: String,
    pub annotation: String,
    pub created: Option<String>,
    /// "highlight" | "note" | "dogear" (older firmware: NULL — inferred).
    pub kind: String,
    pub chapter_progress: Option<f64>,
    pub chapter: Option<String>,
    pub chapter_index: Option<i64>,
    pub color: Option<i64>,
    pub hidden: bool,
    /// Where the highlight starts / ends in the chapter: `span#kobo\.12\.3` (KEPUB) or a
    /// path (EPUB), plus the offset into it. Empty / `None` when the firmware has no such column.
    pub start_path: String,
    pub start_offset: Option<i64>,
    pub end_path: String,
    pub end_offset: Option<i64>,
}

#[derive(Debug, Default)]
pub struct KoboDb {
    pub books: Vec<KoboBook>,
    pub bookmarks: Vec<KoboBookmark>,
}

/// `file:///mnt/onboard/a/b.epub` → `a/b.epub` (books on the internal storage).
pub fn content_path(cid: &str) -> Option<String> {
    let p = cid.strip_prefix("file:///mnt/onboard/")?;
    let p = p.split('!').next().unwrap_or(p);
    Some(p.to_string())
}

/// Kobo's `Attribution`: authors joined by ", " / " & " / ";".
pub fn split_authors(a: &str) -> Vec<String> {
    a.split([';', '&']).flat_map(|x| x.split(" and ")).map(|x| x.trim().to_string()).filter(|x| !x.is_empty()).collect()
}

fn cols(c: &Connection, table: &str) -> Result<HashSet<String>> {
    let mut s = c.prepare(&format!("PRAGMA table_info({table})"))?;
    let v = s.query_map([], |r| r.get::<_, String>(1))?.collect::<rusqlite::Result<HashSet<_>>>()?;
    Ok(v)
}

/// Read books and bookmarks from a temp copy of the device database.
pub fn read_db(root: &Path) -> Result<KoboDb> {
    let src = root.join(".kobo/KoboReader.sqlite");
    let tmp = tempfile::Builder::new().prefix("bs-kobo-").tempdir()?;
    let db = tmp.path().join("KoboReader.sqlite");
    std::fs::copy(&src, &db).with_context(|| src.display().to_string())?;
    let wal = root.join(".kobo/KoboReader.sqlite-wal");
    if wal.is_file() {
        let _ = std::fs::copy(&wal, tmp.path().join("KoboReader.sqlite-wal"));
    }
    let c = Connection::open(&db)?;
    c.pragma_update(None, "query_only", true)?;
    read_conn(&c)
}

fn read_conn(c: &Connection) -> Result<KoboDb> {
    let cc = cols(c, "content")?;
    let o = |set: &HashSet<String>, n: &str| if set.contains(n) { n.to_string() } else { "NULL".into() };
    let sql = format!(
        "SELECT ContentID, COALESCE(Title,''), COALESCE(Attribution,''), {}, {}, {}, {}, {} FROM content WHERE ContentType = 6",
        o(&cc, "___PercentRead"),
        o(&cc, "ReadStatus"),
        o(&cc, "DateLastRead"),
        o(&cc, "MimeType"),
        o(&cc, "___FileSize")
    );
    let mut s = c.prepare(&sql)?;
    let books = s
        .query_map([], |r| {
            Ok(KoboBook {
                content_id: r.get(0)?,
                title: r.get(1)?,
                attribution: r.get(2)?,
                percent: r.get::<_, Option<f64>>(3)?.unwrap_or(0.0),
                read_status: r.get::<_, Option<i64>>(4)?.unwrap_or(0),
                last_read: r.get::<_, Option<String>>(5)?.filter(|x| !x.is_empty()),
                mime: r.get(6)?,
                size: r.get(7)?,
            })
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let bc = cols(c, "Bookmark")?;
    if bc.is_empty() {
        return Ok(KoboDb { books, bookmarks: vec![] });
    }
    let vi = if cc.contains("VolumeIndex") { "(SELECT VolumeIndex FROM content c WHERE c.ContentID IN (b.ContentID, b.ContentID || '-1') AND c.ContentID <> b.VolumeID LIMIT 1)" } else { "NULL" };
    let sql = format!(
        "SELECT b.BookmarkID, b.VolumeID, COALESCE(b.ContentID,''), COALESCE(b.Text,''), COALESCE(b.Annotation,''), b.DateCreated, {}, {}, {}, {},
           (SELECT Title FROM content c WHERE c.ContentID IN (b.ContentID, b.ContentID || '-1') AND c.ContentID <> b.VolumeID LIMIT 1), {vi}, {}, {}, {}, {}
         FROM Bookmark b",
        o(&bc, "Type"),
        o(&bc, "ChapterProgress"),
        o(&bc, "Hidden"),
        o(&bc, "Color"),
        o(&bc, "StartContainerPath"),
        o(&bc, "StartOffset"),
        o(&bc, "EndContainerPath"),
        o(&bc, "EndOffset"),
    );
    let mut s = c.prepare(&sql)?;
    let bookmarks = s
        .query_map([], |r| {
            let text: String = r.get(3)?;
            let annotation: String = r.get(4)?;
            let kind: Option<String> = r.get(6)?;
            let kind = kind.filter(|k| !k.is_empty()).unwrap_or_else(|| {
                if text.trim().is_empty() {
                    "dogear".into()
                } else if annotation.trim().is_empty() {
                    "highlight".into()
                } else {
                    "note".into()
                }
            });
            let hidden: Option<rusqlite::types::Value> = r.get(8)?;
            let hidden = match hidden {
                Some(rusqlite::types::Value::Integer(i)) => i != 0,
                Some(rusqlite::types::Value::Text(t)) => t == "true" || t == "1",
                _ => false,
            };
            Ok(KoboBookmark {
                id: r.get(0)?,
                volume_id: r.get(1)?,
                content_id: r.get(2)?,
                text,
                annotation,
                created: r.get(5)?,
                kind,
                chapter_progress: r.get(7)?,
                hidden,
                color: r.get(9)?,
                chapter: r.get::<_, Option<String>>(10)?.filter(|x| !x.is_empty()),
                chapter_index: r.get(11)?,
                start_path: r.get::<_, Option<String>>(12)?.unwrap_or_default(),
                start_offset: r.get(13)?,
                end_path: r.get::<_, Option<String>>(14)?.unwrap_or_default(),
                end_offset: r.get(15)?,
            })
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(KoboDb { books, bookmarks })
}

/// Kobo dates: `2023-04-05T12:34:56Z`, `2023-04-05T12:34:56.000`, `2023-04-05 12:34:56` → unix ms (UTC).
pub fn date_ms(s: &str) -> Option<i64> {
    let n: Vec<i64> = s.split(|c: char| !c.is_ascii_digit()).filter(|x| !x.is_empty()).take(6).map(|x| x.parse().unwrap_or(0)).collect();
    if n.len() < 3 || n[0] < 1990 {
        return None;
    }
    let g = |i: usize| n.get(i).copied().unwrap_or(0);
    crate::kindle::civil_ms(g(0), g(1), g(2), g(3), g(4), g(5))
}

/// Kobo highlight colour index (newer firmware) → our highlight colour name.
pub fn color_name(c: Option<i64>) -> Option<String> {
    Some(match c? {
        0 => "yellow",
        1 => "pink",
        2 => "blue",
        3 => "green",
        _ => return None,
    }
    .into())
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// The columns of the real schema that we read (and a few we don't), with
    /// the real types: Kobo declares ContentType TEXT.
    pub fn fake_db(root: &Path, with_new_cols: bool) {
        std::fs::create_dir_all(root.join(".kobo")).unwrap();
        let c = Connection::open(root.join(".kobo/KoboReader.sqlite")).unwrap();
        let extra = if with_new_cols { ", Type TEXT, Color INTEGER" } else { "" };
        c.execute_batch(&format!(
            "CREATE TABLE content (ContentID TEXT NOT NULL, ContentType TEXT NOT NULL, MimeType TEXT NOT NULL, BookID TEXT, BookTitle TEXT, ImageId TEXT,
               Title TEXT COLLATE NOCASE, Attribution TEXT COLLATE NOCASE, Description TEXT, DateCreated TEXT, ShortCoverKey TEXT, adobe_location TEXT,
               Publisher TEXT, IsEncrypted BOOL, DateLastRead TEXT, FirstTimeReading BOOL, ChapterIDBookmarked TEXT, ParagraphBookmarked INTEGER,
               BookmarkWordOffset INTEGER, NumShortcovers INTEGER, VolumeIndex INTEGER, ___NumPages INTEGER, ReadStatus INTEGER, ___SyncTime TEXT,
               ___UserID TEXT NOT NULL, PublicationId TEXT, ___FileOffset INTEGER, ___FileSize INTEGER, ___PercentRead INTEGER, ___ExpirationStatus INTEGER,
               PRIMARY KEY (ContentID));
             CREATE TABLE Bookmark (BookmarkID TEXT NOT NULL, VolumeID TEXT NOT NULL, ContentID TEXT NOT NULL, StartContainerPath TEXT NOT NULL,
               StartContainerChildIndex INTEGER NOT NULL, StartOffset INTEGER NOT NULL, EndContainerPath TEXT NOT NULL, EndContainerChildIndex INTEGER NOT NULL,
               EndOffset INTEGER NOT NULL, Text TEXT, Annotation TEXT, ExtraAnnotationData BLOB, DateCreated TEXT, ChapterProgress REAL NOT NULL DEFAULT 0,
               Hidden BOOL NOT NULL DEFAULT 0, Version TEXT, DateModified TEXT, Creator TEXT, UUID TEXT, UserID TEXT, SyncTime TEXT, Published BIT DEFAULT false{extra},
               PRIMARY KEY (BookmarkID));"
        ))
        .unwrap();
        let book = |cid: &str, title: &str, attr: &str, pct: i64, st: i64, last: &str| {
            c.execute(
                "INSERT INTO content(ContentID, ContentType, MimeType, Title, Attribution, ___UserID, ___PercentRead, ReadStatus, DateLastRead, ___FileSize, VolumeIndex)
                 VALUES(?1, '6', 'application/x-kobo-epub+zip', ?2, ?3, 'u', ?4, ?5, ?6, 1234, -1)",
                rusqlite::params![cid, title, attr, pct, st, last],
            )
            .unwrap();
        };
        book("file:///mnt/onboard/Bookshelf/三体 - 刘慈欣.kepub.epub", "三体", "刘慈欣", 45, 1, "2026-12-01T10:00:00Z");
        book("file:///mnt/onboard/Other/Dune.epub", "Dune", "Frank Herbert", 100, 2, "2026-11-01T10:00:00.000");
        book("4c2f0e3a-0000-4000-8000-000000000001", "Store Book", "Ann Author & Bob Writer", 10, 1, "");
        book("file:///mnt/onboard/Gone.epub", "Gone", "Nobody", 0, 0, "");
        // a chapter row (ContentType 9) so bookmarks get a chapter title
        c.execute(
            "INSERT INTO content(ContentID, ContentType, MimeType, Title, ___UserID, VolumeIndex) VALUES('file:///mnt/onboard/Bookshelf/三体 - 刘慈欣.kepub.epub!!ch1.xhtml-1', '9', 'application/xhtml+xml', '第一章 科学边界', 'u', 3)",
            [],
        )
        .unwrap();
        let bm = |id: &str, vol: &str, cid: &str, text: Option<&str>, ann: Option<&str>, hidden: i64| {
            c.execute(
                "INSERT INTO Bookmark(BookmarkID, VolumeID, ContentID, StartContainerPath, StartContainerChildIndex, StartOffset, EndContainerPath, EndContainerChildIndex, EndOffset, Text, Annotation, DateCreated, ChapterProgress, Hidden)
                 VALUES(?1, ?2, ?3, 'span#kobo\\.1\\.1', 0, 0, 'span#kobo\\.1\\.2', 0, 5, ?4, ?5, '2026-12-02T08:30:00Z', 0.25, ?6)",
                rusqlite::params![id, vol, cid, text, ann, hidden],
            )
            .unwrap();
        };
        let santi = "file:///mnt/onboard/Bookshelf/三体 - 刘慈欣.kepub.epub";
        bm("bm-1", santi, &format!("{santi}!!ch1.xhtml"), Some("给岁月以文明"), None, 0);
        bm("bm-2", santi, &format!("{santi}!!ch1.xhtml"), Some("弱小和无知不是生存的障碍"), Some("傲慢才是"), 0);
        bm("bm-3", santi, &format!("{santi}!!ch2.xhtml"), None, None, 0);
        bm("bm-4", santi, &format!("{santi}!!ch2.xhtml"), Some("deleted"), None, 1);
        bm("bm-5", "file:///mnt/onboard/Other/Dune.epub", "file:///mnt/onboard/Other/Dune.epub!!c.html", Some("Fear is the mind-killer."), None, 0);
        if with_new_cols {
            c.execute("UPDATE Bookmark SET Type='highlight', Color=2 WHERE BookmarkID='bm-1'", []).unwrap();
        }
    }

    #[test]
    fn version_file() {
        let v = parse_version("N418310012345,4.1.15,4.38.21908,4.1.15,4.1.15,00000000-0000-0000-0000-000000000376\n");
        assert_eq!(v, Version { serial: Some("N418310012345".into()), firmware: Some("4.38.21908".into()), model: Some("Kobo Clara HD".into()) });
        let v = parse_version("N0000,3.0,4.1.1,x,y,00000000-0000-0000-0000-000000000999");
        assert_eq!((v.serial.as_deref(), v.model), (Some("N0000"), None));
        assert_eq!(parse_version(""), Version::default());
    }

    #[test]
    fn database_both_schemas() {
        for new_cols in [false, true] {
            let t = tempfile::tempdir().unwrap();
            fake_db(t.path(), new_cols);
            let db = read_db(t.path()).unwrap();
            assert_eq!(db.books.len(), 4);
            let s = db.books.iter().find(|b| b.title == "三体").unwrap();
            assert_eq!((s.percent, s.read_status, s.last_read.as_deref()), (45.0, 1, Some("2026-12-01T10:00:00Z")));
            assert_eq!(content_path(&s.content_id).as_deref(), Some("Bookshelf/三体 - 刘慈欣.kepub.epub"));
            assert_eq!(db.bookmarks.len(), 5);
            let b1 = db.bookmarks.iter().find(|b| b.id == "bm-1").unwrap();
            assert_eq!((b1.kind.as_str(), b1.chapter.as_deref(), b1.chapter_index, b1.chapter_progress), ("highlight", Some("第一章 科学边界"), Some(3), Some(0.25)));
            assert_eq!(b1.color, if new_cols { Some(2) } else { None });
            let b2 = db.bookmarks.iter().find(|b| b.id == "bm-2").unwrap();
            assert_eq!((b2.kind.as_str(), b2.annotation.as_str()), ("note", "傲慢才是"));
            assert_eq!(db.bookmarks.iter().find(|b| b.id == "bm-3").unwrap().kind, "dogear");
            assert!(db.bookmarks.iter().find(|b| b.id == "bm-4").unwrap().hidden);
            // the device file is unchanged (read from a copy, no journal left behind)
            assert!(!t.path().join(".kobo/KoboReader.sqlite-journal").exists());
        }
    }

    #[test]
    fn helpers() {
        assert_eq!(content_path("file:///mnt/onboard/a/b.kepub.epub!!x.html"), Some("a/b.kepub.epub".into()));
        assert_eq!(content_path("file:///mnt/sd/a.epub"), None);
        assert_eq!(split_authors("Ann Author & Bob Writer"), vec!["Ann Author", "Bob Writer"]);
        assert_eq!(split_authors(""), Vec::<String>::new());
        assert_eq!(date_ms("2000-03-01T00:00:00Z"), Some(951_868_800_000));
        assert_eq!(date_ms("2026-12-02T08:30:00.000"), date_ms("2026-12-02 08:30:00"));
        assert_eq!(date_ms(""), None);
        assert_eq!(color_name(Some(2)).as_deref(), Some("blue"));
    }
}
