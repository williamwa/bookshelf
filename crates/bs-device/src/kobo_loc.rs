//! Kobo highlight → EPUB CFI in the library's copy of the book, in the shape the reader writes
//! for its own highlights (see `bs_epubout::cfi`), so imported highlights can be drawn, jumped to
//! and linked.
//!
//! 1. The chapter: the `ContentID` of the bookmark names the spine document (KEPUB:
//!    `<volume>!OEBPS!Text/c.xhtml` or `<volume>!!c.xhtml`; EPUB: `<volume>#(3)OEBPS/c.xhtml`),
//!    matched against the library EPUB's spine by path, path suffix or file name.
//! 2. The position: `StartContainerPath` / `EndContainerPath` + offsets. A KEPUB path is a span
//!    (`span#kobo\.12\.3`); our KEPUB writer derives its spans deterministically from the EPUB, so
//!    the span is found again in the library EPUB's chapter. A step path (`/4/2/1`, `point(…)`)
//!    is tried as one. Either way the result must read the highlighted text, or it is dropped.
//! 3. Otherwise a text search for the highlighted text: in that chapter, then the chapter at
//!    Kobo's chapter index, then the whole book when it occurs exactly once. Several hits in a
//!    chapter: the one nearest Kobo's progress through the chapter.
//! 4. Nothing found: no CFI (the highlight is imported without a position, as before).

use bs_epubout::cfi::{same_text, Chapter, Epub, Point};

use crate::kobo::KoboBookmark;

#[derive(Debug, Clone, PartialEq)]
pub struct Located {
    /// Range CFI, e.g. `epubcfi(/6/4!/4/2,/1:0,/1:6)`.
    pub cfi: String,
    /// Spine index (the reader's section index).
    pub index: usize,
    /// The reader's sort key: `index * 1e8 + UTF-16 offset in the section's body text`.
    pub order: f64,
    /// "span" | "path" | "text"
    pub how: &'static str,
}

/// The chapter document a bookmark's `ContentID` names, relative to the book.
pub fn chapter_hint(volume_id: &str, content_id: &str) -> Option<String> {
    let rest = content_id.strip_prefix(volume_id).unwrap_or(content_id);
    let rest = match rest.find("#(") {
        Some(i) => &rest[i + 2 + rest[i + 2..].find(')')? + 1..],
        None => rest,
    };
    let rest = rest.trim_start_matches(['!', '#', '/']).replace('!', "/");
    (!rest.is_empty()).then_some(rest)
}

/// `span#kobo\.12\.3` → `kobo.12.3`.
pub fn span_id(path: &str) -> Option<String> {
    let p = path.replace('\\', "");
    let i = p.find("kobo.")?;
    let tail = &p[i + 5..];
    let n = tail.find(|c: char| !c.is_ascii_digit() && c != '.').unwrap_or(tail.len());
    let id = tail[..n].trim_end_matches('.');
    let (a, b) = id.split_once('.')?;
    (!a.is_empty() && !b.is_empty() && !b.contains('.')).then(|| format!("kobo.{id}"))
}

/// `/4/2/1:5`, `point(/4/2/1:5)` → steps and the offset in the path (if any).
fn step_path(path: &str) -> Option<(Vec<u32>, Option<usize>)> {
    let p = path.trim();
    let p = p.strip_prefix("point(").map(|x| x.trim_end_matches(')')).unwrap_or(p);
    let p = p.rsplit('#').next().unwrap_or(p);
    let p = p.strip_prefix('/')?;
    let (p, off) = match p.split_once(':') {
        Some((a, o)) => (a, Some(o.trim_end_matches(|c: char| !c.is_ascii_digit()).parse().ok()?)),
        None => (p, None),
    };
    let steps = p.split('/').map(|s| s.split('[').next().unwrap_or(s).parse().ok()).collect::<Option<Vec<u32>>>()?;
    (!steps.is_empty()).then_some((steps, off))
}

fn off(o: Option<i64>) -> usize {
    o.unwrap_or(0).max(0) as usize
}

/// Start/end points from the device's paths. `how` is "span" or "path".
fn by_path(ch: &Chapter, bm: &KoboBookmark) -> Option<(Point, Point, &'static str)> {
    if let (Some(s), Some(e)) = (span_id(&bm.start_path), span_id(&bm.end_path)) {
        return Some((ch.kobo_span(&s, off(bm.start_offset))?, ch.kobo_span(&e, off(bm.end_offset))?, "span"));
    }
    let ((s, so), (e, eo)) = (step_path(&bm.start_path)?, step_path(&bm.end_path)?);
    let (so, eo) = (so.unwrap_or(off(bm.start_offset)), eo.unwrap_or(off(bm.end_offset)));
    // as given, or with a leading step for the document / <html> itself
    let at = |s: &[u32], o| ch.at_steps(s, o).or_else(|| ch.at_steps(s.get(1..)?, o));
    Some((at(&s, so)?, at(&e, eo)?, "path"))
}

