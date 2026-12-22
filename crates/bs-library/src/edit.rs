//! Metadata edits with undo/redo, trash, and "整理文件名" (tidy).
//!
//! Every user action is one `edit_log` group of field-level before/after
//! entries. Undo applies the newest non-undone group's `before` values in
//! reverse; redo re-applies the oldest undone group. A new edit clears the
//! redo stack. Trash/restore/rename are logged the same way, so "undo" after
//! deleting a book restores it.
//!
//! Disk-touching operations update the DB first and then move files; the
//! recovery in `Library::open` finishes a move the DB already describes.

use std::path::Path;

use anyhow::{bail, Context, Result};
use rusqlite::{params, Connection, OptionalExtension, Transaction};
use sha2::Digest;
use serde_json::{json, Map, Value};

use crate::import::title_sort;
use crate::{fsx, now_ms, opf, read_book, sanitize, Library, BOOKS, TRASH};

pub const FIELDS: &[&str] = &[
    "title", "title_sort", "author_sort", "authors", "series", "tags", "languages", "identifiers", "publisher", "pubdate", "description", "rating",
];

// ------------------------------------------------------------------ link setters

fn upsert_named(tx: &Transaction, table: &str, name: &str, sort: Option<&str>, device: &str, now: i64) -> Result<i64> {
    let id: Option<i64> = tx.query_row(&format!("SELECT id FROM {table} WHERE name=?"), [name], |r| r.get(0)).optional()?;
    if let Some(id) = id {
        return Ok(id);
    }
    match sort {
        Some(s) => tx.execute(
            &format!("INSERT INTO {table}(uuid, name, sort_name, updated_at, origin_device) VALUES (?1, ?2, ?3, ?4, ?5)"),
            params![crate::new_uuid(), name, s, now, device],
        )?,
        None => tx.execute(
            &format!("INSERT INTO {table}(uuid, name, updated_at, origin_device) VALUES (?1, ?2, ?3, ?4)"),
            params![crate::new_uuid(), name, now, device],
        )?,
    };
    Ok(tx.last_insert_rowid())
}

fn clean_list(v: &[String]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for s in v {
        let s = s.trim();
        if !s.is_empty() && !out.iter().any(|x| x == s) {
            out.push(s.to_string());
        }
    }
    out
}

pub(crate) fn set_authors(tx: &Transaction, id: i64, names: &[String], device: &str, now: i64) -> Result<()> {
    tx.execute("DELETE FROM book_author WHERE book_id=? AND role='aut'", [id])?;
    for (i, a) in clean_list(names).iter().enumerate() {
        let aid = upsert_named(tx, "author", a, Some(&bs_calibre::folder::author_sort(a)), device, now)?;
        tx.execute("INSERT OR IGNORE INTO book_author(book_id, author_id, role, position) VALUES (?1, ?2, 'aut', ?3)", params![id, aid, i as i64])?;
    }
    Ok(())
}

pub(crate) fn set_series(tx: &Transaction, id: i64, series: &[(String, f64)], device: &str, now: i64) -> Result<()> {
    tx.execute("DELETE FROM book_series WHERE book_id=?", [id])?;
    for (i, (s, idx)) in series.iter().enumerate() {
        let s = s.trim();
        if s.is_empty() {
            continue;
        }
        let sid = upsert_named(tx, "series", s, Some(&title_sort(s)), device, now)?;
        tx.execute("INSERT OR IGNORE INTO book_series(book_id, series_id, series_index, position) VALUES (?1, ?2, ?3, ?4)", params![id, sid, idx, i as i64])?;
    }
    Ok(())
}

pub(crate) fn set_tags(tx: &Transaction, id: i64, tags: &[String], device: &str, now: i64) -> Result<()> {
    tx.execute("DELETE FROM book_tag WHERE book_id=?", [id])?;
    for (i, t) in clean_list(tags).iter().enumerate() {
        let tid = upsert_named(tx, "tag", t, None, device, now)?;
        tx.execute("INSERT OR IGNORE INTO book_tag(book_id, tag_id, position) VALUES (?1, ?2, ?3)", params![id, tid, i as i64])?;
    }
    Ok(())
}

pub(crate) fn set_languages(tx: &Transaction, id: i64, langs: &[String]) -> Result<()> {
    tx.execute("DELETE FROM book_language WHERE book_id=?", [id])?;
    for (i, l) in clean_list(langs).iter().enumerate() {
        tx.execute("INSERT OR IGNORE INTO book_language(book_id, lang, position) VALUES (?1, ?2, ?3)", params![id, l, i as i64])?;
    }
    Ok(())
}

pub(crate) fn set_identifiers(tx: &Transaction, id: i64, ids: &[(String, String)]) -> Result<()> {
    tx.execute("DELETE FROM identifier WHERE book_id=?", [id])?;
    for (k, v) in ids {
        let (k, v) = (k.trim().to_lowercase(), v.trim());
        if !k.is_empty() && !v.is_empty() {
            tx.execute("INSERT OR REPLACE INTO identifier(book_id, scheme, value) VALUES (?1, ?2, ?3)", params![id, k, v])?;
        }
    }
    Ok(())
}

