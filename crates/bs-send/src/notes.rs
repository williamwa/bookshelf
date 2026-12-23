//! Notes export (F-306). D12 (myatoms) is unanswered, so per ADR-0018 the
//! feature degrades to export: Markdown (same layout as the notes screen's
//! export) and JSON with a stable, documented schema. [`Exporter`] is the seam
//! a future myatoms push would implement; no myatoms API is assumed here.
//!
//! JSON schema `bookshelf.notes/1`:
//! ```text
//! { schema, app, exported_at (ISO-8601 UTC), count,
//!   books: [{ id (book uuid), library, local_id, title, authors[], isbn|null,
//!             highlights: [{ id, text, note|null, color|null, chapter|null,
//!                            location: { cfi|null, fraction|null },
//!                            created, updated (ISO-8601 UTC|null), link }] }] }
//! ```
//! `link` is `shelfmere://open?book=<uuid>&loc=<percent-encoded cfi>`.

use anyhow::Result;
use serde::{Deserialize, Serialize};
use serde_json::json;

pub const SCHEMA: &str = "bookshelf.notes/1";

/// One book and its highlights, in export order.
#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq)]
pub struct BookNotes {
    /// Book uuid (stable across libraries / devices).
    pub id: String,
    /// Library id the notes belong to.
    pub library: String,
    /// Numeric id inside that library (may change on re-import; informational).
    pub local_id: i64,
    pub title: String,
    pub authors: Vec<String>,
    pub isbn: Option<String>,
    pub highlights: Vec<Highlight>,
}

#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq)]
pub struct Highlight {
    pub id: String,
    pub text: String,
    pub note: String,
    pub color: Option<String>,
    pub chapter: String,
    pub cfi: String,
    pub fraction: Option<f64>,
    /// Unix ms (0 = unknown).
    pub created: i64,
    pub updated: i64,
}

/// What to include and the (already translated) headings.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
#[serde(default)]
pub struct Options {
    pub notes: bool,
    pub chapters: bool,
    pub colors: bool,
    pub dates: bool,
    /// Markdown H1, e.g. "我的笔记".
    pub title: String,
    /// Markdown intro line; `{n}` and `{books}` are replaced.
    pub intro: String,
}

impl Default for Options {
    fn default() -> Self {
        Options { notes: true, chapters: true, colors: false, dates: true, title: "My notes".into(), intro: "Exported from Shelfmere · {n} highlights · {books} books".into() }
    }
}

/// A notes export target. Today: files ([`Markdown`], [`Json`]); later possibly a
/// myatoms push implementing the same trait.
pub trait Exporter {
    /// Short id ("md", "json").
    fn id(&self) -> &'static str;
    /// File extension without the dot.
    fn extension(&self) -> &'static str;
    /// Render `books` at `now_ms` (the export time; passed in so output is reproducible in tests).
    fn render(&self, books: &[BookNotes], o: &Options, now_ms: i64) -> Result<String>;
}

pub struct Markdown;
pub struct Json;

/// Exporter by id.
pub fn exporter(id: &str) -> Option<Box<dyn Exporter + Send + Sync>> {
    match id {
        "md" | "markdown" => Some(Box::new(Markdown)),
        "json" => Some(Box::new(Json)),
        _ => None,
    }
}

/// `shelfmere://open?book=<uuid>&loc=<cfi>` back-link.
pub fn backlink(book: &str, cfi: &str) -> String {
    let mut s = format!("shelfmere://open?book={}", pct(book));
    if !cfi.is_empty() {
        s.push_str("&loc=");
        s.push_str(&pct(cfi));
    }
    s
}

fn pct(s: &str) -> String {
    let mut o = String::with_capacity(s.len());
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || b"-_.~".contains(&b) {
            o.push(b as char);
        } else {
            o.push_str(&format!("%{b:02X}"));
        }
    }
    o
}

/// Unix ms → `YYYY-MM-DDTHH:MM:SSZ` (UTC). `None` for 0 / negative.
pub fn iso(ms: i64) -> Option<String> {
    if ms <= 0 {
        return None;
    }
    let secs = ms / 1000;
    let (days, rem) = (secs.div_euclid(86_400), secs.rem_euclid(86_400));
    // civil-from-days (H. Hinnant)
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + if m <= 2 { 1 } else { 0 };
    Some(format!("{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}Z", rem / 3600, rem % 3600 / 60, rem % 60))
}

fn opt(s: &str) -> Option<&str> {
    let s = s.trim();
    (!s.is_empty()).then_some(s)
}

