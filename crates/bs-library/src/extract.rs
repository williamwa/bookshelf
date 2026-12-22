//! Metadata extraction from the book files themselves (F-201).
//!
//! | format    | source |
//! |-----------|--------|
//! | EPUB      | OPF: title, creators (EPUB2 `opf:role`, EPUB3 `refines` roles), series (`calibre:series` or EPUB3 `belongs-to-collection`, several allowed), identifiers/ISBN, language, publisher, date, description, subjects, cover; DRM from `encryption.xml`/`rights.xml` |
//! | PDF       | document info dictionary (lightweight parser below; the app may pass a PDFium hook instead) |
//! | MOBI/AZW3 | PalmDB + MOBI header + EXTH records (100 author, 101 publisher, 103 description, 104 ISBN, 105 subject, 106 date, 113/504 ASIN, 201 cover offset, 503 title, 524 language) |
//! | FB2       | `<description>`: title-info, publish-info, sequence, coverpage binary |
//! | CBZ       | `ComicInfo.xml` if present; first image is the cover |
//! | TXT       | file name: `作者 - 书名`, `书名（作者）`, `《书名》作者`, `Title - Author`; any encoding (bs-text): `书名：`/`作者：` header lines, language from the script |
//!
//! Every parser is bounded (entry sizes, record counts) and never panics on
//! malformed input; failures yield an empty [`Meta`] and the file name wins.

use std::io::{Read, Seek, SeekFrom};
use std::path::Path;

#[derive(Clone, Default, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Meta {
    pub title: Option<String>,
    pub authors: Vec<String>,
    pub publisher: Option<String>,
    /// Calibre-style `YYYY-MM-DD HH:MM:SS+00:00`.
    pub pubdate: Option<String>,
    pub languages: Vec<String>,
    pub description: Option<String>,
    pub tags: Vec<String>,
    /// (name, index); a book may be in several series.
    pub series: Vec<(String, Option<f64>)>,
    pub identifiers: Vec<(String, String)>,
    #[serde(skip)]
    pub cover: Option<Vec<u8>>,
    pub drm: bool,
}

/// Optional extractor for a format (the app passes PDFium for PDFs).
pub type Hook = dyn Fn(&str, &Path) -> Option<Meta> + Send + Sync;

const MAX_XML: u64 = 8 << 20;
const MAX_COVER: u64 = 20 << 20;

/// Extract metadata from `path` of format `fmt` (uppercase, e.g. "EPUB").
pub fn extract(fmt: &str, path: &Path) -> Meta {
    let m = match fmt {
        "EPUB" | "KEPUB" => epub(path),
        "PDF" => pdf(path),
        "MOBI" | "AZW" | "AZW3" | "PRC" => mobi(path),
        "FB2" => fb2(path),
        "CBZ" => cbz(path),
        "TXT" => txt(path),
        _ => None,
    };
    m.unwrap_or_default()
}

/// TXT (F-209): any encoding; `书名：`/`作者：` header lines; language from
/// the script. The file name still wins when meaningful ([`finalize`]).
fn txt(path: &Path) -> Option<Meta> {
    let mut b = Vec::with_capacity(64 << 10);
    std::fs::File::open(path).ok()?.take(64 << 10).read_to_end(&mut b).ok()?;
    let d = bs_text::decode::decode(&b);
    let (title, author) = bs_text::header_meta(&d.text);
    // as the cleanup language rule writes them; Latin script is left to it
    let lang = match bs_text::decode::guess_lang(&d.text, d.encoding) {
        "zh" | "zh-Hant" => "zh",
        "ja" => "ja",
        "ko" => "ko",
        _ => "",
    };
    Some(Meta { title, authors: author.into_iter().collect(), languages: if lang.is_empty() { vec![] } else { vec![lang.into()] }, ..Default::default() })
}

// ------------------------------------------------------------------ xml

/// Minimal XML walk: `f(local_name, attrs, direct_text)` per element at its end.
pub(crate) fn walk_xml(xml: &str, mut f: impl FnMut(&str, &[(String, String)], &str)) {
    use quick_xml::events::Event;
    let mut r = quick_xml::Reader::from_str(xml);
    type Frame = (String, Vec<(String, String)>, String);
    let mut stack: Vec<Frame> = Vec::new();
    let attrs_of = |e: &quick_xml::events::BytesStart| -> Vec<(String, String)> {
        e.attributes()
            .flatten()
            .map(|a| {
                let k = a.key.as_ref().to_string();
                let v = a
                    .normalized_value(quick_xml::XmlVersion::Explicit1_0)
                    .map(|v| v.into_owned())
                    .unwrap_or_else(|_| a.value.to_string());
                (k, v)
            })
            .collect()
    };
    loop {
        match r.read_event() {
            Ok(Event::Start(e)) => {
                if stack.len() > 256 {
                    break;
                }
                stack.push((e.local_name().as_ref().to_string(), attrs_of(&e), String::new()));
            }
            Ok(Event::Empty(e)) => f(&e.local_name().as_ref().to_string(), &attrs_of(&e), ""),
            Ok(Event::Text(t)) => {
                if let Some(top) = stack.last_mut() {
                    top.2.push_str(&t.xml10_content());
                }
            }
            Ok(Event::CData(t)) => {
                if let Some(top) = stack.last_mut() {
                    top.2.push_str(&t.xml10_content());
                }
            }
            Ok(Event::GeneralRef(g)) => {
                if let Some(top) = stack.last_mut() {
                    if let Ok(Some(c)) = g.resolve_char_ref() {
                        top.2.push(c);
                    } else {
                        top.2.push_str(match g.xml10_content().as_ref() {
                            "amp" => "&",
                            "lt" => "<",
                            "gt" => ">",
                            "quot" => "\"",
                            "apos" => "'",
                            "nbsp" => "\u{a0}",
                            _ => "",
                        });
                    }
                }
            }
            Ok(Event::End(_)) => {
                if let Some((n, a, t)) = stack.pop() {
                    f(&n, &a, t.trim());
                }
            }
            Ok(Event::Eof) | Err(_) => break,
            _ => {}
        }
    }
}

pub(crate) fn attr<'a>(a: &'a [(String, String)], key: &str) -> Option<&'a str> {
    a.iter().find(|(k, _)| k == key || k.rsplit(':').next() == Some(key)).map(|(_, v)| v.as_str())
}

fn push_unique(v: &mut Vec<String>, s: &str) {
    let s = s.trim();
    if !s.is_empty() && !v.iter().any(|x| x == s) {
        v.push(s.to_string());
    }
}

