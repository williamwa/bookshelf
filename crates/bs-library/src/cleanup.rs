//! F-213 metadata cleanup — **rules, not AI** (ADR-0017, D5).
//!
//! Every rule looks at one book (or, for duplicates, the whole library) and
//! produces [`Sugg`]estions: `(book, field, old, new, rule, confidence)`.
//! Nothing here touches the database; `inbox.rs` stores the suggestions and
//! applies the ones the user accepts through the normal undoable edit path.
//!
//! | rule           | what it does |
//! |----------------|--------------|
//! | `filename`     | `Author - Title (Series 3).epub`, `《书名》作者`, `[作者] 书名` … when the current title/author/series is weak or missing |
//! | `casing`       | ALL CAPS / all lower Latin titles, authors, series, publishers → Title Case (CJK untouched) |
//! | `author_order` | `Last, First` → `First Last` (author_sort keeps `Last, First`); `A & B` / `甲、乙` split; `刘慈欣 著` → `刘慈欣` |
//! | `whitespace`   | zero-width/control chars, odd spaces, full-width ASCII letters/digits, `_` separators, space before punctuation |
//! | `language`     | missing language, detected from the book text (script + stop words) |
//! | `weak`         | low-confidence metadata (title looks like a file name / id, no author) — offers an online lookup |
//! | `duplicate`    | same ISBN, or normalised title + matching authors (exact or fuzzy) |

use std::collections::HashMap;
use std::io::Read;
use std::path::Path;

use serde_json::{json, Value};
use unicode_normalization::UnicodeNormalization;

use crate::extract::{norm_author, parse_filename};

/// One suggested change.
#[derive(Clone, Debug, PartialEq, serde::Serialize)]
pub struct Sugg {
    pub rule: &'static str,
    /// Metadata field ("title", "authors", "series", "languages", …); `None` for kinds without a field.
    pub field: Option<&'static str>,
    pub old: Value,
    /// `Value::Null` for suggestions that are only a flag (kind `weak`).
    pub new: Value,
    pub confidence: f64,
    pub note: Option<String>,
}

/// What the per-book rules look at.
#[derive(Clone, Debug, Default)]
pub struct BookInput {
    pub title: String,
    pub authors: Vec<String>,
    pub series: Vec<(String, f64)>,
    pub languages: Vec<String>,
    pub publisher: Option<String>,
    pub description: Option<String>,
    /// File stem of the original file name (without extension).
    pub source_stem: Option<String>,
    /// Format of the primary file ("EPUB", "TXT", …).
    pub format: Option<String>,
    /// A sample of the book's text (for language detection), if available.
    pub text: Option<String>,
}

// ------------------------------------------------------------------ helpers

pub(crate) fn is_han(c: char) -> bool {
    matches!(c as u32, 0x3400..=0x4DBF | 0x4E00..=0x9FFF | 0xF900..=0xFAFF | 0x20000..=0x2FA1F)
}
fn is_kana(c: char) -> bool {
    matches!(c as u32, 0x3040..=0x30FF | 0x31F0..=0x31FF)
}
fn is_hangul(c: char) -> bool {
    matches!(c as u32, 0xAC00..=0xD7AF | 0x1100..=0x11FF | 0x3130..=0x318F)
}
fn is_latin_letter(c: char) -> bool {
    c.is_alphabetic() && (c.is_ascii() || matches!(c as u32, 0xC0..=0x24F))
}

fn sugg(rule: &'static str, field: &'static str, old: Value, new: Value, confidence: f64) -> Sugg {
    Sugg { rule, field: Some(field), old, new, confidence, note: None }
}

// ------------------------------------------------------------------ whitespace & punctuation

/// Whitespace/punctuation normalisation of one value. Returns the input
/// unchanged when there is nothing to fix.
pub fn clean_text(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            // zero-width and BOM: drop
            '\u{200B}' | '\u{200C}' | '\u{200D}' | '\u{2060}' | '\u{FEFF}' | '\u{00AD}' => {}
            c if c.is_control() => out.push(' '),
            // odd spaces (NBSP, ideographic space, thin spaces …) → plain space
            '\u{00A0}' | '\u{3000}' | '\u{2000}'..='\u{200A}' | '\u{202F}' | '\u{205F}' => out.push(' '),
            // full-width ASCII letters and digits → half-width (punctuation stays: it is correct in CJK text)
            '\u{FF10}'..='\u{FF19}' | '\u{FF21}'..='\u{FF3A}' | '\u{FF41}'..='\u{FF5A}' => {
                out.push(char::from_u32(c as u32 - 0xFF01 + 0x21).unwrap_or(c))
            }
            c => out.push(c),
        }
    }
    // "The_Great_Gatsby" (no spaces at all) → "The Great Gatsby"
    if !out.contains(' ') && out.matches('_').count() >= 1 && out.chars().any(|c| c.is_alphanumeric()) {
        out = out.replace('_', " ");
    }
    // collapse runs of whitespace
    let mut s2 = String::with_capacity(out.len());
    let mut sp = false;
    for c in out.trim().chars() {
        if c.is_whitespace() {
            sp = true;
            continue;
        }
        if sp {
            // no space before , . ; : ! ? ) in Latin text, nor before CJK punctuation
            let drop = matches!(c, ',' | '.' | ';' | ':' | '!' | '?' | ')' | ']') && !s2.ends_with(['.', ',', ':'])
                || matches!(c, '，' | '。' | '；' | '：' | '！' | '？' | '）' | '》' | '、');
            if !drop {
                s2.push(' ');
            }
            sp = false;
        }
        s2.push(c);
    }
    // no space right after an opening bracket
    let s2 = s2.replace("( ", "(").replace("[ ", "[").replace("（ ", "（").replace("《 ", "《");
    // dangling separators at the end: "Title -", "Title /", "Title :"
    let t = s2.trim_end_matches([' ', '-', '/', '|', ':', ',', ';', '_']).trim();
    if t.is_empty() {
        s.trim().to_string()
    } else {
        t.to_string()
    }
}

/// Returns the book as it would be with these suggestions applied, so the
/// next rule in the pipeline builds on it (accepting both applies cleanly).
fn rule_whitespace(b: &BookInput, out: &mut Vec<Sugg>) -> BookInput {
    let mut n = b.clone();
    let t = clean_text(&b.title);
    if t != b.title && !t.is_empty() {
        out.push(sugg("whitespace", "title", json!(b.title), json!(t), 0.95));
        n.title = t;
    }
    let a: Vec<String> = b.authors.iter().map(|x| clean_text(x)).filter(|x| !x.is_empty()).collect();
    if a != b.authors {
        out.push(sugg("whitespace", "authors", json!(b.authors), json!(a), 0.95));
        n.authors = a;
    }
    if !b.series.is_empty() {
        let s: Vec<(String, f64)> = b.series.iter().map(|(n, i)| (clean_text(n), *i)).collect();
        if s != b.series {
            out.push(sugg("whitespace", "series", series_json(&b.series), series_json(&s), 0.95));
            n.series = s;
        }
    }
    if let Some(p) = &b.publisher {
        let c = clean_text(p);
        if &c != p {
            out.push(sugg("whitespace", "publisher", json!(p), json!(c), 0.95));
            n.publisher = Some(c);
        }
    }
    n
}

pub(crate) fn series_json(s: &[(String, f64)]) -> Value {
    json!(s.iter().map(|(n, i)| json!({"name": n, "index": i})).collect::<Vec<_>>())
}

// ------------------------------------------------------------------ casing

