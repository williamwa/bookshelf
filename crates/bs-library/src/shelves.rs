//! Shelves (F-207): ordered manual lists and smart shelves (a saved query in
//! the [`bs_calibre::query`] language). Rows live in `shelf` / `shelf_book`
//! (schema v1, `position`/`builtin` from the F-207 migration).
//!
//! * A manual list holds books in `shelf_book.position` order; a book can be
//!   on any number of lists. Removing a book from the library (trash) keeps
//!   the link, so a restore puts it back on its lists; listings skip
//!   trashed books.
//! * Smart shelves store only the query; the app evaluates it against the
//!   in-memory index.
//! * Deleting a shelf is a tombstone (`deleted = 1`, links dropped).
//! * Built-in smart shelves ([`BUILTINS`]) are seeded once per library
//!   (meta `shelves_seeded`); the user may rename, edit or delete them and
//!   they do not come back.

use anyhow::{bail, Result};
use rusqlite::{params, Connection, OptionalExtension};
use serde::Serialize;

use crate::{new_uuid, now_ms, Library};

/// (key, default name, query)
pub const BUILTINS: &[(&str, &str, &str)] = &[
    ("recent", "最近添加", "added:<30d"),
    ("reading", "在读", "status:reading"),
    ("unread", "未读", "status:unread"),
    ("nocover", "无封面", "cover:false"),
    ("nometa", "缺少元数据", "author:false OR author:=unknown OR author:=未知 OR (tag:false AND publisher:false)"),
];

#[derive(Clone, Debug, Serialize, PartialEq)]
pub struct ShelfInfo {
    pub id: i64,
    pub uuid: String,
    pub name: String,
    /// "manual" | "smart"
    pub kind: String,
    pub query: Option<String>,
    pub position: i64,
    pub builtin: Option<String>,
    /// Manual lists: number of (non-trashed) books. Smart shelves: 0 (the
    /// app counts against its index).
    pub count: i64,
    /// Shelves migrated from a Calibre saved search / virtual library.
    pub calibre: Option<CalibreOrigin>,
}

/// Where a migrated smart shelf came from (schema-free: derived from
/// `calibre_shelf` and a fresh run of the converter).
#[derive(Clone, Debug, Serialize, PartialEq)]
pub struct CalibreOrigin {
    /// "saved_search" | "virtual_library"
    pub kind: String,
    pub name: String,
    /// The Calibre expression as migrated.
    pub query: String,
    /// Our translation of it.
    pub converted: String,
    /// Dropped parts ("part: E:CQ_…" reason code); the shelf shows more books than in Calibre.
    pub unsupported: Vec<String>,
    /// Approximated parts.
    pub approx: Vec<String>,
    /// The shelf query differs from the translation (edited since).
    pub edited: bool,
}

/// Calibre origin of every migrated shelf, by shelf id.
fn calibre_origins(c: &Connection) -> Result<std::collections::HashMap<i64, CalibreOrigin>> {
    use bs_calibre::calibre_query::{convert, ConvertCtx};
    use std::collections::HashMap;
    let rows: Vec<(i64, String, String, String, String, Option<String>)> = {
        let mut st = c.prepare("SELECT cs.shelf_id, cs.library_uuid, cs.kind, cs.name, cs.query, s.query FROM calibre_shelf cs JOIN shelf s ON s.id=cs.shelf_id WHERE s.deleted=0")?;
        let v = st.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?)))?.collect::<rusqlite::Result<_>>()?;
        v
    };
    let mut out = HashMap::new();
    if rows.is_empty() {
        return Ok(out);
    }
    // per Calibre library: its searches, virtual libraries and migrated columns
    let mut libs: HashMap<String, (Vec<(String, String)>, Vec<(String, String)>, Vec<(String, String)>)> = HashMap::new();
    for (_, lib, kind, name, q, _) in &rows {
        let e = libs.entry(lib.clone()).or_default();
        if kind == "virtual_library" { e.1.push((name.clone(), q.clone())) } else { e.0.push((name.clone(), q.clone())) }
    }
    {
        let mut st = c.prepare("SELECT key, json_extract(config, '$.calibre.library'), json_extract(config, '$.calibre.label') FROM custom_field WHERE deleted=0 AND json_extract(config, '$.calibre.label') IS NOT NULL")?;
        let v: Vec<(String, Option<String>, String)> = st.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?.collect::<rusqlite::Result<_>>()?;
        for (key, lib, label) in v {
            if let Some(e) = lib.and_then(|l| libs.get_mut(&l)) {
                e.2.push((label, key));
            }
        }
    }
    for (id, lib, kind, name, q, ours) in rows {
        let (ss, vls, cols) = &libs[&lib];
        let conv = convert(&q, ConvertCtx { searches: ss, vls, custom: Some(cols) });
        let f = |v: &[bs_calibre::calibre_query::Issue]| v.iter().map(|i| format!("{}: {}", i.part, i.reason)).collect();
        out.insert(id, CalibreOrigin { edited: ours.as_deref().unwrap_or("") != conv.query, unsupported: f(&conv.unsupported), approx: f(&conv.approx), converted: conv.query, kind, name, query: q });
    }
    Ok(out)
}

