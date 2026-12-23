//! F-212: the library doctor finds and fixes each kind of damage; restore
//! rebuilds library.db from the metadata.opf sidecars.

use std::collections::{BTreeMap, HashSet};
use std::io::Write;
use std::path::Path;

use bs_library::doctor::{examine, Report};
use bs_library::{Library, Options};
use serde_json::json;

fn png(w: u32, h: u32) -> Vec<u8> {
    let img = image::RgbImage::from_pixel(w, h, image::Rgb([20, 90, 200]));
    let mut out = std::io::Cursor::new(Vec::new());
    img.write_to(&mut out, image::ImageFormat::Png).unwrap();
    out.into_inner()
}

fn epub(path: &Path, title: &str, author: &str) {
    let opf = format!(
        r#"<?xml version="1.0"?><package xmlns="http://www.idpf.org/2007/opf" version="3.0"><metadata xmlns:dc="http://purl.org/dc/elements/1.1/">
<dc:title>{title}</dc:title><dc:creator>{author}</dc:creator><dc:language>zh</dc:language>
<meta name="cover" content="cov"/></metadata><manifest><item id="cov" href="c.png" media-type="image/png"/>
<item id="t" href="t.xhtml" media-type="application/xhtml+xml"/></manifest><spine><itemref idref="t"/></spine></package>"#
    );
    let mut w = zip::ZipWriter::new(std::fs::File::create(path).unwrap());
    let cover = png(40, 60);
    for (n, b) in [
        ("mimetype", &b"application/epub+zip"[..]),
        ("META-INF/container.xml", br#"<container><rootfiles><rootfile full-path="OEBPS/content.opf"/></rootfiles></container>"#),
        ("OEBPS/content.opf", opf.as_bytes()),
        ("OEBPS/c.png", &cover),
        ("OEBPS/t.xhtml", format!("<html><body><p>{title}</p></body></html>").as_bytes()),
    ] {
        w.start_file(n, zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored)).unwrap();
        w.write_all(b).unwrap();
    }
    w.finish().unwrap();
}

/// A library of `n` books with edited metadata, one book trashed, a shelf.
fn synth(dir: &Path, n: usize) -> (std::path::PathBuf, Vec<i64>) {
    let src = dir.join("src");
    std::fs::create_dir_all(&src).unwrap();
    for i in 0..n {
        epub(&src.join(format!("b{i}.epub")), &format!("书名 {i}"), &format!("作者{}", i % 3));
    }
    std::fs::write(src.join("plain.txt"), "第一章 开始\n正文。\n第二章 继续\n更多。\n").unwrap();
    let root = dir.join("lib");
    let lib = Library::create(&root, Options::default()).unwrap();
    let p = lib.import(&[src], 2, &|_| {}).unwrap();
    assert_eq!(p.imported, n + 1);
    let idx = lib.index().unwrap();
    let ids: Vec<i64> = idx.ids.clone();
    for (k, &id) in ids.iter().enumerate() {
        let f = json!({
            "title": format!("The Book {k}"),
            "authors": [format!("Author {}", k % 3), "共同作者"],
            "series": [{"name": format!("系列 {}", k % 2), "index": k as f64 + 0.5}, {"name": "Other", "index": 2}],
            "tags": ["科幻", format!("tag{k}")],
            "publisher": "出版社",
            "pubdate": "2001-02-03 00:00:00+00:00",
            "description": format!("<p>描述 {k} & more</p>"),
            "rating": (k % 5 * 2) as i64,
            "identifiers": { "isbn": format!("97875366929{:02}", k), "douban": k.to_string() },
            "languages": ["zh", "en"],
        });
        lib.update_book(id, f.as_object().unwrap()).unwrap();
    }
    let sh = lib.shelf_create("我的书架", "manual", None).unwrap();
    lib.shelf_add(sh, &ids[..3]).unwrap();
    lib.trash(&[*ids.last().unwrap()]).unwrap();
    (root, ids)
}

