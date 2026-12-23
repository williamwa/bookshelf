//! F-202 Calibre → Bookshelf migration: full run, field coverage, idempotent
//! re-run, changed-book update, conflicts, deleted-in-source, crash/resume
//! (SIGKILL of `bslib migrate`), and a read-only check of the source tree.
//!
//! Sources are synthetic Calibre libraries from `tools/synth-library`
//! (built on demand, release profile) over a tiny generated corpus.
//! `BS_MIGRATE_BOOKS` overrides the size of the coverage test (default 5000).

use std::collections::BTreeMap;
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::OnceLock;

use bs_library::{Library, Options};

fn bslib() -> Command {
    Command::new(env!("CARGO_BIN_EXE_bslib"))
}

/// Build `synth-library` (release; cover rendering is slow in debug) once.
fn synth_bin() -> PathBuf {
    static BIN: OnceLock<PathBuf> = OnceLock::new();
    BIN.get_or_init(|| {
        let ok = Command::new(env!("CARGO"))
            .args(["build", "-q", "--release", "-p", "synth-library"])
            .current_dir(env!("CARGO_MANIFEST_DIR"))
            .status()
            .unwrap()
            .success();
        assert!(ok, "cargo build -p synth-library failed");
        let out = Command::new(env!("CARGO"))
            .args(["metadata", "--format-version", "1", "--no-deps"])
            .current_dir(env!("CARGO_MANIFEST_DIR"))
            .output()
            .unwrap();
        let v: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
        PathBuf::from(v["target_directory"].as_str().unwrap())
            .join("release")
            .join("synth-library")
    })
    .clone()
}

fn epub(path: &Path, i: usize, pad: usize) {
    let mut w = zip::ZipWriter::new(std::fs::File::create(path).unwrap());
    let st =
        zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);
    let opf = format!(
        r#"<?xml version="1.0"?><package xmlns="http://www.idpf.org/2007/opf" version="3.0"><metadata xmlns:dc="http://purl.org/dc/elements/1.1/"><dc:title>Corpus {i}</dc:title></metadata><manifest><item id="t" href="t.xhtml" media-type="application/xhtml+xml"/></manifest><spine><itemref idref="t"/></spine></package>"#
    );
    let body = "x".repeat(4000 + i * 131 + pad);
    for (n, b) in [
        ("mimetype", "application/epub+zip"),
        (
            "META-INF/container.xml",
            r#"<container><rootfiles><rootfile full-path="content.opf"/></rootfiles></container>"#,
        ),
        ("content.opf", &opf),
        ("t.xhtml", &body),
    ] {
        w.start_file(n, st).unwrap();
        w.write_all(b.as_bytes()).unwrap();
    }
    w.finish().unwrap();
}

fn corpus(dir: &Path) -> PathBuf {
    let c = dir.join("corpus");
    std::fs::create_dir_all(&c).unwrap();
    for i in 0..6 {
        epub(&c.join(format!("c{i}.epub")), i, 0);
    }
    std::fs::write(
        c.join("c.pdf"),
        [b"%PDF-1.4\n".as_slice(), &vec![7u8; 30_000]].concat(),
    )
    .unwrap();
    c
}

/// A synthetic Calibre library of `n` books under `dir/cal`.
fn calibre(dir: &Path, n: usize, seed: u64) -> PathBuf {
    calibre_with(dir, n, seed, &[])
}

fn calibre_with(dir: &Path, n: usize, seed: u64, extra: &[&str]) -> PathBuf {
    let c = corpus(dir);
    let out = dir.join("cal");
    let st = Command::new(synth_bin())
        .arg("--out")
        .arg(&out)
        .args([
            "--count",
            &n.to_string(),
            "--seed",
            &seed.to_string(),
            "--link-mode",
            "copy",
        ])
        .arg("--files")
        .arg(&c)
        .args(extra)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .unwrap();
    assert!(st.success(), "synth-library failed");
    out
}

/// Edit the Calibre DB the way Calibre would (its triggers need these functions).
fn calibre_sql(root: &Path, sql: &[&str]) {
    let c = rusqlite::Connection::open(root.join("metadata.db")).unwrap();
    use rusqlite::functions::FunctionFlags;
    c.create_scalar_function("title_sort", 1, FunctionFlags::SQLITE_UTF8, |ctx| {
        ctx.get::<String>(0)
    })
    .unwrap();
    c.create_scalar_function("uuid4", 0, FunctionFlags::SQLITE_UTF8, |_| {
        Ok(uuid::Uuid::now_v7().to_string())
    })
    .unwrap();
    c.create_scalar_function("books_list_filter", 1, FunctionFlags::SQLITE_UTF8, |_| {
        Ok(1)
    })
    .unwrap();
    for s in sql {
        c.execute_batch(s).unwrap_or_else(|e| panic!("{s}: {e}"));
    }
}