fn seed(c: &Connection, device: &str) -> Result<()> {
    let done: Option<String> = c.query_row("SELECT value FROM meta WHERE key='shelves_seeded'", [], |r| r.get(0)).optional()?;
    if done.is_some() {
        return Ok(());
    }
    let now = now_ms();
    let base: i64 = c.query_row("SELECT COALESCE(MAX(position), -1) + 1 FROM shelf WHERE deleted=0", [], |r| r.get(0))?;
    for (i, (key, name, q)) in BUILTINS.iter().enumerate() {
        c.execute(
            "INSERT INTO shelf(uuid, name, kind, query, updated_at, origin_device, position, builtin) VALUES(?1,?2,'smart',?3,?4,?5,?6,?7)",
            params![new_uuid(), name, q, now, device, base + i as i64, key],
        )?;
    }
    c.execute("INSERT OR REPLACE INTO meta(key, value) VALUES('shelves_seeded', '1')", [])?;
    Ok(())
}

fn live(c: &Connection, id: i64) -> Result<String> {
    match c.query_row("SELECT kind FROM shelf WHERE id=?1 AND deleted=0", [id], |r| r.get::<_, String>(0)).optional()? {
        Some(k) => Ok(k),
        None => bail!("E:SHELF_NOT_FOUND"),
    }
}

fn manual(c: &Connection, id: i64) -> Result<()> {
    if live(c, id)? != "manual" {
        bail!("E:SMART_SHELF_FIXED");
    }
    Ok(())
}

fn touch(c: &Connection, id: i64) -> Result<()> {
    c.execute("UPDATE shelf SET updated_at=?2 WHERE id=?1", params![id, now_ms()])?;
    Ok(())
}

impl Library {
    /// All shelves in sidebar order (seeds the built-ins on first use).
    pub fn shelves(&self) -> Result<Vec<ShelfInfo>> {
        let mut c = self.conn();
        let tx = c.transaction()?;
        seed(&tx, self.device())?;
        tx.commit()?;
        let mut st = c.prepare(
            "SELECT s.id, s.uuid, s.name, s.kind, s.query, s.position, s.builtin,
                    (SELECT COUNT(*) FROM shelf_book sb JOIN book b ON b.id=sb.book_id WHERE sb.shelf_id=s.id AND b.deleted=0)
             FROM shelf s WHERE s.deleted=0 ORDER BY s.position, s.id",
        )?;
        let rows = st.query_map([], |r| {
            Ok(ShelfInfo {
                id: r.get(0)?,
                uuid: r.get(1)?,
                name: r.get(2)?,
                kind: r.get(3)?,
                query: r.get(4)?,
                position: r.get(5)?,
                builtin: r.get(6)?,
                count: r.get(7)?,
                calibre: None,
            })
        })?;
        let mut v: Vec<ShelfInfo> = rows.collect::<rusqlite::Result<_>>()?;
        let mut origins = calibre_origins(&c)?;
        for s in &mut v {
            s.calibre = origins.remove(&s.id);
        }
        Ok(v)
    }

