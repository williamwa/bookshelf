//! EPUB CFIs for positions in an EPUB of the library, written the way foliate-js (our reader)
//! writes them for its own highlights, so a range made here resolves, draws and flashes like one
//! made in the reader:
//!
//! - `epubcfi(<spine item>!<parent>,<start>,<end>)`; the spine item step is the real position of the
//!   `<itemref>` in the OPF (`/6/4` for the second item of the usual metadata/manifest/spine OPF);
//! - steps inside the document start at the children of `<html>` (`/4` = `<body>` after `<head>`);
//!   elements are even (`/2(k+1)`, with an `[id]` assertion when the element has an id), text
//!   chunks odd; comments and processing instructions are ignored, so the text around one is a
//!   single chunk and offsets add up across it;
//! - offsets are UTF-16 code units of the decoded text (`&amp;` is one unit, CR LF is one `\n`);
//! - the parent is the common prefix of start and end, stopping at the first text step (foliate's
//!   `buildRange`).
//!
//! The document is read as XML (as the reader does for XHTML spine items). A `text/html` item
//! that is not well-formed XML yields no chapter here, so no CFI rather than a wrong one.

use std::cell::OnceCell;
use std::collections::HashMap;
use std::io::BufReader;
use std::path::Path;
use std::rc::Rc;

use quick_xml::events::Event;

/// A position in a [`Chapter`]: text node `node` (document order), `off` UTF-16 units into its text.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct Point {
    pub node: usize,
    pub off: usize,
}

struct El {
    parent: Option<usize>,
    /// Even CFI index in the parent (0 for the root).
    step: u32,
    id: Option<String>,
    kids: Vec<usize>,
    /// Text nodes inside: `texts[text_start..text_end]`.
    text_start: usize,
    text_end: usize,
}

struct Txt {
    parent: usize,
    /// Odd CFI index of the chunk in the parent.
    step: u32,
    /// UTF-16 units of the chunk before this node (text split by a comment).
    chunk_off: usize,
    /// Source bytes (for a text run: the escaped text; for CDATA: the whole section).
    raw: (usize, usize),
    text: String,
    len16: usize,
    /// Inside `<body>`, outside `script`/`style` — what a reader can select.
    body: bool,
}

/// koboSpan `(paragraph, segment)` → byte range in the source document.
type SpanIndex = HashMap<(u32, u32), (usize, usize)>;

/// One spine document, parsed for CFIs.
pub struct Chapter {
    src: String,
    els: Vec<El>,
    texts: Vec<Txt>,
    ids: HashMap<String, usize>,
    spans: OnceCell<Option<SpanIndex>>,
}

/// XML text with references (`&amp;`, `&#160;`) resolved and line ends normalized as an XML parser does.
fn decode(raw: &str) -> String {
    let mut o = String::with_capacity(raw.len());
    let mut it = raw.char_indices().peekable();
    while let Some((i, c)) = it.next() {
        match c {
            '&' => match raw[i..].find(';') {
                Some(semi) => {
                    o.push(crate::util::resolve_ref(&raw[i + 1..i + semi]).unwrap_or('\u{fffd}'));
                    while it.peek().is_some_and(|(j, _)| *j <= i + semi) {
                        it.next();
                    }
                }
                None => o.push('&'),
            },
            '\r' => {
                if it.peek().map(|x| x.1) != Some('\n') {
                    o.push('\n');
                }
            }
            c => o.push(c),
        }
    }
    o
}

fn len16(s: &str) -> usize {
    s.encode_utf16().count()
}

/// Byte index in `s` of UTF-16 offset `off` (rounded down to a char boundary, clamped).
fn byte16(s: &str, off: usize) -> usize {
    let mut n = 0;
    for (i, c) in s.char_indices() {
        if n >= off {
            return i;
        }
        n += c.len_utf16();
        if n > off {
            return i;
        }
    }
    s.len()
}

/// Characters that never decide whether two quotes of a text are the same: whitespace (line
/// breaks differ between devices), soft hyphens and zero-width characters.
fn kept(c: char) -> bool {
    !c.is_whitespace() && !matches!(c, '\u{ad}' | '\u{200b}' | '\u{200c}' | '\u{200d}' | '\u{2060}' | '\u{feff}')
}