const SMALL: &[&str] = &[
    "a", "an", "the", "and", "but", "or", "nor", "for", "so", "yet", "as", "at", "by", "in", "of", "off", "on", "per", "to", "up", "via", "vs", "with", "from",
    "into", "onto", "over",
];
const PARTICLES: &[&str] = &["van", "von", "de", "da", "di", "del", "der", "den", "du", "la", "le", "dos", "das", "y", "bin", "ibn", "al"];
const ROMAN: &[&str] = &["ii", "iii", "iv", "vi", "vii", "viii", "ix", "xi", "xii", "xiii", "xiv", "xv", "xvi", "xvii", "xviii", "xix", "xx"];

/// Which case problem a Latin string has, judged on its Latin letters only.
#[derive(Debug, PartialEq, Eq, Clone, Copy)]
pub enum CaseIssue {
    AllCaps,
    AllLower,
}

pub fn case_issue(s: &str) -> Option<CaseIssue> {
    let letters: Vec<char> = s.chars().filter(|&c| is_latin_letter(c)).collect();
    if letters.len() < 4 {
        return None; // "IBM", "AI", "x"
    }
    let words = s.split_whitespace().filter(|w| w.chars().any(is_latin_letter)).count();
    if letters.iter().all(|c| !c.is_lowercase()) {
        // a single short acronym-like word ("NASA", "HTML5") is fine
        if words < 2 && letters.len() <= 5 {
            return None;
        }
        return Some(CaseIssue::AllCaps);
    }
    if letters.iter().all(|c| !c.is_uppercase()) {
        // "iphone", "e. e. cummings"-like one-word lower names: too ambiguous
        if words < 2 && letters.len() < 6 {
            return None;
        }
        return Some(CaseIssue::AllLower);
    }
    None
}

fn cap_word(w: &str) -> String {
    let lower = w.to_lowercase();
    let mut cs = lower.chars();
    let Some(f) = cs.next() else { return String::new() };
    let mut s: String = f.to_uppercase().chain(cs).collect();
    // O'Brien, D'Artagnan, McDonald
    let chars: Vec<char> = s.chars().collect();
    if chars.len() > 2 && (chars[1] == '\'' || chars[1] == '’') && matches!(chars[0], 'O' | 'D' | 'L') {
        let rest: String = chars[2..].iter().collect();
        s = format!("{}{}{}", chars[0], chars[1], cap_simple(&rest));
    } else if chars.len() > 3 && chars[0] == 'M' && chars[1] == 'c' {
        let rest: String = chars[2..].iter().collect();
        s = format!("Mc{}", cap_simple(&rest));
    }
    s
}
fn cap_simple(w: &str) -> String {
    let mut cs = w.chars();
    cs.next().map(|f| f.to_uppercase().chain(cs).collect()).unwrap_or_default()
}

/// Title Case for the Latin words of `s`; CJK and other scripts untouched.
/// `names`: author-style (every word capitalised except name particles).
pub fn title_case(s: &str, names: bool) -> String {
    let words: Vec<&str> = s.split(' ').collect();
    let n = words.len();
    let mut out: Vec<String> = Vec::with_capacity(n);
    let mut after_colon = false;
    let mut seen_latin = false;
    for (i, w) in words.iter().enumerate() {
        if !w.chars().any(is_latin_letter) {
            out.push(w.to_string());
            after_colon = w.ends_with([':', '—', '–']) || *w == "-";
            continue;
        }
        // split off leading/trailing punctuation: "(the" → "(" + "the"
        let start = w.char_indices().find(|(_, c)| c.is_alphanumeric()).map(|x| x.0).unwrap_or(0);
        let end = w.char_indices().rev().find(|(_, c)| c.is_alphanumeric()).map(|x| x.0 + x.1.len_utf8()).unwrap_or(w.len());
        let (pre, core, post) = (&w[..start], &w[start..end], &w[end..]);
        let lc = core.to_lowercase();
        let first = !seen_latin || after_colon || pre.contains('(') || pre.contains('"') || pre.contains('“');
        let last = i + 1 == n;
        let new_core = if ROMAN.contains(&lc.as_str()) && (core.chars().all(|c| c.is_uppercase()) || !names) && !names {
            lc.to_uppercase()
        } else if names {
            if !first && PARTICLES.contains(&lc.as_str()) {
                lc
            } else if core.contains('.') && core.chars().filter(|c| c.is_alphabetic()).count() <= 3 {
                // initials: "j.r.r." → "J.R.R."
                core.to_uppercase()
            } else {
                core.split('-').map(cap_word).collect::<Vec<_>>().join("-")
            }
        } else if !first && !last && SMALL.contains(&lc.as_str()) {
            lc
        } else {
            core.split('-').map(|p| if p.is_empty() { String::new() } else { cap_simple(&p.to_lowercase()) }).collect::<Vec<_>>().join("-")
        };
        seen_latin = true;
        after_colon = post.ends_with([':', '—', '–', '.', '?', '!']);
        out.push(format!("{pre}{new_core}{post}"));
    }
    out.join(" ")
}

fn rule_casing(b: &BookInput, out: &mut Vec<Sugg>) {
    let conf = |i: CaseIssue| if i == CaseIssue::AllCaps { 0.85 } else { 0.7 };
    if let Some(i) = case_issue(&b.title) {
        let t = title_case(&b.title, false);
        if t != b.title {
            out.push(sugg("casing", "title", json!(b.title), json!(t), conf(i)));
        }
    }
    let mut worst = None;
    let a: Vec<String> = b
        .authors
        .iter()
        .map(|x| match case_issue(x) {
            Some(i) => {
                worst = worst.or(Some(i));
                title_case(x, true)
            }
            None => x.clone(),
        })
        .collect();
    if a != b.authors {
        out.push(sugg("casing", "authors", json!(b.authors), json!(a), conf(worst.unwrap_or(CaseIssue::AllLower))));
    }
    if !b.series.is_empty() {
        let s: Vec<(String, f64)> = b.series.iter().map(|(n, i)| (if case_issue(n).is_some() { title_case(n, false) } else { n.clone() }, *i)).collect();
        if s != b.series {
            out.push(sugg("casing", "series", series_json(&b.series), series_json(&s), 0.75));
        }
    }
    if let Some(p) = &b.publisher {
        if let Some(i) = case_issue(p) {
            let c = title_case(p, false);
            if &c != p {
                out.push(sugg("casing", "publisher", json!(p), json!(c), conf(i) - 0.1));
            }
        }
    }
}

// ------------------------------------------------------------------ author names

/// One author string → the names it should be: order fixed ("Last, First"),
/// several names split ("A & B", "甲、乙"), role suffixes dropped ("刘慈欣 著").
pub fn fix_author(a: &str) -> Vec<String> {
    let a = a.trim();
    // several people in one field
    let parts: Vec<&str> = if a.contains('、') || a.contains('；') || a.contains(';') {
        a.split(['、', '；', ';']).collect()
    } else if a.contains(" & ") || a.contains(" and ") && !a.contains(',') {
        a.split(" & ").flat_map(|x| x.split(" and ")).collect()
    } else {
        vec![a]
    };
    parts
        .into_iter()
        .map(|p| {
            let mut p = p.trim().to_string();
            if p.chars().any(is_han) {
                for suf in ["编著", "主编", " 著", "著", " 编", "（著）", "(著)"] {
                    if p.ends_with(suf) && p.chars().count() > suf.chars().count() + 1 {
                        p = p[..p.len() - suf.len()].trim().to_string();
                        break;
                    }
                }
                p
            } else {
                norm_author(&p)
            }
        })
        .filter(|p| !p.is_empty())
        .collect()
}