// ------------------------------------------------------------------ field get/set as JSON

fn str_list(v: &Value) -> Result<Vec<String>> {
    match v {
        Value::Null => Ok(vec![]),
        Value::String(s) => Ok(s.split(['&', ',', '，', '、']).map(|x| x.trim().to_string()).filter(|x| !x.is_empty()).collect()),
        Value::Array(a) => a.iter().map(|x| x.as_str().map(str::to_string).context("expected strings")).collect(),
        _ => bail!("expected a list of strings"),
    }
}

/// Current value of `field` as JSON (the shape `set_field` accepts).
pub(crate) fn get_field(c: &Connection, id: i64, field: &str) -> Result<Value> {
    let b = read_book(c, id)?;
    Ok(match field {
        "title" => json!(b.title),
        "title_sort" => json!(b.title_sort),
        "author_sort" => json!(b.author_sort),
        "authors" => json!(b.authors.iter().map(|a| &a.0).collect::<Vec<_>>()),
        "series" => json!(b.series.iter().map(|(n, i)| json!({"name": n, "index": i})).collect::<Vec<_>>()),
        "tags" => json!(b.tags),
        "languages" => json!(b.languages),
        "identifiers" => Value::Object(b.identifiers.into_iter().map(|(k, v)| (k, json!(v))).collect()),
        "publisher" => json!(b.publisher),
        "pubdate" => json!(b.pubdate),
        "description" => json!(b.description),
        "rating" => json!(b.rating),
        _ => bail!("unknown field {field}"),
    })
}

fn opt_str(v: &Value) -> Option<String> {
    v.as_str().map(str::trim).filter(|s| !s.is_empty()).map(str::to_string)
}

pub(crate) fn set_field(tx: &Transaction, id: i64, field: &str, v: &Value, device: &str, now: i64) -> Result<()> {
    let col = |c: &str, val: &dyn rusqlite::ToSql| -> Result<()> {
        tx.execute(&format!("UPDATE book SET {c}=? WHERE id=?"), params![val, id])?;
        Ok(())
    };
    match field {
        "title" => {
            let t = opt_str(v).context("title cannot be empty")?;
            col("title", &t)?
        }
        "title_sort" | "author_sort" => col(field, &v.as_str().unwrap_or("").trim().to_string())?,
        "publisher" | "description" => col(field, &opt_str(v))?,
        "pubdate" => {
            let d = match opt_str(v) {
                Some(s) => Some(bs_calibre::folder::norm_date(&s).with_context(|| format!("bad date {s}"))?),
                None => None,
            };
            col("pubdate", &d)?
        }
        "rating" => {
            let r = v.as_i64().or_else(|| v.as_f64().map(|f| f.round() as i64)).unwrap_or(0).clamp(0, 10);
            col("rating", &r)?
        }
        "authors" => set_authors(tx, id, &str_list(v)?, device, now)?,
        "tags" => set_tags(tx, id, &str_list(v)?, device, now)?,
        "languages" => set_languages(tx, id, &str_list(v)?)?,
        "series" => {
            let mut s = Vec::new();
            match v {
                Value::Null => {}
                Value::String(n) => s.push((n.clone(), 1.0)),
                Value::Array(a) => {
                    for x in a {
                        let name = x.get("name").and_then(Value::as_str).or(x.as_str()).context("series needs a name")?;
                        s.push((name.to_string(), x.get("index").and_then(Value::as_f64).unwrap_or(1.0)));
                    }
                }
                _ => bail!("series: expected [{{name, index}}]"),
            }
            set_series(tx, id, &s, device, now)?
        }
        "identifiers" => {
            let m = v.as_object().cloned().unwrap_or_default();
            let ids: Vec<(String, String)> = m.into_iter().filter_map(|(k, v)| v.as_str().map(|s| (k, s.to_string()))).collect();
            set_identifiers(tx, id, &ids)?
        }
        _ => bail!("unknown field {field}"),
    }
    Ok(())
}

// ------------------------------------------------------------------ log

pub(crate) fn next_grp(tx: &Transaction) -> Result<i64> {
    // Group ids must never be reused: the UI binds "Undo" toasts to a grp, so
    // take the max *before* dropping the redo stack (undone groups hold the top ids).
    let grp: i64 = tx.query_row("SELECT coalesce(max(grp), 0) + 1 FROM edit_log", [], |r| r.get(0))?;
    // a new action invalidates the redo stack
    tx.execute("DELETE FROM edit_log WHERE undone=1", [])?;
    Ok(grp)
}

pub(crate) fn log(tx: &Transaction, grp: i64, op: &str, book: i64, field: Option<&str>, before: &Value, after: &Value, state: &str) -> Result<()> {
    tx.execute(
        "INSERT INTO edit_log(grp, ts, op, book_id, field, before, after, state) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
        params![grp, now_ms(), op, book, field, before.to_string(), after.to_string(), state],
    )?;
    Ok(())
}

