//! `library.db` schema (architecture §4.3) and its migrations.
//!
//! * Every syncable entity has an INTEGER rowid for joins plus a `uuid`
//!   (UUIDv7), `updated_at` (unix ms; the HLC of ADR-0013 can replace it
//!   later without a schema change), `origin_device` and a `deleted` tombstone.
//! * Link tables (book_author …) carry no tombstones: a change bumps the
//!   book's `updated_at`, which is what an op-log would key on.
//! * Versioned with `PRAGMA user_version`; [`MIGRATIONS`]`[i]` upgrades
//!   version `i` to `i + 1` inside one transaction.

use anyhow::{Context, Result};
use rusqlite::Connection;

pub const MIGRATIONS: &[&str] = &[
    // v1 — initial schema
    r#"
CREATE TABLE meta(key TEXT PRIMARY KEY, value TEXT NOT NULL);

CREATE TABLE book(
  id INTEGER PRIMARY KEY,
  uuid TEXT NOT NULL UNIQUE,
  short_id TEXT NOT NULL UNIQUE,
  path TEXT NOT NULL,                  -- 'books/<short id> <title head>' (never renamed by edits)
  title TEXT NOT NULL,
  title_sort TEXT NOT NULL,
  subtitle TEXT,
  author_sort TEXT NOT NULL DEFAULT '',
  description TEXT,
  publisher TEXT,
  pubdate TEXT,                        -- 'YYYY-MM-DD HH:MM:SS+00:00' (Calibre style) or NULL
  rating INTEGER NOT NULL DEFAULT 0,   -- 0..10
  page_count INTEGER,
  word_count INTEGER,
  read_status TEXT,
  added_at INTEGER NOT NULL,           -- unix ms
  modified_at INTEGER NOT NULL,        -- metadata last edited (unix ms)
  updated_at INTEGER NOT NULL,
  origin_device TEXT,
  deleted INTEGER NOT NULL DEFAULT 0,  -- 1 = in trash/ (tombstone)
  deleted_at INTEGER,
  trash_path TEXT                      -- 'trash/<dir>' while deleted
);
CREATE INDEX book_deleted ON book(deleted);

CREATE TABLE book_language(book_id INTEGER NOT NULL REFERENCES book(id) ON DELETE CASCADE,
  lang TEXT NOT NULL, position INTEGER NOT NULL, PRIMARY KEY(book_id, lang));

CREATE TABLE author(
  id INTEGER PRIMARY KEY, uuid TEXT NOT NULL UNIQUE,
  name TEXT NOT NULL UNIQUE, sort_name TEXT NOT NULL, link TEXT,
  updated_at INTEGER NOT NULL, origin_device TEXT, deleted INTEGER NOT NULL DEFAULT 0);
CREATE TABLE book_author(
  book_id INTEGER NOT NULL REFERENCES book(id) ON DELETE CASCADE,
  author_id INTEGER NOT NULL REFERENCES author(id),
  role TEXT NOT NULL DEFAULT 'aut',    -- aut / trl / edt …
  position INTEGER NOT NULL,
  PRIMARY KEY(book_id, author_id, role));
CREATE INDEX book_author_a ON book_author(author_id);

CREATE TABLE series(
  id INTEGER PRIMARY KEY, uuid TEXT NOT NULL UNIQUE,
  name TEXT NOT NULL UNIQUE, sort_name TEXT NOT NULL,
  updated_at INTEGER NOT NULL, origin_device TEXT, deleted INTEGER NOT NULL DEFAULT 0);
-- a book can be in several series (FEATURES §10 #8)
CREATE TABLE book_series(
  book_id INTEGER NOT NULL REFERENCES book(id) ON DELETE CASCADE,
  series_id INTEGER NOT NULL REFERENCES series(id),
  series_index REAL NOT NULL DEFAULT 1,
  position INTEGER NOT NULL,
  PRIMARY KEY(book_id, series_id));

-- hierarchical tags use Calibre's '.' separator: 'fiction.sf'
CREATE TABLE tag(
  id INTEGER PRIMARY KEY, uuid TEXT NOT NULL UNIQUE, name TEXT NOT NULL UNIQUE,
  updated_at INTEGER NOT NULL, origin_device TEXT, deleted INTEGER NOT NULL DEFAULT 0);
CREATE TABLE book_tag(
  book_id INTEGER NOT NULL REFERENCES book(id) ON DELETE CASCADE,
  tag_id INTEGER NOT NULL REFERENCES tag(id),
  position INTEGER NOT NULL,
  PRIMARY KEY(book_id, tag_id));

CREATE TABLE identifier(
  book_id INTEGER NOT NULL REFERENCES book(id) ON DELETE CASCADE,
  scheme TEXT NOT NULL, value TEXT NOT NULL,
  PRIMARY KEY(book_id, scheme));

CREATE TABLE file(
  id INTEGER PRIMARY KEY, uuid TEXT NOT NULL UNIQUE,
  book_id INTEGER NOT NULL REFERENCES book(id) ON DELETE CASCADE,
  format TEXT NOT NULL,                -- 'EPUB'
  name TEXT NOT NULL,                  -- file name inside the book dir
  size INTEGER NOT NULL,
  sha256 TEXT NOT NULL,
  mtime INTEGER,                       -- source mtime (unix ms) at import
  role TEXT NOT NULL DEFAULT 'original' CHECK(role IN ('original','derived')),
  derived_from INTEGER REFERENCES file(id),
  drm_flag INTEGER NOT NULL DEFAULT 0,
  source_path TEXT,                    -- where it was imported from (informational)
  updated_at INTEGER NOT NULL, origin_device TEXT, deleted INTEGER NOT NULL DEFAULT 0);
CREATE INDEX file_sha ON file(sha256);
CREATE INDEX file_book ON file(book_id);

CREATE TABLE cover(
  book_id INTEGER PRIMARY KEY REFERENCES book(id) ON DELETE CASCADE,
  name TEXT NOT NULL DEFAULT 'cover.jpg',
  sha256 TEXT, w INTEGER, h INTEGER, source TEXT, dominant_color TEXT, blurhash TEXT,
  updated_at INTEGER NOT NULL);

-- custom fields: definition + typed values (maps Calibre custom_columns)
CREATE TABLE custom_field(
  id INTEGER PRIMARY KEY, uuid TEXT NOT NULL UNIQUE,
  key TEXT NOT NULL UNIQUE, label TEXT NOT NULL,
  type TEXT NOT NULL CHECK(type IN ('text','int','float','bool','date','enum','multi','rating','series','comments')),
  config TEXT,                         -- JSON (enum values, display, calibre column id …)
  updated_at INTEGER NOT NULL, origin_device TEXT, deleted INTEGER NOT NULL DEFAULT 0);
CREATE TABLE custom_value(
  book_id INTEGER NOT NULL REFERENCES book(id) ON DELETE CASCADE,
  field_id INTEGER NOT NULL REFERENCES custom_field(id) ON DELETE CASCADE,
  position INTEGER NOT NULL DEFAULT 0, -- multi-valued fields
  value_text TEXT, value_int INTEGER, value_real REAL,
  PRIMARY KEY(book_id, field_id, position));

CREATE TABLE shelf(
  id INTEGER PRIMARY KEY, uuid TEXT NOT NULL UNIQUE, name TEXT NOT NULL,
  kind TEXT NOT NULL DEFAULT 'manual' CHECK(kind IN ('manual','smart')),
  query TEXT, sort TEXT,
  updated_at INTEGER NOT NULL, origin_device TEXT, deleted INTEGER NOT NULL DEFAULT 0);
CREATE TABLE shelf_book(
  shelf_id INTEGER NOT NULL REFERENCES shelf(id) ON DELETE CASCADE,
  book_id INTEGER NOT NULL REFERENCES book(id) ON DELETE CASCADE,
  position INTEGER NOT NULL DEFAULT 0, added_at INTEGER NOT NULL,
  PRIMARY KEY(shelf_id, book_id));

-- persisted jobs (resumable after a crash)
CREATE TABLE job(
  id INTEGER PRIMARY KEY, uuid TEXT NOT NULL UNIQUE,
  kind TEXT NOT NULL,                  -- 'import'
  payload TEXT NOT NULL,               -- JSON options
  state TEXT NOT NULL CHECK(state IN ('queued','running','done','failed','cancelled')),
  priority INTEGER NOT NULL DEFAULT 0,
  done INTEGER NOT NULL DEFAULT 0, total INTEGER NOT NULL DEFAULT 0,
  error TEXT,
  created_at INTEGER NOT NULL, updated_at INTEGER NOT NULL);
CREATE TABLE job_item(
  job_id INTEGER NOT NULL REFERENCES job(id) ON DELETE CASCADE,
  idx INTEGER NOT NULL,
  payload TEXT NOT NULL,               -- JSON: source files of one book
  state TEXT NOT NULL DEFAULT 'pending' CHECK(state IN ('pending','done','duplicate','failed','skipped')),
  book_id INTEGER, message TEXT,
  PRIMARY KEY(job_id, idx));

-- undo/redo: field-level before/after, grouped per user action
CREATE TABLE edit_log(
  id INTEGER PRIMARY KEY,
  grp INTEGER NOT NULL,
  ts INTEGER NOT NULL,
  op TEXT NOT NULL,                    -- 'set' | 'trash' | 'restore' | 'rename'
  book_id INTEGER NOT NULL,
  field TEXT,                          -- for 'set'
  before TEXT, after TEXT,             -- JSON
  undone INTEGER NOT NULL DEFAULT 0,
  state TEXT NOT NULL DEFAULT 'done' CHECK(state IN ('pending','done')));
CREATE INDEX edit_log_grp ON edit_log(grp);
"#,
    // ---- M2 slice 5 (F-204/205/206/213): inbox suggestions + field locks.
    // Additive only; the coordinator may renumber this block.
    r#"
-- per-book per-field locks: online fetch and cleanup rules never overwrite a locked field
CREATE TABLE field_lock(
  book_id INTEGER NOT NULL REFERENCES book(id) ON DELETE CASCADE,
  field TEXT NOT NULL,                 -- 'title' | 'authors' | … | 'cover'
  locked_at INTEGER NOT NULL,
  PRIMARY KEY(book_id, field));

-- 待整理 (Inbox): suggestions from the cleanup rules (F-213), possible
-- duplicates, broken files, online lookups. Nothing here is applied until the
-- user accepts it; rejected rows stay so the same suggestion never resurfaces.
CREATE TABLE suggestion(
  id INTEGER PRIMARY KEY AUTOINCREMENT, -- ids are never reused: the UI may hold stale ones
  book_id INTEGER REFERENCES book(id) ON DELETE CASCADE,  -- NULL: a failed import item
  kind TEXT NOT NULL CHECK(kind IN ('metadata','duplicate','broken','weak')),
  rule TEXT NOT NULL,                  -- 'filename' | 'casing' | 'author_order' | 'whitespace' | 'language' | 'duplicate' | 'broken' | 'weak' | 'online'
  field TEXT,                          -- metadata field for kind 'metadata'
  old TEXT, new TEXT,                  -- JSON values
  other_book INTEGER REFERENCES book(id) ON DELETE CASCADE, -- duplicate partner
  confidence REAL NOT NULL,
  note TEXT,
  state TEXT NOT NULL DEFAULT 'open' CHECK(state IN ('open','accepted','rejected')),
  fingerprint TEXT NOT NULL,           -- identity of the suggestion (remembers rejections)
  created_at INTEGER NOT NULL,
  decided_at INTEGER);
CREATE UNIQUE INDEX suggestion_fp ON suggestion(coalesce(book_id, 0), fingerprint);
CREATE INDEX suggestion_state ON suggestion(state, rule);
"#,
    // ---- F-207 smart shelves & lists (M2 slice 4) — self-contained block,
    // renumber freely when merging with other slices' migrations.
    // `position` orders the sidebar; `builtin` names a seeded shelf
    // ('recent' | 'reading' | 'unread' | 'nocover' | 'nometa'), see shelves.rs.
    r#"
ALTER TABLE shelf ADD COLUMN position INTEGER NOT NULL DEFAULT 0;
ALTER TABLE shelf ADD COLUMN builtin TEXT;
CREATE INDEX IF NOT EXISTS shelf_book_book ON shelf_book(book_id);
CREATE INDEX IF NOT EXISTS shelf_book_pos ON shelf_book(shelf_id, position);
"#,
    // ---- end F-207
    // ---------------------------------------------------------------------
    // v2 — Calibre migration (M2 slice 3, F-202). Additive only: three new
    // tables, nothing existing is altered. (Coordinator: renumber freely if
    // another slice lands its own v2 first; this block has no dependencies
    // beyond v1.)
    r#"
-- which Calibre book a migrated book came from; drives incremental re-runs
CREATE TABLE calibre_source(
  book_id INTEGER PRIMARY KEY REFERENCES book(id) ON DELETE CASCADE,
  library_uuid TEXT NOT NULL,          -- Calibre library_id.uuid
  calibre_id INTEGER NOT NULL,         -- books.id (informational; uuid is the key)
  calibre_uuid TEXT NOT NULL,          -- books.uuid
  last_modified TEXT NOT NULL,         -- books.last_modified as stored by Calibre
  migrated_at INTEGER NOT NULL,        -- unix ms of the last create/update
  UNIQUE(library_uuid, calibre_uuid));

-- Calibre saved searches / virtual libraries that became smart shelves.
-- shelf.query keeps the Calibre search expression verbatim (syntax='calibre').
CREATE TABLE calibre_shelf(
  shelf_id INTEGER PRIMARY KEY REFERENCES shelf(id) ON DELETE CASCADE,
  library_uuid TEXT NOT NULL,
  kind TEXT NOT NULL CHECK(kind IN ('saved_search','virtual_library')),
  name TEXT NOT NULL,
  query TEXT NOT NULL,
  UNIQUE(library_uuid, kind, name));

-- Calibre highlights / bookmarks / last-read positions mapped to the app's
-- reading-data shape (JSON), waiting to be merged into userdata.db (which
-- lives outside the library). imported_at is set once merged.
CREATE TABLE calibre_annotation(
  book_id INTEGER NOT NULL REFERENCES book(id) ON DELETE CASCADE,
  ann_id TEXT NOT NULL,                -- highlight cfi / bookmark id / 'progress'
  kind TEXT NOT NULL CHECK(kind IN ('hl','bookmark','progress')),
  data TEXT NOT NULL,
  imported_at INTEGER,
  PRIMARY KEY(book_id, ann_id));
CREATE INDEX calibre_annotation_pending ON calibre_annotation(imported_at);
"#,
];

pub fn version(c: &Connection) -> Result<i64> {
    Ok(c.query_row("PRAGMA user_version", [], |r| r.get(0))?)
}

/// Bring `c` to the latest schema. Refuses a database from a newer app.
pub fn migrate(c: &mut Connection) -> Result<()> {
    let v = version(c)? as usize;
    anyhow::ensure!(
        v <= MIGRATIONS.len(),
        "library.db schema v{v} is newer than this app (v{}); please update Bookshelf",
        MIGRATIONS.len()
    );
    for (i, sql) in MIGRATIONS.iter().enumerate().skip(v) {
        let tx = c.transaction()?;
        tx.execute_batch(sql).with_context(|| format!("migration to v{}", i + 1))?;
        tx.pragma_update(None, "user_version", (i + 1) as i64)?;
        tx.commit()?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn migrates_and_refuses_newer() {
        let mut c = Connection::open_in_memory().unwrap();
        migrate(&mut c).unwrap();
        assert_eq!(version(&c).unwrap(), MIGRATIONS.len() as i64);
        migrate(&mut c).unwrap(); // idempotent
        c.pragma_update(None, "user_version", 99).unwrap();
        assert!(migrate(&mut c).is_err());
    }
}
