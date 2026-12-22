use std::io::{Read, Write};
use std::path::Path;

use bs_epubout::{prepare, xml_well_formed, OutMeta, Options};

const JPEG: &[u8] = b"\xFF\xD8\xFF\xE0\x00\x10JFIF\x00old-cover-bytes\xFF\xD9";
const PNG: &[u8] = b"\x89PNG\r\n\x1a\n\x00\x00\x00\x0dIHDRnew-cover-bytes";

const CONTAINER: &str = r#"<?xml version="1.0"?>
<container version="1.0" xmlns="urn:oasis:names:tc:opendocument:xmlns:container">
  <rootfiles><rootfile full-path="OEBPS/content.opf" media-type="application/oebps-package+xml"/></rootfiles>
</container>"#;

const OPF2: &str = r##"<?xml version="1.0" encoding="UTF-8"?>
<package xmlns="http://www.idpf.org/2007/opf" version="2.0" unique-identifier="BookId">
  <metadata xmlns:dc="http://purl.org/dc/elements/1.1/" xmlns:opf="http://www.idpf.org/2007/opf">
    <dc:title>Old Title</dc:title>
    <dc:creator opf:role="aut" opf:file-as="Author, Old">Old Author</dc:creator>
    <dc:creator opf:role="ill">Illustrator Person</dc:creator>
    <dc:language>en</dc:language>
    <dc:identifier id="BookId" opf:scheme="UUID">urn:uuid:11111111-2222</dc:identifier>
    <dc:identifier opf:scheme="ISBN">9780000000002</dc:identifier>
    <dc:subject>Old Tag</dc:subject>
    <!-- a comment that must survive -->
    <meta name="calibre:series" content="Old Series"/>
    <meta name="calibre:series_index" content="9"/>
    <meta name="cover" content="cover-img"/>
  </metadata>
  <manifest>
    <item id="cover-img" href="images/cover.jpg" media-type="image/jpeg"/>
    <item id="ncx" href="toc.ncx" media-type="application/x-dtbncx+xml"/>
    <item id="c1" href="text/ch1.xhtml" media-type="application/xhtml+xml"/>
    <item id="c2" href="text/ch2.xhtml" media-type="application/xhtml+xml"/>
    <item id="bad" href="text/bad.xhtml" media-type="application/xhtml+xml"/>
    <item id="css" href="style.css" media-type="text/css"/>
  </manifest>
  <spine toc="ncx"><itemref idref="c1"/><itemref idref="c2"/><itemref idref="bad"/></spine>
</package>
"##;

const OPF3: &str = r##"<?xml version="1.0" encoding="UTF-8"?>
<package xmlns="http://www.idpf.org/2007/opf" version="3.0" unique-identifier="pub-id" xml:lang="en">
  <metadata xmlns:dc="http://purl.org/dc/elements/1.1/">
    <dc:identifier id="pub-id">urn:uuid:aaaa-bbbb</dc:identifier>
    <dc:title id="t1">Old Title</dc:title>
    <meta refines="#t1" property="title-type">main</meta>
    <dc:creator id="cr1">Old Author</dc:creator>
    <meta refines="#cr1" property="role" scheme="marc:relators">aut</meta>
    <meta refines="#cr1" property="file-as">Author, Old</meta>
    <dc:creator id="cr2">Some Translator</dc:creator>
    <meta refines="#cr2" property="role" scheme="marc:relators">trl</meta>
    <dc:language>en</dc:language>
    <meta property="belongs-to-collection" id="c01">Old Series</meta>
    <meta refines="#c01" property="collection-type">series</meta>
    <meta refines="#c01" property="group-position">2</meta>
    <meta property="dcterms:modified">2020-01-01T00:00:00Z</meta>
  </metadata>
  <manifest>
    <item id="nav" href="nav.xhtml" media-type="application/xhtml+xml" properties="nav"/>
    <item id="c1" href="text/ch1.xhtml" media-type="application/xhtml+xml"/>
    <item id="c2" href="text/ch2.xhtml" media-type="application/xhtml+xml"/>
    <item id="bad" href="text/bad.xhtml" media-type="application/xhtml+xml"/>
    <item id="css" href="style.css" media-type="text/css"/>
  </manifest>
  <spine><itemref idref="nav"/><itemref idref="c1"/><itemref idref="c2"/><itemref idref="bad"/></spine>