fn rule_author_order(b: &BookInput, out: &mut Vec<Sugg>) -> BookInput {
    let mut fixed: Vec<String> = Vec::new();
    for a in &b.authors {
        for x in fix_author(a) {
            if !fixed.contains(&x) {
                fixed.push(x);
            }
        }
    }
    if fixed != b.authors && !fixed.is_empty() {
        let split = fixed.len() != b.authors.len();
        let mut s = sugg("author_order", "authors", json!(b.authors), json!(fixed), if split { 0.75 } else { 0.85 });
        s.note = Some(if split { "split".into() } else { "order".into() });
        out.push(s);
        return BookInput { authors: fixed, ..b.clone() };
    }
    b.clone()
}

// ------------------------------------------------------------------ file names

/// `(rest, series name, index)` from a trailing "(Series 3)", "(Series #3)",
/// "(Series, Book 3)", "[Series 03]", "（三体 2）".
pub fn split_series(stem: &str) -> (String, Option<(String, f64)>) {
    let s = stem.trim();
    for (o, c) in [('(', ')'), ('[', ']'), ('（', '）'), ('【', '】')] {
        if !s.ends_with(c) {
            continue;
        }
        let Some(i) = s.rfind(o) else { continue };
        let inner = s[i + o.len_utf8()..s.len() - c.len_utf8()].trim();
        let rest = s[..i].trim();
        if rest.is_empty() {
            continue;
        }
        // trailing number
        let num_start = inner.rfind(|ch: char| !(ch.is_ascii_digit() || ch == '.')).map(|k| k + inner[k..].chars().next().unwrap().len_utf8()).unwrap_or(0);
        let num = &inner[num_start..];
        let Ok(idx) = num.parse::<f64>() else { continue };
        if num.is_empty() || idx > 999.0 {
            continue;
        }
        let mut name = inner[..num_start].trim().trim_end_matches(['#', ',', '，', ' ']).trim();
        for kw in [", Book", " Book", " book", ", Vol.", " Vol.", " Vol", " vol.", " Volume", " Band", " Tome", " Tomo", " Livre", " 第", " #"] {
            if let Some(x) = name.strip_suffix(kw) {
                name = x.trim().trim_end_matches(',');
            }
        }
        let name = name.trim();
        if name.chars().filter(|c| c.is_alphanumeric()).count() < 2 || name.chars().all(|c| c.is_ascii_digit()) {
            continue;
        }
        // "(2nd edition)" etc. never get here (no trailing number); a 4-digit year is not an index
        if num.len() == 4 && !num.contains('.') {
            continue;
        }
        return (rest.to_string(), Some((name.to_string(), idx)));
    }
    (s.to_string(), None)
}

fn norm_cmp(s: &str) -> String {
    s.nfkc().flat_map(char::to_lowercase).filter(|c| c.is_alphanumeric()).collect()
}

/// A title that probably came from a file name or is an id.
pub fn weak_title(title: &str, stem: Option<&str>) -> bool {
    if bs_calibre::folder::generated_name(title) {
        return true;
    }
    match stem {
        Some(st) => {
            let t = norm_cmp(title);
            !t.is_empty() && (t == norm_cmp(st) || t == norm_cmp(&st.replace('_', " ")))
        }
        None => false,
    }
}

fn rule_filename(b: &BookInput, out: &mut Vec<Sugg>) {
    let Some(stem) = b.source_stem.as_deref() else { return };
    let (rest, series) = split_series(stem);
    let (ft, fa) = parse_filename(&rest);
    let ft = clean_text(&ft);
    let title_weak = weak_title(&b.title, Some(stem)) || weak_title(&b.title, Some(&rest));
    if title_weak && !ft.is_empty() && ft != b.title && !bs_calibre::folder::generated_name(&ft) {
        out.push(sugg("filename", "title", json!(b.title), json!(ft), if fa.is_some() || series.is_some() { 0.8 } else { 0.6 }));
    }
    if b.authors.is_empty() {
        if let Some(a) = &fa {
            out.push(sugg("filename", "authors", json!(b.authors), json!(fix_author(a)), 0.75));
        }
    }
    if b.series.is_empty() {
        if let Some((n, i)) = series {
            out.push(sugg("filename", "series", json!([]), series_json(&[(n, i)]), 0.7));
        }
    }
}

// ------------------------------------------------------------------ language

const STOP: &[(&str, &[&str])] = &[
    ("en", &["the", "and", "of", "to", "in", "is", "that", "it", "was", "he", "for", "with", "his", "you", "her", "she", "had", "not", "but", "this"]),
    ("fr", &["le", "la", "les", "et", "des", "est", "une", "dans", "que", "qui", "pas", "pour", "il", "elle", "du", "au", "sur", "avec", "ce", "nous"]),
    ("de", &["der", "die", "und", "das", "ist", "nicht", "ein", "eine", "ich", "sie", "es", "zu", "mit", "den", "auf", "sich", "dem", "auch", "von", "wie"]),
    ("es", &["el", "la", "de", "que", "y", "los", "las", "una", "por", "con", "para", "del", "se", "no", "es", "su", "al", "lo", "como", "pero"]),
    ("it", &["il", "di", "che", "la", "e", "un", "una", "per", "non", "del", "della", "sono", "gli", "le", "con", "si", "è", "da", "ma", "nel"]),
    ("pt", &["o", "a", "de", "que", "e", "do", "da", "em", "um", "uma", "para", "com", "não", "os", "as", "no", "na", "se", "por", "mais"]),
    ("nl", &["de", "het", "een", "en", "van", "ik", "te", "dat", "die", "in", "is", "niet", "op", "zijn", "met", "voor", "hij", "maar", "ze", "als"]),
];

