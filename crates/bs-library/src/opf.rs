//! `metadata.opf` sidecar in each book directory (OPF 3 with Calibre-style
//! extras), so the library can be rebuilt from the folder alone and other
//! tools can read it. Written atomically after every metadata change.

use std::fmt::Write as _;
use std::path::Path;

use anyhow::Result;

#[derive(Clone, Debug, Default, serde::Serialize, serde::Deserialize)]
pub struct FileRec {
    pub format: String,
    pub name: String,
    pub size: i64,
    pub sha256: String,
    pub role: String,
}

#[derive(Clone, Debug, Default, serde::Serialize, serde::Deserialize)]
pub struct BookFull {
    pub id: i64,
    pub uuid: String,
    pub short_id: String,
    pub path: String,
    pub title: String,
    pub title_sort: String,
    pub author_sort: String,
    /// (name, sort name)
    pub authors: Vec<(String, String)>,
    pub series: Vec<(String, f64)>,
    pub tags: Vec<String>,
    pub languages: Vec<String>,
    pub identifiers: Vec<(String, String)>,
    pub publisher: Option<String>,
    pub pubdate: Option<String>,
    pub description: Option<String>,
    pub rating: i64,
    pub added_at: i64,
    pub modified_at: i64,
    pub deleted: bool,
    pub trash_path: Option<String>,
    pub files: Vec<FileRec>,
    pub has_cover: bool,
}

fn esc(s: &str) -> String {
    let mut o = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => o.push_str("&amp;"),
            '<' => o.push_str("&lt;"),
            '>' => o.push_str("&gt;"),
            '"' => o.push_str("&quot;"),
            // XML 1.0 forbids most control characters
            c if (c as u32) < 0x20 && !matches!(c, '\t' | '\n' | '\r') => {}
            c => o.push(c),
        }
    }
    o
}

pub fn render(b: &BookFull) -> String {
    let mut s = String::with_capacity(2048);
    s.push_str("<?xml version=\"1.0\" encoding=\"utf-8\"?>\n");
    s.push_str("<package xmlns=\"http://www.idpf.org/2007/opf\" version=\"3.0\" unique-identifier=\"uuid_id\">\n");
    s.push_str("  <metadata xmlns:dc=\"http://purl.org/dc/elements/1.1/\" xmlns:opf=\"http://www.idpf.org/2007/opf\">\n");
    let _ = writeln!(s, "    <dc:identifier id=\"uuid_id\">urn:uuid:{}</dc:identifier>", esc(&b.uuid));
    let _ = writeln!(s, "    <dc:title>{}</dc:title>", esc(&b.title));
    for (i, (a, sort)) in b.authors.iter().enumerate() {
        let _ = writeln!(s, "    <dc:creator id=\"aut{i}\" opf:role=\"aut\" opf:file-as=\"{}\">{}</dc:creator>", esc(sort), esc(a));
        let _ = writeln!(s, "    <meta refines=\"#aut{i}\" property=\"role\" scheme=\"marc:relators\">aut</meta>");
        let _ = writeln!(s, "    <meta refines=\"#aut{i}\" property=\"file-as\">{}</meta>", esc(sort));
    }
    for l in &b.languages {
        let _ = writeln!(s, "    <dc:language>{}</dc:language>", esc(l));
    }
    if let Some(p) = &b.publisher {
        let _ = writeln!(s, "    <dc:publisher>{}</dc:publisher>", esc(p));
    }
    if let Some(d) = &b.pubdate {
        let _ = writeln!(s, "    <dc:date>{}</dc:date>", esc(&d.replace(' ', "T").replace("+00:00", "Z")));
    }
    if let Some(d) = &b.description {
        let _ = writeln!(s, "    <dc:description>{}</dc:description>", esc(d));
    }
    for t in &b.tags {
        let _ = writeln!(s, "    <dc:subject>{}</dc:subject>", esc(t));
    }
    for (k, v) in &b.identifiers {
        let _ = writeln!(s, "    <dc:identifier opf:scheme=\"{}\">{}</dc:identifier>", esc(&k.to_uppercase()), esc(v));
    }
    for (i, (name, idx)) in b.series.iter().enumerate() {
        if i == 0 {
            let _ = writeln!(s, "    <meta name=\"calibre:series\" content=\"{}\"/>", esc(name));
            let _ = writeln!(s, "    <meta name=\"calibre:series_index\" content=\"{idx}\"/>");
        }
        let _ = writeln!(s, "    <meta property=\"belongs-to-collection\" id=\"c{i}\">{}</meta>", esc(name));
        let _ = writeln!(s, "    <meta refines=\"#c{i}\" property=\"collection-type\">series</meta>");
        let _ = writeln!(s, "    <meta refines=\"#c{i}\" property=\"group-position\">{idx}</meta>");
    }
    if b.rating > 0 {
        let _ = writeln!(s, "    <meta name=\"calibre:rating\" content=\"{}\"/>", b.rating);
    }
    let _ = writeln!(s, "    <meta name=\"calibre:title_sort\" content=\"{}\"/>", esc(&b.title_sort));
    let _ = writeln!(s, "    <meta name=\"calibre:author_link_map\" content=\"{{}}\"/>");
    let _ = writeln!(s, "    <meta name=\"bookshelf:added\" content=\"{}\"/>", b.added_at);
    let _ = writeln!(s, "    <meta name=\"bookshelf:modified\" content=\"{}\"/>", b.modified_at);
    for f in &b.files {
        let _ = writeln!(
            s,
            "    <meta name=\"bookshelf:file\" content=\"{}\"/>",
            esc(&serde_json::to_string(f).unwrap_or_default())
        );
    }
    s.push_str("  </metadata>\n  <manifest>\n");
    if b.has_cover {
        s.push_str("    <item id=\"cover\" href=\"cover.jpg\" media-type=\"image/jpeg\" properties=\"cover-image\"/>\n");
    }
    for (i, f) in b.files.iter().enumerate() {
        let _ = writeln!(s, "    <item id=\"f{i}\" href=\"{}\" media-type=\"{}\"/>", esc(&f.name), media_type(&f.format));
    }
    s.push_str("  </manifest>\n</package>\n");
    s
}

