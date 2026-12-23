//! F-206 merge duplicates, plus undoable cover changes (used by merge and by
//! online metadata, F-204).
//!
//! A merge is **one** `edit_log` group:
//!
//! ```text
//! merge     keep            {} → {keep, others}        marker (history shows "merge")
//! set       keep  <field>   before → after             per-field winners
//! cover     keep            {blob, row} → {blob, row}     same op as the editor's
//! add_file  keep            {} → {file, from_file}     loser formats copied into keep's dir
//! trash     loser           path → trash path          losers go to the trash
//! ```
//!
//! Undo restores the losers from the trash, marks the copied file rows
//! deleted and removes the copies, puts the old cover back and restores the
//! old field values. Redo replays it. Cover versions are kept as
//! content-addressed blobs in `.bookshelf/covers/` so a cover change can
//! always be undone.

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use anyhow::{bail, Context, Result};
use rusqlite::{params, OptionalExtension, Transaction};
use serde_json::{json, Map, Value};

use crate::edit::{get_field, log, next_grp, set_field, touch};
use crate::import::title_sort;
use crate::{fsx, new_uuid, now_ms, read_book, Library, BOOKS, META_DIR, TRASH};

/// Fields a merge can take from another book.
pub const MERGE_FIELDS: &[&str] = &["title", "authors", "series", "tags", "languages", "identifiers", "publisher", "pubdate", "description", "rating", "cover"];

/// File work that has to happen after the DB transaction commits.
#[derive(Debug, Clone)]
pub enum Post {
    /// Make the copy of `from_file` that `file` describes exist (or not).
    AddFile { file: i64, from_file: i64, present: bool },
    /// Copy the snapshot `src` (relative to the root) to the book's `cover.jpg`, or remove it.
    Cover { book: i64, src: Option<String> },
    /// A converted format (`add_format`): move the book file to/from its stash copy (relative to the root).
    Stash { file: i64, stash: String, present: bool },
}

fn book_rel_dir(tx: &Transaction, id: i64) -> Result<String> {
    let (p, t, del): (String, Option<String>, i64) = tx.query_row("SELECT path, trash_path, deleted FROM book WHERE id=?", [id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?;
    Ok(if del != 0 { t.unwrap_or(p) } else { p })
}

/// Replace a book's cover inside `tx` — the one cover operation, used by the
/// metadata editor, merge, online metadata and "set cover from file".
/// `new`: (jpeg bytes, w, h, source) or `None` to remove the cover.
///
/// Logged as op `cover` with states `{"blob": sha256|null, "row": {w, h, source}|null}`;
/// the bytes live content-addressed in `.bookshelf/covers/<sha>.jpg`, so
/// undo/redo can always rebuild `cover.jpg`. A lazily rendered PDF cover is
/// a file without a row (`blob` set, `row` null). Returns `None` (and logs
/// nothing) if the cover would not change. The file itself is written by
/// [`finish`] after the commit.
pub(crate) fn cover_change(lib: &Library, tx: &Transaction, grp: i64, book: i64, new: Option<(&[u8], u32, u32, &str)>) -> Result<Option<Post>> {
    let cur = lib.root().join(book_rel_dir(tx, book)?).join("cover.jpg");
    let row: Option<(Option<i64>, Option<i64>, Option<String>)> = tx.query_row("SELECT w, h, source FROM cover WHERE book_id=?", [book], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?))).optional()?;
    let before = json!({
        "blob": std::fs::read(&cur).ok().map(|b| lib.put_blob(&b)).transpose()?,
        "row": row.map(|(w, h, s)| json!({"w": w, "h": h, "source": s})),
    });
    let after = match new {
        Some((jpg, w, h, source)) => json!({"blob": lib.put_blob(jpg)?, "row": {"w": w, "h": h, "source": source}}),
        None => json!({"blob": null, "row": null}),
    };
    if before["blob"] == after["blob"] && before["row"].is_null() == after["row"].is_null() {
        return Ok(None);
    }
    let now = now_ms();
    crate::edit::set_cover_row(tx, book, &after, now)?;
    log(tx, grp, "cover", book, Some("cover"), &before, &after, "done")?;
    touch(tx, book, now)?;
    Ok(Some(Post::Cover { book, src: cover_state(&after).1 }))
}

/// A logged cover state as (state for [`crate::edit::set_cover_row`], cover file
/// relative to the root). Reads both forms:
/// - op `cover`: `{"blob": sha|null, "row": {w, h, source}|null}`;
/// - legacy op `cover_file` (merge/online before M3): `{"file": snapshot|null,
///   "row": bool, "sha256", "w", "h", "source"}`, snapshot = `.bookshelf/covers/<uuid>.jpg`.
pub(crate) fn cover_state(v: &Value) -> (Value, Option<String>) {
    if v.get("blob").is_some() {
        let file = v["blob"].as_str().map(|sha| format!("{META_DIR}/covers/{sha}.jpg"));
        return (v.clone(), file);
    }
    let file = v["file"].as_str().map(str::to_string);
    let row = if file.is_some() && v["row"] != json!(false) { json!({"w": v["w"], "h": v["h"], "source": v["source"]}) } else { Value::Null };
    (json!({"blob": if row.is_null() { Value::Null } else { v["sha256"].clone() }, "row": row}), file)
}