/// Language of `text` as an ISO 639-1 code with a confidence, from the
/// script (CJK, Cyrillic, Greek, Arabic, Hebrew, Thai …) and, for Latin
/// text, stop-word counts. `None` when the text is too short or unclear.
pub fn detect_language(text: &str) -> Option<(&'static str, f64)> {
    let (mut han, mut kana, mut hangul, mut cyr, mut greek, mut arabic, mut hebrew, mut thai, mut latin) = (0usize, 0, 0, 0, 0, 0, 0, 0, 0);
    for c in text.chars().take(20_000) {
        match c as u32 {
            _ if is_han(c) => han += 1,
            _ if is_kana(c) => kana += 1,
            _ if is_hangul(c) => hangul += 1,
            0x0400..=0x04FF => cyr += 1,
            0x0370..=0x03FF => greek += 1,
            0x0600..=0x06FF => arabic += 1,
            0x0590..=0x05FF => hebrew += 1,
            0x0E00..=0x0E7F => thai += 1,
            _ if is_latin_letter(c) => latin += 1,
            _ => {}
        }
    }
    let total = han + kana + hangul + cyr + greek + arabic + hebrew + thai + latin;
    if total < 2 {
        return None;
    }
    let share = |n: usize| n as f64 / total as f64;
    let cjk = han + kana + hangul;
    if cjk >= 2 && share(cjk) > 0.3 {
        // Japanese text always has kana; Korean has hangul
        let (l, n) = if kana * 20 > cjk { ("ja", cjk) } else if hangul > han { ("ko", cjk) } else { ("zh", han) };
        let conf = if n >= 20 { 0.9 } else { 0.7 };
        return Some((l, conf));
    }
    for (n, l) in [(cyr, "ru"), (greek, "el"), (arabic, "ar"), (hebrew, "he"), (thai, "th")] {
        if share(n) > 0.5 && n >= 3 {
            // Cyrillic: Ukrainian has і/ї/є/ґ
            if l == "ru" && text.chars().any(|c| matches!(c, 'і' | 'ї' | 'є' | 'ґ')) {
                return Some(("uk", 0.75));
            }
            return Some((l, if n >= 50 { 0.85 } else { 0.65 }));
        }
    }
    if share(latin) < 0.5 {
        return None;
    }
    let words: Vec<String> = text.split(|c: char| !c.is_alphabetic()).filter(|w| !w.is_empty()).take(5000).map(|w| w.to_lowercase()).collect();
    if words.len() < 4 {
        return None;
    }
    let mut scores: Vec<(&'static str, usize)> = STOP.iter().map(|(l, sw)| (*l, words.iter().filter(|w| sw.contains(&w.as_str())).count())).collect();
    scores.sort_by(|a, b| b.1.cmp(&a.1));
    let (best, n1) = scores[0];
    let n2 = scores[1].1;
    if n1 < 2 || n1 * 10 < n2 * 13 {
        return None; // too few hits, or no clear winner
    }
    let conf = if words.len() >= 200 && n1 >= 20 { 0.85 } else if words.len() >= 30 { 0.7 } else { 0.55 };
    Some((best, conf))
}

fn rule_language(b: &BookInput, out: &mut Vec<Sugg>) {
    if !b.languages.is_empty() {
        return;
    }
    // book text first (most reliable), then description + title
    let mut text = b.text.clone().unwrap_or_default();
    if text.chars().count() < 200 {
        text.push(' ');
        text.push_str(b.description.as_deref().unwrap_or(""));
        text.push(' ');
        text.push_str(&b.title);
    }
    if let Some((l, c)) = detect_language(&text) {
        let mut s = sugg("language", "languages", json!([]), json!([l]), c);
        s.note = Some(if b.text.as_deref().is_some_and(|t| t.chars().count() >= 200) { "text".into() } else { "metadata".into() });
        out.push(s);
    }
}

// ------------------------------------------------------------------ low confidence

fn rule_weak(b: &BookInput, has_title_fix: bool, has_author_fix: bool, out: &mut Vec<Sugg>) {
    let mut why = Vec::new();
    if !has_title_fix && weak_title(&b.title, b.source_stem.as_deref()) {
        why.push("title");
    }
    if !has_author_fix && b.authors.is_empty() {
        why.push("authors");
    }
    if why.is_empty() {
        return;
    }
    out.push(Sugg { rule: "weak", field: None, old: json!(why), new: Value::Null, confidence: 0.4, note: Some(why.join(",")) });
}

/// Order in which accepted suggestions are applied (pipeline order).
pub fn stage(rule: &str) -> u8 {
    match rule {
        "filename" => 0,
        "whitespace" => 1,
        "author_order" => 2,
        "casing" => 3,
        "language" => 4,
        _ => 5,
    }
}

/// Every per-book rule (not duplicates — see [`find_duplicates`]).
pub fn book_rules(b: &BookInput) -> Vec<Sugg> {
    let mut out = Vec::new();
    rule_filename(b, &mut out);
    // pipeline: each rule's `old` is the previous rule's `new`
    let b1 = rule_whitespace(b, &mut out);
    let b2 = rule_author_order(&b1, &mut out);
    rule_casing(&b2, &mut out);
    rule_language(b, &mut out);
    let tf = out.iter().any(|s| s.rule == "filename" && s.field == Some("title"));
    let af = out.iter().any(|s| s.field == Some("authors") && s.rule == "filename");
    rule_weak(b, tf, af, &mut out);
    out
}

// ------------------------------------------------------------------ duplicates

#[derive(Clone, Debug, Default)]
pub struct DupInput {
    pub id: i64,
    pub title: String,
    pub authors: Vec<String>,
    pub isbns: Vec<String>,
    pub series: Vec<(String, f64)>,
}

#[derive(Clone, Debug, PartialEq, serde::Serialize)]
pub struct DupPair {
    pub a: i64,
    pub b: i64,
    pub confidence: f64,
    /// "isbn" | "exact" | "fuzzy" | "title"
    pub why: &'static str,
}

/// Title key for matching: NFKC, lower case, leading article and bracketed
/// parts dropped, subtitle dropped, only letters/digits (CJK kept).
pub fn title_key(t: &str) -> String {
    let s: String = t.nfkc().collect::<String>().to_lowercase().replace(" & ", " and ");
    // drop bracketed parts: "(Penguin Classics)", "[精校版]", "（全三册）"
    let mut out = String::new();
    let mut depth = 0i32;
    for c in s.chars() {
        match c {
            '(' | '[' | '（' | '【' | '{' => depth += 1,
            ')' | ']' | '）' | '】' | '}' => depth = (depth - 1).max(0),
            _ if depth == 0 => out.push(c),
            _ => {}
        }
    }
    // subtitle
    let main = out.split([':', '：', '—']).next().unwrap_or(&out).to_string();
    let main = main.split(" - ").next().unwrap_or(&main).trim().to_string();
    let main = ["the ", "a ", "an ", "le ", "la ", "les ", "der ", "die ", "das ", "el "].iter().find_map(|a| main.strip_prefix(a)).unwrap_or(&main).to_string();
    let k: String = main.chars().filter(|c| c.is_alphanumeric()).collect();
    if k.is_empty() {
        s.chars().filter(|c| c.is_alphanumeric()).collect()
    } else {
        k
    }
}

/// Author key: Latin names as a sorted token set ("Liu Cixin" = "Cixin Liu"),
/// CJK names as their characters.
pub fn author_key(a: &str) -> String {
    let n = norm_author(a);
    let s: String = n.nfkc().collect::<String>().to_lowercase();
    if s.chars().any(is_han) {
        return s.chars().filter(|&c| is_han(c)).collect();
    }
    let mut toks: Vec<String> = s.split(|c: char| !c.is_alphanumeric()).filter(|t| t.chars().count() > 1).map(str::to_string).collect();
    toks.sort();
    toks.join(" ")
}

fn authors_match(a: &[String], b: &[String]) -> bool {
    let ka: Vec<String> = a.iter().map(|x| author_key(x)).filter(|k| !k.is_empty()).collect();
    let kb: Vec<String> = b.iter().map(|x| author_key(x)).filter(|k| !k.is_empty()).collect();
    ka.iter().any(|x| kb.contains(x))
        || ka.iter().any(|x| {
            // "J. R. R. Tolkien" vs "John Ronald Reuel Tolkien": same surname token + initials
            kb.iter().any(|y| {
                let (xs, ys): (Vec<&str>, Vec<&str>) = (x.split(' ').collect(), y.split(' ').collect());
                xs.len() >= 2 && ys.len() >= 2 && xs.iter().filter(|t| ys.contains(t)).count() >= 2
            })
        })
}

fn digits(s: &str) -> Vec<String> {
    let mut v = Vec::new();
    let mut cur = String::new();
    for c in s.chars() {
        if c.is_ascii_digit() {
            cur.push(c);
        } else if !cur.is_empty() {
            v.push(std::mem::take(&mut cur));
        }
    }
    if !cur.is_empty() {
        v.push(cur);
    }
    v
}

const CN_NUM: &[char] = &['一', '二', '三', '四', '五', '六', '七', '八', '九', '十', '上', '中', '下'];

/// Two titles that differ only by a volume number are different books.
fn volume_differs(a: &str, b: &str) -> bool {
    if digits(a) != digits(b) {
        return true;
    }
    let ca: Vec<char> = a.chars().filter(|c| CN_NUM.contains(c)).collect();
    let cb: Vec<char> = b.chars().filter(|c| CN_NUM.contains(c)).collect();
    ca != cb
}

fn similarity(a: &str, b: &str) -> f64 {
    strsim::normalized_levenshtein(a, b)
}

/// Suspected duplicate pairs (a < b). ISBN match, or the same title key
/// with matching authors, or a near-identical title with matching authors.
pub fn find_duplicates(books: &[DupInput]) -> Vec<DupPair> {
    let mut pairs: HashMap<(i64, i64), DupPair> = HashMap::new();
    let mut put = |a: i64, b: i64, c: f64, why: &'static str| {
        if a == b {
            return;
        }
        let k = (a.min(b), a.max(b));
        let e = pairs.entry(k).or_insert(DupPair { a: k.0, b: k.1, confidence: 0.0, why });
        if c > e.confidence {
            *e = DupPair { a: k.0, b: k.1, confidence: c, why };
        }
    };
    // 1) ISBN
    let mut by_isbn: HashMap<&str, Vec<i64>> = HashMap::new();
    for b in books {
        for i in &b.isbns {
            if i.len() >= 10 {
                by_isbn.entry(i.as_str()).or_default().push(b.id);
            }
        }
    }
    for ids in by_isbn.values() {
        for (x, &a) in ids.iter().enumerate() {
            for &b in &ids[x + 1..] {
                put(a, b, 0.95, "isbn");
            }
        }
    }
    // 2) exact title key
    let keys: Vec<String> = books.iter().map(|b| title_key(&b.title)).collect();
    let mut by_title: HashMap<&str, Vec<usize>> = HashMap::new();
    for (i, k) in keys.iter().enumerate() {
        if k.chars().count() >= 2 {
            by_title.entry(k.as_str()).or_default().push(i);
        }
    }
    for idx in by_title.values() {
        if idx.len() > 50 {
            continue; // "Untitled", "Poems": not a duplicate signal
        }
        for (x, &i) in idx.iter().enumerate() {
            for &j in &idx[x + 1..] {
                let (p, q) = (&books[i], &books[j]);
                if series_conflict(p, q) || volume_differs(&p.title, &q.title) {
                    continue;
                }
                if authors_match(&p.authors, &q.authors) {
                    put(p.id, q.id, 0.9, "exact");
                } else if p.authors.is_empty() || q.authors.is_empty() {
                    put(p.id, q.id, 0.6, "title");
                }
            }
        }
    }
    // 3) fuzzy title within an author
    let mut by_author: HashMap<String, Vec<usize>> = HashMap::new();
    for (i, b) in books.iter().enumerate() {
        for a in &b.authors {
            let k = author_key(a);
            if !k.is_empty() {
                by_author.entry(k).or_default().push(i);
            }
        }
    }
    for idx in by_author.values() {
        if idx.len() > 400 {
            continue;
        }
        for (x, &i) in idx.iter().enumerate() {
            for &j in &idx[x + 1..] {
                let (ki, kj) = (&keys[i], &keys[j]);
                if ki == kj || ki.chars().count() < 4 || kj.chars().count() < 4 {
                    continue;
                }
                let (p, q) = (&books[i], &books[j]);
                if volume_differs(&p.title, &q.title) || series_conflict(p, q) {
                    continue;
                }
                let sim = similarity(ki, kj);
                if sim >= 0.85 {
                    put(p.id, q.id, 0.5 + (sim - 0.85) * 2.0, "fuzzy");
                }
            }
        }
    }
    let mut v: Vec<DupPair> = pairs.into_values().collect();
    v.sort_by(|x, y| (x.a, x.b).cmp(&(y.a, y.b)));
    v
}