/// Path → (size, mtime ns, sha256) of every file, plus every directory.
fn tree(root: &Path) -> BTreeMap<String, (u64, u128, String)> {
    use sha2::Digest;
    let mut out = BTreeMap::new();
    let mut stack = vec![root.to_path_buf()];
    while let Some(d) = stack.pop() {
        for e in std::fs::read_dir(&d).unwrap().flatten() {
            let p = e.path();
            let rel = p.strip_prefix(root).unwrap().to_string_lossy().to_string();
            let m = std::fs::symlink_metadata(&p).unwrap();
            let mt = m
                .modified()
                .unwrap()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos();
            if m.is_dir() {
                out.insert(format!("{rel}/"), (0, mt, String::new()));
                stack.push(p);
            } else {
                let h: String = sha2::Sha256::digest(std::fs::read(&p).unwrap())
                    .iter()
                    .map(|b| format!("{b:02x}"))
                    .collect();
                out.insert(rel, (m.len(), mt, h));
            }
        }
    }
    out
}

fn migrate(cal: &Path, target: &Path) -> serde_json::Value {
    let out = bslib()
        .arg("migrate")
        .arg(cal)
        .arg(target)
        .args(["--threads", "4", "--quiet"])
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "migrate failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    serde_json::from_slice(&out.stdout).unwrap()
}