/// "isbn:978…", "urn:isbn:978…", scheme attr … → normalised (scheme, value).
pub fn norm_identifier(scheme: Option<&str>, text: &str) -> Option<(String, String)> {
    let t = text.trim();
    let lower = t.to_ascii_lowercase();
    let (mut k, mut v) = match scheme.map(|s| s.to_ascii_lowercase()) {
        Some(s) if !s.is_empty() => (s, t.to_string()),
        _ => {
            let x = lower.strip_prefix("urn:").unwrap_or(&lower);
            match x.split_once(':') {
                Some((k, _)) if matches!(k, "isbn" | "doi" | "asin" | "uuid" | "calibre" | "google" | "amazon" | "goodreads" | "douban") => {
                    let at = t.len() - x.len() + k.len() + 1;
                    (k.to_string(), t[at..].to_string())
                }
                _ => {
                    let digits: String = t.chars().filter(|c| c.is_ascii_alphanumeric()).collect();
                    if (digits.len() == 13 && digits.starts_with("97")) && digits.chars().all(|c| c.is_ascii_digit()) {
                        ("isbn".to_string(), digits)
                    } else {
                        return None;
                    }
                }
            }
        }
    };
    if k.contains("uuid") || k.contains("calibre") || k == "id" || k == "uri" || k == "url" {
        return None;
    }
    if k == "isbn" {
        v = v.chars().filter(|c| c.is_ascii_digit() || *c == 'X' || *c == 'x').collect::<String>().to_ascii_uppercase();
        if v.len() != 10 && v.len() != 13 {
            return None;
        }
    }
    if k == "mobi-asin" {
        k = "asin".into();
    }
    (!v.trim().is_empty()).then(|| (k, v.trim().to_string()))
}

fn add_ident(m: &mut Meta, id: Option<(String, String)>) {
    if let Some((k, v)) = id {
        if !m.identifiers.iter().any(|(a, _)| *a == k) {
            m.identifiers.push((k, v));
        }
    }
}

// ------------------------------------------------------------------ zip helpers

fn zip_read<R: Read + Seek>(z: &mut zip::ZipArchive<R>, name: &str, max: u64) -> Option<Vec<u8>> {
    let f = z.by_name(name).ok()?;
    if f.size() > max {
        return None;
    }
    let mut v = Vec::with_capacity(f.size() as usize);
    f.take(max).read_to_end(&mut v).ok()?;
    Some(v)
}