/// Same text, ignoring whitespace, soft hyphens and zero-width characters.
pub fn same_text(a: &str, b: &str) -> bool {
    a.chars().filter(|c| kept(*c)).eq(b.chars().filter(|c| kept(*c)))
}

fn esc(id: &str) -> String {
    let mut o = String::with_capacity(id.len());
    for c in id.chars() {
        if matches!(c, '^' | '[' | ']' | '(' | ')' | ',' | ';' | '=') {
            o.push('^');
        }
        o.push(c);
    }
    o
}

struct Step<'a> {
    index: u32,
    id: Option<&'a str>,
    off: Option<usize>,
}

fn steps_str(s: &[Step]) -> String {
    let mut o = String::new();
    for p in s {
        o.push_str(&format!("/{}", p.index));
        if let Some(id) = p.id.filter(|x| !x.is_empty()) {
            o.push_str(&format!("[{}]", esc(id)));
        }
        if let (Some(off), true) = (p.off, p.index % 2 == 1) {
            o.push_str(&format!(":{off}"));
        }
    }
    o
}

impl Chapter {
    pub fn parse(src: String) -> Result<Chapter, String> {
        let src = match src.strip_prefix('\u{feff}') {
            Some(s) => s.to_string(),
            None => src,
        };
        let mut els: Vec<El> = Vec::new();
        let mut texts: Vec<Txt> = Vec::new();
        let mut ids = HashMap::new();
        {
            let mut r = quick_xml::Reader::from_str(&src);
            let mut stack: Vec<usize> = Vec::new();
            // per element: (element children so far, UTF-16 length of the current text chunk)
            let mut st: Vec<(u32, usize)> = Vec::new();
            let mut open_text = false;
            // depth of <body>, of script/style
            let mut body: Option<usize> = None;
            let mut skip = 0usize;
            loop {
                let start = r.buffer_position() as usize;
                let ev = r.read_event().map_err(|e| format!("{e} at byte {}", r.error_position()))?;
                let end = r.buffer_position() as usize;
                match ev {
                    Event::Start(ref e) | Event::Empty(ref e) => {
                        open_text = false;
                        let empty = matches!(ev, Event::Empty(_));
                        let local = e.local_name().as_ref().to_ascii_lowercase();
                        let id = e.attributes().flatten().find(|a| a.key.as_ref() == "id").map(|a| a.normalized_value(quick_xml::XmlVersion::Explicit1_0).map(|v| v.into_owned()).unwrap_or_default());
                        let idx = els.len();
                        let (parent, step) = match stack.last() {
                            Some(&p) => {
                                st[p].0 += 1;
                                st[p].1 = 0;
                                els[p].kids.push(idx);
                                (Some(p), 2 * st[p].0)
                            }
                            None if els.is_empty() => (None, 0),
                            None => return Err("more than one root element".into()),
                        };
                        if let Some(id) = id.clone().filter(|x| !x.is_empty()) {
                            ids.entry(id).or_insert(idx);
                        }
                        els.push(El { parent, step, id, kids: vec![], text_start: texts.len(), text_end: texts.len() });
                        st.push((0, 0));
                        if !empty {
                            stack.push(idx);
                            if local == "body" && body.is_none() {
                                body = Some(stack.len());
                            }
                            if matches!(local.as_str(), "script" | "style" | "head") {
                                skip += 1;
                            }
                        }
                    }
                    Event::End(ref e) => {
                        open_text = false;
                        let i = stack.pop().ok_or("unmatched end tag")?;
                        els[i].text_end = texts.len();
                        if body.is_some_and(|d| d > stack.len()) {
                            body = None;
                        }
                        if matches!(e.local_name().as_ref().to_ascii_lowercase().as_str(), "script" | "style" | "head") {
                            skip = skip.saturating_sub(1);
                        }
                    }
                    Event::Text(_) | Event::GeneralRef(_) | Event::CData(_) => {
                        let Some(&p) = stack.last() else { continue };
                        let cdata = matches!(ev, Event::CData(_));
                        let piece = match ev {
                            Event::CData(ref t) => decode_cdata(&t.xml10_content()),
                            _ => decode(&src[start..end]),
                        };
                        let n = len16(&piece);
                        if open_text && !cdata {
                            let t = texts.last_mut().unwrap();
                            t.text.push_str(&piece);
                            t.len16 += n;
                            t.raw.1 = end;
                        } else {
                            texts.push(Txt { parent: p, step: 2 * st[p].0 + 1, chunk_off: st[p].1, raw: (start, end), text: piece, len16: n, body: body.is_some() && skip == 0 });
                        }
                        st[p].1 += n;
                        open_text = !cdata;
                    }
                    Event::Eof => break,
                    _ => open_text = false,
                }
            }
            if !stack.is_empty() {
                return Err(format!("{} unclosed element(s)", stack.len()));
            }
        }
        if els.is_empty() {
            return Err("no root element".into());
        }
        Ok(Chapter { src, els, texts, ids, spans: OnceCell::new() })
    }