fn check(root: &Path) -> i64 {
    let out = bslib().arg("check").arg(root).output().unwrap();
    assert!(
        out.status.success(),
        "check: {}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    let v: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    v["books"].as_i64().unwrap()
}

fn one(root: &Path, sql: &str) -> i64 {
    let c = rusqlite::Connection::open(root.join("library.db")).unwrap();
    c.query_row(sql, [], |r| r.get(0)).unwrap()
}

#[test]
fn full_rerun_update_conflict_readonly() {
    let d = tempfile::tempdir().unwrap();
    let cal = calibre(d.path(), 300, 7);
    let bs = d.path().join("bs");
    let before = tree(&cal);

    // 1) full migration
    let v = migrate(&cal, &bs);
    assert_eq!(v["new"], 300, "{v}");
    assert_eq!(v["failed"], 0);
    assert_eq!(v["coverage_percent"].as_f64().unwrap(), 100.0, "{v}");
    assert_eq!(check(&bs), 300);
    let lib = Library::open(&bs, Options::default()).unwrap();
    let rep = lib.migrate_report(v["job"].as_i64().unwrap()).unwrap();
    // every non-composite custom column became a field, the composite one is reported
    let migrated = rep
        .custom_columns
        .iter()
        .filter(|c| c.status == "migrated")
        .count();
    assert_eq!(migrated, 20);
    assert!(rep.custom_columns.iter().any(|c| c.datatype == "composite"
        && c.status == "skipped"
        && c.reason.as_deref().unwrap_or("").contains("template")));
    assert!(rep.skipped.iter().any(|s| s.what.contains("titleauthor")));
    // saved searches (5) + virtual libraries (3) → smart shelves
    assert_eq!(rep.shelves.len(), 8);
    drop(lib);
    assert_eq!(
        one(
            &bs,
            "SELECT count(*) FROM shelf WHERE kind='smart' AND query IS NOT NULL"
        ),
        8
    );
    assert_eq!(one(&bs, "SELECT count(*) FROM custom_field"), 20);
    shelf_queries_converted(&bs);
    assert!(
        one(
            &bs,
            "SELECT count(*) FROM calibre_annotation WHERE kind='hl'"
        ) > 0
    );
    assert!(
        one(
            &bs,
            "SELECT count(*) FROM calibre_annotation WHERE kind='progress'"
        ) > 0
    );
    // highlights the generator put on PDFs: imported without a position
    assert!(one(&bs, "SELECT count(*) FROM calibre_annotation WHERE kind='hl' AND json_extract(data,'$.cfi')=''") > 0);
    // the Calibre uuid is kept as the book uuid (reading data keyed by it carries over)
    assert_eq!(one(&bs, "SELECT count(*) FROM book b JOIN calibre_source cs ON cs.book_id=b.id WHERE b.uuid=cs.calibre_uuid"), 300);
    assert_eq!(tree(&cal), before, "the Calibre library was modified");

    // 2) idempotent re-run
    let v = migrate(&cal, &bs);
    assert_eq!(
        (
            v["new"].as_i64(),
            v["updated"].as_i64(),
            v["unchanged"].as_i64()
        ),
        (Some(0), Some(0), Some(300)),
        "{v}"
    );
    assert_eq!(v["coverage_percent"].as_f64().unwrap(), 100.0);
    assert_eq!(check(&bs), 300);
    assert_eq!(one(&bs, "SELECT count(*) FROM custom_field"), 20);
    assert_eq!(one(&bs, "SELECT count(*) FROM shelf WHERE builtin IS NULL"), 8);
    assert_eq!(
        tree(&cal),
        before,
        "the Calibre library was modified by a re-run"
    );

    // 3) changes in Calibre: metadata, a replaced EPUB, a deleted book,
    //    and a book also edited in Bookshelf (conflict → kept)
    let c = rusqlite::Connection::open(cal.join("metadata.db")).unwrap();
    let (fid, path, stem): (i64, String, String) = c
        .query_row("SELECT b.id, b.path, d.name FROM books b JOIN data d ON d.book=b.id WHERE d.format='EPUB' ORDER BY b.id LIMIT 1", [], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
        .unwrap();
    let ids: Vec<i64> = c
        .prepare("SELECT id FROM books WHERE id<>? ORDER BY id LIMIT 3")
        .unwrap()
        .query_map([fid], |r| r.get(0))
        .unwrap()
        .map(|r| r.unwrap())
        .collect();
    drop(c);
    let (meta_id, gone_id, conflict_id) = (ids[0], ids[1], ids[2]);
    let new_epub = cal.join(&path).join(format!("{stem}.epub"));
    epub(&new_epub, 99, 7777);
    let lm = "2026-12-01 10:00:00+00:00";
    calibre_sql(
        &cal,
        &[
            &format!("UPDATE books SET title='Renamed In Calibre', last_modified='{lm}' WHERE id={meta_id}"),
            "INSERT OR IGNORE INTO ratings(rating) VALUES (8)",
            &format!("DELETE FROM books_ratings_link WHERE book={meta_id}"),
            &format!("INSERT INTO books_ratings_link(book, rating) SELECT {meta_id}, id FROM ratings WHERE rating=8 LIMIT 1"),
            &format!("UPDATE books SET last_modified='{lm}' WHERE id={fid}"),
            &format!("UPDATE data SET uncompressed_size={} WHERE book={fid} AND format='EPUB'", std::fs::metadata(&new_epub).unwrap().len()),
            &format!("DELETE FROM books WHERE id={gone_id}"),
            &format!("UPDATE books SET title='Calibre Side Edit', last_modified='{lm}' WHERE id={conflict_id}"),
        ],
    );
    let conflict_bs = one(
        &bs,
        &format!("SELECT book_id FROM calibre_source WHERE calibre_id={conflict_id}"),
    );
    {
        let c = rusqlite::Connection::open(bs.join("library.db")).unwrap();
        c.execute(
            "UPDATE book SET title='Bookshelf Side Edit', modified_at=?1 WHERE id=?2",
            rusqlite::params![bs_library::now_ms() + 1000, conflict_bs],
        )
        .unwrap();
    }
    let before = tree(&cal);
    let v = migrate(&cal, &bs);
    assert_eq!(v["updated"], 2, "{v}");
    assert_eq!(v["conflicts"], 1, "{v}");
    assert_eq!(v["deleted_in_source"], 1, "{v}");
    assert_eq!(v["unchanged"], 296, "{v}");
    assert_eq!(
        check(&bs),
        300,
        "a book deleted in Calibre must not be deleted"
    );
    let meta_bs = one(
        &bs,
        &format!("SELECT book_id FROM calibre_source WHERE calibre_id={meta_id}"),
    );
    let lib = Library::open(&bs, Options::default()).unwrap();
    let b = lib.book(meta_bs).unwrap();
    assert_eq!(b.title, "Renamed In Calibre");
    assert_eq!(b.rating, 8);
    assert_eq!(lib.book(conflict_bs).unwrap().title, "Bookshelf Side Edit");
    // the replaced EPUB: new copy live, old row retired, old file gone
    let f_bs = one(
        &bs,
        &format!("SELECT book_id FROM calibre_source WHERE calibre_id={fid}"),
    );
    let fb = lib.book(f_bs).unwrap();
    let e = fb.files.iter().find(|f| f.format == "EPUB").unwrap();
    assert_eq!(e.size as u64, std::fs::metadata(&new_epub).unwrap().len());
    assert_eq!(
        std::fs::metadata(bs.join(&fb.path).join(&e.name))
            .unwrap()
            .len(),
        e.size as u64
    );
    let rep = lib.migrate_report(v["job"].as_i64().unwrap()).unwrap();
    // the only mismatch left is the conflicting title we chose to keep
    assert!(
        rep.coverage
            .mismatches
            .iter()
            .all(|m| m.calibre_id == conflict_id),
        "{:?}",
        rep.coverage.mismatches
    );
    assert!(rep.coverage.percent >= 99.0);
    assert!(rep
        .warnings
        .iter()
        .any(|w| w.contains("deleted in Calibre")));
    assert!(rep.summary().contains("migration report"));
    assert_eq!(
        tree(&cal),
        before,
        "the Calibre library was modified by an update run"
    );
}

/// Field coverage on a 5k-book library (≥ 99 %), timing printed.
#[test]
fn coverage_5k() {
    let n: usize = std::env::var("BS_MIGRATE_BOOKS")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(5000);
    let d = tempfile::tempdir().unwrap();
    let cal = calibre(d.path(), n, 42);
    let before = tree(&cal);
    let bs = d.path().join("bs");
    let t = std::time::Instant::now();
    let v = migrate(&cal, &bs);
    eprintln!(
        "migrated {n} books in {:.1}s: {v}",
        t.elapsed().as_secs_f64()
    );
    assert_eq!(v["new"].as_u64().unwrap() as usize, n);
    assert_eq!(v["failed"], 0);
    let pct = v["coverage_percent"].as_f64().unwrap();
    assert!(pct >= 99.0, "coverage {pct}");
    assert_eq!(check(&bs) as usize, n);
    assert_eq!(tree(&cal), before, "the Calibre library was modified");
}

/// End of a kill epoch: a plain run completes the migration with every book
/// exactly once, and a further run finds nothing to do.
fn finish_migration(cal: &Path, bs: &Path, n: usize) {
    let v = migrate(cal, bs);
    assert_eq!(check(bs) as usize, n);
    assert_eq!(v["failed"], 0, "{v}");
    assert_eq!(v["coverage_percent"].as_f64().unwrap(), 100.0, "{v}");
    assert_eq!(one(bs, "SELECT count(DISTINCT calibre_uuid) FROM calibre_source") as usize, n);
    let v = migrate(cal, bs);
    assert_eq!(v["unchanged"].as_u64().unwrap() as usize, n, "{v}");
    let staging = bs.join(".bookshelf/staging");
    assert!(!staging.exists() || std::fs::read_dir(&staging).unwrap().next().is_none());
}

/// SIGKILL `bslib migrate` at random moments; after every kill the library
/// is consistent, the count never goes down, and a final run completes the
/// migration with every book exactly once. Even kills come right after the
/// n-th finished book, odd ones after a delay drawn from the duration of a
/// measured uninterrupted migration; the target starts over once full, so
/// (nearly) every kill hits a live migration.
#[test]
fn kill_during_migration() {
    const N: usize = 400;
    let loops: usize = std::env::var("BS_CRASH_LOOPS").ok().and_then(|s| s.parse().ok()).unwrap_or(10);
    let d = tempfile::tempdir().unwrap();
    let cal = calibre(d.path(), N, 3);
    let before = tree(&cal);
    let create = |bs: &Path| assert!(bslib().arg("create").arg(bs).stdout(Stdio::null()).status().unwrap().success());
    // calibration: one uninterrupted migration, and a rerun with nothing to do
    let (full, noop) = {
        let bs = d.path().join("calibrate");
        create(&bs);
        let t = std::time::Instant::now();
        migrate(&cal, &bs);
        let full = t.elapsed();
        let t = std::time::Instant::now();
        migrate(&cal, &bs);
        let noop = t.elapsed();
        assert_eq!(check(&bs) as usize, N);
        let _ = std::fs::remove_dir_all(&bs);
        (full, noop)
    };
    eprintln!("uninterrupted migration of {N} books: {full:?} (rerun: {noop:?})");
    let per_book = full.saturating_sub(noop) / N as u32;
    let mut rng: u64 = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos() as u64 | 1;
    let mut next = move || {
        rng ^= rng << 13;
        rng ^= rng >> 7;
        rng ^= rng << 17;
        rng
    };
    let mut epoch = 0;
    let mut bs = d.path().join("bs0");
    create(&bs);
    let mut last = 0;
    let (mut mid, mut partial) = (0, 0);
    for k in 0..loops {
        if last as usize == N {
            finish_migration(&cal, &bs, N);
            let _ = std::fs::remove_dir_all(&bs);
            epoch += 1;
            bs = d.path().join(format!("bs{epoch}"));
            create(&bs);
            last = 0;
        }
        let mut child = bslib()
            .arg("migrate")
            .arg(&cal)
            .arg(&bs)
            .args(["--threads", "4", "--verbose", "--quiet"])
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        let mut lines = BufReader::new(child.stdout.take().unwrap()).lines();
        let what = if k % 2 == 0 {
            // kill after a random number of finished books
            let want = 1 + (next() % 60) as usize;
            let mut seen = 0;
            while seen < want {
                match lines.next() {
                    Some(Ok(l)) if l.starts_with("progress ") => seen += 1,
                    Some(Ok(_)) => {}
                    _ => break,
                }
            }
            format!("after {seen} books")
        } else {
            // kill uniformly within the expected duration (startup + remaining
            // books, capped at a quarter of them so an epoch takes several kills);
            // drain stdout meanwhile so the child never blocks on the pipe
            let rem = (N - last as usize).min(N / 4) as u32;
            let window = (noop + per_book * rem).as_micros().max(1000) as u64;
            let delay = std::time::Duration::from_micros(next() % window);
            std::thread::spawn(move || lines.for_each(drop));
            std::thread::sleep(delay);
            format!("after {:.1} ms", delay.as_secs_f64() * 1e3)
        };
        let finished = child.try_wait().unwrap().is_some();
        let _ = child.kill();
        let _ = child.wait();
        let n = check(&bs);
        assert!(n >= last, "book count went down: {last} → {n}");
        assert!(n as usize <= N);
        assert_eq!(one(&bs, "SELECT count(*) FROM book"), one(&bs, "SELECT count(*) FROM calibre_source"), "book without its Calibre origin");
        if !finished {
            mid += 1;
            if (n as usize) < N {
                partial += 1;
            }
        }
        eprintln!("kill {k} (epoch {epoch}) {what}: {n} in library{}", if finished { " (had finished)" } else { "" });
        last = n;
    }
    finish_migration(&cal, &bs, N);
    assert_eq!(tree(&cal), before, "the Calibre library was modified");
    eprintln!("{mid}/{loops} kills landed mid-run ({partial} left a partially migrated library); {} epochs", epoch + 1);
    assert!(mid * 2 >= loops, "only {mid}/{loops} kills landed mid-run");
    assert!(partial * 3 >= loops, "only {partial}/{loops} kills left a partially migrated library");
}

/// Saved searches / virtual libraries become shelves in our query language
/// (the Calibre original stays in calibre_shelf) and evaluate on the index,
/// custom columns included.
fn shelf_queries_converted(bs: &Path) {
    let lib = Library::open(bs, Options::default()).unwrap();
    let shelves = lib.shelves().unwrap();
    let idx = lib.index().unwrap();
    let get = |n: &str| shelves.iter().find(|s| s.name == n).unwrap_or_else(|| panic!("no shelf {n}"));
    assert_eq!(get("高分科幻").query.as_deref(), Some("tag:\"Science Fiction\" rating:>=4"));
    assert_eq!(get("Fiction").query.as_deref(), Some("tag:Fiction OR tag:\"Science Fiction\""));
    assert_eq!(get("Recently added").query.as_deref(), Some("added:<30d"));
    let o = get("Unread long books").calibre.as_ref().unwrap();
    assert_eq!(o.query, "#read:false and #pages:>400");
    // the synthetic library has no #pages column: dropped and reported
    assert_eq!((o.converted.as_str(), o.unsupported.len(), o.edited), ("#read:false", 1, false), "{o:?}");
    assert!(o.unsupported[0].starts_with("#pages:>400"));
    assert!(get("Series in progress").calibre.as_ref().unwrap().unsupported.is_empty());
    for s in shelves.iter().filter(|s| s.calibre.is_some()) {
        let q = bs_calibre::query::parse(s.query.as_deref().unwrap()).unwrap_or_else(|e| panic!("{}: {e}", s.name));
        let n = idx.query_rows(&q, &Default::default()).len();
        if s.name == "中文书" {
            assert_eq!(n as i64, one_conn(&lib, "SELECT count(DISTINCT book_id) FROM book_language WHERE lang='zho'"));
        }
    }
    // custom column search agrees with the stored values
    let q = bs_calibre::query::parse(get("Unread long books").query.as_deref().unwrap()).unwrap();
    let got = idx.query_rows(&q, &Default::default()).len() as i64;
    drop(lib);
    let want = one(bs, "SELECT count(*) FROM book b WHERE b.deleted=0 AND NOT EXISTS(SELECT 1 FROM custom_value v JOIN custom_field f ON f.id=v.field_id WHERE f.key='read' AND v.book_id=b.id AND v.value_int=1)");
    assert_eq!(got, want);
    assert!(got > 0);
}

fn one_conn(lib: &Library, sql: &str) -> i64 {
    let c = rusqlite::Connection::open(lib.db_path()).unwrap();
    c.query_row(sql, [], |r| r.get(0)).unwrap()
}

fn copy_dir(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).unwrap();
    for e in std::fs::read_dir(from).unwrap().flatten() {
        let p = e.path();
        if p.is_dir() {
            copy_dir(&p, &to.join(e.file_name()));
        } else {
            std::fs::copy(&p, to.join(e.file_name())).unwrap();
        }
    }
}

/// Migrating a Calibre library into a library that already has its books:
/// new books matching an existing one by uuid, ISBN, or title + authors
/// are skipped and listed with the matched book; the verification does not
/// count them as missing; `import_duplicates` imports them anyway.
#[test]
fn duplicates_skipped_and_reported() {
    use bs_library::migrate::MigrateOptions;
    let d = tempfile::tempdir().unwrap();
    let n = 12;
    let cal = calibre(d.path(), n, 3);
    let bs = d.path().join("bs");
    migrate(&cal, &bs);
    assert_eq!(check(&bs), n as i64);

    // the same books in another Calibre library: new library uuid, new book uuids except A,
    // B keeps its ISBN, C and D lose theirs, D gets a title nobody has
    let cal2 = d.path().join("cal2");
    copy_dir(&cal, &cal2);
    let ids: Vec<i64> = {
        let c = rusqlite::Connection::open(cal2.join("metadata.db")).unwrap();
        let mut s = c.prepare("SELECT id FROM books WHERE id IN (SELECT book FROM identifiers WHERE type='isbn') AND id IN (SELECT book FROM books_authors_link) ORDER BY id").unwrap();
        s.query_map([], |r| r.get(0)).unwrap().map(Result::unwrap).collect()
    };
    assert!(ids.len() >= 4, "synthetic books have ISBNs and authors");
    let (a, b, cc, dd) = (ids[0], ids[1], ids[2], ids[3]);
    calibre_sql(&cal2, &[
        "UPDATE library_id SET uuid=uuid4()",
        &format!("UPDATE books SET uuid=uuid4() WHERE id<>{a}"),
        &format!("DELETE FROM identifiers WHERE book IN ({cc},{dd})"),
        &format!("UPDATE books SET title='Zz Quite Unlike Any Other' WHERE id={dd}"),
    ]);
    let title_of = |id: i64| -> String {
        let c = rusqlite::Connection::open(cal2.join("metadata.db")).unwrap();
        c.query_row("SELECT title FROM books WHERE id=?", [id], |r| r.get(0)).unwrap()
    };

    let lib = Library::open(&bs, Options::default()).unwrap();
    let pv = lib.migrate_preview(&cal2).unwrap();
    assert_eq!((pv.new, pv.duplicates), (n, n - 1));

    let rep = lib.migrate_with(&cal2, 2, MigrateOptions::default(), &|_| {}).unwrap();
    assert_eq!((rep.new, rep.failed, rep.duplicates.len()), (1, 0, n - 1), "{}", rep.summary());
    let why = |id: i64| rep.duplicates.iter().find(|x| x.calibre_id == id).map(|x| (x.why.as_str(), x.book_title.clone()));
    assert_eq!(why(a), Some(("uuid", title_of(a))));
    assert_eq!(why(b), Some(("isbn", title_of(b))));
    assert_eq!(why(cc).map(|x| x.0), Some("title_authors"));
    assert_eq!(why(dd), None);
    assert_eq!(one_conn(&lib, "SELECT count(*) FROM book WHERE deleted=0"), n as i64 + 1);
    assert_eq!(one_conn(&lib, "SELECT count(*) FROM book WHERE title='Zz Quite Unlike Any Other'"), 1);
    // the matched books are real, live books of the library
    for x in &rep.duplicates {
        assert_eq!(one_conn(&lib, &format!("SELECT count(*) FROM book WHERE deleted=0 AND id={}", x.book_id)), 1);
    }
    let cov = &rep.coverage;
    assert_eq!((cov.books_migrated, cov.duplicates_skipped), (1, n - 1));
    assert!(cov.percent >= 99.9, "{}", rep.summary());
    assert!(rep.summary().contains("Already in the library, not imported (11)"), "{}", rep.summary());
    let v = lib.verify_migration(&cal2).unwrap();
    assert_eq!((v.books_migrated, v.duplicates_skipped), (1, n - 1));
    assert!(v.percent >= 99.9);

    // import anyway: the skipped ones are planned as new again and imported (A gets a fresh uuid)
    let rep = lib.migrate_with(&cal2, 2, MigrateOptions { import_duplicates: true }, &|_| {}).unwrap();
    assert_eq!((rep.new, rep.failed, rep.unchanged, rep.duplicates.len()), (n - 1, 0, 1, 0), "{}", rep.summary());
    assert_eq!(one_conn(&lib, "SELECT count(*) FROM book WHERE deleted=0"), 2 * n as i64);
    assert_eq!(rep.coverage.books_migrated, n);
    drop(lib);
    assert_eq!(check(&bs), 2 * n as i64);
}

/// Probable duplicates within the Calibre library itself (synth-library's
/// deliberate ones: a later record with the same title + authors, or the same
/// ISBN, as an earlier one) are all imported, never merged or skipped, and
/// listed as groups in the preview, the report and the text summary.
#[test]
fn self_duplicates_imported_and_reported() {
    let d = tempfile::tempdir().unwrap();
    let n = 60;
    let cal = calibre_with(d.path(), n, 11, &["--self-dups", "6"]);
    let gen: serde_json::Value = serde_json::from_slice(&std::fs::read(cal.with_extension("gen.json")).unwrap()).unwrap();
    let made: Vec<(i64, i64, String)> = gen["self_dups"].as_array().unwrap().iter().map(|x| (x[0].as_i64().unwrap(), x[1].as_i64().unwrap(), x[2].as_str().unwrap().to_string())).collect();
    assert_eq!(made.len(), 6, "{gen}");
    assert!(made.iter().any(|m| m.2 == "isbn") && made.iter().any(|m| m.2 == "title_authors"), "{made:?}");
    // an intentional other edition that is not a duplicate: same title + author, other series index
    let (a, b) = (made[0].0, made[0].1);
    calibre_sql(&cal, &[
        "INSERT INTO series(name) VALUES ('Zz Series')",
        &format!("DELETE FROM books_series_link WHERE book IN ({a},{b})"),
        &format!("INSERT INTO books_series_link(book, series) VALUES ({a}, (SELECT id FROM series WHERE name='Zz Series')), ({b}, (SELECT id FROM series WHERE name='Zz Series'))"),
        &format!("UPDATE books SET series_index=1 WHERE id={a}"),
        &format!("UPDATE books SET series_index=2 WHERE id={b}"),
    ]);
    let made = &made[1..];
    let bs = d.path().join("bs");
    let lib = Library::create(&bs, Options::default()).unwrap();
    let pv = lib.migrate_preview(&cal).unwrap();
    let group_of = |groups: &[bs_library::migrate::SelfDupGroup], id: i64| groups.iter().position(|g| g.books.iter().any(|x| x.calibre_id == id));
    for (x, y, why) in made {
        let g = group_of(&pv.self_duplicates, *x).unwrap_or_else(|| panic!("#{x} not grouped: {:?}", pv.self_duplicates));
        assert_eq!(group_of(&pv.self_duplicates, *y), Some(g), "#{x} and #{y}");
        assert!(pv.self_duplicates[g].why.contains(why), "{:?}", pv.self_duplicates[g]);
        let bk = pv.self_duplicates[g].books.iter().find(|k| k.calibre_id == *y).unwrap();
        assert!(!bk.title.is_empty() && !bk.authors.is_empty());
    }
    assert!(group_of(&pv.self_duplicates, a).is_none() || group_of(&pv.self_duplicates, a) != group_of(&pv.self_duplicates, b), "other series index: not the same book");
    for g in &pv.self_duplicates {
        assert!(g.books.len() >= 2 && !g.why.is_empty(), "{g:?}");
        assert!(g.books.windows(2).all(|w| w[0].calibre_id < w[1].calibre_id));
    }
    // no cross-library duplicates in an empty library: everything is imported, duplicates included
    assert_eq!((pv.new, pv.duplicates), (n, 0));
    let rep = lib.migrate(&cal, 2, &|_| {}).unwrap();
    assert_eq!((rep.new, rep.failed, rep.duplicates.len()), (n, 0, 0), "{}", rep.summary());
    assert_eq!(rep.self_duplicates, pv.self_duplicates);
    assert_eq!(one_conn(&lib, "SELECT count(*) FROM book WHERE deleted=0"), n as i64);
    // both records of every pair are separate live books
    let uuid = |id: i64| -> String { rusqlite::Connection::open(cal.join("metadata.db")).unwrap().query_row("SELECT uuid FROM books WHERE id=?", [id], |r| r.get(0)).unwrap() };
    for (x, y, _) in made {
        let q = format!("SELECT count(DISTINCT cs.book_id) FROM calibre_source cs JOIN book b ON b.id=cs.book_id WHERE b.deleted=0 AND cs.calibre_uuid IN ('{}','{}')", uuid(*x), uuid(*y));
        assert_eq!(one_conn(&lib, &q), 2, "#{x} #{y}");
    }
    let books: usize = rep.self_duplicates.iter().map(|g| g.books.len()).sum();
    let line = format!("Probable duplicates within the Calibre library: {} groups, {books} books (all imported)", rep.self_duplicates.len());
    assert!(rep.summary().contains(&line), "{}", rep.summary());
    assert!(rep.coverage.percent >= 99.0, "{}", rep.summary());
    // the saved JSON report carries the groups
    let saved: serde_json::Value = serde_json::from_slice(&std::fs::read(bs.join(".bookshelf/reports").join(format!("migrate-{}.json", rep.job_id))).unwrap()).unwrap();
    assert_eq!(saved["self_duplicates"].as_array().unwrap().len(), rep.self_duplicates.len());
    // re-run: nothing to do, the groups are still reported
    let rep2 = lib.migrate(&cal, 2, &|_| {}).unwrap();
    assert_eq!((rep2.new, rep2.unchanged), (0, n));
    assert_eq!(rep2.self_duplicates, rep.self_duplicates);
    drop(lib);
    assert_eq!(check(&bs), n as i64);
}

/// Calibre viewer annotations on non-EPUB formats. Calibre shows PDF / AZW3 /
/// MOBI through a copy it converted itself, so their CFIs don't point into
/// the file the reader opens: highlights are imported without a position
/// (text, note, colour, chapter kept; `cfi = ""`), bookmarks and last-read
/// positions (nothing but a position) are skipped and reported. EPUB keeps
/// its located highlights and bookmarks. Counts: imported / located / unlocated.
#[test]
fn non_epub_annotations_unlocated() {
    let d = tempfile::tempdir().unwrap();
    let cal = calibre(d.path(), 6, 11);
    let bs = d.path().join("bs");
    let ins = |book: i64, fmt: &str, typ: &str, aid: &str, data: serde_json::Value| {
        format!(
            "INSERT INTO annotations(book,format,user_type,user,timestamp,annot_id,annot_type,annot_data,searchable_text) VALUES ({book},'{fmt}','local','viewer',1.7e9,'{aid}','{typ}','{}','')",
            data.to_string().replace('\'', "''")
        )
    };
    use serde_json::json;
    let hl = |uuid: &str, text: &str, note: &str, si: i64| {
        json!({"type": "highlight", "uuid": uuid, "highlighted_text": text, "notes": note, "start_cfi": "/2/4/6/1:0", "end_cfi": "/2/4/6/1:12",
               "spine_index": si, "toc_family_titles": ["Part 1", format!("Chapter {si}")], "style": {"kind": "color", "type": "builtin", "which": "pink"},
               "timestamp": "2025-05-01T10:00:00.000Z"})
    };
    let bm = json!({"type": "bookmark", "uuid": "b", "title": "Mark", "pos_type": "epubcfi", "pos": "epubcfi(/8/2/4/2:0)", "timestamp": "2025-05-01T10:00:00.000Z"});
    calibre_sql(&cal, &[
        "DELETE FROM annotations",
        "DELETE FROM last_read_positions",
        // book 1: EPUB (located) + PDF
        &ins(1, "EPUB", "highlight", "e1", hl("e1", "epub passage", "", 1)),
        &ins(1, "PDF", "highlight", "p1", hl("p1", "pdf passage", "my pdf note", 2)),
        &ins(1, "PDF", "highlight", "p2", hl("p2", "", "", 3)),
        &ins(1, "PDF", "highlight", "p3", json!({"type": "highlight", "uuid": "p3", "removed": true})),
        &ins(1, "PDF", "bookmark", "pb", bm.clone()),
        // book 2: AZW3 + an EPUB bookmark + an AZW3 last-read position
        &ins(2, "AZW3", "highlight", "k1", hl("k1", "kf8 passage", "", 0)),
        &ins(2, "AZW3", "bookmark", "kb", bm.clone()),
        &ins(2, "EPUB", "bookmark", "eb", bm.clone()),
        "INSERT INTO last_read_positions(book,format,user,device,cfi,epoch,pos_frac) VALUES (2,'AZW3','_','_','epubcfi(/4/2/4/2:0)',1.7e9,0.4)",
    ]);

    let v = migrate(&cal, &bs);
    assert_eq!(v["failed"], 0, "{v}");
    let lib = Library::open(&bs, Options::default()).unwrap();
    let rep = lib.migrate_report(v["job"].as_i64().unwrap()).unwrap();
    let a = &rep.annotations;
    assert_eq!((a.highlights, a.bookmarks, a.positions), (3, 1, 0), "{}", rep.summary());
    assert_eq!((a.imported, a.located, a.unlocated), (4, 2, 2), "{}", rep.summary());
    // empty PDF highlight, PDF bookmark, AZW3 bookmark, AZW3 last-read position
    assert_eq!(a.skipped, 4, "{}", rep.summary());
    let reasons: Vec<_> = rep.skipped.iter().filter(|s| s.what.contains("annotation")).map(|s| s.reason.as_str()).collect();
    for r in [r#"E:CAL_HL_EMPTY|{"fmt":"PDF"}"#, r#"E:CAL_BOOKMARK_UNMAPPED|{"fmt":"PDF"}"#, r#"E:CAL_BOOKMARK_UNMAPPED|{"fmt":"AZW3"}"#, r#"E:CAL_POSITION_UNMAPPED|{"fmt":"AZW3"}"#] {
        assert!(reasons.contains(&r), "{r} not in {reasons:?}");
    }
    assert!(rep.summary().contains("annotations imported: 4 (2 located, 2 without a position"), "{}", rep.summary());

    // the content waiting for the app's userdata
    let p = lib.pending_annotations().unwrap();
    assert_eq!(p.len(), 4);
    let by = |id: &str| p.iter().find(|x| x.ann_id == id).unwrap_or_else(|| panic!("{id} missing: {p:?}"));
    let pdf = &by("calibre-p1").data;
    assert_eq!((pdf["kind"].as_str(), pdf["cfi"].as_str(), pdf["text"].as_str(), pdf["note"].as_str()), (Some("hl"), Some(""), Some("pdf passage"), Some("my pdf note")));
    assert_eq!((pdf["color"].as_str(), pdf["chapter"].as_str(), pdf["extra"]["format"].as_str()), (Some("pink"), Some("Chapter 2"), Some("PDF")));
    assert!(pdf["extra"].get("index").is_none(), "an unlocated highlight must not carry a section index");
    assert_eq!(pdf["created"].as_i64(), Some(1746093600000));
    let kf8 = &by("calibre-k1").data;
    assert_eq!((kf8["cfi"].as_str(), kf8["text"].as_str(), kf8["extra"]["format"].as_str()), (Some(""), Some("kf8 passage"), Some("AZW3")));
    let epub = p.iter().find(|x| x.kind == "hl" && x.data["cfi"] != "").unwrap();
    assert_eq!((epub.data["cfi"].as_str(), epub.data["text"].as_str()), (Some("epubcfi(/6/4!/4/6,/1:0,/1:12)"), Some("epub passage")));
    let ebm = p.iter().find(|x| x.kind == "bookmark").unwrap();
    assert_eq!(ebm.data["cfi"], "epubcfi(/6/8!/4/2:0)");
    drop(lib);
    assert_eq!(one(&bs, "SELECT count(*) FROM calibre_annotation WHERE json_extract(data,'$.cfi')=''"), 2);

    // re-run: nothing new, nothing duplicated, same counts
    let v = migrate(&cal, &bs);
    let lib = Library::open(&bs, Options::default()).unwrap();
    let rep = lib.migrate_report(v["job"].as_i64().unwrap()).unwrap();
    assert_eq!(rep.unchanged, 6, "{}", rep.summary());
    let a = &rep.annotations;
    assert_eq!((a.imported, a.located, a.unlocated, a.skipped), (4, 2, 2, 4));
    assert_eq!(lib.pending_annotations().unwrap().len(), 4);
}