pub(crate) fn touch(tx: &Transaction, id: i64, now: i64) -> Result<()> {
    tx.execute("UPDATE book SET modified_at=?1, updated_at=?1 WHERE id=?2", params![now, id])?;
    Ok(())
}

#[derive(Clone, Debug, serde::Serialize)]
pub struct UndoInfo {
    pub grp: i64,
    pub op: String,
    pub books: Vec<i64>,
    pub fields: Vec<String>,
}

/// Batch edit of many books ([`Library::batch_edit`]).
#[derive(Clone, Debug, Default, serde::Deserialize)]
pub struct Batch {
    /// Fields set to the same value on every book (same shapes as `update_book`).
    #[serde(default)]
    pub set: Map<String, Value>,
    #[serde(default)]
    pub add_tags: Vec<String>,
    #[serde(default)]
    pub remove_tags: Vec<String>,
    /// Put every book in this series; the k-th book (in `ids` order) gets
    /// index `start + k * step`. An empty name removes the series.
    #[serde(default)]
    pub series: Option<SeriesRun>,
}

#[derive(Clone, Debug, serde::Deserialize)]
pub struct SeriesRun {
    pub name: String,
    #[serde(default = "one")]
    pub start: f64,
    #[serde(default = "one")]
    pub step: f64,
}

fn one() -> f64 {
    1.0
}

#[derive(Clone, Debug, serde::Serialize)]
pub struct TrashEntry {
    pub id: i64,
    pub title: String,
    pub authors: Vec<String>,
    pub deleted_at: i64,
    pub formats: Vec<String>,
    pub size: i64,
}

struct CoverChange {
    before: Value,
    after: Value,
    /// the book's `cover.jpg`
    dst: std::path::PathBuf,
}

/// Point the `cover` row at a logged state (`{"row": {w, h, source} | null}`).
fn set_cover_row(tx: &Transaction, id: i64, state: &Value, now: i64) -> Result<()> {
    match state["row"].as_object() {
        Some(r) => {
            tx.execute(
                "INSERT OR REPLACE INTO cover(book_id, name, sha256, w, h, source, updated_at) VALUES (?1, 'cover.jpg', ?2, ?3, ?4, ?5, ?6)",
                params![id, state["blob"].as_str(), r.get("w").and_then(Value::as_i64), r.get("h").and_then(Value::as_i64), r.get("source").and_then(Value::as_str), now],
            )?;
        }
        None => {
            tx.execute("DELETE FROM cover WHERE book_id=?", [id])?;
        }
    }
    Ok(())
}

#[derive(Clone, Debug, serde::Serialize, Default)]
pub struct History {
    pub can_undo: bool,
    pub can_redo: bool,
    pub undo: Option<UndoInfo>,
    pub redo: Option<UndoInfo>,
}

impl Library {
    pub(crate) fn write_opf(&self, ids: &[i64]) {
        for &id in ids {
            let c = self.conn();
            let Ok(b) = read_book(&c, id) else { continue };
            drop(c);
            let dir = self.root().join(if b.deleted { b.trash_path.clone().unwrap_or(b.path.clone()) } else { b.path.clone() });
            let _ = opf::write(&dir, &b);
        }
    }

    /// Set metadata fields of one book (`{"title": "...", "authors": [..]}`),
    /// recorded as one undoable action. Returns the group id, or `None` if
    /// nothing changed. Title/author edits never rename files (D4).
    pub fn update_book(&self, id: i64, fields: &Map<String, Value>) -> Result<Option<i64>> {
        self.update_book_cover(id, fields, None)
    }

    /// Replace a book's cover with an image (JPEG/PNG/GIF/WebP; stored as
    /// `cover.jpg`). One undoable action.
    pub fn set_cover(&self, id: i64, image: &[u8]) -> Result<Option<i64>> {
        self.update_book_cover(id, &Map::new(), Some(image))
    }

    /// [`Self::update_book`] plus an optional new cover image, all in one
    /// undo group. Either everything is applied or nothing (a bad field
    /// value or an unreadable image changes nothing).
    pub fn update_book_cover(&self, id: i64, fields: &Map<String, Value>, cover: Option<&[u8]>) -> Result<Option<i64>> {
        let now = now_ms();
        // the cover is prepared outside the transaction: blobs are content-addressed, so a
        // blob written for an edit that then fails is harmless (collected on the next open)
        let cover = match cover {
            Some(bytes) => Some(self.prepare_cover(id, bytes)?),
            None => None,
        };
        let mut c = self.conn();
        let tx = c.transaction()?;
        let grp = next_grp(&tx)?;
        let mut changed = self.apply_fields(&tx, grp, id, fields, now)?;
        if let Some(cv) = &cover {
            if cv.before["blob"] != cv.after["blob"] || cv.before["row"].is_null() {
                set_cover_row(&tx, id, &cv.after, now)?;
                log(&tx, grp, "cover", id, Some("cover"), &cv.before, &cv.after, "done")?;
                touch(&tx, id, now)?;
                changed += 1;
            }
        }
        if changed == 0 {
            return Ok(None); // rollback: also restores the redo stack
        }
        // the file goes in place before the commit; a failed commit puts the old one back
        let wrote = match &cover {
            Some(cv) if cv.before["blob"] != cv.after["blob"] || cv.before["row"].is_null() => {
                self.put_cover_file(&cv.dst, &cv.after)?;
                true
            }
            _ => false,
        };
        if let Err(x) = tx.commit() {
            if let (true, Some(cv)) = (wrote, &cover) {
                let _ = self.put_cover_file(&cv.dst, &cv.before);
            }
            return Err(x.into());
        }
        drop(c);
        self.write_opf(&[id]);
        Ok(Some(grp))
    }