fn kinds(r: &Report) -> BTreeMap<String, usize> {
    let mut m = BTreeMap::new();
    for i in &r.issues {
        *m.entry(i.kind.clone()).or_default() += 1;
    }
    m
}

fn fix_all(lib: &Library, deep: bool) -> bs_library::doctor::FixReport {
    let r = lib.doctor(deep).unwrap();
    let ids: Vec<String> = r.issues.iter().filter(|i| i.fix.is_some()).map(|i| i.id.clone()).collect();
    lib.doctor_fix(&ids, deep).unwrap()
}

#[test]
fn healthy_library_is_clean() {
    let d = tempfile::tempdir().unwrap();
    let (root, _) = synth(d.path(), 4);
    let r = examine(&root, true).unwrap();
    assert!(r.issues.is_empty(), "{:#?}", r.issues);
    assert_eq!(r.books, 4);
    assert!(r.bytes_hashed > 0);
    let lib = Library::open(&root, Options::default()).unwrap();
    assert!(lib.doctor(false).unwrap().issues.is_empty());
}

#[test]
fn finds_and_fixes_each_problem() {
    let d = tempfile::tempdir().unwrap();
    let (root, ids) = synth(d.path(), 8);
    let (b0, b1, b2, b3, b4, b5, b6, trashed) = (ids[0], ids[1], ids[2], ids[3], ids[4], ids[5], ids[6], ids[8]);
    let lib = Library::open(&root, Options::default()).unwrap();
    let dir = |id: i64| lib.book_dir(id).unwrap();
    let first_file = |id: i64| {
        let b = lib.book(id).unwrap();
        dir(id).join(&b.files[0].name)
    };
    // 1) a book file deleted (the book's only file → forget)
    std::fs::remove_file(first_file(b0)).unwrap();
    // 2) a file grown (size mismatch)
    std::fs::OpenOptions::new().append(true).open(first_file(b1)).unwrap().write_all(b"junk").unwrap();
    // 3) a file changed in place, same size (deep only)
    let p = first_file(b2);
    let mut bytes = std::fs::read(&p).unwrap();
    let k = bytes.len() - 30;
    bytes[k] ^= 0xff;
    std::fs::write(&p, &bytes).unwrap();
    // 4) a book folder renamed (relink by OPF uuid)
    let d3 = dir(b3);
    let renamed = root.join("books").join("moved by hand");
    std::fs::rename(&d3, &renamed).unwrap();
    // 5) stray things inside a book folder
    std::fs::write(dir(b4).join("notes.docx"), b"x").unwrap();
    std::fs::write(dir(b4).join("x.epub.part"), b"x").unwrap();
    std::fs::write(dir(b4).join(".import"), b"whatever").unwrap();
    // 6) a broken cover
    std::fs::write(dir(b5).join("cover.jpg"), b"not an image").unwrap();
    // 7) an unknown folder (no OPF) and a foreign book folder with an OPF (adoptable)
    std::fs::create_dir_all(root.join("books/random stuff")).unwrap();
    std::fs::write(root.join("books/random stuff/a.pdf"), b"%PDF").unwrap();
    let foreign = root.join("books/zzzzzzzz Foreign");
    std::fs::create_dir_all(&foreign).unwrap();
    let bf = lib.book(b6).unwrap();
    for f in &bf.files {
        std::fs::copy(dir(b6).join(&f.name), foreign.join(&f.name)).unwrap();
    }
    let opf = std::fs::read_to_string(dir(b6).join("metadata.opf")).unwrap().replace(&bf.uuid, "01900000-0000-7000-8000-000000000001").replace("The Book 6", "Foreign Book");
    std::fs::write(foreign.join("metadata.opf"), opf).unwrap();
    std::fs::write(root.join("books/loose.txt"), b"x").unwrap();
    // 8) trash: the trashed book's folder vanished; a stray folder in trash/
    let tb = lib.book(trashed).unwrap();
    std::fs::remove_dir_all(root.join(tb.trash_path.as_ref().unwrap())).unwrap();
    std::fs::create_dir_all(root.join("trash/stray")).unwrap();
    std::fs::write(root.join("trash/stray/x.epub"), b"x").unwrap();
    drop(lib);
    // 9) DB damage: dangling link rows, a dropped table (with the library closed)
    {
        let c = rusqlite::Connection::open(root.join("library.db")).unwrap();
        c.execute_batch("PRAGMA foreign_keys=OFF; INSERT INTO book_tag(book_id, tag_id, position) VALUES (99999, 1, 0); INSERT INTO shelf_book(shelf_id, book_id, position, added_at) VALUES (1, 88888, 0, 0); DROP TABLE field_lock;").unwrap();
    }
    // 10) staging leftovers (library closed: everything there is stale)
    std::fs::create_dir_all(root.join(".bookshelf/staging/abc")).unwrap();
    std::fs::write(root.join(".bookshelf/staging/abc/f.part"), b"x").unwrap();

    let r = examine(&root, true).unwrap();
    let k = kinds(&r);
    eprintln!("{k:?}");
    for i in &r.issues {
        eprintln!("{} {:?} {}", i.id, i.fix, i.message);
    }
    let want = [
        ("missing_file", 1),
        ("size_mismatch", 1),
        ("hash_mismatch", 1),
        ("missing_dir", 1),
        ("orphan_file", 2),
        ("partial_file", 1),
        ("stray_marker", 1),
        ("broken_cover", 1),
        ("orphan_dir", 2),
        ("trash_missing", 1),
        ("trash_orphan", 1),
        ("dangling_rows", 2),
        ("missing_table", 1),
        ("leftover_staging", 1),
    ];
    for (kind, n) in want {
        assert_eq!(k.get(kind).copied().unwrap_or(0), n, "{kind}: {k:?}");
    }
    assert_eq!(r.issues.len(), want.iter().map(|x| x.1).sum::<usize>(), "{k:?}");
    let get = |kind: &str| r.issues.iter().find(|i| i.kind == kind).unwrap().clone();
    assert_eq!(get("missing_dir").fix.as_deref(), Some("relink"));
    assert_eq!(get("missing_dir").detail, "books/moved by hand");
    assert_eq!(get("missing_file").fix.as_deref(), Some("forget"));
    assert!(r.issues.iter().any(|i| i.kind == "orphan_dir" && i.fix.as_deref() == Some("adopt") && i.path == "books/zzzzzzzz Foreign"));
    assert!(r.issues.iter().any(|i| i.kind == "orphan_dir" && i.fix.as_deref() == Some("quarantine")));
    // a shallow run skips the hashes
    assert_eq!(kinds(&examine(&root, false).unwrap()).get("hash_mismatch"), None);

    // fix everything (open: recovery already clears staging and the import marker)
    let lib = Library::open(&root, Options::default()).unwrap();
    let before = lib.book_count().unwrap();
    let fr = fix_all(&lib, true);
    assert_eq!(fr.failed, 0, "{:#?}", fr.results);
    assert!(fr.fixed >= 14, "{}", fr.fixed);
    let after = lib.doctor(true).unwrap();
    assert!(after.issues.is_empty(), "{:#?}", after.issues);
    assert!(lib.check().unwrap().is_empty(), "{:?}", lib.check().unwrap());
    // -1 forgotten, +1 adopted
    assert_eq!(lib.book_count().unwrap(), before);
    assert_eq!(lib.book_dir(b3).unwrap(), renamed);
    let idx = lib.index().unwrap();
    let titles: HashSet<String> = (0..idx.len()).map(|r| idx.title.get(r).to_string()).collect();
    assert!(titles.contains("Foreign Book"), "{titles:?}");
    assert!(!lib.book(b5).unwrap().has_cover);
    // nothing deleted that was not ours: the unknown things are in orphans/
    let orphans = root.join(".bookshelf/orphans");
    let mut found = Vec::new();
    for e in walk(&orphans) {
        found.push(e.file_name().unwrap().to_string_lossy().into_owned());
    }
    for n in ["notes.docx", "a.pdf", "loose.txt", "x.epub", "cover.jpg"] {
        assert!(found.iter().any(|f| f == n), "{n} not kept: {found:?}");
    }
    // the log has one JSON line per fix
    let log = std::fs::read_to_string(root.join(&fr.log)).unwrap();
    assert_eq!(log.lines().count(), fr.results.len());
    assert!(log.lines().all(|l| serde_json::from_str::<serde_json::Value>(l).unwrap()["ok"] == true));
    // a stale id is reported, not guessed at
    let again = lib.doctor_fix(&["missing_file:1:x".into()], false).unwrap();
    assert_eq!((again.fixed, again.failed), (0, 1));
}