impl Exporter for Json {
    fn id(&self) -> &'static str {
        "json"
    }
    fn extension(&self) -> &'static str {
        "json"
    }
    /// The JSON schema is fixed: content options don't drop fields (consumers can rely on every key).
    fn render(&self, books: &[BookNotes], _o: &Options, now_ms: i64) -> Result<String> {
        let books: Vec<_> = books
            .iter()
            .map(|b| {
                json!({
                    "id": b.id, "library": b.library, "local_id": b.local_id, "title": b.title, "authors": b.authors, "isbn": b.isbn,
                    "highlights": b.highlights.iter().map(|h| json!({
                        "id": h.id, "text": h.text, "note": opt(&h.note), "color": h.color, "chapter": opt(&h.chapter),
                        "location": { "cfi": opt(&h.cfi), "fraction": h.fraction },
                        "created": iso(h.created), "updated": iso(h.updated.max(h.created)),
                        "link": backlink(&b.id, &h.cfi),
                    })).collect::<Vec<_>>(),
                })
            })
            .collect();
        let count: usize = books.iter().map(|b| b["highlights"].as_array().map_or(0, Vec::len)).sum();
        let v = json!({ "schema": SCHEMA, "app": "Shelfmere", "exported_at": iso(now_ms), "count": count, "books": books });
        Ok(serde_json::to_string_pretty(&v)? + "\n")
    }
}

fn swatch(c: Option<&str>) -> &'static str {
    match c.unwrap_or("yellow") {
        "green" => "🟩",
        "blue" => "🟦",
        "pink" | "red" => "🟥",
        "purple" => "🟪",
        _ => "🟨",
    }
}