fn pct_decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' && i + 2 < b.len() {
            if let Ok(v) = u8::from_str_radix(&s[i + 1..i + 3], 16) {
                out.push(v);
                i += 3;
                continue;
            }
        }
        out.push(b[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn zip_join(base: &str, href: &str) -> String {
    let href = pct_decode(href.split('#').next().unwrap_or(""));
    let mut parts: Vec<&str> = if base.is_empty() { vec![] } else { base.split('/').collect() };
    for seg in href.split('/') {
        match seg {
            "" | "." => {}
            ".." => {
                parts.pop();
            }
            s => parts.push(s),
        }
    }
    parts.join("/")
}

// ------------------------------------------------------------------ EPUB

pub fn epub(path: &Path) -> Option<Meta> {
    let mut z = zip::ZipArchive::new(std::fs::File::open(path).ok()?).ok()?;
    let container = String::from_utf8(zip_read(&mut z, "META-INF/container.xml", MAX_XML)?).ok()?;
    let mut opf_path = None;
    walk_xml(&container, |n, a, _| {
        if n == "rootfile" && opf_path.is_none() {
            opf_path = attr(a, "full-path").map(str::to_string);
        }
    });
    let opf_path = opf_path?;
    let opf = String::from_utf8_lossy(&zip_read(&mut z, &opf_path, MAX_XML)?).into_owned();
    let base = opf_path.rsplit_once('/').map_or("", |x| x.0).to_string();
    let mut m = parse_opf(&opf);

    // DRM: anything in encryption.xml beyond font obfuscation, or a rights.xml
    if let Some(enc) = zip_read(&mut z, "META-INF/encryption.xml", MAX_XML) {
        let enc = String::from_utf8_lossy(&enc);
        let mut drm = false;
        walk_xml(&enc, |n, a, _| {
            if n == "EncryptionMethod" {
                let alg = attr(a, "Algorithm").unwrap_or("");
                if !alg.contains("idpf.org/2008/embedding") && !alg.contains("ns.adobe.com/pdf/enc#RC") {
                    drm = true;
                }
            }
        });
        m.drm |= drm;
    }
    m.drm |= z.by_name("META-INF/rights.xml").is_ok();

    // cover: EPUB3 properties, EPUB2 <meta name=cover>, then a guess by name
    let man = manifest(&opf);
    let cover_id = opf_meta_cover(&opf);
    let is_img = |mt: &str| mt.starts_with("image/");
    let item = man
        .iter()
        .find(|i| i.3.split_whitespace().any(|p| p == "cover-image"))
        .or_else(|| cover_id.as_ref().and_then(|cid| man.iter().find(|i| &i.0 == cid && is_img(&i.2))))
        .or_else(|| man.iter().find(|i| is_img(&i.2) && (i.0.to_lowercase().contains("cover") || i.1.to_lowercase().contains("cover"))));
    if let Some((_, href, _, _)) = item {
        m.cover = zip_read(&mut z, &zip_join(&base, href), MAX_COVER);
    }
    Some(m)
}

/// (id, href, media-type, properties)
fn manifest(opf: &str) -> Vec<(String, String, String, String)> {
    let mut v = Vec::new();
    walk_xml(opf, |n, a, _| {
        if n == "item" {
            v.push((
                attr(a, "id").unwrap_or("").to_string(),
                attr(a, "href").unwrap_or("").to_string(),
                attr(a, "media-type").unwrap_or("").to_string(),
                attr(a, "properties").unwrap_or("").to_string(),
            ));
        }
    });
    v
}

fn opf_meta_cover(opf: &str) -> Option<String> {
    let mut c = None;
    walk_xml(opf, |n, a, _| {
        if n == "meta" && attr(a, "name") == Some("cover") && c.is_none() {
            c = attr(a, "content").map(str::to_string);
        }
    });
    c
}

/// Parse an OPF package document (also our own `metadata.opf` sidecars).
pub fn parse_opf(opf: &str) -> Meta {
    let mut m = Meta::default();
    // EPUB3 refinements: id → [(property, value)]
    let mut refines: std::collections::HashMap<String, Vec<(String, String)>> = Default::default();
    walk_xml(opf, |n, a, t| {
        if n == "meta" {
            if let (Some(r), Some(p)) = (attr(a, "refines"), attr(a, "property")) {
                refines.entry(r.trim_start_matches('#').to_string()).or_default().push((p.to_string(), t.to_string()));
            }
        }
    });
    let refined = |id: Option<&str>, prop: &str| -> Option<String> {
        refines.get(id?)?.iter().find(|(p, _)| p == prop).map(|(_, v)| v.clone())
    };
    let mut cal_series: Option<String> = None;
    let mut cal_index: Option<f64> = None;
    let mut collections: Vec<(String, Option<f64>)> = Vec::new();
    let mut other_creators: Vec<String> = Vec::new();
    walk_xml(opf, |n, a, t| match n {
        "title" if m.title.is_none() && !t.is_empty() => {
            // EPUB3 may have several titles; a subtitle is refined as such
            if refined(attr(a, "id"), "title-type").as_deref().is_none_or(|ty| ty == "main") {
                m.title = Some(t.to_string());
            }
        }
        "creator" => {
            let name = t.trim_matches(&[';', ',', ' '][..]);
            // EPUB2 opf:role, EPUB3 role refinements (possibly several: "ann", "aut" …)
            let mut roles: Vec<String> = attr(a, "role").map(|r| vec![r.to_string()]).unwrap_or_default();
            if let Some(v) = attr(a, "id").and_then(|id| refines.get(id)) {
                roles.extend(v.iter().filter(|(p, _)| p == "role").map(|(_, r)| r.trim().to_string()));
            }
            if roles.is_empty() || roles.iter().any(|r| r == "aut") {
                push_unique(&mut m.authors, name);
            } else {
                push_unique(&mut other_creators, name);
            }
        }
        "publisher" if m.publisher.is_none() && !t.is_empty() => m.publisher = Some(t.to_string()),
        "date" if m.pubdate.is_none() => {
            let ev = attr(a, "event").unwrap_or("publication");
            if ev == "publication" || ev == "original-publication" {
                m.pubdate = bs_calibre::folder::norm_date(t);
            }
        }
        "language" => push_unique(&mut m.languages, t),
        "description" if m.description.is_none() && !t.is_empty() => m.description = Some(t.to_string()),
        "subject" => push_unique(&mut m.tags, t),
        "identifier" if !t.is_empty() => {
            let id = norm_identifier(attr(a, "scheme"), t);
            add_ident(&mut m, id);
        }
        "meta" => {
            let name = attr(a, "name").unwrap_or("");
            let content = attr(a, "content").unwrap_or("");
            match name {
                "calibre:series" if !content.trim().is_empty() => cal_series = Some(content.trim().to_string()),
                "calibre:series_index" => cal_index = content.trim().parse().ok(),
                "calibre:rating" => {}
                _ => {}
            }
            if attr(a, "property") == Some("belongs-to-collection") && !t.is_empty() {
                let id = attr(a, "id");
                let ty = refined(id, "collection-type");
                // untyped collections are commonly series too (Calibre writes them that way)
                if ty.as_deref().is_none_or(|x| x == "series") {
                    let pos = refined(id, "group-position").and_then(|p| p.trim().parse().ok());
                    collections.push((t.to_string(), pos));
                }
            }
        }
        _ => {}
    });
    if m.authors.is_empty() {
        m.authors = other_creators;
    }
    if let Some(s) = cal_series {
        m.series.push((s, cal_index.or(Some(1.0))));
    }
    for (s, i) in collections {
        if !m.series.iter().any(|(x, _)| *x == s) {
            m.series.push((s, i));
        }
    }
    m
}

// ------------------------------------------------------------------ PDF (lightweight)

/// Decode a PDF string object body: `(literal)` or `<hex>`, PDFDocEncoding or UTF-16BE.
fn pdf_string(raw: &[u8]) -> Option<String> {
    let bytes: Vec<u8> = match raw.first()? {
        b'(' => {
            let mut out = Vec::new();
            let mut depth = 0i32;
            let mut i = 0;
            while i < raw.len() {
                let c = raw[i];
                match c {
                    b'(' => {
                        if depth > 0 {
                            out.push(c);
                        }
                        depth += 1;
                    }
                    b')' => {
                        depth -= 1;
                        if depth == 0 {
                            break;
                        }
                        out.push(c);
                    }
                    b'\\' if i + 1 < raw.len() => {
                        i += 1;
                        match raw[i] {
                            b'n' => out.push(b'\n'),
                            b'r' => out.push(b'\r'),
                            b't' => out.push(b'\t'),
                            b'b' => out.push(8),
                            b'f' => out.push(12),
                            b'\r' | b'\n' => {}
                            d @ b'0'..=b'7' => {
                                let mut v = (d - b'0') as u32;
                                for _ in 0..2 {
                                    if i + 1 < raw.len() && (b'0'..=b'7').contains(&raw[i + 1]) {
                                        i += 1;
                                        v = v * 8 + (raw[i] - b'0') as u32;
                                    }
                                }
                                out.push(v as u8);
                            }
                            o => out.push(o),
                        }
                    }
                    _ => out.push(c),
                }
                i += 1;
            }
            out
        }
        b'<' => {
            let hex: Vec<u8> = raw[1..].iter().take_while(|&&c| c != b'>').filter(|c| c.is_ascii_hexdigit()).copied().collect();
            hex.chunks(2)
                .map(|p| {
                    let s = std::str::from_utf8(p).unwrap_or("0");
                    let s = if s.len() == 1 { format!("{s}0") } else { s.to_string() };
                    u8::from_str_radix(&s, 16).unwrap_or(0)
                })
                .collect()
        }
        _ => return None,
    };
    let s = if bytes.starts_with(&[0xFE, 0xFF]) {
        let u: Vec<u16> = bytes[2..].chunks(2).filter(|c| c.len() == 2).map(|c| u16::from_be_bytes([c[0], c[1]])).collect();
        String::from_utf16_lossy(&u)
    } else if bytes.starts_with(&[0xEF, 0xBB, 0xBF]) {
        String::from_utf8_lossy(&bytes[3..]).into_owned()
    } else {
        // PDFDocEncoding ≈ Latin-1 for the printable range
        bytes.iter().map(|&b| b as char).collect()
    };
    let s = s.replace('\0', "").trim().to_string();
    (!s.is_empty()).then_some(s)
}

/// Value of `/Key` in a dictionary body: a string object.
fn pdf_dict_str(dict: &[u8], key: &str) -> Option<String> {
    let k = format!("/{key}");
    let mut from = 0;
    while let Some(off) = memchr::memmem::find(&dict[from..], k.as_bytes()) {
        let at = from + off + k.len();
        // must be the whole key (/Title not /TitleX)
        if dict.get(at).is_some_and(|c| c.is_ascii_alphanumeric()) {
            from = at;
            continue;
        }
        let rest = &dict[at..];
        let start = rest.iter().position(|c| !c.is_ascii_whitespace())?;
        return pdf_string(&rest[start..]);
    }
    None
}

fn read_range(f: &mut std::fs::File, at: u64, len: usize) -> Option<Vec<u8>> {
    f.seek(SeekFrom::Start(at)).ok()?;
    let mut v = vec![0u8; len];
    let mut n = 0;
    while n < len {
        match f.read(&mut v[n..]) {
            Ok(0) => break,
            Ok(k) => n += k,
            Err(_) => return None,
        }
    }
    v.truncate(n);
    Some(v)
}

/// Info dictionary of a PDF without a full parser: trailer `/Info n g R`,
/// object located via the classic xref table or a bounded scan. Compressed
/// object streams (Info inside an ObjStm) are not supported — the app's PDFium
/// hook covers those.
pub fn pdf(path: &Path) -> Option<Meta> {
    let mut f = std::fs::File::open(path).ok()?;
    let len = f.metadata().ok()?.len();
    let head = read_range(&mut f, 0, 1024)?;
    memchr::memmem::find(&head, b"%PDF")?;
    let tail_len = len.min(64 << 10);
    let tail = read_range(&mut f, len - tail_len, tail_len as usize)?;
    let mut m = Meta::default();
    m.drm = memchr::memmem::rfind(&tail, b"/Encrypt").is_some();
    let info = memchr::memmem::rfind(&tail, b"/Info")?;
    let rest = std::str::from_utf8(&tail[info + 5..(info + 40).min(tail.len())]).ok().or_else(|| {
        // tolerate non-UTF-8 after the reference
        let end = tail[info + 5..].iter().position(|&c| c == b'R').map(|p| info + 5 + p + 1)?;
        std::str::from_utf8(&tail[info + 5..end]).ok()
    })?;
    let mut it = rest.split_whitespace();
    let num: u64 = it.next()?.parse().ok()?;
    let gen: u64 = it.next()?.trim_end_matches('R').parse().ok().unwrap_or(0);
    let needle = format!("{num} {gen} obj");
    // 1) classic xref: find the entry for `num`
    let mut obj_at = None;
    if let Some(sx) = memchr::memmem::rfind(&tail, b"startxref") {
        let s = String::from_utf8_lossy(&tail[sx + 9..]).split_whitespace().next().and_then(|x| x.parse::<u64>().ok());
        if let Some(xoff) = s.filter(|&x| x < len) {
            if let Some(x) = read_range(&mut f, xoff, 64 << 10) {
                if x.starts_with(b"xref") {
                    obj_at = xref_lookup(&x, num);
                }
            }
        }
    }
    let candidates: Vec<u64> = obj_at.into_iter().collect();
    let mut dict = None;
    for at in candidates {
        if let Some(b) = read_range(&mut f, at, 16 << 10) {
            if memchr::memmem::find(&b[..b.len().min(40)], needle.as_bytes()).is_some() {
                dict = Some(b);
            }
        }
    }
    // 2) bounded scan of the tail, then the head (linearized files)
    if dict.is_none() {
        for (base, chunk) in [(len - tail_len, tail.clone()), (0, read_range(&mut f, 0, (4 << 20).min(len as usize))?)] {
            let _ = base;
            let mut from = 0;
            while let Some(p) = memchr::memmem::find(&chunk[from..], needle.as_bytes()) {
                let at = from + p;
                // whole number: preceded by a non-digit
                if at == 0 || !chunk[at - 1].is_ascii_digit() {
                    dict = Some(chunk[at..(at + (16 << 10)).min(chunk.len())].to_vec());
                    break;
                }
                from = at + needle.len();
            }
            if dict.is_some() {
                break;
            }
        }
    }
    let d = dict?;
    let end = memchr::memmem::find(&d, b"endobj").unwrap_or(d.len());
    let d = &d[..end];
    m.title = pdf_dict_str(d, "Title");
    m.authors = pdf_dict_str(d, "Author")
        .map(|a| a.split([';', '&', '、']).map(|x| x.trim().to_string()).filter(|x| !x.is_empty()).collect())
        .unwrap_or_default();
    m.description = pdf_dict_str(d, "Subject");
    m.tags = pdf_dict_str(d, "Keywords")
        .map(|k| k.split([',', ';', '，', '；']).map(|x| x.trim().to_string()).filter(|x| !x.is_empty()).take(12).collect())
        .unwrap_or_default();
    Some(m)
}

fn xref_lookup(x: &[u8], num: u64) -> Option<u64> {
    let s = String::from_utf8_lossy(x);
    let mut lines = s.lines().skip(1);
    loop {
        let hdr = lines.next()?.trim().to_string();
        if hdr.starts_with("trailer") {
            return None;
        }
        let mut h = hdr.split_whitespace();
        let (first, count): (u64, u64) = (h.next()?.parse().ok()?, h.next()?.parse().ok()?);
        for i in 0..count {
            let e = lines.next()?;
            if first + i == num {
                let mut p = e.split_whitespace();
                let off: u64 = p.next()?.parse().ok()?;
                let _gen = p.next();
                return (p.next() == Some("n")).then_some(off);
            }
        }
    }
}

// ------------------------------------------------------------------ MOBI / AZW3

fn be32(b: &[u8], at: usize) -> Option<u32> {
    b.get(at..at + 4).map(|x| u32::from_be_bytes([x[0], x[1], x[2], x[3]]))
}
fn be16(b: &[u8], at: usize) -> Option<u16> {
    b.get(at..at + 2).map(|x| u16::from_be_bytes([x[0], x[1]]))
}

pub fn mobi(path: &Path) -> Option<Meta> {
    let mut f = std::fs::File::open(path).ok()?;
    let len = f.metadata().ok()?.len();
    let hdr = read_range(&mut f, 0, 78)?;
    if hdr.get(60..68)? != b"BOOKMOBI" && hdr.get(60..68)? != b"TEXtREAd" {
        return None;
    }
    let nrec = be16(&hdr, 76)? as usize;
    if nrec == 0 || nrec > 65535 {
        return None;
    }
    let list = read_range(&mut f, 78, nrec * 8)?;
    let off = |i: usize| -> Option<u64> { be32(&list, i * 8).map(u64::from) };
    let r0_at = off(0)?;
    let r0_end = if nrec > 1 { off(1)? } else { len };
    let r0 = read_range(&mut f, r0_at, (r0_end.saturating_sub(r0_at) as usize).min(1 << 20))?;
    let mut m = Meta { drm: be16(&r0, 12).unwrap_or(0) != 0, ..Default::default() };
    if r0.get(16..20) != Some(b"MOBI") {
        // plain PalmDOC: the PDB name is all we have
        let name = String::from_utf8_lossy(&hdr[..32]).trim_end_matches('\0').to_string();
        m.title = (!name.is_empty()).then_some(name);
        return Some(m);
    }
    let mobi_len = be32(&r0, 20)? as usize;
    let encoding = be32(&r0, 28).unwrap_or(1252);
    let dec = |b: &[u8]| -> String {
        if encoding == 65001 {
            String::from_utf8_lossy(b).into_owned()
        } else {
            b.iter().map(|&c| cp1252(c)).collect()
        }
    };
    let name_off = be32(&r0, 84).unwrap_or(0) as usize;
    let name_len = be32(&r0, 88).unwrap_or(0) as usize;
    if let Some(n) = r0.get(name_off..name_off + name_len) {
        let s = dec(n).trim().to_string();
        if !s.is_empty() {
            m.title = Some(s);
        }
    }
    let first_img = be32(&r0, 108).unwrap_or(u32::MAX);
    let exth_flags = be32(&r0, 128).unwrap_or(0);
    let mut cover_off = None;
    if exth_flags & 0x40 != 0 {
        let e = 16 + mobi_len;
        if r0.get(e..e + 4) == Some(b"EXTH") {
            let count = be32(&r0, e + 8).unwrap_or(0).min(4096);
            let mut p = e + 12;
            for _ in 0..count {
                let (Some(ty), Some(l)) = (be32(&r0, p), be32(&r0, p + 4)) else { break };
                let l = l as usize;
                if l < 8 || p + l > r0.len() {
                    break;
                }
                let data = &r0[p + 8..p + l];
                let s = || dec(data).trim().to_string();
                match ty {
                    100 => {
                        for a in s().split(['&', ';']) {
                            push_unique(&mut m.authors, a);
                        }
                    }
                    101 => m.publisher = Some(s()).filter(|x| !x.is_empty()),
                    103 => m.description = Some(s()).filter(|x| !x.is_empty()),
                    104 => add_ident(&mut m, norm_identifier(Some("isbn"), &s())),
                    105 => {
                        for t in s().split(';') {
                            push_unique(&mut m.tags, t);
                        }
                    }
                    106 => m.pubdate = bs_calibre::folder::norm_date(&s()),
                    113 | 504 => {
                        let v = s();
                        if v.len() == 10 && v.chars().all(|c| c.is_ascii_alphanumeric()) {
                            add_ident(&mut m, Some(("asin".into(), v)));
                        }
                    }
                    201 => cover_off = be32(data, 0),
                    503 => {
                        let v = s();
                        if !v.is_empty() {
                            m.title = Some(v);
                        }
                    }
                    524 => push_unique(&mut m.languages, &s()),
                    _ => {}
                }
                p += l;
            }
        }
    }
    if let (Some(c), true) = (cover_off, first_img != u32::MAX) {
        let i = first_img as usize + c as usize;
        if i + 1 < nrec || (i < nrec) {
            let a = off(i)?;
            let b = if i + 1 < nrec { off(i + 1)? } else { len };
            if b > a && b - a <= MAX_COVER {
                let img = read_range(&mut f, a, (b - a) as usize)?;
                if img.starts_with(&[0xFF, 0xD8]) || img.starts_with(b"\x89PNG") || img.starts_with(b"GIF8") {
                    m.cover = Some(img);
                }
            }
        }
    }
    Some(m)
}

fn cp1252(c: u8) -> char {
    const HI: [u16; 32] = [
        0x20AC, 0x81, 0x201A, 0x0192, 0x201E, 0x2026, 0x2020, 0x2021, 0x02C6, 0x2030, 0x0160, 0x2039, 0x0152, 0x8D, 0x017D, 0x8F, 0x90, 0x2018, 0x2019,
        0x201C, 0x201D, 0x2022, 0x2013, 0x2014, 0x02DC, 0x2122, 0x0161, 0x203A, 0x0153, 0x9D, 0x017E, 0x0178,
    ];
    if (0x80..0xA0).contains(&c) {
        char::from_u32(HI[(c - 0x80) as usize] as u32).unwrap_or('?')
    } else {
        c as char
    }
}

// ------------------------------------------------------------------ FB2

fn b64_decode(s: &str) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(s.len() * 3 / 4);
    let (mut acc, mut bits) = (0u32, 0u32);
    for c in s.bytes() {
        let v = match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'+' | b'-' => 62,
            b'/' | b'_' => 63,
            b'=' => break,
            c if c.is_ascii_whitespace() => continue,
            _ => return None,
        } as u32;
        acc = (acc << 6) | v;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((acc >> bits) as u8);
            acc &= (1 << bits) - 1;
        }
    }
    Some(out)
}