pub fn media_type(fmt: &str) -> &'static str {
    match fmt {
        "EPUB" | "KEPUB" => "application/epub+zip",
        "PDF" => "application/pdf",
        "MOBI" | "AZW" | "AZW3" | "PRC" => "application/x-mobipocket-ebook",
        "FB2" => "application/x-fictionbook+xml",
        "CBZ" => "application/vnd.comicbook+zip",
        "TXT" => "text/plain",
        "DJVU" => "image/vnd.djvu",
        _ => "application/octet-stream",
    }
}

pub fn write(dir: &Path, b: &BookFull) -> Result<()> {
    crate::fsx::write_atomic(&dir.join("metadata.opf"), render(b).as_bytes())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn roundtrip_through_parser() {
        let b = BookFull {
            uuid: "0190-x".into(),
            title: "三体 & <Co>".into(),
            authors: vec![("刘慈欣".into(), "刘慈欣".into())],
            series: vec![("地球往事".into(), 1.0), ("Other".into(), 2.5)],
            tags: vec!["科幻".into()],
            identifiers: vec![("isbn".into(), "9787536692930".into())],
            languages: vec!["zh".into()],
            pubdate: Some("2008-01-01 00:00:00+00:00".into()),
            ..Default::default()
        };
        let m = crate::extract::parse_opf(&render(&b));
        assert_eq!(m.title.as_deref(), Some("三体 & <Co>"));
        assert_eq!(m.authors, vec!["刘慈欣"]);
        assert_eq!(m.series, vec![("地球往事".into(), Some(1.0)), ("Other".into(), Some(2.5))]);
        assert_eq!(m.identifiers, vec![("isbn".into(), "9787536692930".into())]);
        assert_eq!(m.pubdate.as_deref(), Some("2008-01-01 00:00:00+00:00"));
        assert_eq!(m.tags, vec!["科幻"]);
    }
}