fn walk(p: &Path) -> Vec<std::path::PathBuf> {
    let mut out = Vec::new();
    for e in std::fs::read_dir(p).into_iter().flatten().flatten() {
        if e.file_type().unwrap().is_dir() {
            out.extend(walk(&e.path()));
        } else {
            out.push(e.path());
        }
    }
    out
}

#[test]
fn schema_and_corruption_are_reported() {
    let d = tempfile::tempdir().unwrap();
    let (root, _) = synth(d.path(), 2);
    {
        let c = rusqlite::Connection::open(root.join("library.db")).unwrap();
        c.pragma_update(None, "user_version", 999).unwrap();
    }
    let r = examine(&root, false).unwrap();
    assert!(r.issues.iter().any(|i| i.kind == "schema_newer" && i.severity == "error" && i.fix.is_none()), "{:#?}", r.issues);
    // garbage database
    for x in ["library.db-wal", "library.db-shm"] {
        let _ = std::fs::remove_file(root.join(x));
    }
    std::fs::write(root.join("library.db"), vec![0x42u8; 8192]).unwrap();
    let r = examine(&root, false).unwrap();
    assert_eq!(r.issues.len(), 1);
    assert_eq!((r.issues[0].kind.as_str(), r.issues[0].fix.as_deref()), ("db_unreadable", Some("restore")));
    assert!(Library::open(&root, Options::default()).is_err());
    // restore brings it back
    let rep = bs_library::restore::restore(&root).unwrap();
    assert_eq!((rep.books, rep.trashed), (2, 1));
    assert!(!rep.new_uuid, "library-id file keeps the uuid");
    assert!(rep.salvage_failed.len() == 1, "{:?}", rep.salvage_failed); // ATTACH of garbage fails as a whole
    let lib = Library::open(&root, Options::default()).unwrap();
    assert!(lib.doctor(true).unwrap().issues.is_empty());
}