</package>
"##;

const CH1: &str = r##"<?xml version="1.0" encoding="utf-8"?>
<!DOCTYPE html PUBLIC "-//W3C//DTD XHTML 1.1//EN" "http://www.w3.org/TR/xhtml11/DTD/xhtml11.dtd">
<html xmlns="http://www.w3.org/1999/xhtml" xmlns:epub="http://www.idpf.org/2007/ops">
<head><title>Chapter. One</title><style type="text/css">p { margin: 0. }</style>
<script type="text/javascript"><![CDATA[ if (a < b) { x(); } ]]></script></head>
<body class="c">
  <h1 id="h">Chapter One</h1>
  <p>It was a dark night. The wind &amp; rain &#8220;howled.&#8221; She said: <em>Run! Now.</em> And&nbsp;they ran... Mr. Smith went to e.g. Washington.</p>
  <p lang="zh">这是第一句。这是第二句！第三句？最后</p>
  <p dir="rtl" lang="ar">مرحبا بالعالم. كيف حالك؟ جيد.</p>
  <p lang="ja">「こんにちは。」と彼は言った。</p>
  <pre>let x = 1. let y = 2.
    indented.</pre>
  <div><svg xmlns="http://www.w3.org/2000/svg" width="10" height="10"><text x="1" y="5">Svg text. More.</text></svg></div>
  <p>Inline math <math xmlns="http://www.w3.org/1998/Math/MathML"><mi>x</mi><mo>=</mo><mn>1</mn></math> done.</p>
  <p><img src="../images/cover.jpg" alt="pic"/></p>
  <table><tr><td>Cell one. Cell two.</td></tr></table>
  <ul><li>Item. <a href="#h">Link text.</a></li></ul>
  <ruby>漢<rt>kan</rt>字<rt>ji</rt></ruby>
  <script><![CDATA[ var s = "not. spanned."; ]]></script>
  <!-- comment. with. dots. -->
</body>
</html>
"##;

const CH2: &str = r#"<?xml version="1.0" encoding="utf-8"?>
<html xmlns="http://www.w3.org/1999/xhtml"><head><title>Empty</title></head><body/></html>"#;

const BAD: &str = "<html xmlns=\"http://www.w3.org/1999/xhtml\"><body><p>unclosed<br></p></body></html>";

const NAV: &str = r#"<?xml version="1.0" encoding="utf-8"?>
<html xmlns="http://www.w3.org/1999/xhtml" xmlns:epub="http://www.idpf.org/2007/ops"><head><title>Nav</title></head>
<body><nav epub:type="toc"><ol><li><a href="text/ch1.xhtml">One</a></li></ol></nav></body></html>"#;

fn make_epub(path: &Path, v3: bool) {
    let mut w = zip::ZipWriter::new(std::fs::File::create(path).unwrap());
    let stored = zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);
    let defl = zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);
    w.start_file("mimetype", stored).unwrap();
    w.write_all(b"application/epub+zip").unwrap();
    let mut files: Vec<(&str, &[u8])> = vec![
        ("META-INF/container.xml", CONTAINER.as_bytes()),
        ("OEBPS/content.opf", if v3 { OPF3.as_bytes() } else { OPF2.as_bytes() }),
        ("OEBPS/text/ch1.xhtml", CH1.as_bytes()),
        ("OEBPS/text/ch2.xhtml", CH2.as_bytes()),
        ("OEBPS/text/bad.xhtml", BAD.as_bytes()),
        ("OEBPS/style.css", b"p { margin: 0 }"),
    ];
    if v3 {
        files.push(("OEBPS/nav.xhtml", NAV.as_bytes()));
    } else {
        files.push(("OEBPS/images/cover.jpg", JPEG));
        files.push(("OEBPS/toc.ncx", b"<ncx/>"));
    }
    for (n, d) in files {
        w.start_file(n, defl).unwrap();
        w.write_all(d).unwrap();
    }
    w.finish().unwrap();
}

