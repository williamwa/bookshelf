use super::*;
use crate::{Dict, Library, Links, LoadTimings};

#[derive(Default, Clone)]
pub(crate) struct B {
    pub title: &'static str,
    pub authors: &'static [&'static str],
    pub tags: &'static [&'static str],
    pub series: Option<&'static str>,
    pub publisher: Option<&'static str>,
    /// Calibre scale 0–10
    pub rating: u8,
    pub isbn: Option<&'static str>,
    pub formats: &'static [&'static str],
}

fn t(title: &'static str) -> B {
    B { title, ..B::default() }
}

fn intern(d: &mut Dict, s: &str) -> u32 {
    for i in 0..d.name.len() {
        if d.name.get(i) == s {
            return i as u32;
        }
    }
    d.ids.push(d.name.len() as i64 + 1);
    d.name.push(s);
    d.sort.push(s);
    (d.name.len() - 1) as u32
}

/// An in-memory library from book specs (row = position, id = row + 1).
pub(crate) fn lib(books: &[B]) -> Library {
    let n = books.len();
    let (mut da, mut dt, mut ds, mut dp) = (Dict::default(), Dict::default(), Dict::default(), Dict::default());
    let (mut pa, mut pt) = (vec![], vec![]);
    let mut series = vec![NONE; n];
    let mut publisher = vec![NONE; n];
    let mut format_names: Vec<String> = vec![];
    let mut formats = vec![0u16; n];
    let mut identifiers = vec![];
    let mut title = StrCol::default();
    let mut empty = StrCol::default();
    for (r, b) in books.iter().enumerate() {
        title.push(b.title);
        empty.push("");
        for a in b.authors {
            pa.push((r as u32, intern(&mut da, a)));
        }
        for x in b.tags {
            pt.push((r as u32, intern(&mut dt, x)));
        }
        if let Some(s) = b.series {
            series[r] = intern(&mut ds, s);
        }
        if let Some(p) = b.publisher {
            publisher[r] = intern(&mut dp, p);
        }
        for f in b.formats {
            let i = format_names.iter().position(|x| x == f).unwrap_or_else(|| {
                format_names.push(f.to_string());
                format_names.len() - 1
            });
            formats[r] |= 1 << i;
        }
        if let Some(i) = b.isbn {
            identifiers.push((r as u32, "isbn".to_string(), i.to_string()));
        }
    }
    let mut l = Library {
        root: "/nonexistent".into(),
        db: "/nonexistent/metadata.db".into(),
        ids: (1..=n as i64).collect(),
        sort: empty.clone_col(),
        author_sort: empty.clone_col(),
        path: empty.clone_col(),
        uuid: empty.clone_col(),
        title,
        timestamp: vec![0; n],
        pubdate: vec![0; n],
        last_modified: vec![0; n],
        series_index: vec![1.0; n],
        has_cover: vec![false; n],
        series,
        publisher,
        rating: books.iter().map(|b| b.rating).collect(),
        authors: Links::build(n, &pa),
        tags: Links::build(n, &pt),
        languages: Links::build(n, &[]),
        formats,
        format_names,
        identifiers,
        dict_authors: da,
        dict_tags: dt,
        dict_series: ds,
        dict_publishers: dp,
        dict_languages: Dict::default(),
        custom: vec![],
        haystack: StrCol::default(),
        pinyin: Pinyin::default(),
        timings: LoadTimings::default(),
        folder: None,
    };
    l.build_haystack();
    l
}

impl StrCol {
    fn clone_col(&self) -> StrCol {
        StrCol { buf: self.buf.clone(), ends: self.ends.clone() }
    }
}

/// Titles of the ranked result in row order of `perm = 0..n`.
fn ranked<'a>(l: &'a Library, q: &str) -> Vec<&'a str> {
    let perm: Vec<u32> = (0..l.len() as u32).collect();
    l.search_ranked(q, &perm).iter().map(|&r| l.title.get(r as usize)).collect()
}

fn tier_of(l: &Library, q: &str, title: &str) -> u8 {
    let t = l.search_tiers(q).unwrap();
    let r = (0..l.len()).find(|&r| l.title.get(r) == title).unwrap();
    t[r]
}

// ------------------------------------------------------------ 简繁 recall