pub fn fb2(path: &Path) -> Option<Meta> {
    let f = std::fs::File::open(path).ok()?;
    let mut raw = Vec::new();
    f.take(64 << 20).read_to_end(&mut raw).ok()?;
    // encoding: the declaration says; UTF-8 and windows-1251/1252 are common
    let head = String::from_utf8_lossy(&raw[..raw.len().min(200)]).to_lowercase();
    let xml = if head.contains("windows-125") || head.contains("koi8") {
        if head.contains("1251") {
            raw.iter().map(|&b| cp1251(b)).collect::<String>()
        } else {
            raw.iter().map(|&b| cp1252(b)).collect::<String>()
        }
    } else {
        String::from_utf8_lossy(&raw).into_owned()
    };
    // metadata lives in <description>; the cover is a <binary> at the end
    let desc_end = xml.find("</description>").map(|i| i + 14).unwrap_or(xml.len().min(1 << 20));
    let desc = &xml[..desc_end];
    let mut m = Meta::default();
    let (mut first, mut middle, mut last, mut nick) = (String::new(), String::new(), String::new(), String::new());
    let mut in_title_info = true;
    let mut cover_href = None;
    let mut annotation = Vec::new();
    let mut section = String::new();
    {
        use quick_xml::events::Event;
        let mut r = quick_xml::Reader::from_str(desc);
        let mut stack: Vec<String> = Vec::new();
        let mut text = String::new();
        loop {
            match r.read_event() {
                Ok(Event::Start(e)) => {
                    let n = e.local_name().as_ref().to_string();
                    if n == "title-info" || n == "publish-info" || n == "document-info" || n == "src-title-info" {
                        section = n.clone();
                        in_title_info = n == "title-info";
                    }
                    if n == "sequence" && in_title_info {
                        let a: Vec<(String, String)> = e.attributes().flatten().map(|a| (a.key.as_ref().to_string(), a.value.to_string())).collect();
                        if let Some(nm) = attr(&a, "name").filter(|x| !x.trim().is_empty()) {
                            m.series.push((nm.trim().to_string(), attr(&a, "number").and_then(|x| x.trim().parse().ok())));
                        }
                    }
                    stack.push(n);
                    text.clear();
                }
                Ok(Event::Empty(e)) => {
                    let n = e.local_name().as_ref().to_string();
                    let a: Vec<(String, String)> = e.attributes().flatten().map(|a| (a.key.as_ref().to_string(), a.value.to_string())).collect();
                    if n == "image" && stack.iter().any(|s| s == "coverpage") && in_title_info && cover_href.is_none() {
                        cover_href = attr(&a, "href").map(|h| h.trim_start_matches('#').to_string());
                    }
                    if n == "sequence" && in_title_info {
                        if let Some(nm) = attr(&a, "name").filter(|x| !x.trim().is_empty()) {
                            m.series.push((nm.trim().to_string(), attr(&a, "number").and_then(|x| x.trim().parse().ok())));
                        }
                    }
                }
                Ok(Event::Text(t)) => text.push_str(&t.xml10_content()),
                Ok(Event::GeneralRef(g)) => {
                    if let Ok(Some(c)) = g.resolve_char_ref() {
                        text.push(c);
                    } else {
                        text.push_str(match g.xml10_content().as_ref() {
                            "amp" => "&",
                            "lt" => "<",
                            "gt" => ">",
                            "quot" => "\"",
                            "apos" => "'",
                            _ => "",
                        });
                    }
                }
                Ok(Event::End(_)) => {
                    let n = stack.pop().unwrap_or_default();
                    let t = text.trim().to_string();
                    let parent = stack.last().map(String::as_str).unwrap_or("");
                    let in_ti = section == "title-info";
                    match n.as_str() {
                        "first-name" if in_ti && parent == "author" => first = t.clone(),
                        "middle-name" if in_ti && parent == "author" => middle = t.clone(),
                        "last-name" if in_ti && parent == "author" => last = t.clone(),
                        "nickname" if in_ti && parent == "author" => nick = t.clone(),
                        "author" if in_ti => {
                            let full = [first.as_str(), middle.as_str(), last.as_str()].iter().filter(|x| !x.is_empty()).copied().collect::<Vec<_>>().join(" ");
                            push_unique(&mut m.authors, if full.is_empty() { &nick } else { &full });
                            (first, middle, last, nick) = Default::default();
                        }
                        "book-title" if in_ti && m.title.is_none() && !t.is_empty() => m.title = Some(t.clone()),
                        "genre" if in_ti => push_unique(&mut m.tags, &t),
                        "lang" if in_ti => push_unique(&mut m.languages, &t),
                        "keywords" if in_ti => {
                            for k in t.split([',', ';']) {
                                push_unique(&mut m.tags, k);
                            }
                        }
                        "p" if in_ti && stack.iter().any(|s| s == "annotation") && !t.is_empty() => annotation.push(t.clone()),
                        "date" if in_ti && m.pubdate.is_none() => m.pubdate = bs_calibre::folder::norm_date(&t),
                        "publisher" if section == "publish-info" && !t.is_empty() => m.publisher = Some(t.clone()),
                        "year" if section == "publish-info" => {
                            if let Some(d) = bs_calibre::folder::norm_date(&t) {
                                m.pubdate = Some(d);
                            }
                        }
                        "isbn" if section == "publish-info" => add_ident(&mut m, norm_identifier(Some("isbn"), &t)),
                        _ => {}
                    }
                    text.clear();
                }
                Ok(Event::Eof) | Err(_) => break,
                _ => {}
            }
        }
    }
    if !annotation.is_empty() {
        m.description = Some(annotation.iter().map(|p| format!("<p>{}</p>", html_escape(p))).collect::<String>());
    }
    if let Some(id) = cover_href {
        let pat = format!("id=\"{id}\"");
        if let Some(p) = xml[desc_end..].find(&pat).map(|p| p + desc_end) {
            if let Some(gt) = xml[p..].find('>') {
                let start = p + gt + 1;
                if let Some(end) = xml[start..].find("</") {
                    m.cover = b64_decode(&xml[start..start + end]).filter(|b| b.len() as u64 <= MAX_COVER);
                }
            }
        }
    }
    Some(m)
}

