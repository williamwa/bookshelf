//! EPUB → KEPUB content transform (our own implementation; the general idea — koboSpan
//! sentence spans plus `book-columns`/`book-inner` wrappers — follows what Kobo's own
//! KEPUBs and kepubify produce).
//!
//! The document is streamed with quick-xml and re-emitted from the *original bytes*: every
//! event is copied verbatim and we only insert our own markup between events. Spans never
//! cross element boundaries (a span wraps part of one text node), so if the input is
//! well-formed the output is too. Anything quick-xml rejects is reported as an error and
//! the caller copies the file unchanged.
//!
//! Rules:
//! - `<body>` content is wrapped in `<div id="book-columns"><div id="book-inner">…</div></div>`.
//! - Each block element (p, div, h1–h6, li, td, blockquote, …) starts a new paragraph
//!   `N`; each sentence-ish segment of text in it becomes `<span class="koboSpan" id="kobo.N.M">`.
//!   `<img>` outside SVG also gets its own span (Kobo counts images as positions).
//! - Sentence ends: `. ! ? … ؟ ۔ । ॥` followed by whitespace (after any closing quotes/brackets),
//!   and the CJK full-width `。 ！ ？ ．`, which end a sentence with or without following space.
//!   Entity/character references are atomic; `&#8221;` etc. after a terminator count as closers.
//!   A Latin terminator followed by a lowercase letter does not split ("e.g. the"); other
//!   abbreviations ("Mr. Smith") do — the same trade-off Kobo's own sentence spans make.
//! - No spans inside: `script style svg math` (foreign/non-text content, spans would be
//!   invalid there), `textarea select option button object video audio iframe canvas
//!   noscript template` and ruby annotations `rt rp`, nor as direct children of elements whose
//!   content model has no text (`table tr ul ol dl …`). `<pre>` keeps one span per text
//!   node and is never sentence-split (code/verse whitespace is preserved; spans are inline).
//! - Whitespace-only text is never wrapped.
//! - RTL text needs nothing special: spans are inline and inherit `dir`.
//! - A document that already contains `koboSpan` is left unchanged.
use quick_xml::events::Event;

const BLOCKS: &[&str] = &[
    "p", "div", "h1", "h2", "h3", "h4", "h5", "h6", "li", "dt", "dd", "blockquote", "td", "th", "caption", "figcaption", "figure", "pre", "address", "section", "article", "aside", "header", "footer",
    "nav", "main", "table", "tr", "ul", "ol", "dl", "hr", "center", "body", "details", "summary", "legend", "fieldset",
];
const SKIP: &[&str] = &["script", "style", "svg", "math", "textarea", "select", "option", "button", "object", "video", "audio", "iframe", "canvas", "noscript", "template", "rt", "rp", "head"];
/// Text directly inside these is not allowed to hold a span (and is normally whitespace).
const NO_TEXT: &[&str] = &["html", "table", "thead", "tbody", "tfoot", "tr", "colgroup", "ul", "ol", "dl", "ruby", "picture"];

struct Conv {
    out: String,
    pfx: String,
    para: u32,
    seg: u32,
    new_para: bool,
    /// Every span written: (paragraph, segment, byte range of the wrapped content in the *source*).
    spans: Spans,
}

impl Conv {
    fn open_span(&mut self, src: std::ops::Range<usize>) {
        if self.new_para {
            self.para += 1;
            self.seg = 0;
            self.new_para = false;
        }
        self.seg += 1;
        let (p, s) = (self.para, self.seg);
        self.spans.push((p, s, src.start, src.end));
        let pfx = &self.pfx;
        self.out.push_str(&format!("<{pfx}span class=\"koboSpan\" id=\"kobo.{p}.{s}\">"));
    }
    fn close_span(&mut self) {
        self.out.push_str(&format!("</{}span>", self.pfx));
    }
    /// Emit a raw text run (escaped XML, may contain references) found at byte `at` of the source,
    /// wrapping segments in spans.
    fn text(&mut self, raw: &str, at: usize, split: bool) {
        let segs: Vec<&str> = if split { split_sentences(raw) } else { vec![raw] };
        for seg in segs {
            let body = seg.trim_start_matches(is_xml_ws);
            let lead = &seg[..seg.len() - body.len()];
            self.out.push_str(lead);
            if !body.is_empty() {
                let b = at + (body.as_ptr() as usize - raw.as_ptr() as usize);
                self.open_span(b..b + body.len());
                self.out.push_str(body);
                self.close_span();
            }
        }
    }
}