/// Same series, different index: different books.
fn series_conflict(x: &DupInput, y: &DupInput) -> bool {
    x.series.iter().any(|(n, i)| y.series.iter().any(|(m, j)| n == m && (i - j).abs() > 1e-9))
}

/// Look up one incoming book against a set of existing ones (Calibre
/// migration into a library that already has books): the confident rules of
/// [`find_duplicates`] only, ISBN first, then the same title key with
/// matching authors (no fuzzy titles, no author-less matches: a skipped
/// book is not imported, so a false positive costs more than a miss).
pub struct DupIndex<'a> {
    books: &'a [DupInput],
    by_isbn: HashMap<&'a str, usize>,
    by_title: HashMap<String, Vec<usize>>,
}

impl<'a> DupIndex<'a> {
    pub fn new(books: &'a [DupInput]) -> Self {
        let mut by_isbn = HashMap::new();
        let mut by_title: HashMap<String, Vec<usize>> = HashMap::new();
        for (i, b) in books.iter().enumerate() {
            for x in b.isbns.iter().filter(|x| x.len() >= 10) {
                by_isbn.entry(x.as_str()).or_insert(i);
            }
            let k = title_key(&b.title);
            if k.chars().count() >= 2 {
                by_title.entry(k).or_default().push(i);
            }
        }
        DupIndex { books, by_isbn, by_title }
    }

    /// The existing book `b` duplicates, and why: `"isbn"` | `"title_authors"`.
    pub fn find(&self, b: &DupInput) -> Option<(i64, &'static str)> {
        if let Some(&i) = b.isbns.iter().filter(|x| x.len() >= 10).find_map(|x| self.by_isbn.get(x.as_str())) {
            return Some((self.books[i].id, "isbn"));
        }
        if b.authors.is_empty() {
            return None;
        }
        let idx = self.by_title.get(&title_key(&b.title))?;
        idx.iter().map(|&i| &self.books[i]).find(|q| !q.authors.is_empty() && !series_conflict(b, q) && !volume_differs(&b.title, &q.title) && authors_match(&b.authors, &q.authors)).map(|q| (q.id, "title_authors"))
    }