    fn el_steps(&self, e: usize) -> Vec<Step<'_>> {
        let mut v = Vec::new();
        let mut cur = e;
        while let Some(p) = self.els[cur].parent {
            v.push(Step { index: self.els[cur].step, id: self.els[cur].id.as_deref(), off: None });
            cur = p;
        }
        v.reverse();
        v
    }

    fn point_steps(&self, p: Point) -> Vec<Step<'_>> {
        let t = &self.texts[p.node];
        let mut v = self.el_steps(t.parent);
        v.push(Step { index: t.step, id: None, off: Some(t.chunk_off + p.off) });
        v
    }

    /// Range CFI from `a` to `b` in the spine item whose CFI is `item` (e.g. `/6/4`).
    pub fn range_cfi(&self, item: &str, a: Point, b: Point) -> String {
        let (x, y) = (self.point_steps(a), self.point_steps(b));
        let mut i = 0;
        while i < x.len().max(y.len()) {
            match (x.get(i), y.get(i)) {
                (Some(p), Some(q)) if p.index == q.index && p.off.unwrap_or(0) == 0 && q.off.unwrap_or(0) == 0 => i += 1,
                _ => break,
            }
        }
        let item = item.strip_prefix("epubcfi(").and_then(|s| s.strip_suffix(')')).unwrap_or(item);
        format!("epubcfi({item}!{},{},{})", steps_str(&x[..i]), steps_str(&x[i..]), steps_str(&y[i..]))
    }

    /// Selectable text from `a` to `b`.
    pub fn text(&self, a: Point, b: Point) -> String {
        if b < a {
            return String::new();
        }
        let mut o = String::new();
        for (n, t) in self.texts.iter().enumerate().take(b.node + 1).skip(a.node) {
            if !t.body {
                continue;
            }
            let s = if n == a.node { byte16(&t.text, a.off) } else { 0 };
            let e = if n == b.node { byte16(&t.text, b.off) } else { t.text.len() };
            if s < e {
                o.push_str(&t.text[s..e]);
            }
        }
        o
    }

    /// UTF-16 units of body text before `p` — the reader's sort key within a section.
    pub fn body_offset(&self, p: Point) -> usize {
        self.texts[..p.node].iter().filter(|t| t.body).map(|t| t.len16).sum::<usize>() + p.off
    }

    fn clamp(&self, node: usize, off: usize) -> Point {
        Point { node, off: off.min(self.texts[node].len16) }
    }

    /// Point `off` units into the text of the element with id `id` (first text node inside it).
    pub fn in_element(&self, id: &str, off: usize) -> Option<Point> {
        let el = &self.els[*self.ids.get(id)?];
        let n = (el.text_start..el.text_end).find(|&n| self.texts[n].body)?;
        Some(self.clamp(n, off))
    }

    /// Point `off` units into Kobo span `kobo.N.M`. A KEPUB in the library has the span; for an
    /// EPUB the spans are those our KEPUB writer (`kepub::convert`) puts around this document's
    /// text — it is deterministic, so a KEPUB we sent to the device has exactly these spans.
    pub fn kobo_span(&self, id: &str, off: usize) -> Option<Point> {
        if self.ids.contains_key(id) {
            return self.in_element(id, off);
        }
        let (p, s) = id.strip_prefix("kobo.")?.split_once('.')?;
        let key = (p.parse().ok()?, s.parse().ok()?);
        let spans = self.spans.get_or_init(|| crate::kepub::span_map(&self.src).ok().map(|v| v.into_iter().map(|(p, s, a, b)| ((p, s), (a, b))).collect())).as_ref()?;
        let &(a, b) = spans.get(&key)?;
        let n = self.texts.partition_point(|t| t.raw.0 <= a).checked_sub(1)?;
        let t = &self.texts[n];
        if a >= t.raw.1 || b > t.raw.1 {
            return None; // an image span
        }
        let base = len16(&decode(&self.src[t.raw.0..a]));
        let span = len16(&decode(&self.src[a..b]));
        Some(self.clamp(n, base + off.min(span)))
    }

    /// Point at a CFI-style step path from `<html>` (`[4, 2, 1]` = 1st text chunk of the 1st
    /// element of `<body>`); an element step at the end means its first text node.
    pub fn at_steps(&self, steps: &[u32], off: usize) -> Option<Point> {
        let mut e = 0usize;
        for (i, &s) in steps.iter().enumerate() {
            let last = i + 1 == steps.len();
            if s % 2 == 0 {
                e = *self.els[e].kids.get((s as usize / 2).checked_sub(1)?)?;
                if last {
                    let el = &self.els[e];
                    let n = (el.text_start..el.text_end).find(|&n| self.texts[n].body)?;
                    return Some(self.clamp(n, off));
                }
            } else {
                if !last {
                    return None;
                }
                let el = &self.els[e];
                let chunk: Vec<usize> = (el.text_start..el.text_end).filter(|&n| self.texts[n].parent == e && self.texts[n].step == s).collect();
                for &n in &chunk {
                    let t = &self.texts[n];
                    if off <= t.chunk_off + t.len16 {
                        return Some(Point { node: n, off: off.saturating_sub(t.chunk_off) });
                    }
                }
                return chunk.last().map(|&n| self.clamp(n, usize::MAX));
            }
        }
        None
    }

    /// Occurrences of `needle` in the selectable text (whitespace, soft hyphens and zero-width
    /// characters ignored on both sides): `(start, end)` of each.
    pub fn find_all(&self, needle: &str) -> Vec<(Point, Point)> {
        let nd: String = needle.chars().filter(|c| kept(*c)).collect();
        if nd.is_empty() {
            return vec![];
        }
        let mut hay = String::new();
        // per kept char: (byte in hay, node, off16, len16)
        let mut map: Vec<(usize, usize, usize, usize)> = Vec::new();
        for (n, t) in self.texts.iter().enumerate().filter(|(_, t)| t.body) {
            let mut off = 0;
            for c in t.text.chars() {
                if kept(c) {
                    map.push((hay.len(), n, off, c.len_utf16()));
                    hay.push(c);
                }
                off += c.len_utf16();
            }
        }
        let k = nd.chars().count();
        hay.match_indices(&nd)
            .filter_map(|(b, _)| {
                let i = map.binary_search_by_key(&b, |m| m.0).ok()?;
                let j = map.get(i + k - 1)?;
                Some((Point { node: map[i].1, off: map[i].2 }, Point { node: j.1, off: j.2 + j.3 }))
            })
            .collect()
    }

    /// Selectable text length (UTF-16), for turning a fraction of the chapter into a position.
    pub fn body_len(&self) -> usize {
        self.texts.iter().filter(|t| t.body).map(|t| t.len16).sum()
    }
}