#[test]
fn simp_trad_recall_100() {
    let pairs = crate::fold::tests::PAIRS;
    // library holds the Traditional forms: query Simplified
    let books: Vec<B> = pairs.iter().map(|(tr, _)| t(tr)).collect();
    let l = lib(&books);
    for (r, (tr, s)) in pairs.iter().enumerate() {
        assert!(l.search(s).contains(&(r as u32)), "简体 {s} should find 繁体 {tr}");
        assert!(l.search(tr).contains(&(r as u32)), "繁体 {tr} should find itself");
    }
    // library holds the Simplified forms: query Traditional
    let books: Vec<B> = pairs.iter().map(|(_, s)| t(s)).collect();
    let l = lib(&books);
    for (r, (tr, s)) in pairs.iter().enumerate() {
        assert!(l.search(tr).contains(&(r as u32)), "繁体 {tr} should find 简体 {s}");
    }
    // M0 finding: 孙悟空 vs 孫悟空, inside a longer title and as author
    let l = lib(&[
        B { title: "西遊記", authors: &["吳承恩"], tags: &["古典小說"], ..B::default() },
        B { title: "孫悟空大鬧天宮", ..B::default() },
    ]);
    assert_eq!(l.search("孙悟空"), vec![1]);
    assert_eq!(l.search("吴承恩"), vec![0]);
    assert_eq!(l.search("author:吴承恩"), vec![0]);
    assert_eq!(l.search("tag:古典小说"), vec![0]);
    assert_eq!(l.search("西游记 吴承恩"), vec![0]);
}

#[test]
fn accents_and_width() {
    let l = lib(&[t("Les Misérables"), t("Gödel, Escher, Bach"), t("ＳＱＬ入門")]);
    assert_eq!(l.search("miserables"), vec![0]);
    assert_eq!(l.search("Misérables"), vec![0]);
    assert_eq!(l.search("godel"), vec![1]);
    assert_eq!(l.search("sql入门"), vec![2]);
}

// ------------------------------------------------------------ match semantics

/// The written rule (module docs, ADR-0006): word-prefix matches first, then
/// substring matches, then pinyin; current sort order inside each tier.
#[test]
fn word_prefix_first_then_substring() {
    let l = lib(&[
        t("Usher House"),                 // sub
        t("Sherlock Holmes"),             // prefix
        t("Kosher Cooking"),              // sub
        t("The Adventures of Sherlock"),  // prefix (word 4)
        t("Dashers"),                     // sub
        t("Unrelated"),                   // none
        B { title: "Collected Stories", authors: &["Anna Sherwood"], ..B::default() }, // prefix in author
    ]);
    assert_eq!(
        ranked(&l, "sher"),
        vec!["Sherlock Holmes", "The Adventures of Sherlock", "Collected Stories", "Usher House", "Kosher Cooking", "Dashers"]
    );
    // all terms count: a book is as good as its worst term
    assert_eq!(tier_of(&l, "holmes sher", "Sherlock Holmes"), PREFIX);
    assert_eq!(tier_of(&l, "house sher", "Usher House"), SUBSTR);
    // punctuation and digits are boundaries
    let l = lib(&[t("C++ Primer"), t("Hello-World"), t("2001: A Space Odyssey"), t("x2001")]);
    assert_eq!(tier_of(&l, "world", "Hello-World"), PREFIX);
    assert_eq!(tier_of(&l, "primer", "C++ Primer"), PREFIX);
    assert_eq!(tier_of(&l, "2001", "2001: A Space Odyssey"), PREFIX);
    assert_eq!(tier_of(&l, "2001", "x2001"), SUBSTR);
}

#[test]
fn cjk_run_start_is_word_start() {
    let l = lib(&[
        t("新红楼梦"),           // 红楼 inside a CJK run: substring
        t("红楼梦"),             // run start: prefix
        t("《红楼梦》研究"),     // after punctuation: prefix
        t("Dream of 红楼"),     // after a script change: prefix
        t("红楼vs三国"),
        t("中国小说史略"),
    ]);
    assert_eq!(tier_of(&l, "红楼", "红楼梦"), PREFIX);
    assert_eq!(tier_of(&l, "红楼", "《红楼梦》研究"), PREFIX);
    assert_eq!(tier_of(&l, "红楼", "Dream of 红楼"), PREFIX);
    assert_eq!(tier_of(&l, "红楼", "新红楼梦"), SUBSTR);
    assert_eq!(tier_of(&l, "楼梦", "红楼梦"), SUBSTR);
    assert_eq!(tier_of(&l, "vs", "红楼vs三国"), PREFIX);
    assert_eq!(tier_of(&l, "小说", "中国小说史略"), SUBSTR);
    assert_eq!(ranked(&l, "红楼")[..3], ["红楼梦", "《红楼梦》研究", "Dream of 红楼"]);
    assert_eq!(*ranked(&l, "红楼").last().unwrap(), "新红楼梦");
    // a single CJK char matches everywhere (substring fallback), never nothing
    assert_eq!(l.search("楼").len(), 5);
}

#[test]
fn japanese_korean_degrade_to_substring() {
    let l = lib(&[t("ノルウェイの森"), t("채식주의자"), t("がっこうぐらし")]);
    assert_eq!(l.search("ウェイ"), vec![0]);
    assert_eq!(tier_of(&l, "ノルウェイ", "ノルウェイの森"), PREFIX);
    assert_eq!(tier_of(&l, "주의", "채식주의자"), SUBSTR);
    assert_eq!(l.search("がっこう"), vec![2]);
    assert!(l.search("かっこう").is_empty(), "dakuten is significant");
}