    /// Edit many books as one undoable action (F-203 batch edit): the same
    /// field values on every book, tags added/removed, and/or a series with
    /// auto-incrementing index in `ids` order. All-or-nothing: an unknown or
    /// trashed book, or an invalid value, aborts the whole batch.
    pub fn batch_edit(&self, ids: &[i64], b: &Batch) -> Result<Option<i64>> {
        anyhow::ensure!(!(b.series.is_some() && b.set.contains_key("series")), "series given twice");
        for k in b.set.keys() {
            anyhow::ensure!(FIELDS.contains(&k.as_str()), "unknown field {k}");
        }
        let now = now_ms();
        let mut c = self.conn();
        let tx = c.transaction()?;
        let grp = next_grp(&tx)?;
        let mut changed = 0;
        let mut touched = Vec::new();
        let mut seen = std::collections::HashSet::new();
        for (k, &id) in ids.iter().enumerate() {
            if !seen.insert(id) {
                continue;
            }
            let mut f = b.set.clone();
            if !b.add_tags.is_empty() || !b.remove_tags.is_empty() {
                let mut tags = str_list(&get_field(&tx, id, "tags").with_context(|| format!("no such book {id}"))?)?;
                tags.retain(|t| !b.remove_tags.iter().any(|r| r.trim() == t));
                for a in &b.add_tags {
                    let a = a.trim();
                    if !a.is_empty() && !tags.iter().any(|t| t == a) {
                        tags.push(a.to_string());
                    }
                }
                f.insert("tags".into(), json!(tags));
            }
            if let Some(s) = &b.series {
                let name = s.name.trim();
                f.insert("series".into(), if name.is_empty() { Value::Null } else { json!([{"name": name, "index": s.start + s.step * k as f64}]) });
            }
            let n = self.apply_fields(&tx, grp, id, &f, now)?;
            if n > 0 {
                touched.push(id);
                changed += n;
            }
        }
        if changed == 0 {
            return Ok(None);
        }
        tx.commit()?;
        drop(c);
        self.write_opf(&touched);
        Ok(Some(grp))
    }

    /// Apply `fields` to one book inside `tx`, logging each change in group
    /// `grp`. Returns the number of fields that actually changed.
    fn apply_fields(&self, tx: &Transaction, grp: i64, id: i64, fields: &Map<String, Value>, now: i64) -> Result<usize> {
        let deleted: i64 = tx.query_row("SELECT deleted FROM book WHERE id=?", [id], |r| r.get(0)).optional()?.with_context(|| format!("no such book {id}"))?;
        anyhow::ensure!(deleted == 0, "book {id} is in the trash");
        for k in fields.keys() {
            anyhow::ensure!(FIELDS.contains(&k.as_str()), "unknown field {k}");
        }
        let mut changed = 0;
        let mut apply = |k: &str, v: &Value| -> Result<()> {
            let before = get_field(tx, id, k)?;
            set_field(tx, id, k, v, self.device(), now)?;
            let after = get_field(tx, id, k)?;
            if before != after {
                log(tx, grp, "set", id, Some(k), &before, &after, "done")?;
                changed += 1;
            }
            Ok(())
        };
        for (k, v) in fields {
            apply(k, v)?;
        }
        // derived sort keys follow unless given explicitly
        if fields.contains_key("title") && !fields.contains_key("title_sort") {
            let t: String = tx.query_row("SELECT title FROM book WHERE id=?", [id], |r| r.get(0))?;
            apply("title_sort", &json!(title_sort(&t)))?;
        }
        if fields.contains_key("authors") && !fields.contains_key("author_sort") {
            let b = read_book(tx, id)?;
            apply("author_sort", &json!(b.authors.iter().map(|a| a.1.clone()).collect::<Vec<_>>().join(" & ")))?;
        }
        if changed > 0 {
            touch(tx, id, now)?;
        }
        Ok(changed)
    }

    fn covers_dir(&self) -> std::path::PathBuf {
        self.root().join(crate::META_DIR).join("covers")
    }