fn decode_cdata(s: &str) -> String {
    s.replace("\r\n", "\n").replace('\r', "\n")
}

/// A spine item: zip path of its document and the CFI step(s) of its `<itemref>` (`/6/4`).
#[derive(Debug, Clone)]
pub struct SpineItem {
    pub path: String,
    pub cfi: String,
}

/// An EPUB opened for locating positions; chapters are parsed on first use and kept.
pub struct Epub {
    z: zip::ZipArchive<BufReader<std::fs::File>>,
    pub spine: Vec<SpineItem>,
    cache: HashMap<usize, Option<Rc<Chapter>>>,
}

/// `<spine>` of an OPF: its itemrefs as (CFI steps from the package element, idref).
fn spine_steps(opf: &str) -> Option<Vec<(String, String)>> {
    let mut r = quick_xml::Reader::from_str(opf);
    let mut depth = 0usize;
    let (mut top, mut inner) = (0u32, 0u32);
    let mut spine: Option<String> = None;
    let mut in_spine = false;
    let mut refs = Vec::new();
    let attr = |e: &quick_xml::events::BytesStart, k: &str| e.attributes().flatten().find(|a| a.key.as_ref() == k).and_then(|a| a.normalized_value(quick_xml::XmlVersion::Explicit1_0).ok().map(|v| v.into_owned()));
    let step = |k: u32, id: Option<String>| format!("/{}{}", 2 * k, id.filter(|x| !x.is_empty()).map(|x| format!("[{}]", esc(&x))).unwrap_or_default());
    loop {
        let ev = r.read_event().ok()?;
        match ev {
            Event::Start(ref e) | Event::Empty(ref e) => {
                let local = e.local_name().as_ref().to_ascii_lowercase();
                if depth == 1 {
                    top += 1;
                    if local == "spine" && spine.is_none() {
                        spine = Some(step(top, attr(e, "id")));
                        in_spine = matches!(ev, Event::Start(_));
                    }
                } else if depth == 2 && in_spine {
                    inner += 1;
                    if local == "itemref" {
                        refs.push((format!("{}{}", spine.as_deref().unwrap_or(""), step(inner, attr(e, "id"))), attr(e, "idref").unwrap_or_default()));
                    }
                }
                if matches!(ev, Event::Start(_)) {
                    depth += 1;
                }
            }
            Event::End(_) => {
                depth = depth.saturating_sub(1);
                if depth == 1 {
                    in_spine = false;
                }
            }
            Event::Eof => break,
            _ => {}
        }
    }
    Some(refs)
}