#[test]
fn rank_is_stable_by_sort_within_tier() {
    let l = lib(&[t("ab"), t("xab"), t("abc"), t("yab")]);
    let perm = vec![3, 2, 1, 0]; // some sort order
    let r = l.search_ranked("ab", &perm);
    assert_eq!(r, vec![2, 0, 3, 1]); // prefix (abc, ab) then sub (yab, xab), each in perm order
}

// ------------------------------------------------------------ pinyin

#[test]
fn pinyin_full_initials_mixed() {
    let l = lib(&[
        B { title: "红楼梦", authors: &["曹雪芹"], ..B::default() },
        B { title: "紅樓夢魘", authors: &["張愛玲"], ..B::default() },
        B { title: "长安的荔枝", authors: &["马伯庸"], ..B::default() },
        B { title: "呐喊", authors: &["鲁迅"], series: Some("鲁迅全集"), ..B::default() },
        B { title: "Hello Lambda Monads", ..B::default() },
        B { title: "重庆森林", ..B::default() },
    ]);
    for q in ["hlm", "hongloumeng", "honglou", "hlmeng", "hongloum", "loumeng", "HLM"] {
        let r = l.search(q);
        assert!(r.contains(&0) && r.contains(&1), "{q} -> {r:?}");
    }
    assert_eq!(tier_of(&l, "hlm", "红楼梦"), PINYIN);
    // text matches outrank pinyin matches
    assert_eq!(ranked(&l, "hlm"), vec!["红楼梦", "紅樓夢魘"]);
    // authors and series
    assert_eq!(l.search("cxq"), vec![0]);
    assert_eq!(l.search("caoxueqin"), vec![0]);
    assert_eq!(l.search("zhangailing"), vec![1]);
    assert_eq!(l.search("luxun"), vec![3]);
    assert_eq!(l.search("lxqj"), vec![3]);
    assert_eq!(l.search("author:luxun"), vec![3]);
    assert_eq!(l.search("title:luxun"), Vec::<u32>::new());
    // polyphones: first two readings
    assert_eq!(l.search("changan"), vec![2]);
    assert_eq!(l.search("chongqing"), vec![5]);
    // multi-term: one by text, one by pinyin
    assert_eq!(l.search("呐喊 lx"), vec![3]);
    // non-matches
    assert!(l.search("hlx").is_empty());
    // the FEATURES.md examples: 三体 / liu / santi / st / 三體
    let s3 = lib(&[B { title: "三体", authors: &["刘慈欣"], ..B::default() }, B { title: "Stardust", ..B::default() }]);
    for q in ["三体", "三體", "liu", "santi", "st"] {
        assert!(s3.search(q).contains(&0), "{q}");
    }
    assert_eq!(ranked(&s3, "st"), vec!["Stardust", "三体"], "text before pinyin");
    assert!(!l.search("h").contains(&0), "single letters don't use pinyin");
    // memory: only Han text gets keys
    assert_eq!(l.pinyin.title_rows.len(), 5);
    assert_eq!(l.pinyin.title.get(4), "");
}

#[test]
fn pinyin_key_format() {
    let mut s = String::new();
    pinyin_key("红楼梦 2 长", &mut s);
    // 红 is a heteronym in pinyin-data (hóng / gōng, as in 女红).
    assert_eq!(s, "hong/gong lou meng|zhang/chang");
    s.clear();
    pinyin_key("绿", &mut s);
    assert!(s.starts_with("lv"), "{s}");
    assert!(pinyin_match(b"hlm", "hong lou meng"));
    assert!(pinyin_match(b"lm", "hong lou meng"));
    assert!(!pinyin_match(b"hm", "hong lou meng"), "syllables can't be skipped");
    assert!(!pinyin_match(b"hlmz", "hong lou meng|zhang"), "runs don't join");
}

#[test]
fn text_outranks_pinyin() {
    let l = lib(&[t("呐喊"), t("Luxun Studies"), B { title: "野草", authors: &["鲁迅"], ..B::default() }]);
    assert_eq!(ranked(&l, "luxun"), vec!["Luxun Studies", "野草"]);
    assert_eq!(tier_of(&l, "luxun", "野草"), PINYIN);
}

// ------------------------------------------------------------ field syntax

