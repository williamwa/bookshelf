use super::*;
use crate::builder::{build, BookRec};
use crate::folder::fmt_unix;
use std::path::PathBuf;

const NOW: i64 = 1_790_000_000; // 2026-09-21
const DAY: i64 = 86_400;

struct S {
    title: &'static str,
    authors: &'static [&'static str],
    tags: &'static [&'static str],
    series: Option<&'static str>,
    publisher: Option<&'static str>,
    lang: &'static [&'static str],
    rating: u8,
    fmts: &'static [&'static str],
    added_days_ago: i64,
    pubdate: &'static str,
    cover: bool,
}

fn s(title: &'static str) -> S {
    S {
        title,
        authors: &["Someone"],
        tags: &[],
        series: None,
        publisher: Some("Pub"),
        lang: &[],
        rating: 0,
        fmts: &["EPUB"],
        added_days_ago: 400,
        pubdate: "",
        cover: true,
    }
}

/// Synthetic library: row r = id r+1, uuid `u<id>`.
fn lib() -> Library {
    let books = vec![
        S { authors: &["刘慈欣"], tags: &["科幻"], series: Some("三体"), lang: &["zho"], rating: 10, added_days_ago: 3, pubdate: "2008-01-01 00:00:00+00:00", ..s("三体") },
        S { authors: &["Isaac Asimov"], tags: &["Sci-Fi", "Classic"], series: Some("Foundation"), lang: &["eng"], rating: 8, fmts: &["EPUB", "PDF"], pubdate: "1951-06-01 00:00:00+00:00", ..s("Foundation") },
        S { authors: &["Jane Austen"], tags: &["Classic", "Romance"], lang: &["eng"], rating: 6, fmts: &["AZW3"], added_days_ago: 20, pubdate: "1813-01-28 00:00:00+00:00", cover: false, ..s("Pride and Prejudice") },
        S { authors: &[], publisher: None, fmts: &["PDF"], added_days_ago: 1, cover: false, ..s("scan_0001") },
        S { authors: &["J. R. R. Tolkien"], tags: &["Fantasy"], lang: &["en"], rating: 10, pubdate: "1954-07-29 00:00:00+00:00", ..s("The Lord of the Rings") },
        S { authors: &["Unknown"], tags: &[], publisher: None, lang: &["ja"], fmts: &["TXT"], added_days_ago: 90, ..s("吾輩は猫である") },
    ];
    let recs = books
        .into_iter()
        .enumerate()
        .map(|(i, b)| BookRec {
            id: i as i64 + 1,
            uuid: format!("u{}", i + 1),
            title: b.title.into(),
            sort: b.title.into(),
            authors: b.authors.iter().map(|a| (a.to_string(), String::new())).collect(),
            tags: b.tags.iter().map(|t| t.to_string()).collect(),
            series: b.series.map(|x| (x.to_string(), 1.0)),
            publisher: b.publisher.map(String::from),
            languages: b.lang.iter().map(|l| l.to_string()).collect(),
            rating: b.rating,
            files: b.fmts.iter().map(|f| (f.to_string(), PathBuf::from("/x"), 1)).collect(),
            timestamp: fmt_unix(NOW - b.added_days_ago * DAY),
            pubdate: b.pubdate.into(),
            last_modified: fmt_unix(NOW - b.added_days_ago * DAY),
            cover: b.cover.then(|| PathBuf::from("/x/cover.jpg")),
            ..Default::default()
        })
        .collect();
    build(PathBuf::from("/x"), PathBuf::new(), recs)
}

fn ids(l: &Library, q: &str) -> Vec<i64> {
    ids_ctx(l, q, &Ctx { now_unix: NOW, reading: None })
}

fn ids_ctx(l: &Library, q: &str, ctx: &Ctx) -> Vec<i64> {
    let p = parse(q).unwrap_or_else(|e| panic!("{q}: {e}"));
    l.query_rows(&p, ctx).into_iter().map(|r| l.ids[r as usize]).collect()
}