impl Epub {
    pub fn open(path: &Path) -> anyhow::Result<Epub> {
        let mut z = zip::ZipArchive::new(BufReader::new(std::fs::File::open(path)?))?;
        let container = crate::read_entry(&mut z, "META-INF/container.xml", crate::MAX_OPF).ok().and_then(crate::utf8).unwrap_or_default();
        let opf_path = crate::rootfile(&container).ok_or_else(|| anyhow::anyhow!("no OPF in META-INF/container.xml"))?;
        let opf_dir = opf_path.rsplit_once('/').map_or("", |x| x.0).to_string();
        let text = crate::read_entry(&mut z, &opf_path, crate::MAX_OPF).ok().and_then(crate::utf8).ok_or_else(|| anyhow::anyhow!("{opf_path}: unreadable"))?;
        let text = text.strip_prefix('\u{feff}').unwrap_or(&text);
        let o = crate::opf::parse(text)?;
        let hrefs: HashMap<&str, &str> = o.items.iter().map(|i| (i.id.as_str(), i.href.as_str())).collect();
        let refs = spine_steps(text).ok_or_else(|| anyhow::anyhow!("{opf_path}: unreadable spine"))?;
        let spine = refs.into_iter().map(|(cfi, idref)| SpineItem { path: hrefs.get(idref.as_str()).map(|h| crate::util::zip_join(&opf_dir, h)).unwrap_or_default(), cfi }).collect();
        Ok(Epub { z, spine, cache: HashMap::new() })
    }

    /// Spine item `i`, parsed (`None` if missing, not UTF-8 or not well-formed XML).
    pub fn chapter(&mut self, i: usize) -> Option<Rc<Chapter>> {
        if let Some(c) = self.cache.get(&i) {
            return c.clone();
        }
        let path = self.spine.get(i)?.path.clone();
        let c = (!path.is_empty()).then(|| crate::read_entry(&mut self.z, &path, crate::MAX_XHTML).ok().and_then(crate::utf8)).flatten().and_then(|t| Chapter::parse(t).ok()).map(Rc::new);
        self.cache.insert(i, c.clone());
        c
    }