    /// Probable duplicates among the indexed books themselves (the same rules
    /// as [`Self::find`]), as groups closed under "same ISBN" and "same title
    /// key + matching authors". Linear: books are linked only within their ISBN
    /// or title-key hash bucket (a title bucket of more than 50 books, e.g.
    /// "Untitled", is not a duplicate signal and is skipped), never all pairs.
    /// Groups and their ids are sorted; `why` lists the rules that linked them.
    pub fn groups(&self) -> Vec<DupGroup> {
        let n = self.books.len();
        let mut parent: Vec<usize> = (0..n).collect();
        fn root(p: &mut [usize], mut i: usize) -> usize {
            while p[i] != i {
                p[i] = p[p[i]];
                i = p[i];
            }
            i
        }
        let mut links: Vec<(usize, &'static str)> = Vec::new();
        let mut link = |p: &mut Vec<usize>, a: usize, b: usize, why: &'static str| {
            let (ra, rb) = (root(p, a), root(p, b));
            if ra != rb {
                p[ra.max(rb)] = ra.min(rb);
            }
            links.push((a, why));
        };
        for (i, b) in self.books.iter().enumerate() {
            for x in b.isbns.iter().filter(|x| x.len() >= 10) {
                if let Some(&j) = self.by_isbn.get(x.as_str()) {
                    if j != i {
                        link(&mut parent, i, j, "isbn");
                    }
                }
            }
        }
        for idx in self.by_title.values().filter(|v| v.len() >= 2 && v.len() <= 50) {
            for (x, &i) in idx.iter().enumerate() {
                let p = &self.books[i];
                if p.authors.is_empty() {
                    continue;
                }
                // link to the first earlier book of the bucket it matches: enough for the closure
                if let Some(&j) = idx[..x].iter().find(|&&j| {
                    let q = &self.books[j];
                    !q.authors.is_empty() && !series_conflict(p, q) && !volume_differs(&p.title, &q.title) && authors_match(&p.authors, &q.authors)
                }) {
                    link(&mut parent, i, j, "title_authors");
                }
            }
        }
        let mut by_root: HashMap<usize, (Vec<i64>, Vec<&'static str>)> = HashMap::new();
        for (i, why) in links {
            let r = root(&mut parent, i);
            let e = by_root.entry(r).or_default();
            if !e.1.contains(&why) {
                e.1.push(why);
            }
        }
        for i in 0..n {
            let r = root(&mut parent, i);
            if let Some(e) = by_root.get_mut(&r) {
                e.0.push(self.books[i].id);
            }
        }
        let mut out: Vec<DupGroup> = by_root
            .into_values()
            .map(|(mut ids, mut why)| {
                ids.sort();
                why.sort();
                DupGroup { ids, why }
            })
            .collect();
        out.sort_by(|a, b| a.ids.cmp(&b.ids));
        out
    }
}

/// A set of books that look like the same book ([`DupIndex::groups`]).
#[derive(Clone, Debug, PartialEq, serde::Serialize)]
pub struct DupGroup {
    pub ids: Vec<i64>,
    /// "isbn" | "title_authors" (sorted, no repeats)
    pub why: Vec<&'static str>,
}

// ------------------------------------------------------------------ book text sample

fn strip_tags(html: &str) -> String {
    let mut out = String::with_capacity(html.len() / 2);
    let mut in_tag = false;
    let lower = html.to_ascii_lowercase();
    // skip <head>…</head>
    let body = lower.find("<body").map(|i| &html[i..]).unwrap_or(html);
    for c in body.chars() {
        match c {
            '<' => in_tag = true,
            '>' => {
                in_tag = false;
                out.push(' ');
            }
            _ if !in_tag => out.push(c),
            _ => {}
        }
    }
    out.replace("&nbsp;", " ").replace("&amp;", "&")
}

/// Up to ~`max` chars of the book's text (EPUB content documents, TXT,
/// FB2), for language detection. Best effort; `None` for other formats.
pub fn text_sample(fmt: &str, path: &Path, max: usize) -> Option<String> {
    match fmt {
        "EPUB" | "KEPUB" => {
            let f = std::fs::File::open(path).ok()?;
            let mut z = zip::ZipArchive::new(f).ok()?;
            let mut names: Vec<String> = z
                .file_names()
                .flatten()
                .map(|n| n.into_owned())
                .filter(|n| {
                    let l = n.to_lowercase();
                    (l.ends_with(".xhtml") || l.ends_with(".html") || l.ends_with(".htm"))
                        && !["nav", "toc", "cover", "copyright", "title"].iter().any(|k| l.rsplit('/').next().unwrap_or("").starts_with(k))
                })
                .collect();
            names.sort();
            let mut out = String::new();
            for n in names.iter().take(12) {
                let Ok(e) = z.by_name(n) else { continue };
                let mut s = String::new();
                if e.take(256 << 10).read_to_string(&mut s).is_err() {
                    continue;
                }
                out.push_str(&strip_tags(&s));
                if out.chars().filter(|c| !c.is_whitespace()).count() >= max {
                    break;
                }
            }
            Some(out.chars().take(max * 2).collect())
        }
        "TXT" => {
            let mut b = Vec::new();
            std::fs::File::open(path).ok()?.take(64 << 10).read_to_end(&mut b).ok()?;
            let s = String::from_utf8_lossy(&b);
            // GBK/Big5 text read as UTF-8 is mostly U+FFFD: useless
            if s.chars().filter(|&c| c == '\u{FFFD}').count() * 10 > s.chars().count() {
                return None;
            }
            Some(s.chars().take(max * 2).collect())
        }
        "FB2" => {
            let mut b = Vec::new();
            std::fs::File::open(path).ok()?.take(256 << 10).read_to_end(&mut b).ok()?;
            Some(strip_tags(&String::from_utf8_lossy(&b)).chars().take(max * 2).collect())
        }
        _ => None,
    }
}

/// Quick readability check of a stored file: `Some(problem)` if broken.
pub fn file_problem(fmt: &str, path: &Path, size: i64) -> Option<String> {
    let m = match std::fs::metadata(path) {
        Ok(m) => m,
        Err(_) => return Some("missing".into()),
    };
    if m.len() as i64 != size {
        return Some("size".into());
    }
    let head = |n: usize| -> Option<Vec<u8>> {
        let mut b = vec![0u8; n];
        let mut f = std::fs::File::open(path).ok()?;
        let k = f.read(&mut b).ok()?;
        b.truncate(k);
        Some(b)
    };
    match fmt {
        "EPUB" | "KEPUB" | "CBZ" => {
            let Ok(f) = std::fs::File::open(path) else { return Some("unreadable".into()) };
            match zip::ZipArchive::new(f) {
                Err(_) => Some("zip".into()),
                Ok(z) if fmt != "CBZ" && z.index_for_name("META-INF/container.xml").is_none() => Some("container".into()),
                Ok(_) => None,
            }
        }
        "PDF" => match head(1024) {
            Some(b) if memchr::memmem::find(&b, b"%PDF-").is_some() => None,
            Some(_) => Some("header".into()),
            None => Some("unreadable".into()),
        },
        "MOBI" | "AZW" | "AZW3" | "PRC" => match head(68) {
            Some(b) if b.len() >= 68 && (&b[60..68] == b"BOOKMOBI" || &b[60..68] == b"TEXtREAd") => None,
            Some(_) => Some("header".into()),
            None => Some("unreadable".into()),
        },
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn book(title: &str, authors: &[&str]) -> BookInput {
        BookInput { title: title.into(), authors: authors.iter().map(|s| s.to_string()).collect(), ..Default::default() }
    }
    fn find<'a>(v: &'a [Sugg], rule: &str, field: &str) -> Option<&'a Sugg> {
        v.iter().find(|s| s.rule == rule && s.field == Some(field))
    }

    #[test]
    fn whitespace_en_zh() {
        assert_eq!(clean_text("  The   Great\u{00A0}Gatsby  "), "The Great Gatsby");
        assert_eq!(clean_text("Hello , World !"), "Hello, World!");
        assert_eq!(clean_text("The_Great_Gatsby"), "The Great Gatsby");
        assert_eq!(clean_text("三体\u{3000}\u{3000}黑暗森林"), "三体 黑暗森林");
        assert_eq!(clean_text("三体\u{200B}"), "三体");
        assert_eq!(clean_text("ＡＢＣ谋杀案１２３"), "ABC谋杀案123");
        assert_eq!(clean_text("三体 ，黑暗森林"), "三体，黑暗森林");
        assert_eq!(clean_text("Dune -"), "Dune");
        assert_eq!(clean_text("Dune: Messiah"), "Dune: Messiah");
        assert_eq!(clean_text("三体：黑暗森林"), "三体：黑暗森林"); // full-width punctuation stays
        let s = book_rules(&book(" 三体  ", &["刘慈欣 "]));
        assert_eq!(find(&s, "whitespace", "title").unwrap().new, json!("三体"));
        assert_eq!(find(&s, "whitespace", "authors").unwrap().new, json!(["刘慈欣"]));
        assert!(book_rules(&book("Dune", &["Frank Herbert"])).iter().all(|s| s.rule != "whitespace"));
    }