fn entries(path: &Path) -> Vec<(String, Vec<u8>, zip::CompressionMethod, u64)> {
    let mut z = zip::ZipArchive::new(std::fs::File::open(path).unwrap()).unwrap();
    (0..z.len())
        .map(|i| {
            let mut f = z.by_index(i).unwrap();
            let mut v = Vec::new();
            f.read_to_end(&mut v).unwrap();
            (f.name().unwrap().into_owned(), v, f.compression(), f.compressed_size())
        })
        .collect()
}

fn get(es: &[(String, Vec<u8>, zip::CompressionMethod, u64)], name: &str) -> Option<String> {
    es.iter().find(|e| e.0 == name).map(|e| String::from_utf8(e.1.clone()).unwrap())
}

fn full_meta() -> OutMeta {
    OutMeta {
        title: "New Title & <Co>".into(),
        authors: vec!["Ann Writer".into(), "李白".into()],
        series: Some("The Saga".into()),
        series_index: Some(3.0),
        language: Some("fr".into()),
        publisher: Some("Pub House".into()),
        description: Some("A <b>bold</b> book.".into()),
        tags: vec!["Fiction".into(), "Sci-Fi".into()],
        isbn: Some("978-3-16-148410-0".into()),
        uuid: Some("0192f0c4-aaaa-7bbb-8ccc-123456789abc".into()),
        ..Default::default()
    }
}

fn assert_mimetype_first(path: &Path) {
    let raw = std::fs::read(path).unwrap();
    assert_eq!(&raw[0..4], b"PK\x03\x04");
    assert_eq!(u16::from_le_bytes([raw[8], raw[9]]), 0, "mimetype must be stored");
    assert_eq!(&raw[30..38], b"mimetype");
    let name_len = u16::from_le_bytes([raw[26], raw[27]]) as usize;
    let extra_len = u16::from_le_bytes([raw[28], raw[29]]) as usize;
    assert_eq!(name_len, 8);
    assert_eq!(&raw[30 + 8 + extra_len..30 + 8 + extra_len + 20], b"application/epub+zip");
    let es = entries(path);
    assert_eq!(es[0].0, "mimetype");
    assert_eq!(es[0].2, zip::CompressionMethod::Stored);
}

fn check_meta(path: &Path) -> bs_library::extract::Meta {
    let m = bs_library::extract::epub(path).expect("re-read");
    assert_eq!(m.title.as_deref(), Some("New Title & <Co>"));
    assert_eq!(m.publisher.as_deref(), Some("Pub House"));
    assert_eq!(m.description.as_deref(), Some("A <b>bold</b> book."));
    assert_eq!(m.languages, vec!["fr".to_string()]);
    assert_eq!(m.tags, vec!["Fiction".to_string(), "Sci-Fi".to_string()]);
    assert_eq!(m.series, vec![("The Saga".to_string(), Some(3.0))]);
    assert!(m.identifiers.contains(&("isbn".into(), "9783161484100".into())), "{:?}", m.identifiers);
    assert!(m.identifiers.contains(&("bookshelf".into(), "0192f0c4-aaaa-7bbb-8ccc-123456789abc".into())), "{:?}", m.identifiers);
    m
}