fn cp1251(c: u8) -> char {
    match c {
        0xC0..=0xFF => char::from_u32(0x0410 + (c - 0xC0) as u32).unwrap_or('?'),
        0xA8 => 'Ё',
        0xB8 => 'ё',
        _ => cp1252(c),
    }
}

pub(crate) fn html_escape(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;")
}

// ------------------------------------------------------------------ CBZ

const IMG_EXTS: &[&str] = &["jpg", "jpeg", "png", "gif", "webp"];

pub fn cbz(path: &Path) -> Option<Meta> {
    let mut z = zip::ZipArchive::new(std::fs::File::open(path).ok()?).ok()?;
    let mut m = Meta::default();
    let names: Vec<String> = z.file_names().flatten().map(|n| n.into_owned()).collect();
    if let Some(ci) = names.iter().find(|n| n.eq_ignore_ascii_case("ComicInfo.xml")).cloned() {
        if let Some(b) = zip_read(&mut z, &ci, MAX_XML) {
            let xml = String::from_utf8_lossy(&b).into_owned();
            let (mut series, mut number) = (None, None);
            let mut year = None;
            walk_xml(&xml, |n, _, t| {
                if t.is_empty() {
                    return;
                }
                match n {
                    "Title" => m.title = Some(t.to_string()),
                    "Series" => series = Some(t.to_string()),
                    "Number" => number = t.parse::<f64>().ok(),
                    "Writer" => {
                        for a in t.split(',') {
                            push_unique(&mut m.authors, a);
                        }
                    }
                    "Publisher" => m.publisher = Some(t.to_string()),
                    "Summary" => m.description = Some(format!("<p>{}</p>", html_escape(t))),
                    "Year" => year = Some(t.to_string()),
                    "LanguageISO" => push_unique(&mut m.languages, t),
                    "Genre" | "Tags" => {
                        for g in t.split(',') {
                            push_unique(&mut m.tags, g);
                        }
                    }
                    _ => {}
                }
            });
            if let Some(s) = series {
                if m.title.is_none() {
                    m.title = Some(match number {
                        Some(n) => format!("{s} #{n}"),
                        None => s.clone(),
                    });
                }
                m.series.push((s, number));
            }
            m.pubdate = year.and_then(|y| bs_calibre::folder::norm_date(&y));
        }
    }
    let mut imgs: Vec<&String> = names
        .iter()
        .filter(|n| !n.starts_with("__MACOSX") && n.rsplit('.').next().is_some_and(|e| IMG_EXTS.contains(&e.to_ascii_lowercase().as_str())))
        .collect();
    imgs.sort_by_key(|n| n.to_lowercase());
    if let Some(first) = imgs.first().map(|s| s.to_string()) {
        m.cover = zip_read(&mut z, &first, MAX_COVER);
    }
    Some(m)
}