    /// Normalise `bytes` to JPEG, store it (and the current cover) as
    /// content-addressed blobs, and describe before/after for the log.
    fn prepare_cover(&self, id: i64, bytes: &[u8]) -> Result<CoverChange> {
        let (jpg, w, h) = crate::import::cover_jpeg(bytes).context("not a supported image (JPEG, PNG, GIF or WebP)")?;
        let dir = self.book_dir(id)?;
        std::fs::create_dir_all(self.covers_dir())?;
        let row: Option<(Option<i64>, Option<i64>, Option<String>)> =
            self.conn().query_row("SELECT w, h, source FROM cover WHERE book_id=?", [id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?))).optional()?;
        let old = std::fs::read(dir.join("cover.jpg")).ok();
        let before = json!({
            "blob": old.as_deref().map(|b| self.put_blob(b)).transpose()?,
            "row": row.map(|(w, h, s)| json!({"w": w, "h": h, "source": s})),
        });
        let after = json!({"blob": self.put_blob(&jpg)?, "row": {"w": w, "h": h, "source": "user"}});
        Ok(CoverChange { before, after, dst: dir.join("cover.jpg") })
    }

    fn put_blob(&self, bytes: &[u8]) -> Result<String> {
        let sha = fsx::hex(&sha2::Sha256::digest(bytes));
        let p = self.covers_dir().join(format!("{sha}.jpg"));
        if !p.exists() {
            fsx::write_atomic(&p, bytes)?;
        }
        Ok(sha)
    }

    /// Make the book's `cover.jpg` match a logged cover state (`{"blob": sha|null}`).
    fn put_cover_file(&self, dst: &Path, state: &Value) -> Result<()> {
        match state["blob"].as_str() {
            Some(sha) => {
                let bytes = std::fs::read(self.covers_dir().join(format!("{sha}.jpg"))).with_context(|| format!("cover blob {sha} missing"))?;
                fsx::write_atomic(dst, &bytes)?;
            }
            None => {
                let _ = std::fs::remove_file(dst);
            }
        }
        Ok(())
    }

    /// Delete cover blobs no undo entry refers to any more.
    pub(crate) fn gc_cover_blobs(&self) -> Result<()> {
        let dir = self.covers_dir();
        if !dir.exists() {
            return Ok(());
        }
        let mut keep = std::collections::HashSet::new();
        {
            let c = self.conn();
            let mut s = c.prepare("SELECT before, after FROM edit_log WHERE op='cover'")?;
            let rows: Vec<(String, String)> = s.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<rusqlite::Result<_>>()?;
            for (b, a) in rows {
                for v in [b, a] {
                    if let Some(sha) = serde_json::from_str::<Value>(&v).ok().and_then(|v| v["blob"].as_str().map(str::to_string)) {
                        keep.insert(format!("{sha}.jpg"));
                    }
                }
            }
        }
        for e in std::fs::read_dir(&dir)?.flatten() {
            let n = e.file_name().to_string_lossy().into_owned();
            if !keep.contains(&n) {
                let _ = std::fs::remove_file(e.path());
            }
        }
        Ok(())
    }

    /// Books in the trash with what a trash view shows.
    pub fn trash_entries(&self) -> Result<Vec<TrashEntry>> {
        let c = self.conn();
        let mut s = c.prepare(
            "SELECT b.id, b.title, coalesce(b.deleted_at, 0),
                    (SELECT group_concat(name, ' & ') FROM (SELECT a.name FROM book_author ba JOIN author a ON a.id=ba.author_id
                        WHERE ba.book_id=b.id AND ba.role='aut' ORDER BY ba.position)),
                    (SELECT group_concat(format, ',') FROM (SELECT DISTINCT format FROM file WHERE book_id=b.id AND deleted=0)),
                    (SELECT coalesce(sum(size), 0) FROM file WHERE book_id=b.id AND deleted=0)
             FROM book b WHERE b.deleted=1 ORDER BY b.deleted_at DESC, b.id DESC",
        )?;
        let v = s
            .query_map([], |r| {
                Ok(TrashEntry {
                    id: r.get(0)?,
                    title: r.get(1)?,
                    deleted_at: r.get(2)?,
                    authors: r.get::<_, Option<String>>(3)?.map(|a| a.split(" & ").map(str::to_string).collect()).unwrap_or_default(),
                    formats: r.get::<_, Option<String>>(4)?.map(|a| a.split(',').map(str::to_string).collect()).unwrap_or_default(),
                    size: r.get(5)?,
                })
            })?
            .collect::<rusqlite::Result<_>>()?;
        Ok(v)
    }

    /// Move books to `trash/` (one undoable action).
    pub fn trash(&self, ids: &[i64]) -> Result<Option<i64>> {
        let now = now_ms();
        let mut moves = Vec::new();
        let grp;
        {
            let mut c = self.conn();
            let tx = c.transaction()?;
            grp = next_grp(&tx)?;
            for &id in ids {
                let (path, deleted): (String, i64) = tx.query_row("SELECT path, deleted FROM book WHERE id=?", [id], |r| Ok((r.get(0)?, r.get(1)?)))?;
                if deleted != 0 {
                    continue;
                }
                let name = path.rsplit('/').next().unwrap_or(&path).to_string();
                let mut tp = format!("{TRASH}/{name}");
                let mut k = 2;
                while self.root().join(&tp).exists() {
                    tp = format!("{TRASH}/{name} ({k})");
                    k += 1;
                }
                tx.execute("UPDATE book SET deleted=1, deleted_at=?1, trash_path=?2, updated_at=?1 WHERE id=?3", params![now, tp, id])?;
                log(&tx, grp, "trash", id, None, &json!(path), &json!(tp), "done")?;
                moves.push((path, tp));
            }
            if moves.is_empty() {
                return Ok(None);
            }
            tx.commit()?;
        }
        for (from, to) in &moves {
            let (f, t) = (self.root().join(from), self.root().join(to));
            if f.exists() {
                std::fs::rename(&f, &t).with_context(|| format!("move {} to trash", f.display()))?;
            }
        }
        fsx::fsync_dir(&self.root().join(TRASH));
        fsx::fsync_dir(&self.root().join(BOOKS));
        Ok(Some(grp))
    }

    /// Bring books back from the trash (one undoable action).
    pub fn restore(&self, ids: &[i64]) -> Result<Option<i64>> {
        let now = now_ms();
        let mut moves = Vec::new();
        let grp;
        {
            let mut c = self.conn();
            let tx = c.transaction()?;
            grp = next_grp(&tx)?;
            for &id in ids {
                let (path, tp, deleted): (String, Option<String>, i64) =
                    tx.query_row("SELECT path, trash_path, deleted FROM book WHERE id=?", [id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?;
                if deleted != 1 {
                    continue;
                }
                let tp = tp.unwrap_or_default();
                tx.execute("UPDATE book SET deleted=0, deleted_at=NULL, updated_at=?1 WHERE id=?2", params![now, id])?;
                log(&tx, grp, "restore", id, None, &json!(tp), &json!(path), "done")?;
                moves.push((tp, path));
            }
            if moves.is_empty() {
                return Ok(None);
            }
            tx.commit()?;
        }
        for (from, to) in &moves {
            let (f, t) = (self.root().join(from), self.root().join(to));
            if f.exists() && !t.exists() {
                std::fs::rename(&f, &t).with_context(|| format!("restore {}", f.display()))?;
            }
        }
        fsx::fsync_dir(&self.root().join(BOOKS));
        Ok(Some(grp))
    }

    /// Books in the trash: (id, title, deleted_at ms).
    pub fn list_trash(&self) -> Result<Vec<(i64, String, i64)>> {
        let c = self.conn();
        let mut s = c.prepare("SELECT id, title, deleted_at FROM book WHERE deleted=1 ORDER BY deleted_at DESC")?;
        let v = s.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get::<_, Option<i64>>(2)?.unwrap_or(0))))?.collect::<rusqlite::Result<_>>()?;
        Ok(v)
    }

    /// Permanently delete everything in the trash (not undoable). Rows stay
    /// as tombstones (`deleted=2`) for sync; their files no longer count as
    /// duplicates.
    pub fn empty_trash(&self) -> Result<usize> {
        let now = now_ms();
        let dirs: Vec<String> = {
            let mut c = self.conn();
            let tx = c.transaction()?;
            let dirs: Vec<String> = tx.prepare("SELECT trash_path FROM book WHERE deleted=1 AND trash_path IS NOT NULL")?.query_map([], |r| r.get(0))?.collect::<rusqlite::Result<_>>()?;
            tx.execute("UPDATE file SET deleted=1, updated_at=?1 WHERE book_id IN (SELECT id FROM book WHERE deleted=1)", [now])?;
            tx.execute("DELETE FROM edit_log WHERE book_id IN (SELECT id FROM book WHERE deleted=1)", [])?;
            tx.execute("UPDATE book SET deleted=2, updated_at=?1 WHERE deleted=1", [now])?;
            tx.commit()?;
            dirs
        };
        for d in &dirs {
            let p = self.root().join(d);
            if p.exists() {
                std::fs::remove_dir_all(&p).with_context(|| format!("delete {}", p.display()))?;
            }
        }
        let _ = self.gc_cover_blobs();
        Ok(dirs.len())
    }

    pub fn history(&self) -> Result<History> {
        let c = self.conn();
        let info = |grp: Option<i64>| -> Result<Option<UndoInfo>> {
            let Some(g) = grp else { return Ok(None) };
            let mut s = c.prepare("SELECT op, book_id, coalesce(field, '') FROM edit_log WHERE grp=? ORDER BY id")?;
            let rows: Vec<(String, i64, String)> = s.query_map([g], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?.collect::<rusqlite::Result<_>>()?;
            let mut books: Vec<i64> = rows.iter().map(|r| r.1).collect();
            books.dedup();
            Ok(Some(UndoInfo {
                grp: g,
                op: rows.first().map(|r| r.0.clone()).unwrap_or_default(),
                books,
                fields: rows.iter().map(|r| r.2.clone()).filter(|f| !f.is_empty()).collect(),
            }))
        };
        let u: Option<i64> = c.query_row("SELECT max(grp) FROM edit_log WHERE undone=0", [], |r| r.get(0))?;
        let r: Option<i64> = c.query_row("SELECT min(grp) FROM edit_log WHERE undone=1", [], |r| r.get(0))?;
        Ok(History { can_undo: u.is_some(), can_redo: r.is_some(), undo: info(u)?, redo: info(r)? })
    }

    /// Undo the latest action. Returns what was undone.
    pub fn undo(&self) -> Result<Option<UndoInfo>> {
        self.replay(true)
    }

    /// Redo the most recently undone action.
    pub fn redo(&self) -> Result<Option<UndoInfo>> {
        self.replay(false)
    }

    fn replay(&self, undo: bool) -> Result<Option<UndoInfo>> {
        let h = self.history()?;
        let Some(info) = (if undo { h.undo } else { h.redo }) else { return Ok(None) };
        let now = now_ms();
        let mut moves: Vec<(String, String)> = Vec::new();
        let mut renames: Vec<i64> = Vec::new();
        let mut covers: Vec<(i64, Value)> = Vec::new();
        let mut post: Vec<crate::merge::Post> = Vec::new(); // merge file work (slice 5)
        {
            let mut c = self.conn();
            let tx = c.transaction()?;
            let mut s = tx.prepare("SELECT id, op, book_id, field, before, after FROM edit_log WHERE grp=? ORDER BY id")?;
            let mut rows: Vec<(i64, String, i64, Option<String>, String, String)> =
                s.query_map([info.grp], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?)))?.collect::<rusqlite::Result<_>>()?;
            drop(s);
            if undo {
                rows.reverse();
            }
            for (log_id, op, book, field, before, after) in rows {
                let (from, to): (Value, Value) = (serde_json::from_str(&before)?, serde_json::from_str(&after)?);
                let target = if undo { &from } else { &to };
                match op.as_str() {
                    "set" => {
                        set_field(&tx, book, field.as_deref().unwrap_or(""), target, self.device(), now)?;
                        touch(&tx, book, now)?;
                    }
                    "trash" | "restore" => {
                        // trash: before = book path, after = trash path; restore: the reverse
                        let into_trash = (op == "trash") != undo;
                        let (src, dst) = if undo { (to.as_str().unwrap_or(""), from.as_str().unwrap_or("")) } else { (from.as_str().unwrap_or(""), to.as_str().unwrap_or("")) };
                        if into_trash {
                            tx.execute("UPDATE book SET deleted=1, deleted_at=?1, trash_path=?2, updated_at=?1 WHERE id=?3", params![now, dst, book])?;
                        } else {
                            tx.execute("UPDATE book SET deleted=0, deleted_at=NULL, updated_at=?1 WHERE id=?2", params![now, book])?;
                        }
                        moves.push((src.to_string(), dst.to_string()));
                    }
                    "cover" => {
                        set_cover_row(&tx, book, target, now)?;
                        touch(&tx, book, now)?;
                        covers.push((book, target.clone()));
                    }
                    "rename" => {
                        apply_rename_db(&tx, book, target)?;
                        tx.execute("UPDATE edit_log SET state='pending' WHERE id=?", [log_id])?;
                        renames.push(log_id);
                    }
                    "add_file" | "add_format" | "cover_file" => post.push(crate::merge::replay_row(&tx, &op, book, &from, &to, undo)?),
                    _ => {}
                }
            }
            tx.execute("UPDATE edit_log SET undone=? WHERE grp=?", params![undo, info.grp])?;
            tx.commit()?;
        }
        for (src, dst) in &moves {
            let (f, t) = (self.root().join(src), self.root().join(dst));
            if f.exists() && !t.exists() {
                std::fs::rename(&f, &t)?;
            }
        }
        for id in renames {
            finish_rename(self, id)?;
        }
        for (book, state) in &covers {
            let dst = self.book_dir(*book)?.join("cover.jpg");
            self.put_cover_file(&dst, state)?;
        }
        crate::merge::finish(self, &post)?;
        self.write_opf(&info.books);
        Ok(Some(info))
    }

    /// "整理文件名": rename book directories and files to the current
    /// template (`<short id> <title head>/<Title> - <Author>.<ext>`). One
    /// undoable action; `ids = None` means every live book. Returns the
    /// number of books renamed.
    pub fn tidy(&self, ids: Option<&[i64]>) -> Result<usize> {
        let mut pending: Vec<i64> = Vec::new();
        let mut books = Vec::new();
        {
            let mut c = self.conn();
            let tx = c.transaction()?;
            let all: Vec<i64> = match ids {
                Some(v) => v.to_vec(),
                None => tx.prepare("SELECT id FROM book WHERE deleted=0")?.query_map([], |r| r.get(0))?.collect::<rusqlite::Result<_>>()?,
            };
            let grp = next_grp(&tx)?;
            for id in all {
                let b = read_book(&tx, id)?;
                if b.deleted {
                    continue;
                }
                let dir = sanitize::book_dir(&b.short_id, &b.title);
                let stem = sanitize::book_file_stem(&b.title, &b.authors.iter().map(|a| a.0.clone()).collect::<Vec<_>>());
                let mut fs: Vec<(i64, String, String)> = Vec::new(); // (file id, old, new)
                let mut used: Vec<String> = Vec::new();
                let mut st = tx.prepare("SELECT id, name FROM file WHERE book_id=? AND deleted=0 ORDER BY id")?;
                let rows: Vec<(i64, String)> = st.query_map([id], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<rusqlite::Result<_>>()?;
                drop(st);
                for (fid, old) in rows {
                    let ext = crate::import::format_of(&old).map(|x| x.1).unwrap_or_else(|| old.rsplit_once('.').map(|x| x.1.to_string()).unwrap_or_default());
                    let mut n = sanitize::book_file(&dir, &stem, &ext);
                    let mut k = 2;
                    while used.iter().any(|x| x.eq_ignore_ascii_case(&n)) {
                        n = sanitize::book_file(&dir, &format!("{stem} ({k})"), &ext);
                        k += 1;
                    }
                    used.push(n.clone());
                    fs.push((fid, old, n));
                }
                let new_path = format!("{BOOKS}/{dir}");
                if new_path == b.path && fs.iter().all(|f| f.1 == f.2) {
                    continue;
                }
                anyhow::ensure!(new_path == b.path || !self.root().join(&new_path).exists(), "{new_path} exists");
                let before = json!({"path": b.path, "files": fs.iter().map(|f| json!([f.0, f.1])).collect::<Vec<_>>()});
                let after = json!({"path": new_path, "files": fs.iter().map(|f| json!([f.0, f.2])).collect::<Vec<_>>()});
                apply_rename_db(&tx, id, &after)?;
                log(&tx, grp, "rename", id, None, &before, &after, "pending")?;
                pending.push(tx.last_insert_rowid());
                books.push(id);
            }
            tx.commit()?;
        }
        for id in &pending {
            finish_rename(self, *id)?;
        }
        self.write_opf(&books);
        Ok(books.len())
    }
}