#[test]
fn epub2_metadata_and_cover_replace() {
    let d = tempfile::tempdir().unwrap();
    let src = d.path().join("in.epub");
    let dst = d.path().join("out.epub");
    make_epub(&src, false);
    let before = std::fs::read(&src).unwrap();
    let rep = prepare(&src, &dst, &full_meta(), Some(PNG), &Options::default()).unwrap();
    assert_eq!(std::fs::read(&src).unwrap(), before, "src must not change");
    assert!(rep.metadata_written && rep.cover_written && !rep.kepub, "{rep:?}");
    assert!(rep.warnings.is_empty(), "{:?}", rep.warnings);
    assert_eq!(rep.bytes, std::fs::metadata(&dst).unwrap().len());
    assert_mimetype_first(&dst);
    let m = check_meta(&dst);
    assert_eq!(m.authors, vec!["Ann Writer".to_string(), "李白".to_string()]);
    assert_eq!(m.cover.as_deref(), Some(PNG));

    let es = entries(&dst);
    let opf = get(&es, "OEBPS/content.opf").unwrap();
    xml_well_formed(&opf).unwrap();
    assert!(opf.contains(r#"<dc:identifier id="BookId" opf:scheme="UUID">urn:uuid:11111111-2222</dc:identifier>"#), "unique id kept");
    assert!(opf.contains("Illustrator Person"), "non-author creators kept");
    assert!(opf.contains("<!-- a comment that must survive -->"));
    assert!(!opf.contains("Old Title") && !opf.contains("Old Author") && !opf.contains("Old Series") && !opf.contains("Old Tag") && !opf.contains("9780000000002"));
    assert!(opf.contains(r#"<dc:identifier opf:scheme="bookshelf">0192f0c4-aaaa-7bbb-8ccc-123456789abc</dc:identifier>"#));
    assert!(opf.contains(r#"<dc:creator opf:role="aut">Ann Writer</dc:creator>"#));
    assert!(opf.contains(r#"href="images/cover.jpg" media-type="image/png""#), "{opf}");
    assert!(!opf.contains("belongs-to-collection"), "no EPUB3 meta in EPUB2");
    assert_eq!(opf.matches(r#"name="cover""#).count(), 1);
    assert_eq!(es.iter().filter(|e| e.0 == "OEBPS/images/cover.jpg").count(), 1);

    // everything else byte-for-byte (same data, same compressed size)
    let orig = entries(&src);
    for e in &orig {
        if e.0 == "OEBPS/content.opf" || e.0 == "OEBPS/images/cover.jpg" {
            continue;
        }
        let o = es.iter().find(|x| x.0 == e.0).unwrap_or_else(|| panic!("{} missing", e.0));
        assert_eq!(o.1, e.1, "{}", e.0);
        assert_eq!(o.3, e.3, "{} compressed size", e.0);
    }
    assert_eq!(es.len(), orig.len());
}

#[test]
fn epub3_metadata_and_cover_added() {
    let d = tempfile::tempdir().unwrap();
    let src = d.path().join("in.epub");
    let dst = d.path().join("out.epub");
    make_epub(&src, true);
    let rep = prepare(&src, &dst, &full_meta(), Some(JPEG), &Options::default()).unwrap();
    assert!(rep.metadata_written && rep.cover_written, "{rep:?}");
    assert_mimetype_first(&dst);
    let m = check_meta(&dst);
    assert_eq!(m.authors, vec!["Ann Writer".to_string(), "李白".to_string()]);
    assert_eq!(m.cover.as_deref(), Some(JPEG));
    let es = entries(&dst);
    let opf = get(&es, "OEBPS/content.opf").unwrap();
    xml_well_formed(&opf).unwrap();
    assert!(opf.contains(r#"<dc:identifier id="pub-id">urn:uuid:aaaa-bbbb</dc:identifier>"#));
    assert!(opf.contains("dcterms:modified"));
    assert!(opf.contains("Some Translator") && opf.contains(r##"<meta refines="#cr2" property="role" scheme="marc:relators">trl</meta>"##));
    assert!(!opf.contains("#cr1") && !opf.contains("#t1") && !opf.contains("#c01") && !opf.contains("Old "), "{opf}");
    assert!(opf.contains(r#"property="belongs-to-collection""#) && opf.contains(">series</meta>") && opf.contains(r#"property="group-position">3</meta>"#));
    assert!(opf.contains(r#"<meta name="calibre:series" content="The Saga"/>"#));
    assert!(opf.contains("<dc:identifier>urn:isbn:9783161484100</dc:identifier>"));
    assert!(opf.contains(r#"xmlns:opf="http://www.idpf.org/2007/opf""#), "opf prefix declared for opf:scheme");
    assert!(opf.contains(r#"<item id="bs-cover" href="bs-cover.jpg" media-type="image/jpeg" properties="cover-image"/>"#), "{opf}");
    assert!(opf.contains(r#"<meta name="cover" content="bs-cover"/>"#));
    assert_eq!(es.iter().find(|e| e.0 == "OEBPS/bs-cover.jpg").unwrap().1, JPEG);
}

#[test]
fn empty_meta_is_a_copy() {
    let d = tempfile::tempdir().unwrap();
    let src = d.path().join("in.epub");
    let dst = d.path().join("out.epub");
    make_epub(&src, true);
    let rep = prepare(&src, &dst, &OutMeta::default(), None, &Options::default()).unwrap();
    assert!(!rep.metadata_written && !rep.cover_written);
    let (a, b) = (entries(&src), entries(&dst));
    assert_eq!(a.iter().map(|e| (&e.0, &e.1)).collect::<Vec<_>>(), b.iter().map(|e| (&e.0, &e.1)).collect::<Vec<_>>());
    assert!(prepare(&src, &src, &OutMeta::default(), None, &Options::default()).is_err(), "dst == src refused");
}

/// (text content of the document, kobo span ids, spans found inside svg/math/script/style/rt)
fn scan(xml: &str) -> (String, Vec<String>, usize) {
    use quick_xml::events::Event;
    let mut r = quick_xml::Reader::from_str(xml);
    let mut text = String::new();
    let mut ids = Vec::new();
    let mut stack: Vec<String> = Vec::new();
    let mut bad = 0;
    loop {
        match r.read_event().unwrap() {
            Event::Start(e) => {
                let n = e.local_name().as_ref().to_string();
                if n == "span" {
                    let id = e.attributes().flatten().find(|a| a.key.as_ref() == "id").map(|a| a.value.to_string());
                    if let Some(id) = id.filter(|i| i.starts_with("kobo.")) {
                        if stack.iter().any(|s| matches!(s.as_str(), "svg" | "math" | "script" | "style" | "rt")) {
                            bad += 1;
                        }
                        ids.push(id);
                    }
                }
                stack.push(n);
            }
            Event::End(_) => {
                stack.pop();
            }
            Event::Text(t) => text.push_str(&t),
            Event::GeneralRef(g) => text.push_str(&format!("&{};", &*g)),
            Event::CData(t) => text.push_str(&t),
            Event::Eof => break,
            _ => {}
        }
    }
    (text, ids, bad)
}

fn spans_in(xml: &str, marker: &str) -> usize {
    let p = xml.find(marker).unwrap();
    let end = p + xml[p..].find("</p>").unwrap();
    xml[p..end].matches("class=\"koboSpan\"").count()
}

#[test]
fn kepub_epub2_and_epub3() {
    for v3 in [false, true] {
        let d = tempfile::tempdir().unwrap();
        let src = d.path().join("in.epub");
        let dst = d.path().join("out.kepub.epub");
        make_epub(&src, v3);
        let rep = prepare(&src, &dst, &full_meta(), None, &Options { kepub: true }).unwrap();
        assert!(rep.kepub && rep.metadata_written);
        assert_eq!(rep.warnings.len(), 1, "{:?}", rep.warnings);
        assert!(rep.warnings[0].contains("bad.xhtml"), "{:?}", rep.warnings);
        assert_mimetype_first(&dst);
        check_meta(&dst);
        let es = entries(&dst);
        let opf = get(&es, "OEBPS/content.opf").unwrap();
        if !v3 {
            assert!(opf.contains(r#"<item id="cover-img" href="images/cover.jpg" media-type="image/jpeg" properties="cover-image"/>"#), "{opf}");
        }
        let mut docs = vec![("OEBPS/text/ch1.xhtml", CH1), ("OEBPS/text/ch2.xhtml", CH2)];
        if v3 {
            docs.push(("OEBPS/nav.xhtml", NAV));
        }
        for (name, orig) in docs {
            let out = get(&es, name).unwrap();
            xml_well_formed(&out).unwrap_or_else(|e| panic!("{name}: {e}\n{out}"));
            assert!(out.contains(r#"<div id="book-columns"><div id="book-inner">"#), "{name}");
            let (t_in, _, _) = scan(orig);
            let (t_out, ids, bad) = scan(&out);
            assert_eq!(t_in, t_out, "{name}: text content changed");
            assert_eq!(bad, 0, "{name}: span inside svg/math/script/style/rt");
            let mut u = ids.clone();
            u.sort();
            u.dedup();
            assert_eq!(u.len(), ids.len(), "{name}: duplicate span ids");
            if name.ends_with("ch1.xhtml") {
                assert_eq!(spans_in(&out, "<p lang=\"zh\">"), 4, "CJK sentences\n{out}");
                assert_eq!(spans_in(&out, "<p dir=\"rtl\""), 3, "RTL sentences\n{out}");
                assert_eq!(spans_in(&out, "<p lang=\"ja\">"), 2, "{out}");
                // It was a dark night. | The wind & rain "howled." | She said: | Run! | Now. | And&nbsp;they ran... | Mr. | Smith went to e.g. | Washington.
                assert_eq!(spans_in(&out, "<p>"), 9, "{out}");
                assert!(out.contains(r#"<span class="koboSpan" id="kobo.1.1">Chapter One</span>"#), "{out}");
                assert!(out.contains("<pre><span class=\"koboSpan\" id=\"kobo.6.1\">let x = 1. let y = 2.\n    indented.</span></pre>"), "{out}");
                assert!(out.contains(r#"<text x="1" y="5">Svg text. More.</text>"#));
                assert!(out.contains(r#"<img src="../images/cover.jpg" alt="pic"/></span>"#));
                assert!(out.contains("\"not. spanned.\""));
            }
        }
        assert_eq!(get(&es, "OEBPS/text/bad.xhtml").unwrap(), BAD, "unparseable file copied unchanged");
    }
}

#[test]
fn sentence_splitter() {
    let s = |x: &str| bs_epubout::kepubify_xhtml(&format!("<html><body><p>{x}</p></body></html>")).unwrap();
    assert!(s("One. Two.").contains(r#"<span class="koboSpan" id="kobo.1.1">One. </span><span class="koboSpan" id="kobo.1.2">Two.</span>"#));
    assert!(s("etc. and so.").contains(r#"<span class="koboSpan" id="kobo.1.1">etc. and so.</span>"#));
    assert!(s("3.14 is pi.").contains(r#"<span class="koboSpan" id="kobo.1.1">3.14 is pi.</span>"#));
    assert!(s("“Quote.” Next").contains(r#"id="kobo.1.1">“Quote.” </span>"#));
    assert!(s("AT&amp;T. Next").contains(r#"id="kobo.1.1">AT&amp;T. </span><span class="koboSpan" id="kobo.1.2">Next</span>"#), "references are atomic");
    assert!(s("甲。乙").contains(r#"id="kobo.1.1">甲。</span><span class="koboSpan" id="kobo.1.2">乙</span>"#));
    assert!(s("  ").contains("<p>  </p>"));
    // already a kepub: untouched
    assert!(bs_epubout::kepubify_xhtml(r#"<html><body><span class="koboSpan">x</span></body></html>"#).is_err());
    // prefixed XHTML root: our elements use the same prefix
    let p = bs_epubout::kepubify_xhtml(r#"<h:html xmlns:h="http://www.w3.org/1999/xhtml"><h:body><h:p>Hi.</h:p></h:body></h:html>"#).unwrap();
    assert!(p.contains(r#"<h:div id="book-columns"><h:div id="book-inner"><h:p><h:span class="koboSpan" id="kobo.1.1">Hi.</h:span></h:p></h:div></h:div></h:body>"#), "{p}");
    xml_well_formed(&p).unwrap();
}

fn make_custom(path: &Path, opf: &str) {
    let mut w = zip::ZipWriter::new(std::fs::File::create(path).unwrap());
    let defl = zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);
    // deliberately NOT first and compressed: output must still put a stored mimetype first
    w.start_file("META-INF/container.xml", defl).unwrap();
    w.write_all(CONTAINER.as_bytes()).unwrap();
    w.start_file("mimetype", defl).unwrap();
    w.write_all(b"application/epub+zip").unwrap();
    w.start_file("OEBPS/content.opf", defl).unwrap();
    w.write_all(opf.as_bytes()).unwrap();
    w.start_file("OEBPS/text/ch2.xhtml", defl).unwrap();
    w.write_all(CH2.as_bytes()).unwrap();
    w.finish().unwrap();
}

#[test]
fn replace_clears_removed_fields() {
    for v3 in [false, true] {
        let d = tempfile::tempdir().unwrap();
        let (src, mid, keep, cleared) = (d.path().join("in.epub"), d.path().join("mid.epub"), d.path().join("keep.epub"), d.path().join("clear.epub"));
        make_epub(&src, v3);
        prepare(&src, &mid, &full_meta(), None, &Options::default()).unwrap();
        // the user then removed tags, series, publisher and description in the library
        let base = OutMeta { title: "T".into(), authors: vec!["A".into()], ..Default::default() };
        prepare(&mid, &keep, &base, None, &Options::default()).unwrap();
        prepare(&mid, &cleared, &OutMeta { replace: true, ..base.clone() }, None, &Options::default()).unwrap();
        let k = get(&entries(&keep), "OEBPS/content.opf").unwrap();
        assert!(k.contains("Sci-Fi") && k.contains("The Saga") && k.contains("Pub House"), "default keeps the file's values\n{k}");
        let c = get(&entries(&cleared), "OEBPS/content.opf").unwrap();
        xml_well_formed(&c).unwrap_or_else(|e| panic!("{e}\n{c}"));
        for gone in ["Sci-Fi", "Fiction", "The Saga", "calibre:series", "belongs-to-collection", "group-position", "Pub House", "bold"] {
            assert!(!c.contains(gone), "v3={v3}: {gone} should be gone\n{c}");
        }
        let m = bs_library::extract::epub(&cleared).unwrap();
        assert_eq!(m.title.as_deref(), Some("T"));
        assert_eq!(m.authors, vec!["A".to_string()]);
        assert!(c.contains("language>fr<"), "language is never removed\n{c}");
    }
}

#[test]
fn odd_opfs_prefixed_and_opf1_wrappers() {
    let d = tempfile::tempdir().unwrap();
    // fully prefixed OPF, no default namespace, dc declared on the element itself
    let prefixed = r#"<?xml version="1.0"?>
<opf:package xmlns:opf="http://www.idpf.org/2007/opf" version="2.0" unique-identifier="id">
<opf:metadata><dc:identifier xmlns:dc="http://purl.org/dc/elements/1.1/" id="id">x-1</dc:identifier><dc:title xmlns:dc="http://purl.org/dc/elements/1.1/">Old</dc:title></opf:metadata>
<opf:manifest><opf:item id="c2" href="text/ch2.xhtml" media-type="application/xhtml+xml"/></opf:manifest>
<opf:spine><opf:itemref idref="c2"/></opf:spine></opf:package>"#;
    // OPF 1.x style wrappers with capitalised DC element names
    let opf1 = r#"<?xml version="1.0"?>
<package xmlns="http://www.idpf.org/2007/opf" unique-identifier="id">
  <metadata>
    <dc-metadata xmlns:dc="http://purl.org/dc/elements/1.1/">
      <dc:Title>Old</dc:Title>
      <dc:Identifier id="id">x-2</dc:Identifier>
    </dc-metadata>
  </metadata>
  <manifest><item id="c2" href="text/ch2.xhtml" media-type="application/xhtml+xml"/></manifest>
  <spine><itemref idref="c2"/></spine>
</package>"#;
    for (i, opf) in [prefixed, opf1].into_iter().enumerate() {
        let src = d.path().join(format!("{i}.epub"));
        let dst = d.path().join(format!("{i}.out.epub"));
        make_custom(&src, opf);
        let meta = OutMeta { title: "New".into(), authors: vec!["A".into()], uuid: Some("u".into()), series: Some("S".into()), ..Default::default() };
        let rep = prepare(&src, &dst, &meta, Some(PNG), &Options { kepub: true }).unwrap();
        assert!(rep.metadata_written && rep.cover_written && rep.warnings.is_empty(), "{rep:?}");
        assert_mimetype_first(&dst);
        let es = entries(&dst);
        assert_eq!(es.iter().filter(|e| e.0 == "mimetype").count(), 1);
        let out = get(&es, "OEBPS/content.opf").unwrap();
        xml_well_formed(&out).unwrap_or_else(|e| panic!("{e}\n{out}"));
        assert!(!out.contains(">Old<"), "{out}");
        let m = bs_library::extract::epub(&dst).unwrap();
        assert_eq!(m.title.as_deref(), Some("New"), "{out}");
        assert_eq!(m.authors, vec!["A".to_string()]);
        assert_eq!(m.cover.as_deref(), Some(PNG), "{out}");
        assert!(out.contains("x-1") || out.contains("x-2"));
        xml_well_formed(&get(&es, "OEBPS/text/ch2.xhtml").unwrap()).unwrap();
    }
}
