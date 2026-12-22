//! Minimal EPUB → plain text for indexing (spine order, tags stripped).
//! Spike quality: good enough for body-search benchmarks, not a renderer.
//!
//! [`normalize_cjk_spacing`] cleans extracted text before indexing: OCR text
//! layers of scanned CJK PDFs put a space between every character
//! ("被 遗 忘 的"), which defeats word segmentation (M0 report §4.3).

use anyhow::{Context, Result};
use std::io::Read;
use std::path::Path;

fn attr<'a>(tag: &'a str, name: &str) -> Option<&'a str> {
    let mut rest = tag;
    while let Some(i) = rest.find(name) {
        let before_ok = i == 0 || rest.as_bytes()[i - 1].is_ascii_whitespace();
        let after = &rest[i + name.len()..];
        let after_t = after.trim_start();
        if before_ok && after_t.starts_with('=') {
            let v = after_t[1..].trim_start();
            let q = v.chars().next()?;
            if q == '"' || q == '\'' {
                let end = v[1..].find(q)?;
                return Some(&v[1..1 + end]);
            }
        }
        rest = &rest[i + name.len()..];
    }
    None
}

fn tags<'a>(xml: &'a str, name: &'a str) -> impl Iterator<Item = &'a str> + 'a {
    let open = format!("<{name}");
    let mut pos = 0;
    std::iter::from_fn(move || loop {
        let i = xml[pos..].find(&open)? + pos;
        let j = xml[i..].find('>')? + i;
        pos = j + 1;
        let next = xml.as_bytes().get(i + open.len()).copied().unwrap_or(b' ');
        if next.is_ascii_whitespace() || next == b'/' || next == b'>' {
            return Some(&xml[i..=j]);
        }
    })
}

fn decode_entity(e: &str) -> Option<char> {
    Some(match e {
        "amp" => '&',
        "lt" => '<',
        "gt" => '>',
        "quot" => '"',
        "apos" => '\'',
        "nbsp" => ' ',
        "mdash" => '—',
        "ndash" => '–',
        "hellip" => '…',
        _ if e.starts_with("#x") || e.starts_with("#X") => char::from_u32(u32::from_str_radix(&e[2..], 16).ok()?)?,
        _ if e.starts_with('#') => char::from_u32(e[1..].parse().ok()?)?,
        _ => return None,
    })
}

/// Strip markup from (X)HTML, keeping paragraph breaks.
pub fn html_to_text(html: &str, out: &mut String) {
    let body = html.find("<body").map(|i| &html[i..]).unwrap_or(html);
    let mut chars = body.char_indices().peekable();
    let mut skip_until: Option<&str> = None;
    while let Some((i, c)) = chars.next() {
        if c == '<' {
            let end = body[i..].find('>').map(|j| i + j).unwrap_or(body.len() - 1);
            let tag = &body[i + 1..end];
            let lname: String = tag.trim_start_matches('/').chars().take_while(|c| c.is_ascii_alphanumeric()).collect::<String>().to_ascii_lowercase();
            if let Some(stop) = skip_until {
                if tag.starts_with('/') && lname == stop {
                    skip_until = None;
                }
            } else if !tag.starts_with('/') && (lname == "script" || lname == "style") && !tag.ends_with('/') {
                skip_until = Some(if lname == "script" { "script" } else { "style" });
            } else if matches!(lname.as_str(), "p" | "div" | "br" | "h1" | "h2" | "h3" | "h4" | "h5" | "h6" | "li" | "tr" | "blockquote" | "section")
                && !out.ends_with('\n')
            {
                out.push('\n');
            }
            while let Some(&(k, _)) = chars.peek() {
                if k > end {
                    break;
                }
                chars.next();
            }
            continue;
        }
        if skip_until.is_some() {
            continue;
        }
        if c == '&' {
            if let Some(semi) = body[i..].find(';').filter(|&s| s <= 10) {
                if let Some(ch) = decode_entity(&body[i + 1..i + semi]) {
                    out.push(ch);
                    for _ in 0..semi {
                        chars.next();
                    }
                    continue;
                }
            }
        }
        if c.is_whitespace() {
            if !out.ends_with(|x: char| x.is_whitespace()) {
                out.push(' ');
            }
        } else {
            out.push(c);
        }
    }
}

/// Extract the text of an EPUB in spine order.
pub fn epub_text(path: &Path) -> Result<String> {
    let f = std::fs::File::open(path)?;
    let mut z = zip::ZipArchive::new(f).with_context(|| format!("zip {}", path.display()))?;
    let mut read = |name: &str| -> Result<String> {
        let mut e = z.by_name(name).with_context(|| format!("missing {name}"))?;
        anyhow::ensure!(e.size() < 64 << 20, "entry too large: {name}");
        let mut s = String::new();
        e.read_to_string(&mut s)?;
        Ok(s)
    };
    let container = read("META-INF/container.xml")?;
    let opf_path = tags(&container, "rootfile").find_map(|t| attr(t, "full-path")).context("no rootfile")?.to_string();
    let opf = read(&opf_path)?;
    let base = opf_path.rfind('/').map(|i| &opf_path[..=i]).unwrap_or("");
    let manifest: std::collections::HashMap<&str, &str> =
        tags(&opf, "item").filter_map(|t| Some((attr(t, "id")?, attr(t, "href")?))).collect();
    let mut out = String::new();
    for idref in tags(&opf, "itemref").filter_map(|t| attr(t, "idref")) {
        let Some(href) = manifest.get(idref) else { continue };
        let href = href.split('#').next().unwrap_or(href);
        let href = href.replace("%20", " ");
        if let Ok(html) = read(&format!("{base}{href}")) {
            html_to_text(&html, &mut out);
            out.push('\n');
        }
    }
    Ok(out)
}