/// DB side of undo/redo for a cover row (op `cover`, or legacy `cover_file`);
/// the file follows in [`finish`].
pub(crate) fn replay_cover(tx: &Transaction, book: i64, target: &Value, now: i64) -> Result<Post> {
    let (state, src) = cover_state(target);
    crate::edit::set_cover_row(tx, book, &state, now)?;
    touch(tx, book, now)?;
    Ok(Post::Cover { book, src })
}

/// DB side of undo/redo for the file ops this module logs (called from `edit::replay`).
pub(crate) fn replay_row(tx: &Transaction, op: &str, to: &Value, undo: bool) -> Result<Post> {
    match op {
        "add_file" => {
            let file = to["file"].as_i64().context("add_file: file")?;
            let from_file = to["from_file"].as_i64().context("add_file: from_file")?;
            tx.execute("UPDATE file SET deleted=?1, updated_at=?2 WHERE id=?3", params![undo, now_ms(), file])?;
            Ok(Post::AddFile { file, from_file, present: !undo })
        }
        "add_format" => {
            let file = to["file"].as_i64().context("add_format: file")?;
            let stash = to["stash"].as_str().context("add_format: stash")?.to_string();
            tx.execute("UPDATE file SET deleted=?1, updated_at=?2 WHERE id=?3", params![undo, now_ms(), file])?;
            Ok(Post::Stash { file, stash, present: !undo })
        }
        _ => bail!("not a merge op: {op}"),
    }
}

fn file_path(lib: &Library, file: i64) -> Result<PathBuf> {
    let (book, name): (i64, String) = lib.conn().query_row("SELECT book_id, name FROM file WHERE id=?", [file], |r| Ok((r.get(0)?, r.get(1)?)))?;
    Ok(lib.book_dir(book)?.join(name))
}

/// File side of undo/redo, after the transaction committed. Idempotent.
pub(crate) fn finish(lib: &Library, posts: &[Post]) -> Result<()> {
    for p in posts {
        match p {
            Post::AddFile { file, from_file, present } => {
                let dst = file_path(lib, *file)?;
                if *present {
                    if !dst.exists() {
                        let src = file_path(lib, *from_file)?;
                        let part = dst.with_extension("part");
                        fsx::copy_into(&src, &part, None).with_context(|| format!("copy {}", src.display()))?;
                        std::fs::rename(&part, &dst)?;
                    }
                } else if dst.exists() {
                    std::fs::remove_file(&dst)?;
                }
                if let Some(d) = dst.parent() {
                    fsx::fsync_dir(d);
                }
            }
            Post::Stash { file, stash, present } => {
                let dst = file_path(lib, *file)?;
                let st = lib.root().join(stash);
                let (from, to) = if *present { (&st, &dst) } else { (&dst, &st) };
                if from.exists() && !to.exists() {
                    if let Some(d) = to.parent() {
                        std::fs::create_dir_all(d)?;
                    }
                    std::fs::rename(from, to).with_context(|| format!("move {}", from.display()))?;
                }
                for p in [&dst, &st] {
                    if let Some(d) = p.parent() {
                        fsx::fsync_dir(d);
                    }
                }
            }
            Post::Cover { book, src } => {
                let dst = lib.book_dir(*book)?.join("cover.jpg");
                match src {
                    Some(s) => match std::fs::read(lib.root().join(s)) {
                        Ok(bytes) => fsx::write_atomic(&dst, &bytes)?,
                        // the DB side is already committed; a lost snapshot (legacy rows could lose theirs
                        // to the blob GC before M3) leaves the current file rather than failing half-way
                        Err(e) => eprintln!("cover {s}: {e}; keeping the current cover.jpg"),
                    },
                    None => {
                        let _ = std::fs::remove_file(&dst);
                    }
                }
            }
        }
    }
    Ok(())
}

