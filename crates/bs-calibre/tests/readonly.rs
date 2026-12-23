//! M1 acceptance: "挂载前后 Calibre 书库目录逐文件 sha256 完全一致".
//!
//! Every test snapshots the whole library directory (relative path → sha256,
//! plus the set of directories), exercises everything the app does with an
//! attached library, and asserts the snapshot is byte-for-byte identical:
//! no file modified, created (incl. `-journal`/`-wal`/`-shm`) or deleted.

use bs_calibre::attach::{first_page, Access, Attached};
use bs_calibre::{sort, Library};
use rusqlite::functions::FunctionFlags;
use rusqlite::Connection;
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

const SCHEMA: &str = include_str!("../../../tools/synth-library/schema/calibre-9.21.sql");

type Tree = BTreeMap<String, String>; // rel path -> sha256 hex, dirs as "<dir>"

fn tree(root: &Path) -> Tree {
    fn walk(root: &Path, dir: &Path, out: &mut Tree) {
        let mut ents: Vec<_> = std::fs::read_dir(dir).unwrap().map(|e| e.unwrap()).collect();
        ents.sort_by_key(|e| e.file_name());
        for e in ents {
            let p = e.path();
            let rel = p.strip_prefix(root).unwrap().to_string_lossy().replace('\\', "/");
            if e.file_type().unwrap().is_dir() {
                out.insert(rel, "<dir>".into());
                walk(root, &p, out);
            } else {
                let h = Sha256::digest(std::fs::read(&p).unwrap());
                out.insert(rel, h.iter().map(|b| format!("{b:02x}")).collect());
            }
        }
    }
    let mut t = Tree::new();
    walk(root, root, &mut t);
    t
}

fn assert_same(before: &Tree, after: &Tree) {
    if before == after {
        return;
    }
    let mut diff = Vec::new();
    for (k, v) in after {
        match before.get(k) {
            None => diff.push(format!("created  {k}")),
            Some(b) if b != v => diff.push(format!("modified {k}")),
            _ => {}
        }
    }
    for k in before.keys().filter(|k| !after.contains_key(*k)) {
        diff.push(format!("deleted  {k}"));
    }
    panic!("Calibre library directory changed:\n  {}", diff.join("\n  "));
}

fn calibre_conn(db: &Path) -> Connection {
    let c = Connection::open(db).unwrap();
    // Calibre registers these; the schema's triggers call them.
    c.create_scalar_function("title_sort", 1, FunctionFlags::SQLITE_UTF8, |ctx| ctx.get::<String>(0)).unwrap();
    c.create_scalar_function("uuid4", 0, FunctionFlags::SQLITE_UTF8, |_| {
        use std::sync::atomic::{AtomicU64, Ordering};
        static N: AtomicU64 = AtomicU64::new(1);
        Ok(format!("00000000-0000-4000-8000-{:012x}", N.fetch_add(1, Ordering::Relaxed)))
    })
    .unwrap();
    c.create_scalar_function("books_list_filter", 1, FunctionFlags::SQLITE_UTF8, |_| Ok(1)).unwrap();
    c
}

struct Fixture {
    _tmp: tempfile::TempDir,
    lib: PathBuf,
    data: PathBuf,
}

