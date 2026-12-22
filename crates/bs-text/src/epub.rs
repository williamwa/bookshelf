//! A plain-text book as an in-memory EPUB 3 for the reader: one XHTML file
//! per section (spine order = section order), nested nav for the TOC.
//! The output is deterministic for the same input (fixed zip timestamps,
//! fixed modified date) so reading positions (CFIs) stay valid.

use std::io::{Cursor, Write};

use anyhow::Result;
use zip::write::SimpleFileOptions;

use crate::chapters::Section;

pub struct Meta<'a> {
    pub title: &'a str,
    pub authors: &'a [String],
    pub lang: &'a str,
    /// Book uuid (any stable string).
    pub id: &'a str,
}

pub(crate) fn esc(s: &str, out: &mut String) {
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            // not allowed in XML 1.0
            '\u{0}'..='\u{8}' | '\u{b}' | '\u{c}' | '\u{e}'..='\u{1f}' | '\u{fffe}' | '\u{ffff}' => {}
            c => out.push(c),
        }
    }
}

fn e(s: &str) -> String {
    let mut o = String::with_capacity(s.len() + 8);
    esc(s, &mut o);
    o
}

const CSS: &str = "body{margin:0 4%;line-height:1.8}\nh1,h2{text-align:center;margin:1.5em 0 1em;line-height:1.4}\nh1{font-size:1.5em}\nh2{font-size:1.25em}\np{margin:0 0 .4em;text-indent:2em}\n:lang(en) p{text-indent:1.5em}\n";

fn section_xhtml(text: &str, s: &Section, lang: &str) -> String {
    let body = &text[s.body..s.end];
    let mut x = String::with_capacity(body.len() + body.len() / 8 + 512);
    x.push_str("<?xml version=\"1.0\" encoding=\"utf-8\"?>\n<!DOCTYPE html>\n<html xmlns=\"http://www.w3.org/1999/xhtml\" xmlns:epub=\"http://www.idpf.org/2007/ops\" lang=\"");
    x.push_str(lang);
    x.push_str("\" xml:lang=\"");
    x.push_str(lang);
    x.push_str("\"><head><meta charset=\"utf-8\"/><title>");
    esc(&s.title, &mut x);
    x.push_str("</title><link rel=\"stylesheet\" type=\"text/css\" href=\"style.css\"/></head><body><section>\n");
    if s.heading {
        let h = if s.level == 0 { "h1" } else { "h2" };
        x.push_str(&format!("<{h}>"));
        esc(&s.title, &mut x);
        x.push_str(&format!("</{h}>\n"));
    }
    for l in body.lines() {
        let l = l.trim_matches(|c: char| c.is_whitespace() || c == '\u{3000}');
        if l.is_empty() {
            continue;
        }
        x.push_str("<p>");
        esc(l, &mut x);
        x.push_str("</p>\n");
    }
    x.push_str("</section></body></html>\n");
    x
}

fn nav(secs: &[Section], lang: &str, title: &str) -> String {
    let mut x = format!("<?xml version=\"1.0\" encoding=\"utf-8\"?>\n<!DOCTYPE html>\n<html xmlns=\"http://www.w3.org/1999/xhtml\" xmlns:epub=\"http://www.idpf.org/2007/ops\" lang=\"{lang}\" xml:lang=\"{lang}\"><head><meta charset=\"utf-8\"/><title>{}</title></head><body><nav epub:type=\"toc\" id=\"toc\"><ol>\n", e(title));
    // level-0 entries open a nested list for the chapters after them
    let mut open = false;
    for (i, s) in secs.iter().enumerate() {
        let a = format!("<a href=\"{}\">{}</a>", file(i), e(&s.title));
        if s.level == 0 {
            if open {
                x.push_str("</ol></li>\n");
            }
            x.push_str(&format!("<li>{a}<ol>\n"));
            open = true;
        } else {
            x.push_str(&format!("<li>{a}</li>\n"));
        }
    }
    if open {
        x.push_str("</ol></li>\n");
    }
    // an empty <ol> is invalid: volumes without chapters
    let x = x.replace("<ol>\n</ol>", "");
    x + "</ol></nav></body></html>\n"
}

fn file(i: usize) -> String {
    format!("s{:04}.xhtml", i + 1)
}

fn opf(secs: &[Section], m: &Meta) -> String {
    let mut x = String::from("<?xml version=\"1.0\" encoding=\"utf-8\"?>\n<package xmlns=\"http://www.idpf.org/2007/opf\" version=\"3.0\" unique-identifier=\"id\">\n<metadata xmlns:dc=\"http://purl.org/dc/elements/1.1/\">\n");
    x.push_str(&format!("<dc:identifier id=\"id\">urn:bookshelf:{}</dc:identifier>\n<dc:title>{}</dc:title>\n<dc:language>{}</dc:language>\n", e(m.id), e(m.title), e(m.lang)));
    for a in m.authors {
        x.push_str(&format!("<dc:creator>{}</dc:creator>\n", e(a)));
    }
    x.push_str("<meta property=\"dcterms:modified\">2000-01-01T00:00:00Z</meta>\n</metadata>\n<manifest>\n<item id=\"nav\" href=\"nav.xhtml\" media-type=\"application/xhtml+xml\" properties=\"nav\"/>\n<item id=\"css\" href=\"style.css\" media-type=\"text/css\"/>\n");
    for i in 0..secs.len() {
        x.push_str(&format!("<item id=\"s{}\" href=\"{}\" media-type=\"application/xhtml+xml\"/>\n", i + 1, file(i)));
    }
    x.push_str("</manifest>\n<spine>\n");
    for i in 0..secs.len() {
        x.push_str(&format!("<itemref idref=\"s{}\"/>\n", i + 1));
    }
    x.push_str("</spine>\n</package>\n");
    x
}

/// Build the EPUB.
pub fn build(text: &str, secs: &[Section], m: &Meta) -> Result<Vec<u8>> {
    let mut z = zip::ZipWriter::new(Cursor::new(Vec::with_capacity(text.len() + text.len() / 6 + 4096)));
    let o = SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored).last_modified_time(zip::DateTime::default());
    z.start_file("mimetype", o)?;
    z.write_all(b"application/epub+zip")?;
    z.start_file("META-INF/container.xml", o)?;
    z.write_all(b"<?xml version=\"1.0\" encoding=\"utf-8\"?>\n<container version=\"1.0\" xmlns=\"urn:oasis:names:tc:opendocument:xmlns:container\"><rootfiles><rootfile full-path=\"OEBPS/content.opf\" media-type=\"application/oebps-package+xml\"/></rootfiles></container>\n")?;
    z.start_file("OEBPS/content.opf", o)?;
    z.write_all(opf(secs, m).as_bytes())?;
    z.start_file("OEBPS/nav.xhtml", o)?;
    z.write_all(nav(secs, m.lang, m.title).as_bytes())?;
    z.start_file("OEBPS/style.css", o)?;
    z.write_all(CSS.as_bytes())?;
    for (i, s) in secs.iter().enumerate() {
        z.start_file(format!("OEBPS/{}", file(i)), o)?;
        z.write_all(section_xhtml(text, s, m.lang).as_bytes())?;
    }
    Ok(z.finish()?.into_inner())
}