/// Point the DB at the names in `v` (`{"path", "files": [[id, name]]}`).
fn apply_rename_db(tx: &Transaction, book: i64, v: &Value) -> Result<()> {
    let path = v["path"].as_str().context("rename: path")?;
    tx.execute("UPDATE book SET path=?1, updated_at=?2 WHERE id=?3", params![path, now_ms(), book])?;
    for f in v["files"].as_array().into_iter().flatten() {
        tx.execute("UPDATE file SET name=?1 WHERE id=?2", params![f[1].as_str().unwrap_or(""), f[0].as_i64().unwrap_or(-1)])?;
    }
    Ok(())
}

/// Make the disk match a pending rename entry (target = after, or before
/// if the entry is undone), then mark it done. Idempotent.
fn finish_rename(lib: &Library, log_id: i64) -> Result<()> {
    let (before, after, undone): (String, String, bool) =
        lib.conn().query_row("SELECT before, after, undone FROM edit_log WHERE id=?", [log_id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?;
    let (b, a): (Value, Value) = (serde_json::from_str(&before)?, serde_json::from_str(&after)?);
    let (from, to) = if undone { (&a, &b) } else { (&b, &a) };
    let (fp, tp) = (from["path"].as_str().unwrap_or(""), to["path"].as_str().unwrap_or(""));
    let root = lib.root();
    // files first (inside whichever dir currently exists), then the dir
    let cur_dir = if root.join(fp).exists() { root.join(fp) } else { root.join(tp) };
    let olds: Vec<(i64, String)> = from["files"].as_array().into_iter().flatten().map(|f| (f[0].as_i64().unwrap_or(-1), f[1].as_str().unwrap_or("").to_string())).collect();
    let news: Vec<(i64, String)> = to["files"].as_array().into_iter().flatten().map(|f| (f[0].as_i64().unwrap_or(-1), f[1].as_str().unwrap_or("").to_string())).collect();
    // two-phase via temp names so swaps (a→b, b→a) cannot collide
    let mut staged = Vec::new();
    for (id, old) in &olds {
        let Some((_, new)) = news.iter().find(|n| n.0 == *id) else { continue };
        if old == new {
            continue;
        }
        let src = cur_dir.join(old);
        if src.exists() {
            let tmp = cur_dir.join(format!(".rename-{id}"));
            std::fs::rename(&src, &tmp)?;
            staged.push((tmp, cur_dir.join(new)));
        } else if cur_dir.join(format!(".rename-{id}")).exists() {
            staged.push((cur_dir.join(format!(".rename-{id}")), cur_dir.join(new)));
        }
    }
    for (tmp, dst) in staged {
        std::fs::rename(&tmp, &dst)?;
    }
    fsx::fsync_dir(&cur_dir);
    if fp != tp && root.join(fp).exists() && !root.join(tp).exists() {
        std::fs::rename(root.join(fp), root.join(tp))?;
        fsx::fsync_dir(&root.join(BOOKS));
    }
    lib.conn().execute("UPDATE edit_log SET state='done' WHERE id=?", [log_id])?;
    Ok(())
}

pub(crate) fn recover_renames(lib: &Library) -> Result<()> {
    let ids: Vec<i64> = lib.conn().prepare("SELECT id FROM edit_log WHERE state='pending' ORDER BY id")?.query_map([], |r| r.get(0))?.collect::<rusqlite::Result<_>>()?;
    for id in ids {
        finish_rename(lib, id)?;
    }
    Ok(())
}