type Snap = BTreeMap<String, serde_json::Value>;

fn snapshot(lib: &Library) -> Snap {
    let c = rusqlite::Connection::open_with_flags(lib.db_path(), rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY).unwrap();
    let ids: Vec<i64> = c.prepare("SELECT id FROM book WHERE deleted IN (0, 1)").unwrap().query_map([], |r| r.get(0)).unwrap().map(|x| x.unwrap()).collect();
    let mut m = Snap::new();
    for id in ids {
        let mut b = serde_json::to_value(lib.book(id).unwrap()).unwrap();
        let o = b.as_object_mut().unwrap();
        o.remove("id");
        let uuid = o["uuid"].as_str().unwrap().to_string();
        let shelves: Vec<String> = lib.book_shelves(id).unwrap().iter().map(|s| s.to_string()).collect();
        o.insert("shelves".into(), json!(shelves));
        m.insert(uuid, b);
    }
    m
}

#[test]
fn restore_round_trips_metadata() {
    let d = tempfile::tempdir().unwrap();
    let (root, _) = synth(d.path(), 6);
    let lib = Library::open(&root, Options::default()).unwrap();
    let uuid = lib.uuid().unwrap();
    let before = snapshot(&lib);
    assert_eq!(before.len(), 7);
    drop(lib);

    // a) the DB is fine: everything comes back, shelves included (salvaged)
    let rep = bs_library::restore::restore(&root).unwrap();
    assert_eq!((rep.books, rep.trashed), (6, 1), "{rep:?}");
    assert!(rep.without_opf.is_empty() && rep.missing_files.is_empty() && rep.rehashed_files.is_empty(), "{rep:?}");
    assert!(rep.salvage_failed.is_empty(), "{rep:?}");
    assert!(root.join(rep.backup.as_ref().unwrap()).exists());
    let lib = Library::open(&root, Options::default()).unwrap();
    assert_eq!(lib.uuid().unwrap(), uuid);
    let after = snapshot(&lib);
    assert_eq!(serde_json::to_string_pretty(&before).unwrap(), serde_json::to_string_pretty(&after).unwrap());
    assert!(lib.check().unwrap().is_empty());
    assert!(lib.doctor(true).unwrap().issues.is_empty(), "{:#?}", lib.doctor(true).unwrap().issues);
    drop(lib);

    // b) the DB is gone entirely: metadata comes back from the OPFs, shelves do not
    for x in ["library.db", "library.db-wal", "library.db-shm"] {
        let _ = std::fs::remove_file(root.join(x));
    }
    let rep = bs_library::restore::restore(&root).unwrap();
    assert_eq!((rep.books, rep.trashed), (6, 1));
    assert!(rep.backup.is_none() && !rep.new_uuid);
    let lib = Library::open(&root, Options::default()).unwrap();
    assert_eq!(lib.uuid().unwrap(), uuid);
    let strip = |s: &Snap| -> Snap {
        s.iter()
            .map(|(k, v)| {
                let mut v = v.clone();
                v.as_object_mut().unwrap().remove("shelves");
                (k.clone(), v)
            })
            .collect()
    };
    assert_eq!(serde_json::to_string_pretty(&strip(&before)).unwrap(), serde_json::to_string_pretty(&strip(&snapshot(&lib))).unwrap());
    // the library is usable: edit, trash, restore from trash
    let idx = lib.index().unwrap();
    assert_eq!(idx.len(), 6);
    let id = idx.ids[0];
    lib.update_book(id, json!({"title": "after restore"}).as_object().unwrap()).unwrap();
    let tr = lib.trash_entries().unwrap();
    assert_eq!(tr.len(), 1);
    lib.restore(&[tr[0].id]).unwrap();
    assert_eq!(lib.book_count().unwrap(), 7);
    assert!(lib.check().unwrap().is_empty(), "{:?}", lib.check().unwrap());

    // c) refused while the library is open
    assert!(bs_library::restore::restore(&root).is_err());
}