#[test]
fn parser_structure() {
    assert_eq!(parse("").unwrap().root, Node::All);
    assert!(parse("a b").unwrap().simple);
    assert!(parse("a -b").unwrap().simple);
    assert!(!parse("a OR b").unwrap().simple);
    assert!(!parse("added:<30d").unwrap().simple);
    assert!(matches!(parse("a OR b c").unwrap().root, Node::Or(ref v) if v.len() == 2 && matches!(v[1], Node::And(_))));
    assert!(matches!(parse("NOT (a | b)").unwrap().root, Node::Not(_)));
    assert!(matches!(parse("-(a b)").unwrap().root, Node::Not(_)));
    // lower-case words are text, not operators
    assert!(parse("war and peace").unwrap().simple);
    // phrases keep their spaces and parentheses
    match parse(r#"title:"a (b) c""#).unwrap().root {
        Node::Leaf(Leaf::Clause(c)) => assert_eq!(c.text, "a (b) c"),
        n => panic!("{n:?}"),
    }
    // a hyphen inside a word is not negation
    match parse("tag:sci-fi").unwrap().root {
        Node::Leaf(Leaf::Clause(c)) => assert_eq!(c.text, "sci-fi"),
        n => panic!("{n:?}"),
    }
}

#[test]
fn parser_errors() {
    for q in ["(a", "a)", "a OR", "OR a", "NOT", "a (b OR", "added:yesterdayish", "status:maybe", "rating:x..y"] {
        assert!(parse(q).is_err(), "{q} should fail");
    }
    // the main search box falls back to plain search instead
    let l = lib();
    assert!(l.search_tiers_ctx("(foundation", &Ctx::default()).is_some());
}

#[test]
fn dates_parse() {
    assert_eq!(parse_date("2024"), Some(DateSpec::Abs(enc(2024, 1, 1), enc(2025, 1, 1))));
    assert_eq!(parse_date(">=2024-03"), Some(DateSpec::Abs(enc(2024, 3, 1), i64::MAX)));
    assert_eq!(parse_date("<2024-12-31"), Some(DateSpec::Abs(i64::MIN, enc(2024, 12, 31))));
    assert_eq!(parse_date("1900..1950"), Some(DateSpec::Abs(enc(1900, 1, 1), enc(1951, 1, 1))));
    assert_eq!(parse_date("<30d"), Some(DateSpec::Age { secs: 30 * DAY, newer: true }));
    assert_eq!(parse_date(">1y"), Some(DateSpec::Age { secs: 365 * DAY, newer: false }));
    assert_eq!(parse_date("2024-13"), None);
    // month and day roll-over keep ordering
    assert_eq!(enc(2024, 12, 32), enc(2025, 1, 1));
    assert_eq!(enc(2024, 13, 1), enc(2025, 1, 1));
}

#[test]
fn boolean_evaluation() {
    let l = lib();
    assert_eq!(ids(&l, "tag:classic"), vec![2, 3]);
    assert_eq!(ids(&l, "tag:classic OR tag:fantasy"), vec![2, 3, 5]);
    assert_eq!(ids(&l, "tag:classic AND NOT author:austen"), vec![2]);
    assert_eq!(ids(&l, "(tag:fantasy | tag:科幻) rating:5"), vec![1, 5]);
    assert_eq!(ids(&l, "-(tag:classic OR tag:fantasy) format:epub"), vec![1]);
    assert_eq!(ids(&l, "rating:3..4"), vec![2, 3]);
    assert_eq!(ids(&l, "rating:4.5.."), vec![1, 5]);
    // pinyin still works inside an expression
    assert_eq!(ids(&l, "santi OR austen"), vec![1, 3]);
    // simple queries give the same tiers as the instant search
    let ctx = Ctx::default();
    assert_eq!(l.search_tiers_ctx("found -pdf", &ctx), l.search_tiers("found -pdf"));
}