    /// New shelf at the end of the sidebar. `kind` = "manual" | "smart".
    pub fn shelf_create(&self, name: &str, kind: &str, query: Option<&str>) -> Result<i64> {
        let name = name.trim();
        if name.is_empty() {
            bail!("E:NAME_EMPTY");
        }
        if !matches!(kind, "manual" | "smart") {
            bail!("E:SHELF_KIND_UNKNOWN|{}", serde_json::json!({"kind": kind}));
        }
        let c = self.conn();
        let pos: i64 = c.query_row("SELECT COALESCE(MAX(position), -1) + 1 FROM shelf WHERE deleted=0", [], |r| r.get(0))?;
        let q = if kind == "smart" { Some(query.unwrap_or("").trim().to_string()) } else { None };
        c.execute(
            "INSERT INTO shelf(uuid, name, kind, query, updated_at, origin_device, position) VALUES(?1,?2,?3,?4,?5,?6,?7)",
            params![new_uuid(), name, kind, q, now_ms(), self.device(), pos],
        )?;
        Ok(c.last_insert_rowid())
    }

    /// Rename and/or change a smart shelf's query (`None` = unchanged).
    pub fn shelf_update(&self, id: i64, name: Option<&str>, query: Option<&str>) -> Result<()> {
        let c = self.conn();
        let kind = live(&c, id)?;
        if let Some(n) = name {
            let n = n.trim();
            if n.is_empty() {
                bail!("E:NAME_EMPTY");
            }
            c.execute("UPDATE shelf SET name=?2 WHERE id=?1", params![id, n])?;
        }
        if let Some(q) = query {
            if kind != "smart" {
                bail!("E:SHELF_NO_QUERY");
            }
            c.execute("UPDATE shelf SET query=?2 WHERE id=?1", params![id, q.trim()])?;
        }
        touch(&c, id)
    }

    pub fn shelf_delete(&self, id: i64) -> Result<()> {
        let mut c = self.conn();
        let tx = c.transaction()?;
        live(&tx, id)?;
        tx.execute("DELETE FROM shelf_book WHERE shelf_id=?1", [id])?;
        tx.execute("UPDATE shelf SET deleted=1, updated_at=?2 WHERE id=?1", params![id, now_ms()])?;
        tx.commit()?;
        Ok(())
    }

    /// Sidebar order: `ids` first, in this order; others keep theirs after.
    pub fn shelves_order(&self, ids: &[i64]) -> Result<()> {
        let mut c = self.conn();
        let tx = c.transaction()?;
        let all: Vec<i64> = {
            let mut st = tx.prepare("SELECT id FROM shelf WHERE deleted=0 ORDER BY position, id")?;
            let v = st.query_map([], |r| r.get(0))?.collect::<rusqlite::Result<_>>()?;
            v
        };
        let mut order: Vec<i64> = ids.iter().copied().filter(|i| all.contains(i)).collect();
        order.extend(all.iter().filter(|i| !ids.contains(i)));
        for (p, id) in order.iter().enumerate() {
            tx.execute("UPDATE shelf SET position=?2 WHERE id=?1", params![id, p as i64])?;
        }
        tx.commit()?;
        Ok(())
    }

    /// Append `books` (in order, skipping ones already on the list).
    /// Returns how many were added.
    pub fn shelf_add(&self, id: i64, books: &[i64]) -> Result<usize> {
        let mut c = self.conn();
        let tx = c.transaction()?;
        manual(&tx, id)?;
        let mut pos: i64 = tx.query_row("SELECT COALESCE(MAX(position), -1) + 1 FROM shelf_book WHERE shelf_id=?1", [id], |r| r.get(0))?;
        let now = now_ms();
        let mut n = 0;
        for b in books {
            let ok: bool = tx.query_row("SELECT EXISTS(SELECT 1 FROM book WHERE id=?1)", [b], |r| r.get(0))?;
            if !ok {
                continue;
            }
            let k = tx.execute("INSERT OR IGNORE INTO shelf_book(shelf_id, book_id, position, added_at) VALUES(?1,?2,?3,?4)", params![id, b, pos, now])?;
            if k > 0 {
                pos += 1;
                n += 1;
            }
        }
        touch(&tx, id)?;
        tx.commit()?;
        Ok(n)
    }