impl Exporter for Markdown {
    fn id(&self) -> &'static str {
        "md"
    }
    fn extension(&self) -> &'static str {
        "md"
    }
    /// Same layout as the notes screen's JS export: H1 + intro, `##` per book,
    /// `###` per chapter, quoted highlights, `✎` notes, italic meta line.
    fn render(&self, books: &[BookNotes], o: &Options, _now_ms: i64) -> Result<String> {
        let n: usize = books.iter().map(|b| b.highlights.len()).sum();
        let mut out: Vec<String> = vec![format!("# {}", o.title), String::new(), format!("> {}", o.intro.replace("{n}", &n.to_string()).replace("{books}", &books.len().to_string())), String::new()];
        for b in books {
            out.push(format!("## {}", b.title));
            if !b.authors.is_empty() {
                out.push(format!("*{}*", b.authors.join(" & ")));
            }
            out.push(String::new());
            let mut items: Vec<&Highlight> = b.highlights.iter().collect();
            if o.chapters {
                // stable: keeps reading order within a chapter
                items.sort_by(|a, b| a.fraction.unwrap_or(0.0).partial_cmp(&b.fraction.unwrap_or(0.0)).unwrap_or(std::cmp::Ordering::Equal));
            }
            let mut ch: Option<&str> = None;
            for h in items {
                if o.chapters && ch != Some(h.chapter.as_str()) {
                    ch = Some(h.chapter.as_str());
                    if let Some(c) = opt(&h.chapter) {
                        out.push(format!("### {c}"));
                        out.push(String::new());
                    }
                }
                let text = h.text.trim().replace('\n', "\n> ");
                out.push(if o.colors { format!("> {} {text}", swatch(h.color.as_deref())) } else { format!("> {text}") });
                if o.notes && !h.note.trim().is_empty() {
                    out.push(String::new());
                    out.push(format!("✎ {}", h.note.trim()));
                }
                let mut meta: Vec<String> = Vec::new();
                if !o.chapters {
                    meta.extend(opt(&h.chapter).map(str::to_string));
                }
                if o.dates {
                    meta.extend(iso(h.created).map(|s| s[..10].to_string()));
                }
                if !meta.is_empty() {
                    out.push(String::new());
                    out.push(format!("*{}*", meta.join(" · ")));
                }
                out.push(String::new());
            }
        }
        Ok(out.join("\n").trim_end().to_string() + "\n")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> Vec<BookNotes> {
        vec![
            BookNotes {
                id: "0b1c-uuid".into(),
                library: "lib1".into(),
                local_id: 7,
                title: "三体".into(),
                authors: vec!["刘慈欣".into()],
                isbn: Some("9787536692930".into()),
                highlights: vec![
                    Highlight { id: "h2".into(), text: "给岁月以文明".into(), note: "".into(), color: Some("blue".into()), chapter: "第二章".into(), cfi: "epubcfi(/6/8!/4/2,/1:0,/1:6)".into(), fraction: Some(0.2), created: 1_700_000_100_000, updated: 0 },
                    Highlight { id: "h1".into(), text: "弱小和无知不是生存的障碍".into(), note: "傲慢才是".into(), color: Some("yellow".into()), chapter: "第一章".into(), cfi: "epubcfi(/6/4!/4/2/1:0)".into(), fraction: Some(0.1), created: 1_700_000_000_000, updated: 1_700_000_500_000 },
                ],
            },
            BookNotes { id: "u2".into(), library: "lib1".into(), local_id: 9, title: "Walden".into(), authors: vec![], isbn: None, highlights: vec![Highlight { id: "h3".into(), text: "Simplify, simplify.".into(), ..Default::default() }] },
        ]
    }

    #[test]
    fn iso_and_links() {
        assert_eq!(iso(0), None);
        assert_eq!(iso(1_700_000_000_000).as_deref(), Some("2023-11-14T22:13:20Z"));
        assert_eq!(iso(951_782_400_000).as_deref(), Some("2000-02-29T00:00:00Z"));
        assert_eq!(backlink("u-1", "epubcfi(/6/4!/4:0)"), "shelfmere://open?book=u-1&loc=epubcfi%28%2F6%2F4%21%2F4%3A0%29");
        assert_eq!(backlink("u-1", ""), "shelfmere://open?book=u-1");
        assert!(exporter("md").is_some() && exporter("json").is_some() && exporter("myatoms").is_none());
    }

    #[test]
    fn json_schema_is_stable() {
        let s = Json.render(&sample(), &Options::default(), 1_700_000_000_000).unwrap();
        let v: serde_json::Value = serde_json::from_str(&s).unwrap();
        assert_eq!(v["schema"], SCHEMA);
        assert_eq!(v["app"], "Shelfmere");
        assert_eq!(v["exported_at"], "2023-11-14T22:13:20Z");
        assert_eq!(v["count"], 3);
        let keys = |o: &serde_json::Value| o.as_object().unwrap().keys().cloned().collect::<Vec<_>>().join(",");
        assert_eq!(keys(&v), "app,books,count,exported_at,schema");
        let b = &v["books"][0];
        assert_eq!(keys(b), "authors,highlights,id,isbn,library,local_id,title");
        assert_eq!((b["id"].as_str(), b["isbn"].as_str(), b["local_id"].as_i64()), (Some("0b1c-uuid"), Some("9787536692930"), Some(7)));
        let h = &b["highlights"][1];
        assert_eq!(keys(h), "chapter,color,created,id,link,location,note,text,updated");
        assert_eq!(keys(&h["location"]), "cfi,fraction");
        assert_eq!(h["note"], "傲慢才是");
        assert_eq!(h["location"]["cfi"], "epubcfi(/6/4!/4/2/1:0)");
        assert_eq!(h["updated"], "2023-11-14T22:21:40Z");
        assert!(h["link"].as_str().unwrap().starts_with("shelfmere://open?book=0b1c-uuid&loc=epubcfi%28"));
        // empty values are null, not "" — and every key is still present
        let e = &v["books"][1]["highlights"][0];
        assert_eq!((e["note"].is_null(), e["chapter"].is_null(), e["color"].is_null(), e["created"].is_null(), e["location"]["cfi"].is_null()), (true, true, true, true, true));
        assert!(v["books"][1]["isbn"].is_null());
    }

    #[test]
    fn markdown_snapshot() {
        let o = Options { title: "我的笔记".into(), intro: "导出自 Shelfmere · {n} 条高亮 · {books} 本书".into(), ..Default::default() };
        let s = Markdown.render(&sample(), &o, 0).unwrap();
        let want = "# 我的笔记

> 导出自 Shelfmere · 3 条高亮 · 2 本书

## 三体
*刘慈欣*

### 第一章

> 弱小和无知不是生存的障碍

✎ 傲慢才是

*2023-11-14*

### 第二章

> 给岁月以文明

*2023-11-14*

## Walden

> Simplify, simplify.
";
        assert_eq!(s, want);
        let s = Markdown.render(&sample()[..1], &Options { chapters: false, colors: true, notes: false, dates: false, ..o }, 0).unwrap();
        assert!(s.contains("> 🟦 给岁月以文明\n\n*第二章*"), "{s}");
        assert!(!s.contains("✎"));
    }
}