    /// Spine index of a document named by a reader device (a zip path, maybe relative to some other
    /// root or percent-encoded): exact path, then a unique path suffix match, then a unique file name.
    pub fn find_spine(&self, hint: &str) -> Option<usize> {
        let hint = crate::util::zip_join("", hint);
        if hint.is_empty() {
            return None;
        }
        let low = hint.to_lowercase();
        let unique = |f: &dyn Fn(&str) -> bool| {
            let v: Vec<usize> = self.spine.iter().enumerate().filter(|(_, s)| !s.path.is_empty() && f(&s.path.to_lowercase())).map(|(i, _)| i).collect();
            (v.len() == 1).then(|| v[0])
        };
        if let Some(i) = self.spine.iter().position(|s| s.path == hint) {
            return Some(i);
        }
        unique(&|p| p == low)
            .or_else(|| unique(&|p| p.ends_with(&format!("/{low}")) || low.ends_with(&format!("/{p}"))))
            .or_else(|| {
                let name = low.rsplit('/').next().unwrap_or(&low).to_string();
                unique(&|p| p.rsplit('/').next() == Some(name.as_str()))
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const DOC: &str = "<?xml version=\"1.0\" encoding=\"utf-8\"?>\r\n<html xmlns=\"http://www.w3.org/1999/xhtml\"><head><title>T</title></head>\n<body>\n<h1 id=\"c1\">Chapter One</h1>\n<p>Fear is the mind-killer. Fear is the <i>little</i>-death &amp; more.</p>\n<p>a<!-- c -->b&#233;c</p>\n</body></html>";

    #[test]
    fn foliate_shapes() {
        let c = Chapter::parse(DOC.to_string()).unwrap();
        // body is /4 (after head); the <p> is its 2nd element child (/4), the text its 1st chunk
        let hits = c.find_all("mind-killer");
        assert_eq!(hits.len(), 1);
        let (a, b) = hits[0];
        assert_eq!(c.range_cfi("/6/4", a, b), "epubcfi(/6/4!/4/4,/1:12,/1:23)");
        assert_eq!(c.text(a, b), "mind-killer");
        // across the <i> element
        let (a, b) = c.find_all("the little-death &")[0];
        assert_eq!(c.range_cfi("/6/4", a, b), "epubcfi(/6/4!/4/4,/1:33,/3:8)");
        // id assertion, and a range starting at offset 0
        let (a, b) = c.find_all("Chapter")[0];
        assert_eq!(c.range_cfi("/6/2", a, b), "epubcfi(/6/2!/4/2[c1],/1:0,/1:7)");
        // a comment does not split the chunk: offsets add up; references are one unit
        let (a, b) = c.find_all("béc")[0];
        assert_eq!(c.range_cfi("/6/2", a, b), "epubcfi(/6/2!/4/6,/1:1,/1:4)");
        assert_eq!(c.at_steps(&[4, 6, 1], 2), Some(Point { node: b.node, off: 1 }));
        assert_eq!(c.at_steps(&[4, 2], 3).map(|p| c.text(p, Point { node: p.node, off: 7 })), Some("pter".into()));
        assert!(c.find_all("nowhere").is_empty());
        assert!(c.find_all("T").iter().all(|(a, _)| c.texts[a.node].body), "head text is not selectable");
        assert!(same_text("a b\u{ad}c", "ab c"));
    }

    #[test]
    fn kepub_spans_back_to_source() {
        let c = Chapter::parse(DOC.to_string()).unwrap();
        let k = crate::kepub::convert(DOC).unwrap();
        let kc = Chapter::parse(k).unwrap();
        // every span of the KEPUB maps to the same text in the source
        for (p, s, _, _) in crate::kepub::span_map(DOC).unwrap() {
            let id = format!("kobo.{p}.{s}");
            let (Some(a), Some(ka)) = (c.kobo_span(&id, 0), kc.kobo_span(&id, 0)) else { continue };
            let kt = &kc.texts[ka.node];
            let b = Point { node: a.node, off: a.off + kt.len16 };
            assert_eq!(c.text(a, b), kt.text, "{id}");
        }
        let a = c.kobo_span("kobo.2.2", 5).unwrap();
        assert_eq!(c.text(a, Point { node: a.node, off: a.off + 6 }), "is the");
        assert_eq!(c.kobo_span("kobo.9.9", 0), None);
    }
}