    pub fn shelf_remove(&self, id: i64, books: &[i64]) -> Result<usize> {
        let mut c = self.conn();
        let tx = c.transaction()?;
        manual(&tx, id)?;
        let mut n = 0;
        for b in books {
            n += tx.execute("DELETE FROM shelf_book WHERE shelf_id=?1 AND book_id=?2", params![id, b])?;
        }
        touch(&tx, id)?;
        tx.commit()?;
        Ok(n)
    }

    /// New order of the list: `books` first (in this order), the rest keep
    /// their relative order after them.
    pub fn shelf_reorder(&self, id: i64, books: &[i64]) -> Result<()> {
        let mut c = self.conn();
        let tx = c.transaction()?;
        manual(&tx, id)?;
        let cur = list(&tx, id, true)?;
        let mut order: Vec<i64> = books.iter().copied().filter(|b| cur.contains(b)).collect();
        order.dedup();
        order.extend(cur.iter().filter(|b| !books.contains(b)));
        for (p, b) in order.iter().enumerate() {
            tx.execute("UPDATE shelf_book SET position=?3 WHERE shelf_id=?1 AND book_id=?2", params![id, b, p as i64])?;
        }
        touch(&tx, id)?;
        tx.commit()?;
        Ok(())
    }

    /// Book ids of a manual list in list order (trashed books skipped).
    pub fn shelf_books(&self, id: i64) -> Result<Vec<i64>> {
        let c = self.conn();
        manual(&c, id)?;
        list(&c, id, false)
    }

    /// Manual lists containing `book`.
    pub fn book_shelves(&self, book: i64) -> Result<Vec<i64>> {
        let c = self.conn();
        let mut st = c.prepare("SELECT sb.shelf_id FROM shelf_book sb JOIN shelf s ON s.id=sb.shelf_id WHERE sb.book_id=?1 AND s.deleted=0 ORDER BY s.position")?;
        let v = st.query_map([book], |r| r.get(0))?.collect::<rusqlite::Result<_>>()?;
        Ok(v)
    }
}