fn located(epub: &Epub, ch: &Chapter, i: usize, a: Point, b: Point, how: &'static str) -> Located {
    Located { cfi: ch.range_cfi(&epub.spine[i].cfi, a, b), index: i, order: i as f64 * 1e8 + ch.body_offset(a) as f64, how }
}

/// CFI of a Kobo highlight in `epub` (the library's EPUB of the book), if it can be found.
pub fn locate(epub: &mut Epub, bm: &KoboBookmark) -> Option<Located> {
    let text = bm.text.trim();
    let hinted = chapter_hint(&bm.volume_id, &bm.content_id).and_then(|h| epub.find_spine(&h));
    if let Some(i) = hinted {
        if let Some(ch) = epub.chapter(i) {
            if let Some((a, b, how)) = by_path(&ch, bm) {
                if a < b && (text.is_empty() || same_text(&ch.text(a, b), text)) {
                    return Some(located(epub, &ch, i, a, b, how));
                }
            }
        }
    }
    if text.is_empty() {
        return None;
    }
    let mut tried = Vec::new();
    for i in [hinted, bm.chapter_index.filter(|x| *x >= 0).map(|x| x as usize)].into_iter().flatten() {
        if tried.contains(&i) {
            continue;
        }
        tried.push(i);
        let Some(ch) = epub.chapter(i) else { continue };
        let target = bm.chapter_progress.unwrap_or(0.0).clamp(0.0, 1.0) * ch.body_len() as f64;
        if let Some((a, b)) = ch.find_all(text).into_iter().min_by(|x, y| (ch.body_offset(x.0) as f64 - target).abs().total_cmp(&(ch.body_offset(y.0) as f64 - target).abs())) {
            return Some(located(epub, &ch, i, a, b, "text"));
        }
    }
    // anywhere in the book, but only when there is no doubt
    let mut found = None;
    for i in (0..epub.spine.len()).filter(|i| !tried.contains(i)) {
        let Some(ch) = epub.chapter(i) else { continue };
        let hits = ch.find_all(text);
        match (hits.len(), &found) {
            (0, _) => {}
            (1, None) => found = Some((i, ch, hits[0])),
            _ => return None,
        }
    }
    let (i, ch, (a, b)) = found?;
    Some(located(epub, &ch, i, a, b, "text"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use std::path::Path;

    const CH1: &str = "<?xml version=\"1.0\" encoding=\"utf-8\"?>\n<html xmlns=\"http://www.w3.org/1999/xhtml\"><head><title>第一章</title></head>\n<body>\n<h1 id=\"c1\">第一章 科学边界</h1>\n<p>汪淼觉得，来找他的这四个人是一个奇怪的组合。给岁月以文明，而不是给文明以岁月。</p>\n<p>弱小和无知不是生存的障碍，傲慢才是。<em>弱小</em>和无知。</p>\n</body></html>";
    const CH2: &str = "<?xml version=\"1.0\" encoding=\"utf-8\"?>\n<html xmlns=\"http://www.w3.org/1999/xhtml\"><head><title>第二章</title></head>\n<body>\n<p>宇宙很大，生活更大。</p>\n<p>失去人性，失去很多；失去兽性，失去一切。</p>\n</body></html>";

    fn epub(path: &Path) {
        let mut z = zip::ZipWriter::new(std::fs::File::create(path).unwrap());
        let o = zip::write::SimpleFileOptions::default();
        let files = [
            ("mimetype", "application/epub+zip".to_string()),
            ("META-INF/container.xml", r#"<?xml version="1.0"?><container version="1.0" xmlns="urn:oasis:names:tc:opendocument:xmlns:container"><rootfiles><rootfile full-path="OEBPS/content.opf" media-type="application/oebps-package+xml"/></rootfiles></container>"#.to_string()),
            (
                "OEBPS/content.opf",
                r#"<?xml version="1.0"?>
<package xmlns="http://www.idpf.org/2007/opf" version="2.0" unique-identifier="id"><metadata xmlns:dc="http://purl.org/dc/elements/1.1/"><dc:title>三体</dc:title><dc:creator>刘慈欣</dc:creator><dc:identifier id="id">x</dc:identifier></metadata>
<manifest><item id="t" href="title.xhtml" media-type="application/xhtml+xml"/><item id="c1" href="Text/ch1.xhtml" media-type="application/xhtml+xml"/><item id="c2" href="Text/ch2.xhtml" media-type="application/xhtml+xml"/></manifest>
<spine><itemref idref="t"/><itemref idref="c1"/><itemref idref="c2"/></spine></package>"#
                    .to_string(),
            ),
            ("OEBPS/title.xhtml", "<html xmlns=\"http://www.w3.org/1999/xhtml\"><head><title>三体</title></head><body><p>三体</p></body></html>".to_string()),
            ("OEBPS/Text/ch1.xhtml", CH1.to_string()),
            ("OEBPS/Text/ch2.xhtml", CH2.to_string()),
        ];
        for (n, d) in files {
            z.start_file(n, o).unwrap();
            z.write_all(d.as_bytes()).unwrap();
        }
        z.finish().unwrap();
    }

    /// What the device sees: the span of the sent KEPUB that holds `text`, and the offset into it.
    fn kepub_pos(kepub: &Path, doc: &str, text: &str) -> (String, i64) {
        let mut z = zip::ZipArchive::new(std::fs::File::open(kepub).unwrap()).unwrap();
        let mut s = String::new();
        std::io::Read::read_to_string(&mut z.by_name(doc).unwrap(), &mut s).unwrap();
        let at = s.find(text).unwrap();
        let open = s[..at].rfind("<span class=\"koboSpan\" id=\"").unwrap();
        let id = s[open + 27..].split('"').next().unwrap().to_string();
        let body = s[open..].find('>').unwrap() + open + 1;
        (format!("span#{}", id.replace('.', "\\.")), s[body..at].chars().count() as i64)
    }

    #[test]
    fn hints_and_paths() {
        let v = "file:///mnt/onboard/a.kepub.epub";
        assert_eq!(chapter_hint(v, &format!("{v}!OEBPS!Text/ch1.xhtml")).as_deref(), Some("OEBPS/Text/ch1.xhtml"));
        assert_eq!(chapter_hint(v, &format!("{v}!!ch1.xhtml")).as_deref(), Some("ch1.xhtml"));
        assert_eq!(chapter_hint("/mnt/onboard/b.epub", "/mnt/onboard/b.epub#(3)OEBPS/c.xhtml").as_deref(), Some("OEBPS/c.xhtml"));
        assert_eq!(chapter_hint(v, v), None);
        assert_eq!(span_id(r"span#kobo\.12\.3").as_deref(), Some("kobo.12.3"));
        assert_eq!(span_id("kobo.4.1").as_deref(), Some("kobo.4.1"));
        assert_eq!(span_id("span#other"), None);
        assert_eq!(step_path("point(/1/4/2/1:5)"), Some((vec![1, 4, 2, 1], Some(5))));
        assert_eq!(step_path("/4/2[x]"), Some((vec![4, 2], None)));
        assert_eq!(step_path(r"span#kobo\.1\.1"), None);
    }

    #[test]
    fn kobo_highlights_to_cfi() {
        let t = tempfile::tempdir().unwrap();
        let src = t.path().join("santi.epub");
        epub(&src);
        // the KEPUB we would send to the device
        let kepub = t.path().join("santi.kepub.epub");
        bs_epubout::prepare(&src, &kepub, &bs_epubout::OutMeta::default(), None, &bs_epubout::Options { kepub: true }).unwrap();
        // the fake device database, with positions as the device records them in that KEPUB
        let dev = t.path().join("dev");
        crate::kobo::tests::fake_db(&dev, true);
        let c = rusqlite::Connection::open(dev.join(".kobo/KoboReader.sqlite")).unwrap();
        let set = |id: &str, cid: &str, s: (String, i64), e: (String, i64)| {
            c.execute("UPDATE Bookmark SET ContentID=?2, StartContainerPath=?3, StartOffset=?4, EndContainerPath=?5, EndOffset=?6 WHERE BookmarkID=?1", rusqlite::params![id, cid, s.0, s.1, e.0, e.1]).unwrap();
        };
        let santi = "file:///mnt/onboard/Bookshelf/三体 - 刘慈欣.kepub.epub";
        let ch1 = format!("{santi}!OEBPS!Text/ch1.xhtml");
        // bm-1: span mapping (the highlight starts mid-span and ends in the same span)
        let (s, so) = kepub_pos(&kepub, "OEBPS/Text/ch1.xhtml", "给岁月以文明");
        set("bm-1", &ch1, (s.clone(), so), (s, so + 6));
        // bm-2: a stale span position (another book version): found by searching the text
        set("bm-2", &ch1, (r"span#kobo\.1\.1".into(), 0), (r"span#kobo\.1\.1".into(), 3));
        // bm-5: a chapter id from another book layout, text in ch2 (unique in the book)
        c.execute("UPDATE Bookmark SET VolumeID=?1, ContentID=?2, Text='失去人性，失去很多' WHERE BookmarkID='bm-5'", rusqlite::params![santi, format!("{santi}!!nowhere.xhtml")]).unwrap();
        // bm-4: text that is not in the book
        c.execute("UPDATE Bookmark SET Text='Fear is the mind-killer.', ContentID=?1 WHERE BookmarkID='bm-4'", [&ch1]).unwrap();
        drop(c);
        let db = crate::kobo::read_db(&dev).unwrap();
        let bm = |id: &str| db.bookmarks.iter().find(|b| b.id == id).unwrap();
        assert_eq!((bm("bm-2").start_path.as_str(), bm("bm-2").end_offset), (r"span#kobo\.1\.1", Some(3)));

        let mut e = Epub::open(&src).unwrap();
        assert_eq!(e.spine.iter().map(|s| s.cfi.as_str()).collect::<Vec<_>>(), ["/6/2", "/6/4", "/6/6"]);
        let ch = e.chapter(1).unwrap();
        let check = |l: &Located, text: &str| {
            // the CFI reads the highlighted text back from the library EPUB
            let inner = l.cfi.strip_prefix("epubcfi(/6/4!").unwrap().strip_suffix(')').unwrap();
            let p: Vec<&str> = inner.split(',').collect();
            let pt = |s: &str| {
                let steps: Vec<u32> = format!("{}{s}", p[0]).split('/').skip(1).map(|x| x.split([':', '[']).next().unwrap().parse().unwrap()).collect();
                ch.at_steps(&steps, s.rsplit(':').next().unwrap().parse().unwrap()).unwrap()
            };
            assert_eq!(ch.text(pt(p[1]), pt(p[2])), text, "{}", l.cfi);
        };

        let l1 = locate(&mut e, bm("bm-1")).unwrap();
        assert_eq!((l1.cfi.as_str(), l1.index, l1.how), ("epubcfi(/6/4!/4/4,/1:22,/1:28)", 1, "span"));
        check(&l1, "给岁月以文明");
        let l2 = locate(&mut e, bm("bm-2")).unwrap();
        assert_eq!((l2.cfi.as_str(), l2.how), ("epubcfi(/6/4!/4/6,/1:0,/1:12)", "text"));
        check(&l2, "弱小和无知不是生存的障碍");
        assert!(l1.order < l2.order && l1.order > 1e8);
        let l5 = locate(&mut e, bm("bm-5")).unwrap();
        assert_eq!((l5.cfi.as_str(), l5.index, l5.how), ("epubcfi(/6/6!/4/4,/1:0,/1:9)", 2, "text"));
        assert_eq!(locate(&mut e, bm("bm-4")), None, "not in the book");
        assert_eq!(locate(&mut e, bm("bm-3")), None, "a dog-ear has no text");

        // the library holds the KEPUB itself: the span is in the document
        let mut k = Epub::open(&kepub).unwrap();
        let lk = locate(&mut k, bm("bm-1")).unwrap();
        assert_eq!(lk.how, "span");
        assert!(lk.cfi.contains("[kobo.2.2]"), "{}", lk.cfi);

        // a highlight spanning two spans / elements: "傲慢才是。" + "弱小"
        let (s, so) = kepub_pos(&kepub, "OEBPS/Text/ch1.xhtml", "傲慢才是");
        let (e2, eo) = kepub_pos(&kepub, "OEBPS/Text/ch1.xhtml", "小</span></em>");
        let x = KoboBookmark { volume_id: santi.into(), content_id: ch1.clone(), text: "傲慢才是。弱小".into(), start_path: s, start_offset: Some(so), end_path: e2, end_offset: Some(eo + 1), ..Default::default() };
        let lx = locate(&mut e, &x).unwrap();
        assert_eq!((lx.cfi.as_str(), lx.how), ("epubcfi(/6/4!/4/6,/1:13,/2/1:2)", "span"));
        // two hits in the chapter: the one nearest the chapter progress
        let y = KoboBookmark { volume_id: santi.into(), content_id: ch1, text: "无知".into(), chapter_progress: Some(0.95), ..Default::default() };
        assert_eq!(locate(&mut e, &y).unwrap().cfi, "epubcfi(/6/4!/4/6,/3:1,/3:3)");
    }
}