    #[test]
    fn casing_en_and_cjk_untouched() {
        assert_eq!(case_issue("THE LORD OF THE RINGS"), Some(CaseIssue::AllCaps));
        assert_eq!(case_issue("the lord of the rings"), Some(CaseIssue::AllLower));
        assert_eq!(case_issue("NASA"), None);
        assert_eq!(case_issue("The Lord of the Rings"), None);
        assert_eq!(case_issue("三体"), None);
        assert_eq!(case_issue("iPhone"), None);
        assert_eq!(title_case("THE LORD OF THE RINGS", false), "The Lord of the Rings");
        assert_eq!(title_case("the return of the king: a novel", false), "The Return of the King: A Novel");
        assert_eq!(title_case("WORLD WAR II AND THE WEST", false), "World War II and the West");
        assert_eq!(title_case("STAR-CROSSED LOVERS", false), "Star-Crossed Lovers");
        assert_eq!(title_case("JOHN RONALD O'BRIEN", true), "John Ronald O'Brien");
        assert_eq!(title_case("ludwig van beethoven", true), "Ludwig van Beethoven");
        assert_eq!(title_case("j.r.r. tolkien", true), "J.R.R. Tolkien");
        assert_eq!(title_case("ronald mcdonald", true), "Ronald McDonald");
        // mixed CJK + Latin: only the Latin words change
        assert_eq!(title_case("三体 THE THREE-BODY PROBLEM", false), "三体 The Three-Body Problem");
        let s = book_rules(&book("THE HOBBIT", &["J. R. R. TOLKIEN"]));
        assert_eq!(find(&s, "casing", "title").unwrap().new, json!("The Hobbit"));
        assert_eq!(find(&s, "casing", "authors").unwrap().new, json!(["J. R. R. Tolkien"]));
        assert!(book_rules(&book("三体", &["刘慈欣"])).iter().all(|s| s.rule != "casing"));
    }

    #[test]
    fn author_order_en_zh() {
        assert_eq!(fix_author("Tolkien, J. R. R."), vec!["J. R. R. Tolkien"]);
        assert_eq!(fix_author("Carroll, Lewis, 1832-1898"), vec!["Lewis Carroll"]);
        assert_eq!(fix_author("Neil Gaiman & Terry Pratchett"), vec!["Neil Gaiman", "Terry Pratchett"]);
        assert_eq!(fix_author("刘慈欣 著"), vec!["刘慈欣"]);
        assert_eq!(fix_author("钱钟书、杨绛"), vec!["钱钟书", "杨绛"]);
        assert_eq!(fix_author("刘慈欣"), vec!["刘慈欣"]);
        assert_eq!(fix_author("Jane Austen"), vec!["Jane Austen"]);
        let s = book_rules(&book("Emma", &["Austen, Jane"]));
        let a = find(&s, "author_order", "authors").unwrap();
        assert_eq!(a.new, json!(["Jane Austen"]));
        // author_sort is derived from the new name: still "Austen, Jane"
        assert_eq!(bs_calibre::folder::author_sort("Jane Austen"), "Austen, Jane");
        assert!(book_rules(&book("三体", &["刘慈欣"])).iter().all(|s| s.rule != "author_order"));
    }

    #[test]
    fn filename_en_zh() {
        assert_eq!(split_series("Leviathan Wakes (The Expanse 1)"), ("Leviathan Wakes".into(), Some(("The Expanse".into(), 1.0))));
        assert_eq!(split_series("Dune (Dune #1)"), ("Dune".into(), Some(("Dune".into(), 1.0))));
        assert_eq!(split_series("Foundation (Foundation, Book 3)"), ("Foundation".into(), Some(("Foundation".into(), 3.0))));
        assert_eq!(split_series("黑暗森林（三体 2）"), ("黑暗森林".into(), Some(("三体".into(), 2.0))));
        assert_eq!(split_series("Physics (2nd edition)").1, None);
        assert_eq!(split_series("Report (2019)").1, None);
        // TXT imported as "Frank Herbert - Dune (Dune 1)": title is the stem
        let mut b = book("Frank Herbert - Dune (Dune 1)", &[]);
        b.source_stem = Some("Frank Herbert - Dune (Dune 1)".into());
        let s = book_rules(&b);
        assert_eq!(find(&s, "filename", "title").unwrap().new, json!("Dune"));
        assert_eq!(find(&s, "filename", "authors").unwrap().new, json!(["Frank Herbert"]));
        assert_eq!(find(&s, "filename", "series").unwrap().new, json!([{"name": "Dune", "index": 1.0}]));
        // Chinese patterns
        let mut b = book("《三体》刘慈欣", &[]);
        b.source_stem = Some("《三体》刘慈欣".into());
        let s = book_rules(&b);
        assert_eq!(find(&s, "filename", "title").unwrap().new, json!("三体"));
        assert_eq!(find(&s, "filename", "authors").unwrap().new, json!(["刘慈欣"]));
        let mut b = book("[金庸] 天龙八部", &[]);
        b.source_stem = Some("[金庸] 天龙八部".into());
        let s = book_rules(&b);
        assert_eq!(find(&s, "filename", "title").unwrap().new, json!("天龙八部"));
        // a curated title is not replaced; missing series is still offered
        let mut b = book("Leviathan Wakes", &["James S. A. Corey"]);
        b.source_stem = Some("James S. A. Corey - Leviathan Wakes (The Expanse 1)".into());
        let s = book_rules(&b);
        assert!(find(&s, "filename", "title").is_none());
        assert!(find(&s, "filename", "series").is_some());
    }

    #[test]
    fn language_detection() {
        let en = "It was the best of times, it was the worst of times, it was the age of wisdom, and it was the age of foolishness, that was the season";
        assert_eq!(detect_language(en).map(|x| x.0), Some("en"));
        let fr = "Il était une fois une petite fille de village, la plus jolie qu'on eût su voir; sa mère en était folle, et sa mère-grand plus folle encore et pour la";
        assert_eq!(detect_language(fr).map(|x| x.0), Some("fr"));
        let de = "Als Gregor Samsa eines Morgens aus unruhigen Träumen erwachte, fand er sich in seinem Bett zu einem ungeheueren Ungeziefer verwandelt und die Decke";
        assert_eq!(detect_language(de).map(|x| x.0), Some("de"));
        assert_eq!(detect_language("汪淼觉得，来找他的这四个人是一个奇怪的组合，两名警察和两名军人").map(|x| x.0), Some("zh"));
        assert_eq!(detect_language("吾輩は猫である。名前はまだ無い。どこで生れたかとんと見当がつかぬ。").map(|x| x.0), Some("ja"));
        assert_eq!(detect_language("Все счастливые семьи похожи друг на друга").map(|x| x.0), Some("ru"));
        assert_eq!(detect_language("Dune"), None);
        let mut b = book("三体", &["刘慈欣"]);
        b.text = Some("汪淼觉得，来找他的这四个人是一个奇怪的组合".repeat(20));
        let s = book_rules(&b);
        assert_eq!(find(&s, "language", "languages").unwrap().new, json!(["zh"]));
        b.languages = vec!["zh".into()];
        assert!(book_rules(&b).iter().all(|s| s.rule != "language"));
    }