fn is_xml_ws(c: char) -> bool {
    matches!(c, ' ' | '\t' | '\n' | '\r')
}

fn is_closer(c: char) -> bool {
    matches!(c, '"' | '\'' | ')' | ']' | '}' | '\u{201d}' | '\u{2019}' | '\u{bb}' | '\u{203a}' | '\u{300d}' | '\u{300f}' | '\u{ff09}' | '\u{300b}' | '\u{3011}' | '\u{3009}' | '\u{ff3d}' | '\u{ff63}' | '*' | '_')
}

/// Split escaped XML text into segments (concatenation == input). References are atomic.
pub(crate) fn split_sentences(raw: &str) -> Vec<&str> {
    // tokens: (byte offset, char value used for classification, byte len)
    let mut toks: Vec<(usize, char, usize)> = Vec::new();
    let mut it = raw.char_indices().peekable();
    while let Some((i, c)) = it.next() {
        if c == '&' {
            if let Some(semi) = raw[i..].find(';') {
                let name = &raw[i + 1..i + semi];
                let ch = crate::util::resolve_ref(name).unwrap_or('\u{fffc}');
                // a reference to a whitespace char behaves as content (e.g. &#160;), not as a break
                let ch = if is_xml_ws(ch) { '\u{fffc}' } else { ch };
                toks.push((i, ch, semi + 1));
                while it.peek().is_some_and(|(j, _)| *j < i + semi + 1) {
                    it.next();
                }
                continue;
            }
        }
        toks.push((i, c, c.len_utf8()));
    }
    let mut segs = Vec::new();
    let mut seg_start = 0;
    let mut k = 0;
    while k < toks.len() {
        let c = toks[k].1;
        let cjk = matches!(c, '。' | '！' | '？' | '．');
        let latin = matches!(c, '.' | '!' | '?' | '…' | '\u{61f}' | '\u{6d4}' | '\u{964}' | '\u{965}');
        if !(cjk || latin) {
            k += 1;
            continue;
        }
        let mut j = k + 1;
        while j < toks.len() && matches!(toks[j].1, '.' | '!' | '?' | '…' | '。' | '！' | '？' | '．') {
            j += 1;
        }
        while j < toks.len() && is_closer(toks[j].1) {
            j += 1;
        }
        let ws_follows = j < toks.len() && toks[j].1.is_whitespace() && !matches!(toks[j].1, '\u{a0}' | '\u{202f}' | '\u{2007}');
        if cjk || ws_follows {
            while j < toks.len() && is_xml_ws(toks[j].1) {
                j += 1;
            }
            // "e.g. the", "etc. and": a lowercase continuation is not a new sentence
            if j < toks.len() && !(latin && toks[j].1.is_lowercase()) {
                let end = toks[j].0;
                segs.push(&raw[seg_start..end]);
                seg_start = end;
            }
        }
        k = j.max(k + 1);
    }
    segs.push(&raw[seg_start..]);
    segs.retain(|s| !s.is_empty());
    segs
}

/// Convert one XHTML content document. `Err` = leave the file unchanged (message for the warning).
pub fn convert(src: &str) -> Result<String, String> {
    convert_spans(src).map(|x| x.0)
}

/// koboSpan `(paragraph, segment, start, end)`: the byte range of the source
/// document's body that span `kobo.<paragraph>.<segment>` wraps.
pub type Spans = Vec<(u32, u32, usize, usize)>;

/// Where each `kobo.N.M` span of [`convert`]'s output comes from: `(N, M, start..end)` byte
/// range of the wrapped content in `src` (text spans: part of one text node; image spans: the `<img>` tag).
pub fn span_map(src: &str) -> Result<Spans, String> {
    convert_spans(src).map(|x| x.1)
}