#[test]
fn or_keeps_best_tier() {
    let l = lib();
    let t = l.query_tiers(&parse("ound OR foundation").unwrap(), &Ctx::default()).unwrap();
    assert_eq!(t[1], PREFIX);
    let t = l.query_tiers(&parse("ound AND foundation").unwrap(), &Ctx::default()).unwrap();
    assert_eq!(t[1], search::SUBSTR);
}

#[test]
fn languages() {
    let l = lib();
    assert_eq!(ids(&l, "lang:en"), vec![2, 3, 5]);
    assert_eq!(ids(&l, "language:eng"), vec![2, 3, 5]);
    assert_eq!(ids(&l, "lang:中文"), vec![1]);
    assert_eq!(ids(&l, "lang:jpn OR lang:zh"), vec![1, 6]);
    assert_eq!(ids(&l, "lang:false"), vec![4]);
}

#[test]
fn date_ranges() {
    let l = lib();
    assert_eq!(ids(&l, "added:<30d"), vec![1, 3, 4]);
    assert_eq!(ids(&l, "added:<1w"), vec![1, 4]);
    assert_eq!(ids(&l, "added:>60d"), vec![2, 5, 6]);
    assert_eq!(ids(&l, "added:today"), Vec::<i64>::new());
    assert_eq!(ids(&l, "pubdate:<1900"), vec![3]);
    assert_eq!(ids(&l, "pubdate:1950..1960"), vec![2, 5]);
    assert_eq!(ids(&l, "pubdate:>=2000"), vec![1]);
    assert_eq!(ids(&l, "published:1954-07"), vec![5]);
    assert_eq!(ids(&l, "pubdate:false"), vec![4, 6]);
    // an unknown pubdate never matches an open range
    assert_eq!(ids(&l, "pubdate:<3000"), vec![1, 2, 3, 5]);
    let added_2026 = ids(&l, "added:2026");
    assert!(added_2026.contains(&1) && !added_2026.contains(&2));
}

#[test]
fn has_fields_and_cover() {
    let l = lib();
    assert_eq!(ids(&l, "cover:false"), vec![3, 4]);
    assert_eq!(ids(&l, "author:false"), vec![4]);
    assert_eq!(ids(&l, "series:true"), vec![1, 2]);
    assert_eq!(ids(&l, "publisher:false"), vec![4, 6]);
    assert_eq!(ids(&l, "tag:false AND publisher:false"), vec![4, 6]);
    // the built-in "no metadata" shelf
    assert_eq!(ids(&l, "author:false OR author:=unknown OR (tags:false AND publisher:false)"), vec![4, 6]);
}

#[test]
fn reading_status() {
    let l = lib();
    let mut m = HashMap::new();
    m.insert("u1".to_string(), ReadState { status: Some("reading".into()), fraction: 0.3 });
    m.insert("u2".to_string(), ReadState { status: Some("done".into()), fraction: 1.0 });
    m.insert("u3".to_string(), ReadState { status: Some("want".into()), fraction: 0.0 });
    m.insert("u5".to_string(), ReadState { status: None, fraction: 0.5 });
    let ctx = Ctx { now_unix: NOW, reading: Some(&m) };
    assert!(parse("status:reading").unwrap().needs_status());
    assert_eq!(ids_ctx(&l, "status:reading", &ctx), vec![1, 5]);
    assert_eq!(ids_ctx(&l, "status:done", &ctx), vec![2]);
    assert_eq!(ids_ctx(&l, "status:want", &ctx), vec![3]);
    assert_eq!(ids_ctx(&l, "status:unread", &ctx), vec![3, 4, 6]);
    assert_eq!(ids_ctx(&l, "status:unread lang:en", &ctx), vec![3]);
    assert_eq!(ids_ctx(&l, "status:none", &ctx), vec![4, 6]);
    // without user data every book is unread
    assert_eq!(ids(&l, "status:unread").len(), 6);
}