// ------------------------------------------------------------------ file names

fn is_han(c: char) -> bool {
    matches!(c as u32, 0x3400..=0x4DBF | 0x4E00..=0x9FFF | 0xF900..=0xFAFF | 0x20000..=0x2FA1F)
}

/// A short CJK personal name ("刘慈欣", "J.K.罗琳" is not, "阿加莎·克里斯蒂" is),
/// optionally with a "[国籍]" prefix or "著/编" suffix.
fn looks_cjk_name(s: &str) -> bool {
    let s = s.trim().trim_start_matches(|c| c == '[' || c == '（' || c == '(' || c == '【');
    let s = s.trim_end_matches(['著', '编', '译']);
    let n = s.chars().filter(|&c| is_han(c)).count();
    (2..=8).contains(&n) && s.chars().all(|c| is_han(c) || c == '·' || c == '•' || c == '・' || c == ' ') && s.chars().count() <= 10
}

fn looks_latin_name(x: &str) -> bool {
    let w: Vec<&str> = x.split_whitespace().collect();
    (2..=4).contains(&w.len())
        && w.iter().all(|p| {
            p.chars().next().is_some_and(|c| c.is_uppercase()) && p.chars().all(|c| c.is_alphabetic() || c == '.' || c == '-' || c == '\'')
        })
}

fn looks_name(s: &str) -> bool {
    looks_cjk_name(s) || looks_latin_name(s.trim())
}