#[test]
fn parse_syntax() {
    let c = parse(r#"author:dickens -tag:"science fiction" "history of" rating:>=4 re:zero title:=Emma"#);
    let f: Vec<_> = c.iter().map(|c| (c.neg, c.field, c.text.as_str(), c.exact, c.phrase)).collect();
    assert_eq!(
        f,
        vec![
            (false, Field::Author, "dickens", false, false),
            (true, Field::Tag, "science fiction", false, true),
            (false, Field::Any, "history of", false, true),
            (false, Field::Rating, "", false, false),
            (false, Field::Any, "re:zero", false, false),
            (false, Field::Title, "emma", true, false),
        ]
    );
    assert_eq!(c[3].num, Some((Cmp::Ge, 4.0)));
    assert!(parse("author:").is_empty(), "empty field value is ignored while typing");
    assert!(parse("  -  ").len() == 1 && parse("-").len() == 1, "a lone dash is text");
    assert_eq!(parse("Authors:Tolkien")[0].field, Field::Author);
    assert_eq!(parse("isbn:978-0-14")[0].text, "978014");
    assert_eq!(parse("rating:false")[0].num, Some((Cmp::Eq, 0.0)));
}

fn calibre_like() -> Library {
    lib(&[
        B { title: "Great Expectations", authors: &["Charles Dickens"], tags: &["Fiction", "Classics"], series: None, publisher: Some("Penguin"), rating: 8, isbn: Some("978-0-14-143956-3"), formats: &["EPUB"] },
        B { title: "Oliver Twist", authors: &["Charles Dickens"], tags: &["Fiction"], series: None, publisher: Some("Penguin"), rating: 6, isbn: Some("9780141439747"), formats: &["EPUB", "PDF"] },
        B { title: "Dune", authors: &["Frank Herbert"], tags: &["Science Fiction"], series: Some("Dune Chronicles"), publisher: Some("Ace"), rating: 10, isbn: None, formats: &["AZW3"] },
        B { title: "A History of Dickens", authors: &["Peter Ackroyd"], tags: &["Biography"], series: None, publisher: Some("Vintage"), rating: 0, isbn: None, formats: &["PDF"] },
        B { title: "Penguin Island", authors: &["Anatole France"], tags: &["Fiction"], series: None, publisher: Some("Dodd"), rating: 7, isbn: None, formats: &["EPUB"] },
    ])
}

#[test]
fn fields_scope_the_match() {
    let l = calibre_like();
    assert_eq!(l.search("dickens"), vec![0, 1, 3]);
    assert_eq!(l.search("author:dickens"), vec![0, 1]);
    assert_eq!(l.search("title:dickens"), vec![3]);
    assert_eq!(l.search("publisher:penguin"), vec![0, 1]);
    assert_eq!(l.search("title:penguin"), vec![4]);
    assert_eq!(l.search("tag:fiction"), vec![0, 1, 2, 4]);
    assert_eq!(l.search(r#"author:="Charles Dickens""#), vec![0, 1]);
    assert_eq!(l.search(r#"author:="Charles""#), Vec::<u32>::new(), "exact = whole author");
    assert_eq!(l.search(r#"tag:="fiction""#), vec![0, 1, 4]);
    assert_eq!(l.search("tag:=fiction"), vec![0, 1, 4]);
    assert_eq!(l.search(r#"tag:"=science fiction""#), vec![2]);
    assert_eq!(l.search("series:dune"), vec![2]);
    assert_eq!(l.search("series:chronicles"), vec![2]);
    assert_eq!(l.search("tags:classics"), vec![0]);
}

#[test]
fn phrases_negation_rating_isbn_format() {
    let l = calibre_like();
    assert_eq!(l.search(r#""history of""#), vec![3]);
    assert_eq!(l.search("history dickens"), vec![3]);
    assert_eq!(l.search(r#""of history""#), Vec::<u32>::new());
    assert_eq!(l.search("dickens -author:dickens"), vec![3]);
    assert_eq!(l.search("-fiction"), vec![3]);
    assert_eq!(l.search(r#"-tag:"=fiction""#), vec![2, 3]);
    assert_eq!(l.search("rating:>=4"), vec![0, 2]);
    assert_eq!(l.search("rating:4"), vec![0]);
    assert_eq!(l.search("rating:<3.5"), vec![1, 3]);
    assert_eq!(l.search("rating:false"), vec![3]);
    assert_eq!(l.search("rating:true author:dickens"), vec![0, 1]);
    assert_eq!(l.search("isbn:9780141439563"), vec![0]);
    assert_eq!(l.search("isbn:978-0-14"), vec![0, 1]);
    assert_eq!(l.search("isbn:=9780141439747"), vec![1]);
    assert_eq!(l.search("9780141439747"), vec![1], "bare ISBN-like numbers search ISBNs");
    assert_eq!(l.search("format:pdf"), vec![1, 3]);
    assert_eq!(l.search("formats:epub -author:dickens"), vec![4]);
    assert_eq!(l.search("re:zero"), Vec::<u32>::new(), "unknown prefix is text");
    assert!(l.search_tiers("   ").is_none());
    assert_eq!(l.search("author:").len(), 5, "incomplete field shows everything");
}