/// Small library with the real Calibre 9.21 schema: CJK + Latin titles,
/// multi-author books, timestamp ties and a NULL timestamp, cover files.
fn fixture() -> Fixture {
    let tmp = tempfile::tempdir().unwrap();
    let lib = tmp.path().join("Calibre Library");
    let data = tmp.path().join("bookshelf-data");
    std::fs::create_dir_all(&lib).unwrap();
    let c = calibre_conn(&lib.join("metadata.db"));
    c.execute_batch("PRAGMA journal_mode=DELETE;").unwrap();
    c.execute_batch(SCHEMA).unwrap();
    c.execute("INSERT INTO library_id(uuid) VALUES ('11111111-2222-4333-8444-555555555555')", []).unwrap();
    // (id, title, timestamp, authors, has_cover)
    type Book<'a> = (i64, &'a str, Option<&'a str>, &'a [&'a str], bool);
    let books: &[Book] = &[
        (1, "西游记", Some("2024-01-01 10:00:00+00:00"), &["吴承恩"], true),
        (2, "Moby Dick", Some("2024-03-01 10:00:00.250000+00:00"), &["Herman Melville"], true),
        (3, "Good Omens", Some("2024-03-01 10:00:00.900000+00:00"), &["Terry Pratchett", "Neil Gaiman"], false),
        (4, "紅樓夢", Some("2023-12-31 23:59:59+00:00"), &["曹雪芹", "高鶚"], true),
        (5, "No Date", None, &["Anonymous"], false),
        (6, "Pride and Prejudice", Some("2025-06-01 08:00:00+00:00"), &["Jane Austen"], true),
    ];
    for &(id, title, ts, authors, cover) in books {
        let path = format!("{}/{} ({id})", authors[0], title);
        c.execute(
            "INSERT INTO books(id,title,timestamp,author_sort,path,has_cover) VALUES (?1,?2,?3,?4,?5,?6)",
            rusqlite::params![id, title, ts, authors[0], path, cover],
        )
        .unwrap();
        for a in authors {
            c.execute("INSERT OR IGNORE INTO authors(name,sort,link) VALUES (?1,?1,'')", [a]).unwrap();
            c.execute(
                "INSERT INTO books_authors_link(book,author) SELECT ?1, id FROM authors WHERE name=?2",
                rusqlite::params![id, a],
            )
            .unwrap();
        }
        c.execute("INSERT INTO comments(book,text) VALUES (?1,?2)", rusqlite::params![id, format!("<p>about {title}</p>")])
            .unwrap();
        c.execute("INSERT INTO data(book,format,uncompressed_size,name) VALUES (?1,'EPUB',3,'book')", [id]).unwrap();
        let dir = lib.join(&path);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("book.epub"), format!("epub {id}")).unwrap();
        std::fs::write(dir.join("metadata.opf"), "<package/>").unwrap();
        if cover {
            std::fs::write(dir.join("cover.jpg"), [0xff, 0xd8, 0xff, id as u8]).unwrap();
        }
    }
    drop(c);
    Fixture { _tmp: tmp, lib, data }
}

/// Everything the app does with an attached library.
fn exercise(a: &Attached) -> Library {
    let lib = Library::open_attached(a).unwrap();
    for q in ["melville", "西游", "a e", ""] {
        lib.search(q);
    }
    let coll = sort::collator("zh");
    for k in [sort::Key::TitleIcu, sort::Key::AuthorIcu, sort::Key::Added, sort::Key::Pubdate] {
        assert_eq!(lib.sorted(k, &coll).len(), lib.len());
    }
    let ranks = sort::Ranks::compute(&lib, &coll);
    for k in [sort::Key::TitleIcu, sort::Key::AuthorIcu] {
        assert_eq!(lib.sorted_ranked(k, &ranks, &coll), lib.sorted(k, &coll));
    }
    for r in 0..lib.len() {
        lib.comments(r).unwrap();
        if let Some(p) = lib.cover_path(r) {
            std::fs::read(p).unwrap();
        }
    }
    first_page(&a.connect().unwrap(), 100).unwrap();
    let _ = a.changed();
    lib
}

#[test]
fn direct_attach_leaves_library_untouched() {
    let f = fixture();
    let before = tree(&f.lib);
    let a = Attached::attach(&f.lib, &f.data).unwrap();
    assert_eq!(a.access, Access::Direct);
    assert_eq!(a.library_uuid, "11111111-2222-4333-8444-555555555555");
    assert!(a.sidecar.starts_with(&f.data));
    let lib = exercise(&a);
    assert_eq!(lib.len(), 6);
    assert_eq!(lib.search("melville").len(), 1);
    assert_eq!(lib.search("西游").len(), 1);
    assert!(!a.changed(), "our own reads must not look like a change");
    drop(lib);
    assert_same(&before, &tree(&f.lib));
}

#[test]
fn first_page_matches_full_added_sort() {
    let f = fixture();
    let a = Attached::attach(&f.lib, &f.data).unwrap();
    let lib = Library::open_attached(&a).unwrap();
    let perm = lib.sorted(sort::Key::Added, &sort::collator("zh"));
    let full: Vec<i64> = perm.iter().map(|&r| lib.ids[r as usize]).collect();
    let fast = first_page(&a.connect().unwrap(), 100).unwrap();
    assert_eq!(fast.iter().map(|r| r.id).collect::<Vec<_>>(), full);
    // ties at second resolution keep id order; NULL timestamp sorts last
    assert_eq!(full, vec![6, 2, 3, 1, 4, 5]);
    let go = fast.iter().find(|r| r.id == 3).unwrap();
    assert_eq!(go.authors, "Terry Pratchett & Neil Gaiman");
    assert_eq!(fast.iter().find(|r| r.id == 4).unwrap().authors, "曹雪芹 & 高鶚");
    // same cover-URL version as the full index serves later
    for r in &fast {
        let row = lib.ids.binary_search(&r.id).unwrap();
        assert_eq!(r.last_modified, lib.last_modified[row], "book {}", r.id);
    }
    let n2 = first_page(&a.connect().unwrap(), 2).unwrap();
    assert_eq!(n2.len(), 2);
}