fn list(c: &Connection, id: i64, with_trashed: bool) -> Result<Vec<i64>> {
    let sql = if with_trashed {
        "SELECT book_id FROM shelf_book WHERE shelf_id=?1 ORDER BY position, added_at, book_id"
    } else {
        "SELECT sb.book_id FROM shelf_book sb JOIN book b ON b.id=sb.book_id WHERE sb.shelf_id=?1 AND b.deleted=0 ORDER BY sb.position, sb.added_at, sb.book_id"
    };
    let mut st = c.prepare(sql)?;
    let v = st.query_map([id], |r| r.get(0))?.collect::<rusqlite::Result<_>>()?;
    Ok(v)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Options;

    fn lib_with_books(n: i64) -> (tempfile::TempDir, Library) {
        let d = tempfile::tempdir().unwrap();
        let lib = Library::create(&d.path().join("lib"), Options::default()).unwrap();
        {
            let c = lib.conn();
            for i in 1..=n {
                c.execute(
                    "INSERT INTO book(id, uuid, short_id, path, title, title_sort, added_at, modified_at, updated_at) VALUES(?1,?2,?3,'p',?4,?4,0,0,0)",
                    params![i, format!("u{i}"), format!("s{i}"), format!("B{i}")],
                )
                .unwrap();
            }
        }
        (d, lib)
    }

    #[test]
    fn builtins_seeded_once() {
        let (_d, lib) = lib_with_books(0);
        let s = lib.shelves().unwrap();
        assert_eq!(s.len(), BUILTINS.len());
        assert!(s.iter().all(|x| x.kind == "smart" && x.builtin.is_some()));
        assert_eq!(s[0].builtin.as_deref(), Some("recent"));
        // a deleted built-in stays deleted
        lib.shelf_delete(s[0].id).unwrap();
        assert_eq!(lib.shelves().unwrap().len(), BUILTINS.len() - 1);
        // every built-in query parses
        for (_, _, q) in BUILTINS {
            bs_calibre::query::parse(q).unwrap();
        }
    }

    #[test]
    fn manual_lists() {
        let (_d, lib) = lib_with_books(5);
        let a = lib.shelf_create("  待读 ", "manual", None).unwrap();
        let b = lib.shelf_create("Favourites", "manual", None).unwrap();
        assert_eq!(lib.shelf_add(a, &[3, 1, 2, 3, 99]).unwrap(), 3, "dups and unknown ids skipped");
        assert_eq!(lib.shelf_add(a, &[1, 4]).unwrap(), 1);
        assert_eq!(lib.shelf_books(a).unwrap(), vec![3, 1, 2, 4]);
        lib.shelf_add(b, &[1]).unwrap();
        assert_eq!(lib.book_shelves(1).unwrap(), vec![a, b]);
        lib.shelf_reorder(a, &[4, 2]).unwrap();
        assert_eq!(lib.shelf_books(a).unwrap(), vec![4, 2, 3, 1]);
        assert_eq!(lib.shelf_remove(a, &[2, 5]).unwrap(), 1);
        assert_eq!(lib.shelf_books(a).unwrap(), vec![4, 3, 1]);
        // trashed books are hidden but keep their place
        lib.conn().execute("UPDATE book SET deleted=1 WHERE id=3", []).unwrap();
        assert_eq!(lib.shelf_books(a).unwrap(), vec![4, 1]);
        let info = lib.shelves().unwrap().into_iter().find(|s| s.id == a).unwrap();
        assert_eq!((info.name.as_str(), info.count), ("待读", 2));
        lib.conn().execute("UPDATE book SET deleted=0 WHERE id=3", []).unwrap();
        assert_eq!(lib.shelf_books(a).unwrap(), vec![4, 3, 1]);
        // delete
        lib.shelf_delete(a).unwrap();
        assert!(lib.shelf_books(a).is_err());
        assert_eq!(lib.book_shelves(1).unwrap(), vec![b]);
        assert!(lib.shelf_create(" ", "manual", None).is_err());
    }

    #[test]
    fn smart_shelves_and_order() {
        let (_d, lib) = lib_with_books(2);
        let n0 = lib.shelves().unwrap().len();
        let s = lib.shelf_create("科幻", "smart", Some("tag:科幻 OR tag:sf")).unwrap();
        assert!(lib.shelf_add(s, &[1]).is_err(), "smart shelves hold no links");
        lib.shelf_update(s, Some("SF"), Some("tag:sf")).unwrap();
        let all = lib.shelves().unwrap();
        assert_eq!(all.len(), n0 + 1);
        let x = all.last().unwrap();
        assert_eq!((x.name.as_str(), x.query.as_deref()), ("SF", Some("tag:sf")));
        let m = lib.shelf_create("L", "manual", None).unwrap();
        assert!(lib.shelf_update(m, None, Some("x")).is_err());
        lib.shelves_order(&[m, s]).unwrap();
        let ids: Vec<i64> = lib.shelves().unwrap().iter().map(|x| x.id).collect();
        assert_eq!(&ids[..2], &[m, s]);
    }

    #[test]
    fn migration_upgrades_v1() {
        let mut c = Connection::open_in_memory().unwrap();
        c.execute_batch(crate::schema::MIGRATIONS[0]).unwrap();
        c.pragma_update(None, "user_version", 1).unwrap();
        c.execute("INSERT INTO shelf(uuid, name, updated_at) VALUES('x','old',0)", []).unwrap();
        crate::schema::migrate(&mut c).unwrap();
        let (p, b): (i64, Option<String>) = c.query_row("SELECT position, builtin FROM shelf", [], |r| Ok((r.get(0)?, r.get(1)?))).unwrap();
        assert_eq!((p, b), (0, None));
    }
}