    #[test]
    fn weak_metadata() {
        let mut b = book("scan0001", &[]);
        b.source_stem = Some("scan0001".into());
        let s = book_rules(&b);
        let w = s.iter().find(|s| s.rule == "weak").unwrap();
        assert_eq!(w.note.as_deref(), Some("title,authors"));
        assert!(book_rules(&book("Dune", &["Frank Herbert"])).iter().all(|s| s.rule != "weak"));
    }

    #[test]
    fn duplicates() {
        let d = |id: i64, t: &str, a: &[&str], isbn: &[&str]| DupInput {
            id,
            title: t.into(),
            authors: a.iter().map(|s| s.to_string()).collect(),
            isbns: isbn.iter().map(|s| s.to_string()).collect(),
            series: vec![],
        };
        let books = vec![
            d(1, "The Three-Body Problem", &["Cixin Liu"], &[]),
            d(2, "Three-Body Problem (Remembrance of Earth's Past)", &["Liu Cixin"], &[]),
            d(3, "三体", &["刘慈欣"], &["9787536692930"]),
            d(4, "三体（典藏版）", &["刘慈欣"], &[]),
            d(5, "Dune", &["Frank Herbert"], &["9780441172719"]),
            d(6, "Dune Messiah", &["Frank Herbert"], &[]),
            d(7, "Something Else", &["X Y"], &["9780441172719"]),
            d(8, "Harry Potter and the Philosopher's Stone", &["J. K. Rowling"], &[]),
            d(9, "Harry Potter and the Philosophers Stone", &["J.K. Rowling"], &[]),
            d(10, "Volume 1", &["A B"], &[]),
            d(11, "Volume 2", &["A B"], &[]),
            d(12, "天龙八部（一）", &["金庸"], &[]),
            d(13, "天龙八部（二）", &["金庸"], &[]),
            d(14, "Pride and Prejudice", &["Jane Austen"], &[]),
            d(15, "Pride & Prejudice", &["Austen, Jane"], &[]),
        ];
        let p = find_duplicates(&books);
        let has = |a: i64, b: i64| p.iter().find(|x| x.a == a && x.b == b);
        assert_eq!(has(1, 2).unwrap().why, "exact");
        assert_eq!(has(3, 4).unwrap().why, "exact");
        assert_eq!(has(5, 7).unwrap().why, "isbn");
        assert!(has(5, 6).is_none(), "Dune ≠ Dune Messiah");
        assert!(has(8, 9).is_some(), "fuzzy Harry Potter");
        assert!(has(10, 11).is_none(), "volume numbers differ");
        assert!(has(12, 13).is_some() == false, "Chinese volume markers inside brackets are dropped, but 一/二 differ");
        assert!(has(14, 15).is_some(), "& vs and with reversed author");
    }

    #[test]
    fn dup_index() {
        let d = |id: i64, t: &str, a: &[&str], isbn: &[&str], series: &[(&str, f64)]| DupInput { id, title: t.into(), authors: a.iter().map(|s| s.to_string()).collect(), isbns: isbn.iter().map(|s| s.to_string()).collect(), series: series.iter().map(|(n, i)| (n.to_string(), *i)).collect() };
        let have = vec![d(1, "The Three-Body Problem", &["Cixin Liu"], &[], &[]), d(2, "Dune", &["Frank Herbert"], &["9780441172719"], &[]), d(3, "Foundation", &["Isaac Asimov"], &[], &[("Foundation", 1.0)]), d(4, "Untitled", &[], &[], &[])];
        let ix = DupIndex::new(&have);
        assert_eq!(ix.find(&d(0, "Something else entirely", &["X Y"], &["9780441172719"], &[])), Some((2, "isbn")));
        assert_eq!(ix.find(&d(0, "Three-Body Problem (Remembrance of Earth's Past)", &["Liu Cixin"], &[], &[])), Some((1, "title_authors")));
        assert_eq!(ix.find(&d(0, "Dune", &["Someone Else"], &[], &[])), None, "same title, other author");
        assert_eq!(ix.find(&d(0, "Dune Messiah", &["Frank Herbert"], &[], &[])), None, "no fuzzy titles");
        assert_eq!(ix.find(&d(0, "Foundation", &["Isaac Asimov"], &[], &[("Foundation", 2.0)])), None, "same series, other index");
        assert_eq!(ix.find(&d(0, "Untitled", &[], &[], &[])), None, "no author-less matches");
        assert_eq!(ix.find(&d(0, "Untitled", &["A B"], &[], &[])), None);
    }

    #[test]
    fn dup_index_groups() {
        let d = |id: i64, t: &str, a: &[&str], isbn: &[&str], series: &[(&str, f64)]| DupInput { id, title: t.into(), authors: a.iter().map(|s| s.to_string()).collect(), isbns: isbn.iter().map(|s| s.to_string()).collect(), series: series.iter().map(|(n, i)| (n.to_string(), *i)).collect() };
        let books = vec![
            d(10, "Dune", &["Frank Herbert"], &["9780441172719"], &[]),
            d(11, "Dune (Deluxe Edition)", &["Herbert, Frank"], &[], &[]),
            d(12, "Some other title", &["X"], &["9780441172719"], &[]),
            d(13, "Foundation", &["Isaac Asimov"], &[], &[("Foundation", 1.0)]),
            d(14, "Foundation", &["Isaac Asimov"], &[], &[("Foundation", 2.0)]),
            d(15, "Untitled", &[], &[], &[]),
            d(16, "Untitled", &[], &[], &[]),
            d(17, "三体", &["刘慈欣"], &[], &[]),
            d(18, "三体", &["刘慈欣"], &["9787536692930"], &[]),
            d(19, "Dune Messiah", &["Frank Herbert"], &[], &[]),
            d(20, "Vol 1", &["A B"], &[], &[]),
            d(21, "Vol 2", &["A B"], &[], &[]),
        ];
        let g = DupIndex::new(&books).groups();
        assert_eq!(g, vec![DupGroup { ids: vec![10, 11, 12], why: vec!["isbn", "title_authors"] }, DupGroup { ids: vec![17, 18], why: vec!["title_authors"] }]);
        // linear in practice: 20 000 books, a handful of groups, well under a second
        let many: Vec<DupInput> = (0..20_000).map(|i| d(i, &format!("Book {} {}", i, i * 7919 % 10007), &[&format!("Author {}", i % 997)], &[&format!("978{:010}", i)], &[])).chain([d(-1, &format!("Book 5 {}", 5 * 7919 % 10007), &["Author 5"], &[], &[]), d(-2, "x", &["y"], &["9780000000007"], &[])]).collect();
        let t = std::time::Instant::now();
        let g = DupIndex::new(&many).groups();
        assert_eq!(g.iter().map(|x| x.ids.clone()).collect::<Vec<_>>(), vec![vec![-2, 7], vec![-1, 5]]);
        assert!(t.elapsed().as_secs_f64() < 2.0, "{:?}", t.elapsed());
    }

    #[test]
    fn file_problems() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("x.epub");
        std::fs::write(&p, b"not a zip").unwrap();
        assert_eq!(file_problem("EPUB", &p, 9).as_deref(), Some("zip"));
        assert_eq!(file_problem("EPUB", &p, 10).as_deref(), Some("size"));
        assert_eq!(file_problem("EPUB", &d.path().join("nope"), 1).as_deref(), Some("missing"));
        let q = d.path().join("x.pdf");
        std::fs::write(&q, b"%PDF-1.4\n...").unwrap();
        assert_eq!(file_problem("PDF", &q, 12), None);
    }
}