/// Download-site and format junk at the end of names: "(z-lib.org)", "[epub]", "(3)".
fn strip_junk(s: &str) -> String {
    let mut s = s.replace('_', " ").trim().to_string();
    loop {
        let t = s.trim_end();
        let Some(last) = t.chars().last() else { break };
        let open = match last {
            ')' => '(',
            '）' => '（',
            ']' => '[',
            '】' => '【',
            _ => break,
        };
        let Some(i) = t.rfind(open) else { break };
        let inner = t[i + open.len_utf8()..t.len() - last.len_utf8()].to_lowercase();
        let junk = inner.contains("z-lib") || inner.contains("zlib") || inner.contains("libgen") || inner.contains("anna")
            || ["epub", "pdf", "mobi", "azw3", "txt", "精校", "全本", "完整版", "校对版"].iter().any(|j| inner == *j)
            || (!inner.is_empty() && inner.chars().all(|c| c.is_ascii_digit()));
        if !junk || i == 0 {
            break;
        }
        s = t[..i].trim_end().to_string();
    }
    s
}

/// Title and author from a file stem. Recognises `作者 - 书名`, `书名 - 作者`
/// (when only one side looks like a name; if both do, the first is the
/// author), `书名（作者）` / `书名(Author Name)`, `《书名》作者`, `[作者] 书名`.
pub fn parse_filename(stem: &str) -> (String, Option<String>) {
    let s = strip_junk(stem);
    let s = s.trim();
    // 《书名》作者 / 《书名》
    if let Some(rest) = s.strip_prefix('《') {
        if let Some((t, a)) = rest.split_once('》') {
            let a = a.trim().trim_start_matches(['-', '—', ' ']).trim();
            let a = a.trim_end_matches(['著', '编']).trim();
            return (t.trim().to_string(), (!a.is_empty() && looks_name(a)).then(|| a.to_string()));
        }
    }
    // [作者] 书名 / 【作者】书名
    for (o, c) in [('[', ']'), ('【', '】')] {
        if let Some(rest) = s.strip_prefix(o) {
            if let Some((a, t)) = rest.split_once(c) {
                if looks_name(a) && !t.trim().is_empty() {
                    return (t.trim().to_string(), Some(a.trim().to_string()));
                }
            }
        }
    }
    // 书名（作者） / Title (Author Name)
    for (o, c) in [('（', '）'), ('(', ')'), ('【', '】'), ('[', ']')] {
        if s.ends_with(c) {
            if let Some(i) = s.rfind(o) {
                let inner = s[i + o.len_utf8()..s.len() - c.len_utf8()].trim();
                let inner = inner.trim_end_matches(['著', '编']).trim();
                let title = s[..i].trim();
                if !title.is_empty() && looks_name(inner) {
                    return (title.to_string(), Some(inner.to_string()));
                }
            }
        }
    }
    // A - B
    for sep in [" - ", " — ", "－", " – "] {
        if let Some((a, b)) = s.split_once(sep) {
            let (a, b) = (a.trim(), b.trim());
            if a.is_empty() || b.is_empty() {
                continue;
            }
            return match (looks_name(a), looks_name(b)) {
                (true, _) => (b.to_string(), Some(a.to_string())),
                (false, true) => (a.to_string(), Some(b.to_string())),
                _ => (s.to_string(), None),
            };
        }
    }
    // CJK convention without spaces: 作者-书名
    if let Some((a, b)) = s.split_once('-') {
        if looks_cjk_name(a) && !b.trim().is_empty() && b.chars().any(is_han) {
            return (b.trim().to_string(), Some(a.trim().to_string()));
        }
    }
    (s.to_string(), None)
}

/// "Carroll, Lewis, 1832-1898" → "Lewis Carroll"; CJK names untouched.
pub fn norm_author(a: &str) -> String {
    let mut s = a.trim().to_string();
    // trailing life dates: ", 1832-1898" / " (1832-1898)" / ", 1900-"
    let is_dates = |x: &str| {
        let x = x.trim().trim_matches(['(', ')']);
        !x.is_empty() && x.chars().all(|c| c.is_ascii_digit() || c == '-' || c == '?' || c == ' ') && x.chars().filter(|c| c.is_ascii_digit()).count() >= 3
    };
    if let Some((head, tail)) = s.rsplit_once([',', '(']) {
        if is_dates(tail) {
            s = head.trim().trim_end_matches(',').trim().to_string();
        }
    }
    if s.chars().any(is_han) {
        return s;
    }
    if let Some((last, first)) = s.split_once(", ") {
        if !first.contains(',') && !last.is_empty() && !first.is_empty() && last.split_whitespace().count() <= 3 && first.split_whitespace().count() <= 3 {
            return format!("{} {}", first.trim(), last.trim());
        }
    }
    s
}

