//! End-to-end behaviour of a Bookshelf library on synthetic books (always)
//! and the M0 corpus (when `data/corpus` is linked).

use std::io::Write;
use std::path::{Path, PathBuf};

use bs_library::{Library, Options};
use serde_json::json;

fn png(w: u32, h: u32) -> Vec<u8> {
    let img = image::RgbImage::from_pixel(w, h, image::Rgb([200, 30, 30]));
    let mut out = std::io::Cursor::new(Vec::new());
    img.write_to(&mut out, image::ImageFormat::Png).unwrap();
    out.into_inner()
}

fn zip_file(path: &Path, entries: &[(&str, &[u8])]) {
    let mut w = zip::ZipWriter::new(std::fs::File::create(path).unwrap());
    for (n, b) in entries {
        let m = if *n == "mimetype" { zip::CompressionMethod::Stored } else { zip::CompressionMethod::Deflated };
        w.start_file(*n, zip::write::SimpleFileOptions::default().compression_method(m)).unwrap();
        w.write_all(b).unwrap();
    }
    w.finish().unwrap();
}

fn epub(path: &Path, title: &str, author: &str, extra_meta: &str) {
    let opf = format!(
        r#"<?xml version="1.0"?><package xmlns="http://www.idpf.org/2007/opf" version="3.0"><metadata xmlns:dc="http://purl.org/dc/elements/1.1/">
<dc:title>{title}</dc:title><dc:creator>{author}</dc:creator><dc:language>zh</dc:language>{extra_meta}
<meta name="cover" content="cov"/></metadata><manifest><item id="cov" href="images/c.png" media-type="image/png"/>
<item id="t" href="t.xhtml" media-type="application/xhtml+xml"/></manifest><spine><itemref idref="t"/></spine></package>"#
    );
    let cover = png(60, 90);
    zip_file(
        path,
        &[
            ("mimetype", b"application/epub+zip"),
            ("META-INF/container.xml", br#"<container><rootfiles><rootfile full-path="OEBPS/content.opf"/></rootfiles></container>"#),
            ("OEBPS/content.opf", opf.as_bytes()),
            ("OEBPS/images/c.png", &cover),
            ("OEBPS/t.xhtml", b"<html><body><p>hi</p></body></html>"),
        ],
    );
}

fn fb2(path: &Path) {
    use base64_lite as b64;
    let cover = png(30, 40);
    let s = format!(
        r##"<?xml version="1.0" encoding="utf-8"?><FictionBook xmlns="http://www.gribuser.ru/xml/fictionbook/2.0" xmlns:l="http://www.w3.org/1999/xlink">
<description><title-info><genre>sf</genre><author><first-name>Аркадий</first-name><last-name>Стругацкий</last-name></author>
<author><first-name>Борис</first-name><last-name>Стругацкий</last-name></author>
<book-title>Пикник на обочине</book-title><annotation><p>Зона.</p></annotation><date>1972</date>
<coverpage><image l:href="#cover.png"/></coverpage><lang>ru</lang><sequence name="Мир Полудня" number="3"/></title-info>
<publish-info><publisher>Молодая гвардия</publisher><isbn>978-5-17-090999-1</isbn></publish-info></description>
<body><section><p>Text</p></section></body><binary id="cover.png" content-type="image/png">{}</binary></FictionBook>"##,
        b64::encode(&cover)
    );
    std::fs::write(path, s).unwrap();
}

mod base64_lite {
    pub fn encode(b: &[u8]) -> String {
        const A: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
        let mut s = String::new();
        for c in b.chunks(3) {
            let n = (c[0] as u32) << 16 | (*c.get(1).unwrap_or(&0) as u32) << 8 | *c.get(2).unwrap_or(&0) as u32;
            for i in 0..4 {
                if i <= c.len() {
                    s.push(A[(n >> (18 - 6 * i) & 63) as usize] as char);
                } else {
                    s.push('=');
                }
            }
        }
        s
    }
}

fn pdf(path: &Path, title: &str, author: &str) {
    // minimal PDF with a classic xref and an Info dictionary
    let mut out = String::from("%PDF-1.4\n");
    let mut offs = vec![];
    let objs = [
        "<< /Type /Catalog /Pages 2 0 R >>".to_string(),
        "<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_string(),
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 200 200] >>".to_string(),
        format!("<< /Title ({title}) /Author ({author}) /Producer (test) >>"),
    ];
    for (i, o) in objs.iter().enumerate() {
        offs.push(out.len());
        out.push_str(&format!("{} 0 obj\n{o}\nendobj\n", i + 1));
    }
    let xref = out.len();
    out.push_str(&format!("xref\n0 {}\n0000000000 65535 f \n", objs.len() + 1));
    for o in offs {
        out.push_str(&format!("{o:010} 00000 n \n"));
    }
    out.push_str(&format!("trailer\n<< /Size {} /Root 1 0 R /Info 4 0 R >>\nstartxref\n{xref}\n%%EOF\n", objs.len() + 1));
    std::fs::write(path, out).unwrap();
}