/// The app's "restore from metadata.opf" path: a library whose library.db is
/// missing / empty / garbage is recognised (`db_problem`), never opened as an
/// empty library, and `restore_with` rebuilds it with progress and a
/// per-folder skip reason; the books and their metadata come back unchanged.
#[test]
fn restore_with_progress_and_skip_reasons() {
    let d = tempfile::tempdir().unwrap();
    let (root, _) = synth(d.path(), 5);
    let lib = Library::open(&root, Options::default()).unwrap();
    let uuid = lib.uuid().unwrap();
    let before = snapshot(&lib);
    drop(lib);
    assert_eq!(bs_library::restore::db_problem(&root), None, "healthy library");
    // folders that are not books: an empty one, and a half-imported one (import marker)
    std::fs::create_dir_all(root.join("books/zzzzzzzz empty")).unwrap();
    std::fs::create_dir_all(root.join("books/yyyyyyyy half")).unwrap();
    std::fs::write(root.join("books/yyyyyyyy half/x.epub"), b"PK").unwrap();
    std::fs::write(root.join("books/yyyyyyyy half/.import"), uuid.as_bytes()).unwrap();
    let user_files = |root: &Path| -> Vec<String> {
        let mut v: Vec<String> = walk(&root.join("books")).into_iter().chain(walk(&root.join("trash"))).map(|p| p.strip_prefix(root).unwrap().to_string_lossy().into_owned()).collect();
        v.sort();
        v
    };
    let files_before = user_files(&root);

    // 1) an empty library.db (truncated): not opened as a fresh, empty library
    for x in ["library.db-wal", "library.db-shm"] {
        let _ = std::fs::remove_file(root.join(x));
    }
    std::fs::write(root.join("library.db"), b"").unwrap();
    assert!(Library::open(&root, Options::default()).is_err(), "an empty library.db must not open as an empty library");
    assert!(bs_library::restore::db_problem(&root).is_some());
    // 2) missing: reported with the UI code, the uuid survives in .bookshelf/library-id
    std::fs::remove_file(root.join("library.db")).unwrap();
    assert_eq!(bs_library::restore::db_problem(&root).as_deref(), Some("E:DB_MISSING"));
    assert_eq!(bs_library::restore::saved_uuid(&root).as_deref(), Some(uuid.as_str()));
    assert!(Library::open(&root, Options::default()).is_err());

    // restore with progress
    let seen = std::sync::Mutex::new(Vec::<(usize, usize)>::new());
    let rep = bs_library::restore::restore_with(&root, &|done, total, _| seen.lock().unwrap().push((done, total))).unwrap();
    let seen = seen.into_inner().unwrap();
    let total = 6 + 2; // 5 epubs + the txt (one of them in the trash) + 2 folders that are not books
    assert_eq!(seen.first(), Some(&(0, total)));
    assert_eq!(seen.last(), Some(&(total, total)));
    assert!(seen.windows(2).all(|w| w[0].0 <= w[1].0), "progress goes forward: {seen:?}");
    assert_eq!((rep.books, rep.trashed), (5, 1), "{rep:?}");
    assert!(!rep.new_uuid && rep.backup.is_none());
    let mut why: Vec<(String, &str)> = rep.skips.iter().map(|s| (s.path.clone(), s.reason)).collect();
    why.sort();
    assert_eq!(why, vec![("books/yyyyyyyy half".to_string(), "half_imported"), ("books/zzzzzzzz empty".to_string(), "no_book_file")]);
    assert_eq!(rep.skipped.len(), 2);
    // nothing of the user's was removed or moved
    assert_eq!(user_files(&root), files_before);
    // same books, same metadata (shelves live only in the DB)
    let lib = Library::open(&root, Options::default()).unwrap();
    assert_eq!(lib.uuid().unwrap(), uuid);
    let strip = |s: &Snap| -> Snap {
        s.iter()
            .map(|(k, v)| {
                let mut v = v.clone();
                v.as_object_mut().unwrap().remove("shelves");
                (k.clone(), v)
            })
            .collect()
    };
    assert_eq!(serde_json::to_string_pretty(&strip(&before)).unwrap(), serde_json::to_string_pretty(&strip(&snapshot(&lib))).unwrap());
    drop(lib);

    // 3) a garbage library.db is moved aside (timestamped), never deleted
    std::fs::write(root.join("library.db"), vec![0x42u8; 8192]).unwrap();
    assert!(bs_library::restore::db_problem(&root).is_some());
    let rep = bs_library::restore::restore(&root).unwrap();
    let backup = root.join(rep.backup.as_ref().unwrap());
    assert!(rep.backup.as_ref().unwrap().starts_with(".bookshelf/backup/library-") && rep.backup.as_ref().unwrap().ends_with(".db"), "{:?}", rep.backup);
    assert_eq!(std::fs::read(&backup).unwrap(), vec![0x42u8; 8192]);
    assert_eq!(rep.books, 5);
}