/// Characters that are written without spaces between them: Han, kana,
/// CJK punctuation, fullwidth forms. Hangul is *not* included (Korean uses
/// spaces between words).
pub fn is_cjk(c: char) -> bool {
    matches!(c as u32,
        0x3001..=0x303F      // CJK symbols & punctuation (not U+3000, the ideographic space)
        | 0x3040..=0x30FF    // hiragana, katakana
        | 0x31F0..=0x31FF    // katakana phonetic extensions
        | 0x3400..=0x4DBF    // ext A
        | 0x4E00..=0x9FFF    // unified ideographs
        | 0xF900..=0xFAFF    // compatibility ideographs
        | 0xFE30..=0xFE4F    // CJK compatibility forms (vertical punctuation)
        | 0xFF01..=0xFF60    // fullwidth ASCII variants and punctuation
        | 0xFF61..=0xFF9F    // halfwidth katakana
        | 0x20000..=0x3FFFF) // ext B.. (SIP, TIP)
}

/// Remove the whitespace OCR (and some PDF producers) put between CJK
/// characters, so "被 遗 忘 的 图 书 馆" indexes like "被遗忘的图书馆".
///
/// A whitespace run is dropped only when both neighbours are [`is_cjk`] and
/// the run holds horizontal space (space, tab, NBSP, U+3000) plus at most one
/// line break — a single line break inside CJK text is a layout artefact,
/// a blank line or a page break (form feed) is kept. Latin, digits and Hangul
/// keep their spaces. Borrowed when nothing changes.
pub fn normalize_cjk_spacing(s: &str) -> std::borrow::Cow<'_, str> {
    let horizontal = |c: char| matches!(c, ' ' | '\t' | '\u{a0}' | '\u{3000}');
    let droppable = |run: &str| {
        let nl = run.chars().filter(|&c| c == '\n').count();
        nl <= 1 && run.chars().all(|c| horizontal(c) || c == '\n' || c == '\r') && run.chars().filter(|&c| c == '\r').count() <= 1
    };
    let mut out: Option<String> = None;
    let mut prev: Option<char> = None;
    let mut it = s.char_indices().peekable();
    while let Some((i, c)) = it.next() {
        if c.is_whitespace() && prev.is_some_and(is_cjk) {
            // the whole whitespace run and what follows it
            let mut end = i + c.len_utf8();
            while let Some(&(j, d)) = it.peek() {
                if !d.is_whitespace() {
                    break;
                }
                end = j + d.len_utf8();
                it.next();
            }
            let next = s[end..].chars().next();
            if next.is_some_and(is_cjk) && droppable(&s[i..end]) {
                out.get_or_insert_with(|| s[..i].to_string());
            } else if let Some(o) = out.as_mut() {
                o.push_str(&s[i..end]);
            }
            prev = Some(' ');
            continue;
        }
        if let Some(o) = out.as_mut() {
            o.push(c);
        }
        prev = Some(c);
    }
    match out {
        Some(o) => std::borrow::Cow::Owned(o),
        None => std::borrow::Cow::Borrowed(s),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn cjk_spacing() {
        let n = |s: &str| normalize_cjk_spacing(s).into_owned();
        assert_eq!(n("被 遗 忘 的 图 书 馆"), "被遗忘的图书馆");
        assert_eq!(n("孫\u{3000}悟\t空 ， 齊 天"), "孫悟空，齊天");
        // one line break inside a sentence is layout; a blank line / page break is structure
        assert_eq!(n("图 书\n馆"), "图书馆");
        assert_eq!(n("图 书\r\n馆"), "图书馆");
        assert_eq!(n("第一段\n\n第二段"), "第一段\n\n第二段");
        assert_eq!(n("页一\u{c}页二"), "页一\u{c}页二");
        // Latin, digits, Hangul and mixed boundaries keep their spaces
        assert_eq!(n("the luminous map"), "the luminous map");
        assert_eq!(n("第 3 章 Alice 在 洞 里"), "第 3 章 Alice 在洞里");
        assert_eq!(n("한국 어 문장"), "한국 어 문장");
        assert_eq!(n("ひ ら が な カ タ カ ナ"), "ひらがなカタカナ");
        assert!(matches!(normalize_cjk_spacing("no change 不变"), std::borrow::Cow::Borrowed(_)));
    }
    #[test]
    fn strips() {
        let mut s = String::new();
        html_to_text("<html><head><style>p{}</style></head><body><p>a &amp; b</p><p>c&#x4E2D;</p><script>x</script></body>", &mut s);
        assert_eq!(s.trim(), "a & b\nc中");
    }
    #[test]
    fn attrs() {
        assert_eq!(attr(r#"<item id="x" href='a b.html'/>"#, "href"), Some("a b.html"));
        assert_eq!(attr(r#"<item xid="x" id="y"/>"#, "id"), Some("y"));
    }
}