/// Combine embedded metadata with the file name: EPUB/FB2/MOBI/CBZ metadata
/// is usually curated; PDF info is often junk ("Microsoft Word - x.doc"), so a
/// meaningful file name wins there, as for TXT.
pub fn finalize(fmt: &str, file_stem: &str, mut m: Meta) -> Meta {
    let (fn_title, fn_author) = parse_filename(file_stem);
    let junk_title = |t: &str| {
        let l = t.to_lowercase();
        l.starts_with("microsoft word") || l.ends_with(".doc") || l.ends_with(".docx") || l.ends_with(".pdf") || l == "untitled" || l.starts_with("untitled document")
    };
    let curated = matches!(fmt, "EPUB" | "KEPUB" | "FB2" | "MOBI" | "AZW" | "AZW3" | "CBZ");
    let meta_title = m.title.take().map(|t| t.trim().to_string()).filter(|t| !t.is_empty() && !junk_title(t));
    let fn_generated = bs_calibre::folder::generated_name(&fn_title);
    // "little-nemo-1905-1914", "alicesadventures88carr": an id, not a title
    let fn_meaningful = !fn_generated && (fn_title.contains(' ') || fn_title.chars().any(is_han) || fn_author.is_some());
    m.title = Some(match (curated, meta_title) {
        (true, Some(t)) => t,
        (false, Some(t)) if !fn_meaningful => t,
        _ => fn_title.clone(),
    });
    m.authors = m.authors.iter().map(|a| norm_author(a)).collect();
    m.authors.retain(|a| !a.trim().is_empty() && !a.eq_ignore_ascii_case("unknown") && a != "未知");
    if (!curated || m.authors.is_empty()) && fn_author.is_some() && (!fn_generated || m.authors.is_empty()) {
        m.authors = fn_author.into_iter().collect();
    }
    m
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn txt_header_any_encoding() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("dl_12345.txt");
        let (gbk, _, _) = encoding_rs::GBK.encode("书名：《夜雨江湖》\n作者：某甲\n\n第一章 初入江湖\n少年背着行囊离开了山村，走了三天三夜才看到城门。\n");
        std::fs::write(&p, &gbk).unwrap();
        let m = extract("TXT", &p);
        assert_eq!((m.title.as_deref(), m.authors.clone(), m.languages.clone()), (Some("夜雨江湖"), vec!["某甲".to_string()], vec!["zh".to_string()]));
        // a meaningful file name still wins
        let m = finalize("TXT", "某乙 - 另一个书名", m);
        assert_eq!((m.title.as_deref(), m.authors), (Some("另一个书名"), vec!["某乙".to_string()]));
    }

    #[test]
    fn filenames() {
        let p = |s: &str| parse_filename(s);
        assert_eq!(p("刘慈欣 - 三体"), ("三体".into(), Some("刘慈欣".into())));
        assert_eq!(p("三体（刘慈欣）"), ("三体".into(), Some("刘慈欣".into())));
        assert_eq!(p("三体(刘慈欣)"), ("三体".into(), Some("刘慈欣".into())));
        assert_eq!(p("《万历十五年》黄仁宇"), ("万历十五年".into(), Some("黄仁宇".into())));
        assert_eq!(p("[黄仁宇] 万历十五年"), ("万历十五年".into(), Some("黄仁宇".into())));
        assert_eq!(p("Dune - Frank Herbert"), ("Dune".into(), Some("Frank Herbert".into())));
        assert_eq!(p("Ted Chiang - Exhalation"), ("Exhalation".into(), Some("Ted Chiang".into())));
        assert_eq!(p("Naven (Gregory Bateson)"), ("Naven".into(), Some("Gregory Bateson".into())));
        assert_eq!(p("Physics (2nd edition)"), ("Physics (2nd edition)".into(), None));
        assert_eq!(p("斗破苍穹"), ("斗破苍穹".into(), None));
        assert_eq!(p("置身事内 (z-lib.org)"), ("置身事内".into(), None));
        assert_eq!(p("乡土中国（费孝通）(z-lib.org)"), ("乡土中国".into(), Some("费孝通".into())));
        assert_eq!(p("阿加莎·克里斯蒂 - 无人生还"), ("无人生还".into(), Some("阿加莎·克里斯蒂".into())));
        assert_eq!(p("天龙八部_金庸"), ("天龙八部 金庸".into(), None));
        assert_eq!(p("金庸-天龙八部"), ("天龙八部".into(), Some("金庸".into())));
    }

    #[test]
    fn identifiers() {
        assert_eq!(norm_identifier(Some("ISBN"), "978-7-5366-9293-0"), Some(("isbn".into(), "9787536692930".into())));
        assert_eq!(norm_identifier(None, "urn:isbn:9780141439518"), Some(("isbn".into(), "9780141439518".into())));
        assert_eq!(norm_identifier(None, "urn:uuid:1234"), None);
        assert_eq!(norm_identifier(Some("calibre"), "12"), None);
        assert_eq!(norm_identifier(None, "http://www.gutenberg.org/84"), None);
        assert_eq!(norm_identifier(None, "doi:10.1000/182"), Some(("doi".into(), "10.1000/182".into())));
    }

    #[test]
    fn opf_epub3_collections_and_roles() {
        let opf = r##"<package xmlns="http://www.idpf.org/2007/opf" version="3.0"><metadata xmlns:dc="http://purl.org/dc/elements/1.1/">
          <dc:title id="t1">The Fellowship</dc:title><meta refines="#t1" property="title-type">main</meta>
          <dc:creator id="c1">J. R. R. Tolkien</dc:creator><meta refines="#c1" property="role" scheme="marc:relators">aut</meta>
          <dc:creator id="c2">Someone Else</dc:creator><meta refines="#c2" property="role" scheme="marc:relators">ill</meta>
          <meta property="belongs-to-collection" id="s1">The Lord of the Rings</meta>
          <meta refines="#s1" property="collection-type">series</meta><meta refines="#s1" property="group-position">1</meta>
          <meta property="belongs-to-collection" id="s2">Middle-earth</meta>
          <meta refines="#s2" property="collection-type">series</meta><meta refines="#s2" property="group-position">4.5</meta>
          <meta property="belongs-to-collection" id="s3">Classics Set</meta><meta refines="#s3" property="collection-type">set</meta>
          <dc:identifier>urn:isbn:9780261102354</dc:identifier><dc:language>en</dc:language><dc:date>1954-07-29</dc:date>
          </metadata></package>"##;
        let m = parse_opf(opf);
        assert_eq!(m.title.as_deref(), Some("The Fellowship"));
        assert_eq!(m.authors, vec!["J. R. R. Tolkien"]);
        assert_eq!(m.series, vec![("The Lord of the Rings".into(), Some(1.0)), ("Middle-earth".into(), Some(4.5))]);
        assert_eq!(m.identifiers, vec![("isbn".into(), "9780261102354".into())]);
        assert_eq!(m.pubdate.as_deref(), Some("1954-07-29 00:00:00+00:00"));
    }

    #[test]
    fn pdf_strings() {
        assert_eq!(pdf_string(b"(Hello \\(World\\))").as_deref(), Some("Hello (World)"));
        assert_eq!(pdf_string(b"<FEFF4E09 4F53>").as_deref(), Some("三体"));
        assert_eq!(pdf_string(b"(caf\\351)").as_deref(), Some("café"));
        assert_eq!(pdf_dict_str(b"<< /TitleX (no) /Title (Yes) >>", "Title").as_deref(), Some("Yes"));
    }

    #[test]
    fn author_names() {
        assert_eq!(norm_author("Carroll, Lewis, 1832-1898"), "Lewis Carroll");
        assert_eq!(norm_author("Shelley, Mary"), "Mary Shelley");
        assert_eq!(norm_author("Mark Twain (1835-1910)"), "Mark Twain");
        assert_eq!(norm_author("(唐)陸德明撰"), "(唐)陸德明撰");
        assert_eq!(norm_author("Jane Austen"), "Jane Austen");
    }

    #[test]
    fn finalize_prefers() {
        let m = Meta { title: Some("Microsoft Word - draft.doc".into()), authors: vec!["admin".into()], ..Default::default() };
        let f = finalize("PDF", "刘慈欣 - 球状闪电", m);
        assert_eq!(f.title.as_deref(), Some("球状闪电"));
        assert_eq!(f.authors, vec!["刘慈欣"]);
        let m = Meta { title: Some("Real Title".into()), authors: vec!["A B".into()], ..Default::default() };
        let f = finalize("EPUB", "scan0001", m);
        assert_eq!(f.title.as_deref(), Some("Real Title"));
        assert_eq!(f.authors, vec!["A B"]);
        let f = finalize("PDF", "scan0001", Meta { title: Some("Good PDF Title".into()), ..Default::default() });
        assert_eq!(f.title.as_deref(), Some("Good PDF Title"));
        let f = finalize("PDF", "little-nemo-1905-1914", Meta { title: Some("Little Nemo".into()), ..Default::default() });
        assert_eq!(f.title.as_deref(), Some("Little Nemo"));
        let f = finalize("PDF", "Little Nemo in Slumberland", Meta { title: Some("scan".into()), ..Default::default() });
        assert_eq!(f.title.as_deref(), Some("Little Nemo in Slumberland"));
    }
}