struct Fixture {
    _d: tempfile::TempDir,
    root: PathBuf,
    src: PathBuf,
}

fn fixture() -> Fixture {
    let d = tempfile::tempdir().unwrap();
    let root = d.path().join("lib");
    let src = d.path().join("src");
    std::fs::create_dir_all(src.join("sub/deeper")).unwrap();
    epub(&src.join("santi.epub"), "三体", "刘慈欣", r#"<meta name="calibre:series" content="地球往事"/><meta name="calibre:series_index" content="1"/><dc:identifier opf:scheme="ISBN">9787536692930</dc:identifier>"#);
    // same book as PDF next to it → one book, two formats
    pdf(&src.join("santi.pdf"), "Three Body", "Liu Cixin");
    fb2(&src.join("sub/picnic.fb2"));
    std::fs::write(src.join("sub/deeper/刘慈欣 - 球状闪电.txt"), "球状闪电……").unwrap();
    std::fs::write(src.join("sub/deeper/乡土中国（费孝通）.txt"), "文字").unwrap();
    pdf(&src.join("sub/scan0001.pdf"), "A Real PDF Title", "Carroll, Lewis, 1832-1898");
    // ZIP with an EPUB and a TXT inside
    let mut inner = Vec::new();
    {
        let p = src.join("inner.epub");
        epub(&p, "Zipped Book", "Ann Author", "");
        inner = std::fs::read(&p).unwrap_or(inner);
        std::fs::remove_file(&p).unwrap();
    }
    zip_file(&src.join("bundle.zip"), &[("books/Zipped.epub", &inner), ("books/Ted Chiang - Exhalation.txt", b"story"), ("../../evil.txt", b"x")]);
    // ZIP of images → CBZ
    let p1 = png(40, 60);
    zip_file(&src.join("comic.zip"), &[("001.png", &p1), ("002.png", &p1)]);
    std::fs::write(src.join("notes.docx"), b"nope").unwrap();
    Fixture { _d: d, root, src }
}

fn titles(lib: &Library) -> Vec<String> {
    let idx = lib.index().unwrap();
    let mut v: Vec<String> = (0..idx.len()).map(|r| idx.title.get(r).to_string()).collect();
    v.sort();
    v
}

#[test]
fn import_formats_duplicates_and_index() {
    let f = fixture();
    let lib = Library::create(&f.root, Options::default()).unwrap();
    let pv = lib.preview(&[f.src.clone()]).unwrap();
    assert_eq!(pv.new_count, 9, "{:#?}", pv.items);
    assert_eq!(pv.skipped_count, 1); // notes.docx
    assert!(lib.book_count().unwrap() == 0, "preview must not import");
    let p = lib.import(&[f.src.clone()], 3, &|_| {}).unwrap();
    assert_eq!((p.imported, p.duplicates, p.failed), (9, 0, 0), "{p:?}");
    assert!(lib.check().unwrap().is_empty(), "{:?}", lib.check());
    let t = titles(&lib);
    for want in ["三体", "Пикник на обочине", "球状闪电", "乡土中国", "Zipped Book", "Exhalation", "A Real PDF Title", "comic"] {
        assert!(t.iter().any(|x| x == want), "missing {want} in {t:?}");
    }
    let idx = lib.index().unwrap();
    let row = (0..idx.len()).find(|&r| idx.title.get(r) == "三体").unwrap();
    let fmts: Vec<String> = idx.format_files(row).unwrap().into_iter().map(|f| f.0).collect();
    assert_eq!(fmts, vec!["EPUB", "PDF"]);
    assert!(idx.cover_path(row).unwrap().exists());
    assert_eq!(idx.dict_series.name.get(idx.series[row] as usize), "地球往事");
    let b = lib.book(idx.ids[row]).unwrap();
    assert_eq!(b.identifiers, vec![("isbn".to_string(), "9787536692930".to_string())]);
    assert!(b.files.iter().any(|f| f.name == "三体 - 刘慈欣.epub"), "{:?}", b.files);
    assert!(b.path.starts_with("books/") && b.path.ends_with(" 三体"));
    assert!(lib.root().join(&b.path).join("metadata.opf").exists());
    // FB2 details
    let row = (0..idx.len()).find(|&r| idx.title.get(r) == "Пикник на обочине").unwrap();
    let b = lib.book(idx.ids[row]).unwrap();
    assert_eq!(b.authors.len(), 2);
    assert_eq!(b.series, vec![("Мир Полудня".to_string(), 3.0)]);
    assert!(b.has_cover);
    // PDF author normalised
    let row = (0..idx.len()).find(|&r| idx.title.get(r) == "A Real PDF Title").unwrap();
    assert_eq!(lib.book(idx.ids[row]).unwrap().authors[0].0, "Lewis Carroll");
    // CBZ from an image ZIP
    let row = (0..idx.len()).find(|&r| idx.title.get(r) == "comic").unwrap();
    assert_eq!(idx.format_files(row).unwrap()[0].0, "CBZ");
    // sources untouched
    assert!(f.src.join("santi.epub").exists() && f.src.join("bundle.zip").exists());

    // re-import: everything is a duplicate, nothing added
    let pv = lib.preview(&[f.src.clone()]).unwrap();
    assert_eq!((pv.new_count, pv.duplicate_count), (0, 9));
    let p = lib.import(&[f.src.clone()], 2, &|_| {}).unwrap();
    assert_eq!((p.imported, p.duplicates), (0, 9));
    assert_eq!(lib.book_count().unwrap(), 9);
    // duplicates within one selection
    let d2 = f.src.parent().unwrap().join("again");
    std::fs::create_dir_all(&d2).unwrap();
    epub(&d2.join("x.epub"), "Twice", "A B", "");
    std::fs::copy(d2.join("x.epub"), d2.join("y.epub")).unwrap();
    let pv = lib.preview(&[d2.clone()]).unwrap();
    assert_eq!((pv.new_count, pv.duplicate_count), (1, 1));
    let p = lib.import(&[d2], 2, &|_| {}).unwrap();
    assert_eq!((p.imported, p.duplicates), (1, 1));
    // importing from inside the library is refused per item
    let pv = lib.preview(&[f.root.clone()]).unwrap();
    assert_eq!(pv.new_count, 0);
}

#[test]
fn trash_restore_undo_redo_tidy() {
    let f = fixture();
    let lib = Library::create(&f.root, Options::default()).unwrap();
    lib.import(&[f.src.join("santi.epub")], 1, &|_| {}).unwrap();
    let id = lib.index().unwrap().ids[0];
    let dir0 = lib.book_dir(id).unwrap();

    // edit: title + authors, never renames (D4)
    let mut m = serde_json::Map::new();
    m.insert("title".into(), json!("三体 I"));
    m.insert("authors".into(), json!(["刘慈欣", "Ken Liu"]));
    m.insert("tags".into(), json!(["科幻", "fiction.sf"]));
    assert!(lib.update_book(id, &m).unwrap().is_some());
    assert!(lib.update_book(id, &m).unwrap().is_none(), "no-op edit is not logged");
    let b = lib.book(id).unwrap();
    assert_eq!(b.title, "三体 I");
    assert_eq!(b.authors.len(), 2);
    assert_eq!(lib.book_dir(id).unwrap(), dir0, "edits never rename");
    let opf = std::fs::read_to_string(dir0.join("metadata.opf")).unwrap();
    assert!(opf.contains("三体 I") && opf.contains("Ken Liu"));

    lib.undo().unwrap().unwrap();
    let b = lib.book(id).unwrap();
    assert_eq!((b.title.as_str(), b.authors.len(), b.tags.len()), ("三体", 1, 0));
    lib.redo().unwrap().unwrap();
    assert_eq!(lib.book(id).unwrap().title, "三体 I");
    assert!(!lib.history().unwrap().can_redo);

    // tidy renames dir + files to the template, undoable
    assert_eq!(lib.tidy(None).unwrap(), 1);
    let b = lib.book(id).unwrap();
    assert!(b.path.ends_with(" 三体 I"), "{}", b.path);
    assert_eq!(b.files[0].name, "三体 I - 刘慈欣 et al.epub");
    assert!(lib.root().join(&b.path).join(&b.files[0].name).exists());
    assert!(!dir0.exists());
    assert!(lib.check().unwrap().is_empty(), "{:?}", lib.check());
    lib.undo().unwrap().unwrap();
    assert_eq!(lib.book_dir(id).unwrap(), dir0);
    assert!(dir0.join("三体 - 刘慈欣.epub").exists());
    assert!(lib.check().unwrap().is_empty(), "{:?}", lib.check());

    // trash / undo / restore / empty
    lib.trash(&[id]).unwrap().unwrap();
    assert_eq!(lib.book_count().unwrap(), 0);
    assert!(!dir0.exists());
    assert_eq!(lib.list_trash().unwrap().len(), 1);
    assert!(lib.index().unwrap().is_empty());
    assert!(lib.check().unwrap().is_empty(), "{:?}", lib.check());
    lib.undo().unwrap().unwrap();
    assert!(dir0.exists());
    assert_eq!(lib.book_count().unwrap(), 1);
    lib.trash(&[id]).unwrap();
    lib.restore(&[id]).unwrap().unwrap();
    assert!(dir0.exists());
    lib.trash(&[id]).unwrap();
    assert_eq!(lib.empty_trash().unwrap(), 1);
    assert!(std::fs::read_dir(lib.root().join("trash")).unwrap().next().is_none());
    assert!(lib.list_trash().unwrap().is_empty());
    // an emptied book can be imported again
    let p = lib.import(&[f.src.join("santi.epub")], 1, &|_| {}).unwrap();
    assert_eq!(p.imported, 1);
}

#[test]
fn recovery_removes_uncommitted_and_finishes_moves() {
    let f = fixture();
    let lib = Library::create(&f.root, Options::default()).unwrap();
    lib.import(&[f.src.join("santi.epub")], 1, &|_| {}).unwrap();
    let id = lib.index().unwrap().ids[0];
    let dir = lib.book_dir(id).unwrap();
    drop(lib);
    // a book dir that made it into books/ but whose DB commit never happened
    let orphan = f.root.join("books/zzzzzzzz Orphan");
    std::fs::create_dir_all(&orphan).unwrap();
    std::fs::write(orphan.join(".import"), "0190aaaa-0000-7000-8000-000000000000").unwrap();
    std::fs::write(orphan.join("x.epub"), "partial").unwrap();
    // leftovers in staging
    std::fs::create_dir_all(f.root.join(".bookshelf/staging/abc")).unwrap();
    std::fs::write(f.root.join(".bookshelf/staging/abc/src-0.epub.part"), "x").unwrap();
    // a trash whose DB commit happened but the move did not
    {
        let c = rusqlite::Connection::open(f.root.join("library.db")).unwrap();
        let name = dir.file_name().unwrap().to_string_lossy().to_string();
        c.execute("UPDATE book SET deleted=1, trash_path=? WHERE id=?", rusqlite::params![format!("trash/{name}"), id]).unwrap();
    }
    let lib = Library::open(&f.root, Options::default()).unwrap();
    assert!(!orphan.exists());
    assert!(!f.root.join(".bookshelf/staging/abc").exists());
    assert!(!dir.exists() && lib.book_dir(id).unwrap().exists());
    assert!(lib.check().unwrap().is_empty(), "{:?}", lib.check());
}

#[test]
fn zip_limits() {
    let d = tempfile::tempdir().unwrap();
    let lib = Library::create(&d.path().join("lib"), Options::default()).unwrap();
    // highly compressible 50 MiB entry → ratio check (zip bomb)
    let big = vec![0u8; 50 << 20];
    zip_file(&d.path().join("bomb.zip"), &[("a.txt", &big)]);
    let pv = lib.preview(&[d.path().join("bomb.zip")]).unwrap();
    assert_eq!(pv.new_count, 0);
    assert!(pv.skipped[0].1.contains("compression ratio"), "{:?}", pv.skipped);
}

/// The M0 corpus (real EPUB/MOBI/PDF/CBZ files), when linked.
#[test]
fn corpus_import() {
    let corpus = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../data/corpus");
    if !corpus.is_dir() {
        eprintln!("skipping: no data/corpus");
        return;
    }
    let d = tempfile::tempdir().unwrap();
    let lib = Library::create(&d.path().join("lib"), Options::default()).unwrap();
    let p = lib.import(&[corpus.clone()], 4, &|_| {}).unwrap();
    assert!(p.imported >= 20 && p.failed == 0, "{p:?}");
    assert!(lib.check().unwrap().is_empty());
    let idx = lib.index().unwrap();
    let t: Vec<&str> = (0..idx.len()).map(|r| idx.title.get(r)).collect();
    for want in ["Pride and Prejudice", "狂人日記", "The Tale of Peter Rabbit", "Frankenstein"] {
        assert!(t.contains(&want), "{want} not in {t:?}");
    }
    let row = t.iter().position(|x| *x == "Frankenstein").unwrap();
    assert_eq!(idx.dict_authors.name.get(idx.authors.of(row)[0] as usize), "Mary Shelley");
}