/// Set fields of one book inside a transaction, logging each change as a
/// `set` row of `grp`; title_sort / author_sort follow title / authors.
/// Returns the number of logged changes.
pub(crate) fn set_fields_logged(tx: &Transaction, grp: i64, id: i64, fields: &Map<String, Value>, device: &str, now: i64) -> Result<usize> {
    let mut changed = 0;
    let mut apply = |k: &str, v: &Value| -> Result<()> {
        let before = get_field(tx, id, k)?;
        set_field(tx, id, k, v, device, now)?;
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

fn empty(v: &Value) -> bool {
    match v {
        Value::Null => true,
        Value::String(s) => s.trim().is_empty(),
        Value::Array(a) => a.is_empty(),
        Value::Object(o) => o.is_empty(),
        Value::Number(n) => n.as_f64() == Some(0.0),
        Value::Bool(_) => false,
    }
}

fn union(field: &str, vals: &[Value]) -> Value {
    if field == "identifiers" {
        // first book wins on conflicting schemes
        let mut m = Map::new();
        for v in vals {
            for (k, x) in v.as_object().into_iter().flatten() {
                m.entry(k.clone()).or_insert(x.clone());
            }
        }
        return Value::Object(m);
    }
    let mut out: Vec<Value> = Vec::new();
    for v in vals {
        for x in v.as_array().into_iter().flatten() {
            let dup = match field {
                "series" => out.iter().any(|y| y["name"] == x["name"]),
                _ => out.contains(x),
            };
            if !dup {
                out.push(x.clone());
            }
        }
    }
    Value::Array(out)
}

#[derive(Clone, Debug, serde::Serialize)]
pub struct MergeReport {
    pub grp: i64,
    pub keep: i64,
    pub trashed: Vec<i64>,
    pub files_added: usize,
    pub fields: Vec<String>,
}

struct PlannedFile {
    from_file: i64,
    format: String,
    name: String,
    size: i64,
    sha256: String,
    mtime: Option<i64>,
    drm: i64,
    source_path: Option<String>,
}

impl Library {
    /// Merge `others` into `keep` (F-206). `winners` maps a field to the id
    /// of the book whose value wins, or to `"union"` (tags, languages,
    /// identifiers, authors, series). Unlisted fields keep `keep`'s value,
    /// filled from the first other book when `keep`'s is empty; tags and
    /// identifiers default to the union. Formats `keep` lacks (by content)
    /// are copied in; the other books go to the trash. One undoable action.
    /// A merge is an explicit user choice, so it may change locked fields.
    pub fn merge(&self, keep: i64, others: &[i64], winners: &Map<String, Value>) -> Result<MergeReport> {
        let mut others: Vec<i64> = others.iter().copied().filter(|&o| o != keep).collect();
        others.dedup();
        anyhow::ensure!(!others.is_empty(), "merge needs at least two books");
        for k in winners.keys() {
            anyhow::ensure!(MERGE_FIELDS.contains(&k.as_str()), "cannot merge field {k}");
        }
        let all: Vec<i64> = std::iter::once(keep).chain(others.iter().copied()).collect();
        let now = now_ms();

        // ---- plan (read-only)
        let (books, keep_dir, planned) = {
            let c = self.conn();
            let mut books = Vec::new();
            for &id in &all {
                let b = read_book(&c, id).with_context(|| format!("no book {id}"))?;
                anyhow::ensure!(!b.deleted, "book {id} is in the trash");
                books.push(b);
            }
            let keep_dir = self.root().join(&books[0].path);
            let mut have: HashSet<String> = books[0].files.iter().map(|f| f.sha256.clone()).collect();
            let mut names: Vec<String> = std::fs::read_dir(&keep_dir).into_iter().flatten().flatten().map(|e| e.file_name().to_string_lossy().to_lowercase()).collect();
            names.extend(["cover.jpg".into(), "metadata.opf".into()]);
            let mut planned: Vec<PlannedFile> = Vec::new();
            for &o in &others {
                let mut s = c.prepare("SELECT id, format, name, size, sha256, mtime, drm_flag, source_path FROM file WHERE book_id=? AND deleted=0 AND role='original' ORDER BY id")?;
                let rows: Vec<PlannedFile> = s
                    .query_map([o], |r| {
                        Ok(PlannedFile {
                            from_file: r.get(0)?,
                            format: r.get(1)?,
                            name: r.get(2)?,
                            size: r.get(3)?,
                            sha256: r.get(4)?,
                            mtime: r.get(5)?,
                            drm: r.get(6)?,
                            source_path: r.get(7)?,
                        })
                    })?
                    .collect::<rusqlite::Result<_>>()?;
                for mut f in rows {
                    if !have.insert(f.sha256.clone()) {
                        continue; // same content already in keep
                    }
                    let (stem, ext) = match f.name.rsplit_once('.') {
                        Some((s, e)) => (s.to_string(), format!(".{e}")),
                        None => (f.name.clone(), String::new()),
                    };
                    let mut n = f.name.clone();
                    let mut k = 2;
                    while names.contains(&n.to_lowercase()) {
                        n = format!("{stem} ({k}){ext}");
                        k += 1;
                    }
                    names.push(n.to_lowercase());
                    f.name = n;
                    planned.push(f);
                }
            }
            (books, keep_dir, planned)
        };

        // ---- field values
        let mut fields = Map::new();
        let mut cover_from: Option<i64> = None;
        for &f in MERGE_FIELDS {
            let w = winners.get(f);
            if f == "cover" {
                match w.and_then(Value::as_i64) {
                    Some(id) if id != keep => {
                        anyhow::ensure!(all.contains(&id), "cover winner {id} is not being merged");
                        cover_from = Some(id);
                    }
                    Some(_) => {}
                    None if !books[0].has_cover && !self.root().join(&books[0].path).join("cover.jpg").exists() => {
                        cover_from = books[1..].iter().find(|b| b.has_cover).map(|b| b.id);
                    }
                    None => {}
                }
                continue;
            }
            let c = self.conn();
            let vals: Vec<Value> = all.iter().map(|&id| get_field(&c, id, f)).collect::<Result<_>>()?;
            drop(c);
            let v = match w {
                Some(Value::String(s)) if s == "union" => {
                    anyhow::ensure!(matches!(f, "tags" | "languages" | "identifiers" | "authors" | "series"), "{f} cannot be a union");
                    union(f, &vals)
                }
                Some(x) => {
                    let id = x.as_i64().context("winner must be a book id or \"union\"")?;
                    let i = all.iter().position(|&b| b == id).with_context(|| format!("winner {id} is not being merged"))?;
                    vals[i].clone()
                }
                None if matches!(f, "tags" | "identifiers") => union(f, &vals),
                None if empty(&vals[0]) => vals.iter().find(|v| !empty(v)).cloned().unwrap_or(Value::Null),
                None => continue,
            };
            if f == "title" && empty(&v) {
                continue;
            }
            fields.insert(f.to_string(), v);
        }

        // ---- copy files first (a failed copy aborts before any DB change)
        let mut created: Vec<PathBuf> = Vec::new();
        let copy_all = || -> Result<Vec<PathBuf>> {
            let mut made = Vec::new();
            for f in &planned {
                let src = {
                    let c = self.conn();
                    let (book, name): (i64, String) = c.query_row("SELECT book_id, name FROM file WHERE id=?", [f.from_file], |r| Ok((r.get(0)?, r.get(1)?)))?;
                    let p: String = c.query_row("SELECT path FROM book WHERE id=?", [book], |r| r.get(0))?;
                    self.root().join(p).join(name)
                };
                let dst = keep_dir.join(&f.name);
                let part = keep_dir.join(format!("{}.part", f.name));
                let r = fsx::copy_into(&src, &part, Some(&f.sha256)).and_then(|_| Ok(std::fs::rename(&part, &dst)?));
                let _ = std::fs::remove_file(&part);
                if let Err(e) = r {
                    for p in &made {
                        let _ = std::fs::remove_file(p);
                    }
                    return Err(e).with_context(|| format!("copy {}", src.display()));
                }
                made.push(dst);
            }
            Ok(made)
        };
        created.extend(copy_all()?);

        // ---- one transaction
        let result = (|| -> Result<(i64, Vec<(String, String)>, Vec<Post>, Vec<String>)> {
            let mut c = self.conn();
            let tx = c.transaction()?;
            let grp = next_grp(&tx)?;
            log(&tx, grp, "merge", keep, None, &json!({}), &json!({"keep": keep, "others": others}), "done")?;
            let mut changed: Vec<String> = Vec::new();
            {
                let before: Vec<String> = fields.keys().cloned().collect();
                let n = set_fields_logged(&tx, grp, keep, &fields, self.device(), now)?;
                if n > 0 {
                    changed = before;
                }
            }
            let mut posts = Vec::new();
            if let Some(src) = cover_from {
                let dir = book_rel_dir(&tx, src)?;
                let p = self.root().join(dir).join("cover.jpg");
                if let Ok(bytes) = std::fs::read(&p) {
                    let (w, h): (i64, i64) = tx.query_row("SELECT coalesce(w,0), coalesce(h,0) FROM cover WHERE book_id=?", [src], |r| Ok((r.get(0)?, r.get(1)?))).optional()?.unwrap_or((0, 0));
                    if let Some(p) = cover_change(self, &tx, grp, keep, Some((&bytes, w as u32, h as u32, "merge")))? {
                        posts.push(p);
                        changed.push("cover".into());
                    }
                }
            }
            for f in &planned {
                tx.execute(
                    "INSERT INTO file(uuid, book_id, format, name, size, sha256, mtime, role, drm_flag, source_path, updated_at, origin_device)
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, 'original', ?8, ?9, ?10, ?11)",
                    params![new_uuid(), keep, f.format, f.name, f.size, f.sha256, f.mtime, f.drm, f.source_path, now, self.device()],
                )?;
                let fid = tx.last_insert_rowid();
                log(&tx, grp, "add_file", keep, None, &json!({}), &json!({"file": fid, "from_file": f.from_file, "name": f.name}), "done")?;
            }
            // losers → trash (same as Library::trash, inside this group)
            let mut moves = Vec::new();
            for &o in &others {
                let path: String = tx.query_row("SELECT path FROM book WHERE id=?", [o], |r| r.get(0))?;
                let name = path.rsplit('/').next().unwrap_or(&path).to_string();
                let mut tp = format!("{TRASH}/{name}");
                let mut k = 2;
                while self.root().join(&tp).exists() || moves.iter().any(|(_, t): &(String, String)| *t == tp) {
                    tp = format!("{TRASH}/{name} ({k})");
                    k += 1;
                }
                tx.execute("UPDATE book SET deleted=1, deleted_at=?1, trash_path=?2, updated_at=?1 WHERE id=?3", params![now, tp, o])?;
                log(&tx, grp, "trash", o, None, &json!(path), &json!(tp), "done")?;
                moves.push((path, tp));
            }
            // the duplicate suggestions between these books are resolved
            let ids = all.iter().map(|i| i.to_string()).collect::<Vec<_>>().join(",");
            tx.execute(
                &format!("UPDATE suggestion SET state='accepted', decided_at=?1 WHERE kind='duplicate' AND state='open' AND book_id IN ({ids}) AND other_book IN ({ids})"),
                [now],
            )?;
            touch(&tx, keep, now)?;
            tx.commit()?;
            Ok((grp, moves, posts, changed))
        })();
        let (grp, moves, posts, changed) = match result {
            Ok(x) => x,
            Err(e) => {
                for p in &created {
                    let _ = std::fs::remove_file(p);
                }
                return Err(e);
            }
        };
        for d in created.iter().filter_map(|p| p.parent()) {
            fsx::fsync_dir(d);
        }
        for (from, to) in &moves {
            let (f, t) = (self.root().join(from), self.root().join(to));
            if f.exists() {
                std::fs::rename(&f, &t).with_context(|| format!("move {} to trash", f.display()))?;
            }
        }
        fsx::fsync_dir(&self.root().join(TRASH));
        fsx::fsync_dir(&self.root().join(BOOKS));
        finish(self, &posts)?;
        self.write_opf(&all);
        Ok(MergeReport { grp, keep, trashed: others, files_added: planned.len(), fields: changed })
    }

    /// Replace a book's cover as one undoable action (`None` removes it).
    pub fn set_cover_file(&self, id: i64, jpeg: Option<&[u8]>, source: &str) -> Result<i64> {
        let new = match jpeg {
            Some(b) => Some(crate::import::cover_jpeg(b).context("not a usable image")?),
            None => None,
        };
        let post;
        let grp;
        {
            let mut c = self.conn();
            let tx = c.transaction()?;
            grp = next_grp(&tx)?;
            post = cover_change(self, &tx, grp, id, new.as_ref().map(|(j, w, h)| (j.as_slice(), *w, *h, source)))?;
            tx.commit()?;
        }
        finish(self, post.as_slice())?;
        Ok(grp)
    }

    /// Add `src` as another format of book `id` (e.g. an ebook-convert result),
    /// as one undoable action (op `add_format`). The file is copied next to the
    /// book's existing files as `<stem>.<ext>`; undo moves it to
    /// `.bookshelf/stash/` and redo moves it back. Returns (grp, file id).
    pub fn add_format(&self, id: i64, src: &Path, format: &str) -> Result<(i64, i64)> {
        let format = format.trim().to_ascii_uppercase();
        if format.is_empty() || !format.chars().all(|c| c.is_ascii_alphanumeric()) {
            bail!("bad format {format:?}");
        }
        let ext = if format == "KEPUB" { "kepub.epub".to_string() } else { format.to_lowercase() };
        let dir = self.book_dir(id)?;
        let first: Option<String> = self.conn().query_row("SELECT name FROM file WHERE book_id=? AND deleted=0 AND role='original' ORDER BY id LIMIT 1", [id], |r| r.get(0)).optional()?;
        let stem = match &first {
            Some(n) => n.strip_suffix(".kepub.epub").or_else(|| n.rsplit_once('.').map(|(s, _)| s)).unwrap_or(n).to_string(),
            None => crate::sanitize::file_name(&self.book(id)?.title, "x").trim_end_matches(".x").to_string(),
        };
        let taken = |n: &str| -> Result<bool> {
            Ok(dir.join(n).exists() || self.conn().query_row("SELECT count(*) FROM file WHERE book_id=? AND name=?", params![id, n], |r| r.get::<_, i64>(0))? > 0)
        };
        let mut name = format!("{stem}.{ext}");
        let mut i = 2;
        while taken(&name)? {
            name = format!("{stem} ({i}).{ext}");
            i += 1;
        }
        std::fs::create_dir_all(&dir)?;
        let dst = dir.join(&name);
        let part = dir.join(format!("{name}.part"));
        let (size, sha, _) = fsx::copy_into(src, &part, None).with_context(|| format!("copy {}", src.display()))?;
        std::fs::rename(&part, &dst)?;
        fsx::fsync_dir(&dir);
        let mtime = std::fs::metadata(&dst).and_then(|m| m.modified()).ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map_or(0, |d| d.as_millis() as i64);
        let stash = format!("{META_DIR}/stash/{}-{name}", new_uuid());
        let res = (|| -> Result<(i64, i64)> {
            let mut c = self.conn();
            let tx = c.transaction()?;
            let grp = next_grp(&tx)?;
            let now = now_ms();
            tx.execute(
                "INSERT INTO file(uuid, book_id, format, name, size, sha256, mtime, role, drm_flag, source_path, updated_at, origin_device)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, 'original', 0, ?8, ?9, ?10)",
                params![new_uuid(), id, format, name, size as i64, sha, mtime, src.to_string_lossy(), now, self.device()],
            )?;
            let fid = tx.last_insert_rowid();
            log(&tx, grp, "add_format", id, Some("formats"), &json!({}), &json!({"file": fid, "name": name, "format": format, "stash": stash}), "done")?;
            touch(&tx, id, now)?;
            tx.commit()?;
            Ok((grp, fid))
        })();
        if res.is_err() {
            let _ = std::fs::remove_file(&dst);
        }
        let _ = self.gc_stash();
        self.write_opf(&[id]);
        res
    }

    /// Remove stashed files no `add_format` log row refers to any more (redo stack dropped).
    fn gc_stash(&self) -> Result<()> {
        let dir = self.root().join(META_DIR).join("stash");
        if !dir.exists() {
            return Ok(());
        }
        let keep: std::collections::HashSet<String> = {
            let c = self.conn();
            let mut s = c.prepare("SELECT after FROM edit_log WHERE op='add_format'")?;
            let rows: Vec<String> = s.query_map([], |r| r.get(0))?.collect::<rusqlite::Result<_>>()?;
            rows.iter().filter_map(|a| serde_json::from_str::<Value>(a).ok()?["stash"].as_str().map(str::to_string)).collect()
        };
        for e in std::fs::read_dir(&dir)?.flatten() {
            let rel = format!("{META_DIR}/stash/{}", e.file_name().to_string_lossy());
            if !keep.contains(&rel) {
                let _ = std::fs::remove_file(e.path());
            }
        }
        Ok(())
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::Options;

    /// A minimal valid EPUB with the given title/author (and distinct bytes per `salt`).
    pub(crate) fn epub(title: &str, author: &str, salt: &str) -> Vec<u8> {
        use std::io::Write;
        let mut buf = std::io::Cursor::new(Vec::new());
        {
            let mut z = zip::ZipWriter::new(&mut buf);
            let st = zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);
            z.start_file("mimetype", st).unwrap();
            z.write_all(b"application/epub+zip").unwrap();
            z.start_file("META-INF/container.xml", st).unwrap();
            z.write_all(br#"<?xml version="1.0"?><container version="1.0" xmlns="urn:oasis:names:tc:opendocument:xmlns:container"><rootfiles><rootfile full-path="content.opf" media-type="application/oebps-package+xml"/></rootfiles></container>"#).unwrap();
            z.start_file("content.opf", st).unwrap();
            let a = if author.is_empty() { String::new() } else { format!("<dc:creator>{author}</dc:creator>") };
            write!(z, r#"<?xml version="1.0"?><package xmlns="http://www.idpf.org/2007/opf" version="2.0"><metadata xmlns:dc="http://purl.org/dc/elements/1.1/"><dc:title>{title}</dc:title>{a}<dc:identifier>{salt}</dc:identifier></metadata><manifest><item id="c" href="c.xhtml" media-type="application/xhtml+xml"/></manifest><spine><itemref idref="c"/></spine></package>"#).unwrap();
            z.start_file("c.xhtml", st).unwrap();
            write!(z, "<html><body><p>It was the best of times, it was the worst of times, and it was the age of wisdom. {salt}</p></body></html>").unwrap();
            z.finish().unwrap();
        }
        buf.into_inner()
    }

    pub(crate) fn lib_with(files: &[(&str, Vec<u8>)]) -> (tempfile::TempDir, Library) {
        let d = tempfile::tempdir().unwrap();
        let src = d.path().join("src");
        std::fs::create_dir_all(&src).unwrap();
        let mut paths = Vec::new();
        for (n, b) in files {
            let p = src.join(n);
            std::fs::write(&p, b).unwrap();
            paths.push(p);
        }
        let lib = Library::create(&d.path().join("lib"), Options::default()).unwrap();
        lib.import(&paths, 2, &|_| {}).unwrap();
        (d, lib)
    }

    pub(crate) fn id_of(lib: &Library, title: &str) -> i64 {
        lib.conn().query_row("SELECT id FROM book WHERE title=? AND deleted=0", [title], |r| r.get(0)).unwrap()
    }

    #[test]
    fn merge_then_undo_redo() {
        let mut txt = b"It was the best of times".to_vec();
        txt.extend(std::iter::repeat_n(b'.', 10));
        let (_d, lib) = lib_with(&[("Dune.epub", epub("Dune", "Frank Herbert", "a")), ("Frank Herbert - Dune.txt", txt)]);
        let keep: i64 = lib.conn().query_row("SELECT book_id FROM file WHERE format='EPUB'", [], |r| r.get(0)).unwrap();
        let other: i64 = lib.conn().query_row("SELECT id FROM book WHERE id<>?", [keep], |r| r.get(0)).unwrap();
        lib.update_book(other, &serde_json::from_value(json!({"tags": ["SF"], "publisher": "Ace"})).unwrap()).unwrap();
        let before = lib.book(keep).unwrap();
        assert_eq!(before.files.len(), 1);

        let r = lib.merge(keep, &[other], &serde_json::from_value(json!({"publisher": other})).unwrap()).unwrap();
        assert_eq!(r.files_added, 1);
        let b = lib.book(keep).unwrap();
        assert_eq!(b.files.len(), 2, "TXT copied into the kept book");
        assert_eq!(b.publisher.as_deref(), Some("Ace"));
        assert_eq!(b.tags, vec!["SF"], "tags default to the union");
        assert!(lib.book(other).unwrap().deleted, "loser trashed");
        assert!(lib.check().unwrap().is_empty(), "{:?}", lib.check().unwrap());
        assert_eq!(lib.history().unwrap().undo.unwrap().op, "merge");

        lib.undo().unwrap();
        let b = lib.book(keep).unwrap();
        assert_eq!(b.files.len(), 1);
        assert_eq!(b.publisher, None);
        assert!(b.tags.is_empty());
        assert!(!lib.book(other).unwrap().deleted, "loser restored");
        assert_eq!(std::fs::read_dir(lib.book_dir(keep).unwrap()).unwrap().flatten().filter(|e| e.file_name().to_string_lossy().ends_with(".txt")).count(), 0, "copy removed");
        assert!(lib.check().unwrap().is_empty(), "{:?}", lib.check().unwrap());

        lib.redo().unwrap();
        assert_eq!(lib.book(keep).unwrap().files.len(), 2);
        assert!(lib.book(other).unwrap().deleted);
        assert!(lib.check().unwrap().is_empty(), "{:?}", lib.check().unwrap());
    }

    #[test]
    fn add_format_is_undoable() {
        let (d, lib) = lib_with(&[("Dune.epub", epub("Dune", "Frank Herbert", "a"))]);
        let id = id_of(&lib, "Dune");
        let conv = d.path().join("out.azw3");
        std::fs::write(&conv, b"converted azw3").unwrap();
        let (_, fid) = lib.add_format(id, &conv, "azw3").unwrap();
        let b = lib.book(id).unwrap();
        assert_eq!(b.files.len(), 2);
        let name: String = lib.conn().query_row("SELECT name FROM file WHERE id=?", [fid], |r| r.get(0)).unwrap();
        assert!(name.ends_with(".azw3"), "{name}");
        let dst = lib.book_dir(id).unwrap().join(&name);
        assert_eq!(std::fs::read(&dst).unwrap(), b"converted azw3");
        assert!(conv.exists(), "source left alone");
        assert!(lib.check().unwrap().is_empty(), "{:?}", lib.check().unwrap());
        assert_eq!(lib.history().unwrap().undo.unwrap().op, "add_format");

        lib.undo().unwrap();
        assert_eq!(lib.book(id).unwrap().files.len(), 1);
        assert!(!dst.exists());
        assert!(lib.check().unwrap().is_empty(), "{:?}", lib.check().unwrap());
        lib.redo().unwrap();
        assert_eq!(std::fs::read(&dst).unwrap(), b"converted azw3");
        assert_eq!(lib.book(id).unwrap().files.len(), 2);

        // a second conversion to the same format gets a distinct name; KEPUB keeps its double extension
        let (_, f2) = lib.add_format(id, &conv, "AZW3").unwrap();
        let (_, f3) = lib.add_format(id, &conv, "KEPUB").unwrap();
        let n = |f: i64| -> String { lib.conn().query_row("SELECT name FROM file WHERE id=?", [f], |r| r.get(0)).unwrap() };
        assert!(n(f2).ends_with(" (2).azw3"), "{}", n(f2));
        assert!(n(f3).ends_with(".kepub.epub"), "{}", n(f3));
        assert!(lib.add_format(id, &conv, "../x").is_err());
        // undo then a new action: the stashed copy is garbage-collected
        lib.undo().unwrap();
        assert_eq!(std::fs::read_dir(lib.root().join(META_DIR).join("stash")).unwrap().count(), 1);
        lib.add_format(id, &conv, "PDF").unwrap();
        assert_eq!(std::fs::read_dir(lib.root().join(META_DIR).join("stash")).unwrap().count(), 0);
        assert!(lib.check().unwrap().is_empty(), "{:?}", lib.check().unwrap());
    }

    #[test]
    fn cover_change_is_undoable() {
        let (_d, lib) = lib_with(&[("Dune.epub", epub("Dune", "Frank Herbert", "a"))]);
        let id = id_of(&lib, "Dune");
        assert!(!lib.book(id).unwrap().has_cover);
        let mut png = Vec::new();
        image::DynamicImage::new_rgb8(40, 60).write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png).unwrap();
        lib.set_cover_file(id, Some(&png), "online").unwrap();
        assert!(lib.book(id).unwrap().has_cover);
        assert!(lib.book_dir(id).unwrap().join("cover.jpg").exists());
        lib.undo().unwrap();
        assert!(!lib.book(id).unwrap().has_cover);
        assert!(!lib.book_dir(id).unwrap().join("cover.jpg").exists());
        lib.redo().unwrap();
        assert!(lib.book_dir(id).unwrap().join("cover.jpg").exists());
    }

    fn png(w: u32, h: u32, c: u8) -> Vec<u8> {
        let mut out = Vec::new();
        image::DynamicImage::ImageRgb8(image::RgbImage::from_pixel(w, h, image::Rgb([c, 255 - c, 90]))).write_to(&mut std::io::Cursor::new(&mut out), image::ImageFormat::Png).unwrap();
        out
    }

    fn cover_bytes(lib: &Library, id: i64) -> Option<Vec<u8>> {
        std::fs::read(lib.book_dir(id).unwrap().join("cover.jpg")).ok()
    }

    fn ops(lib: &Library) -> Vec<String> {
        lib.conn().prepare("SELECT op FROM edit_log ORDER BY id").unwrap().query_map([], |r| r.get(0)).unwrap().collect::<rusqlite::Result<_>>().unwrap()
    }

    #[test]
    fn every_cover_change_is_one_op() {
        let (_d, lib) = lib_with(&[("Dune.epub", epub("Dune", "Frank Herbert", "a")), ("Emma.epub", epub("Emma", "Jane Austen", "b"))]);
        let (dune, emma) = (id_of(&lib, "Dune"), id_of(&lib, "Emma"));
        lib.set_cover(dune, &png(40, 60, 10)).unwrap().unwrap();
        lib.set_cover_file(emma, Some(&png(40, 60, 200)), "online").unwrap();
        lib.merge(dune, &[emma], &serde_json::from_value(json!({"cover": emma})).unwrap()).unwrap();
        let all = ops(&lib);
        assert!(all.iter().filter(|o| o.starts_with("cover")).all(|o| o == "cover"), "{all:?}");
        assert_eq!(all.iter().filter(|o| *o == "cover").count(), 3, "{all:?}");
    }

    #[test]
    fn editor_cover_undo_redo() {
        let (_d, lib) = lib_with(&[("Dune.epub", epub("Dune", "Frank Herbert", "a"))]);
        let id = id_of(&lib, "Dune");
        lib.set_cover(id, &png(40, 60, 10)).unwrap().unwrap();
        let first = cover_bytes(&lib, id).unwrap();
        let mut m = Map::new();
        m.insert("title".into(), json!("Dune Messiah"));
        lib.update_book_cover(id, &m, Some(&png(50, 70, 120))).unwrap().unwrap();
        let second = cover_bytes(&lib, id).unwrap();
        assert_ne!(first, second);
        assert_eq!(lib.book(id).unwrap().title, "Dune Messiah");
        let h = lib.history().unwrap().undo.unwrap();
        assert!(h.fields.contains(&"cover".to_string()) && h.fields.contains(&"title".to_string()), "{h:?}");

        lib.undo().unwrap();
        assert_eq!(cover_bytes(&lib, id).unwrap(), first, "previous cover back");
        assert_eq!(lib.book(id).unwrap().title, "Dune");
        let (w, src): (i64, String) = lib.conn().query_row("SELECT w, source FROM cover WHERE book_id=?", [id], |r| Ok((r.get(0)?, r.get(1)?))).unwrap();
        assert_eq!((w, src.as_str()), (40, "user"));

        // reopening runs the blob GC; redo must still find its bytes
        let root = lib.root().to_path_buf();
        drop(lib);
        let lib = Library::open(&root, crate::Options::default()).unwrap();
        lib.redo().unwrap();
        assert_eq!(cover_bytes(&lib, id).unwrap(), second);
        assert_eq!(lib.book(id).unwrap().title, "Dune Messiah");
        lib.undo().unwrap();
        lib.undo().unwrap();
        assert!(cover_bytes(&lib, id).is_none(), "back to no cover");
        assert!(!lib.book(id).unwrap().has_cover);
        assert!(lib.check().unwrap().is_empty(), "{:?}", lib.check().unwrap());
    }

    #[test]
    fn merge_cover_undo() {
        let (_d, lib) = lib_with(&[("Dune.epub", epub("Dune", "Frank Herbert", "a")), ("Dune2.epub", epub("Dune 2", "Frank Herbert", "b"))]);
        let (keep, other) = (id_of(&lib, "Dune"), id_of(&lib, "Dune 2"));
        lib.set_cover(keep, &png(40, 60, 10)).unwrap().unwrap();
        lib.set_cover(other, &png(40, 60, 200)).unwrap().unwrap();
        let (mine, theirs) = (cover_bytes(&lib, keep).unwrap(), cover_bytes(&lib, other).unwrap());
        lib.merge(keep, &[other], &serde_json::from_value(json!({"cover": other})).unwrap()).unwrap();
        assert_eq!(cover_bytes(&lib, keep).unwrap(), theirs);
        let root = lib.root().to_path_buf();
        drop(lib);
        let lib = Library::open(&root, crate::Options::default()).unwrap();
        lib.undo().unwrap();
        assert_eq!(cover_bytes(&lib, keep).unwrap(), mine, "kept book's own cover back");
        assert!(!lib.book(other).unwrap().deleted);
        lib.redo().unwrap();
        assert_eq!(cover_bytes(&lib, keep).unwrap(), theirs);
        assert!(lib.check().unwrap().is_empty(), "{:?}", lib.check().unwrap());
    }

    /// Rows written before M3 (op `cover_file`, uuid snapshots) still undo and redo, and the blob GC keeps their snapshots.
    #[test]
    fn legacy_cover_file_rows_still_undo() {
        let (_d, lib) = lib_with(&[("Dune.epub", epub("Dune", "Frank Herbert", "a")), ("Emma.epub", epub("Emma", "Jane Austen", "b"))]);
        let (dune, emma) = (id_of(&lib, "Dune"), id_of(&lib, "Emma"));
        lib.set_cover(emma, &png(40, 60, 10)).unwrap().unwrap();
        let old = cover_bytes(&lib, emma).unwrap();
        let new = png(30, 45, 200);
        let covers = lib.root().join(META_DIR).join("covers");
        std::fs::write(covers.join("11111111-old.jpg"), &old).unwrap();
        std::fs::write(covers.join("22222222-new.jpg"), &new).unwrap();
        {
            // a legacy online-cover change on Emma (had a cover) and one on Dune (had none), the way merge.rs logged them
            let mut c = lib.conn();
            let tx = c.transaction().unwrap();
            let g = next_grp(&tx).unwrap();
            let snap = |n: &str| format!("{META_DIR}/covers/{n}");
            let before = json!({"file": snap("11111111-old.jpg"), "row": true, "sha256": "x", "w": 40, "h": 60, "source": "user"});
            let after = json!({"file": snap("22222222-new.jpg"), "row": true, "sha256": "y", "w": 30, "h": 45, "source": "online"});
            log(&tx, g, "cover_file", emma, Some("cover"), &before, &after, "done").unwrap();
            log(&tx, g, "cover_file", dune, Some("cover"), &json!({"file": null}), &after, "done").unwrap();
            tx.execute("UPDATE cover SET w=30, h=45, source='online' WHERE book_id=?", [emma]).unwrap();
            tx.execute("INSERT INTO cover(book_id, name, sha256, w, h, source, updated_at) VALUES (?1, 'cover.jpg', 'y', 30, 45, 'online', 0)", [dune]).unwrap();
            tx.commit().unwrap();
        }
        std::fs::write(lib.book_dir(emma).unwrap().join("cover.jpg"), &new).unwrap();
        std::fs::write(lib.book_dir(dune).unwrap().join("cover.jpg"), &new).unwrap();
        let root = lib.root().to_path_buf();
        drop(lib);
        let lib = Library::open(&root, crate::Options::default()).unwrap();
        assert!(covers.join("11111111-old.jpg").exists() && covers.join("22222222-new.jpg").exists(), "GC keeps legacy snapshots");

        lib.undo().unwrap();
        assert_eq!(cover_bytes(&lib, emma).unwrap(), old);
        assert!(cover_bytes(&lib, dune).is_none());
        assert!(!lib.book(dune).unwrap().has_cover);
        let src: String = lib.conn().query_row("SELECT source FROM cover WHERE book_id=?", [emma], |r| r.get(0)).unwrap();
        assert_eq!(src, "user");
        lib.redo().unwrap();
        assert_eq!(cover_bytes(&lib, emma).unwrap(), new);
        assert_eq!(cover_bytes(&lib, dune).unwrap(), new);
        lib.undo().unwrap();
        // a new cover change after the legacy rows uses the unified op and undoes on top of them
        lib.set_cover(dune, &png(40, 60, 99)).unwrap().unwrap();
        lib.undo().unwrap();
        assert!(cover_bytes(&lib, dune).is_none());
        lib.undo().unwrap(); // Emma's own set_cover
        assert!(cover_bytes(&lib, emma).is_none());
    }
}