#[test]
fn wal_library_is_read_from_a_snapshot() {
    let f = fixture();
    // Calibre-like writer in WAL mode, still open: -wal and -shm exist and the
    // newest book lives only in the WAL.
    let w = calibre_conn(&f.lib.join("metadata.db"));
    w.query_row("PRAGMA journal_mode=WAL", [], |_| Ok(())).unwrap();
    w.execute_batch("PRAGMA wal_autocheckpoint=0;").unwrap();
    w.execute("INSERT INTO books(id,title,timestamp,path) VALUES (7,'Only In WAL','2026-01-01 00:00:00+00:00','x/y (7)')", [])
        .unwrap();
    assert!(f.lib.join("metadata.db-wal").exists());
    let before = tree(&f.lib);
    let a = Attached::attach(&f.lib, &f.data).unwrap();
    assert!(matches!(a.access, Access::Snapshot { .. }), "{:?}", a.access);
    assert!(a.db.starts_with(&f.data));
    let lib = exercise(&a);
    assert_eq!(lib.len(), 7, "snapshot must include committed WAL content");
    assert_same(&before, &tree(&f.lib));
    drop(w);
}

#[test]
fn open_write_transaction_falls_back_to_snapshot_of_last_commit() {
    let f = fixture();
    let w = calibre_conn(&f.lib.join("metadata.db"));
    // Tiny cache so the uncommitted change spills to the db file and the
    // rollback journal is non-empty while the transaction is open.
    w.execute_batch("PRAGMA cache_size=1; BEGIN IMMEDIATE;").unwrap();
    for i in 0..200 {
        w.execute(
            "INSERT INTO books(title,timestamp,path) VALUES (?1,'2026-01-01 00:00:00+00:00',?1)",
            [format!("uncommitted {i} {}", "x".repeat(500))],
        )
        .unwrap();
    }
    assert!(f.lib.join("metadata.db-journal").exists());
    let before = tree(&f.lib);
    let a = Attached::attach(&f.lib, &f.data).unwrap();
    assert!(matches!(a.access, Access::Snapshot { .. }), "{:?}", a.access);
    let lib = exercise(&a);
    assert_eq!(lib.len(), 6, "must see the last committed state, not the open transaction");
    assert_same(&before, &tree(&f.lib));
    w.execute_batch("ROLLBACK").unwrap();
}

#[test]
fn detects_calibre_writes_and_reattaches() {
    let f = fixture();
    let a = Attached::attach(&f.lib, &f.data).unwrap();
    assert!(!a.changed());
    std::thread::sleep(std::time::Duration::from_millis(20)); // coarse mtime filesystems
    {
        let w = calibre_conn(&f.lib.join("metadata.db"));
        w.execute("INSERT INTO books(id,title,timestamp,path) VALUES (8,'New','2026-02-02 00:00:00+00:00','n (8)')", [])
            .unwrap();
    }
    assert!(a.changed());
    let b = a.reattach().unwrap();
    assert!(!b.changed());
    assert_eq!(Library::open_attached(&b).unwrap().len(), 7);
    assert_eq!(first_page(&b.connect().unwrap(), 1).unwrap()[0].id, 8);
}

#[test]
fn rejects_non_libraries_and_data_dir_inside_library() {
    let f = fixture();
    let tmp = tempfile::tempdir().unwrap();
    assert!(Attached::attach(tmp.path(), &f.data).is_err());
    let before = tree(&f.lib);
    assert!(Attached::attach(&f.lib, &f.lib.join(".bookshelf")).is_err());
    assert_same(&before, &tree(&f.lib));
}

/// Same check on a whole library on disk: data/synth/lib-2k, or the absolute
/// path in `BS_TEST_LIB`. `cargo test --release -p bs-calibre -- --ignored`.
#[test]
#[ignore]
fn library_on_disk_untouched() {
    let root = std::env::var_os("BS_TEST_LIB")
        .map(PathBuf::from)
        .unwrap_or_else(|| Path::new(env!("CARGO_MANIFEST_DIR")).join("../../data/synth/lib-2k"));
    if !root.join("metadata.db").exists() {
        eprintln!("skipped: no library at {}", root.display());
        return;
    }
    let data = tempfile::tempdir().unwrap();
    let before = tree(&root);
    let a = Attached::attach(&root, data.path()).unwrap();
    let lib = exercise(&a);
    let t = std::time::Instant::now();
    let fp = first_page(&a.connect().unwrap(), 100).unwrap();
    eprintln!("{} books, access {:?}, first_page(100) {:.1}ms, {} files checked", lib.len(), a.access,
        t.elapsed().as_secs_f64() * 1e3, before.len());
    assert_eq!(fp.len(), 100.min(lib.len()));
    assert_same(&before, &tree(&root));
}