fn convert_spans(src: &str) -> Result<(String, Spans), String> {
    if src.contains("koboSpan") {
        return Err("already contains koboSpan".into());
    }
    let mut r = quick_xml::Reader::from_str(src);
    r.config_mut().check_comments = true;
    let mut c = Conv { out: String::with_capacity(src.len() + src.len() / 3 + 256), pfx: String::new(), para: 0, seg: 0, new_para: true, spans: Vec::new() };
    // (local name lowercased, opened a skip region)
    let mut stack: Vec<(String, bool)> = Vec::new();
    let mut skip = 0usize;
    let mut pre = 0usize;
    let mut body_depth: Option<usize> = None;
    let mut body_seen = false;
    let mut run: Option<(usize, usize)> = None;
    let mut last = 0usize;

    macro_rules! flush {
        () => {
            if let Some((a, b)) = run.take() {
                let raw = &src[a..b];
                let parent = stack.last().map(|(n, _)| n.as_str()).unwrap_or("");
                if body_depth.is_some() && skip == 0 && !NO_TEXT.contains(&parent) {
                    c.text(raw, a, pre == 0);
                } else {
                    c.out.push_str(raw);
                }
            }
        };
    }
    loop {
        let ev = r.read_event().map_err(|e| format!("{e} at byte {}", r.error_position()))?;
        let pos = r.buffer_position() as usize;
        let raw = &src[last..pos];
        let start = last;
        last = pos;
        match ev {
            Event::Text(_) | Event::GeneralRef(_) => {
                run = Some((run.map_or(start, |(a, _)| a), pos));
                continue;
            }
            Event::Eof => {
                flush!();
                break;
            }
            _ => {}
        }
        flush!();
        match ev {
            Event::Start(e) => {
                let qn = e.name().as_ref().to_string();
                let local = e.local_name().as_ref().to_ascii_lowercase();
                if stack.is_empty() {
                    if local != "html" {
                        return Err(format!("root element is <{qn}>, not <html>"));
                    }
                    c.pfx = qn.split_once(':').map(|(p, _)| format!("{p}:")).unwrap_or_default();
                }
                c.out.push_str(raw);
                let in_body = body_depth.is_some();
                if local == "body" && !body_seen && stack.len() == 1 {
                    body_seen = true;
                    body_depth = Some(stack.len() + 1);
                    let p = &c.pfx;
                    c.out.push_str(&format!("<{p}div id=\"book-columns\"><{p}div id=\"book-inner\">"));
                }
                let sk = in_body && SKIP.contains(&local.as_str());
                if sk {
                    skip += 1;
                }
                if local == "pre" {
                    pre += 1;
                }
                if BLOCKS.contains(&local.as_str()) {
                    c.new_para = true;
                }
                if stack.len() > 1024 {
                    return Err("nesting too deep".into());
                }
                stack.push((local, sk));
            }
            Event::Empty(e) => {
                let local = e.local_name().as_ref().to_ascii_lowercase();
                if stack.is_empty() {
                    return Err("empty root element".into());
                }
                if local == "body" && !body_seen && stack.len() == 1 {
                    body_seen = true;
                    let p = &c.pfx;
                    let open = raw.trim_end_matches('>').trim_end_matches('/').trim_end();
                    c.out.push_str(&format!("{open}><{p}div id=\"book-columns\"><{p}div id=\"book-inner\"></{p}div></{p}div></{}>", e.name().as_ref()));
                } else if body_depth.is_some() && skip == 0 && local == "img" && !NO_TEXT.contains(&stack.last().map(|(n, _)| n.as_str()).unwrap_or("")) {
                    c.open_span(start..pos);
                    c.out.push_str(raw);
                    c.close_span();
                } else {
                    c.out.push_str(raw);
                }
                if BLOCKS.contains(&local.as_str()) {
                    c.new_para = true;
                }
            }
            Event::End(_) => {
                let (local, sk) = stack.pop().ok_or("unmatched end tag")?;
                if sk {
                    skip -= 1;
                }
                if local == "pre" {
                    pre = pre.saturating_sub(1);
                }
                if body_depth == Some(stack.len() + 1) {
                    let p = &c.pfx;
                    c.out.push_str(&format!("</{p}div></{p}div>"));
                    body_depth = None;
                }
                c.out.push_str(raw);
                if BLOCKS.contains(&local.as_str()) {
                    c.new_para = true;
                }
            }
            _ => c.out.push_str(raw),
        }
    }
    if !stack.is_empty() {
        return Err(format!("{} unclosed element(s)", stack.len()));
    }
    if !body_seen {
        return Err("no <body>".into());
    }
    Ok((c.out, c.spans))
}
