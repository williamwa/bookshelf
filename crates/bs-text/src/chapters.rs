//! Chapter detection for plain-text books.
//!
//! A heading is a short line on its own:
//!
//! * Chinese: `第X章/回/节/卷/集/部/篇/话`（X in Arabic, full-width or
//!   Chinese numerals, optionally after `正文`), `序章`, `楔子`, `引子`,
//!   `序`, `前言`, `后记`, `尾声`, `终章`, `番外…`, `完本感言`;
//! * English: `Chapter 12`, `CHAPTER IV`, `Chapter Twelve`, `Part II`,
//!   `Book One`, `Prologue`, `Epilogue`, `Preface` …;
//! * when none of those occur: a numbered sequence (`1.` / `1、` / `一、` /
//!   a bare Roman numeral) counting up from 1.
//!
//! A run of three or more headings with nothing between them is a table of
//! contents and is not split. Text before the first heading becomes a front
//! section titled by its first line. No headings at all → fixed-size parts;
//! very long chapters are split at line boundaries. Sections cover the text
//! contiguously, in order, so section *i* is spine item *i* of the generated
//! EPUB and full-text section *i*.

/// Version of the built-in chapter rules. **Bump it whenever a change to
/// this module can move a section boundary** (new heading pattern, TOC or
/// size thresholds …): reading positions and highlights are EPUB CFIs into
/// the sections, so the app records per book which version split it (see
/// [`split_with`]) and offers a re-split when the book is behind.
pub const RULES_VERSION: u32 = 1;
/// Oldest rule version [`split_with`] can still reproduce.
pub const OLDEST_RULES: u32 = 1;

/// The rule version a book recorded as `v` is actually split with: `v` while
/// it can still be reproduced, otherwise the current rules.
pub fn effective_rules(v: u32) -> u32 {
    if (OLDEST_RULES..=RULES_VERSION).contains(&v) {
        v
    } else {
        RULES_VERSION
    }
}

/// [`split`] with the rules of version `v` (see [`effective_rules`]), so a
/// book keeps its sections — and its CFIs — until the user re-splits it.
/// When the rules change, keep the old behaviour reachable here behind its
/// version (e.g. `1 => split_v1(text)`) for as long as `OLDEST_RULES` allows.
pub fn split_with(text: &str, v: u32) -> Vec<Section> {
    // only one rule set so far, so every reproducible version is the current one
    debug_assert_eq!(effective_rules(v), RULES_VERSION);
    split(text)
}

/// Split a chapter longer than this (bytes) …
pub const MAX_SECTION: usize = 256 << 10;
/// … into parts of about this size; also the size of fixed-size parts.
pub const PART: usize = 128 << 10;

#[derive(Debug, Clone, PartialEq)]
pub struct Section {
    /// TOC label.
    pub title: String,
    /// 0 = volume / part, 1 = chapter.
    pub level: u8,
    /// Byte range in the text: `[start, body)` is the heading line (empty
    /// for untitled sections), `[body, end)` the content.
    pub start: usize,
    pub body: usize,
    pub end: usize,
    /// Title shown as a heading in the section (false for front matter,
    /// fixed-size parts and continuation parts).
    pub heading: bool,
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Kind {
    Primary(u8),
    /// numbered-sequence candidate with its number
    Seq(u32),
}

struct Cand {
    start: usize,
    end: usize,
    title: String,
    kind: Kind,
}

const CN_NUM: &str = "0123456789０１２３４５６７８９零〇一二两三四五六七八九十百千万壹贰贰叁肆伍陆柒捌玖拾佰仟";
const CN_UNIT_VOL: &str = "卷集部篇";
const CN_UNIT_CH: &str = "章回节節话話幕";
const CN_SPECIAL: &[&str] = &["序章", "序言", "序幕", "楔子", "引子", "前言", "引言", "后记", "後記", "尾声", "尾聲", "终章", "終章", "番外", "后序", "後序", "完本感言", "卷首语", "序", "跋"];
const EN_CH: &[&str] = &["chapter", "chap.", "ch."];
const EN_VOL: &[&str] = &["part", "book", "volume", "vol."];
const EN_SPECIAL: &[&str] = &["prologue", "epilogue", "preface", "foreword", "introduction", "afterword", "interlude", "postscript", "appendix"];
const EN_WORDS: &[&str] = &[
    "one", "two", "three", "four", "five", "six", "seven", "eight", "nine", "ten", "eleven", "twelve", "thirteen", "fourteen", "fifteen", "sixteen", "seventeen", "eighteen", "nineteen", "twenty", "thirty", "forty", "fifty", "sixty", "seventy", "eighty", "ninety", "hundred", "first", "second", "third", "fourth", "fifth", "sixth", "seventh", "eighth", "ninth", "tenth", "last", "final",
];

fn is_sep(c: char) -> bool {
    c.is_whitespace() || "：:、.．·—–-_|【】[]()（）「」『』《》\"“”'".contains(c)
}

/// Prose, not a heading: ends like a sentence or contains a full stop.
fn prose(line: &str) -> bool {
    line.ends_with(['。', '，', ',', '；', ';', '：']) || line.contains('。')
}

fn trim(l: &str) -> &str {
    l.trim_matches(|c: char| c.is_whitespace() || c == '\u{3000}' || c == '\u{feff}')
}

fn cn_numbered(l: &str) -> Option<u8> {
    let l = l.strip_prefix("正文").map(trim).unwrap_or(l);
    let rest = l.strip_prefix('第')?;
    let n = rest.chars().take_while(|c| CN_NUM.contains(*c)).count();
    if n == 0 || n > 12 {
        return None;
    }
    let mut it = rest.chars().skip(n);
    let unit = it.next()?;
    let level = if CN_UNIT_VOL.contains(unit) {
        0
    } else if CN_UNIT_CH.contains(unit) {
        1
    } else {
        return None;
    };
    let tail: String = it.collect();
    match tail.chars().next() {
        None => Some(level),
        Some(c) if is_sep(c) => Some(level),
        // "第一章风起" — fine when short; "第一节课上…" is prose
        Some(_) if tail.chars().count() <= 20 => Some(level),
        _ => None,
    }
}

fn cn_special(l: &str) -> bool {
    CN_SPECIAL.iter().any(|k| match l.strip_prefix(k) {
        Some("") => true,
        Some(t) => {
            let c = t.chars().next().unwrap();
            // 番外 often runs on: "番外一 xx", "番外篇"
            is_sep(c) || (*k == "番外" && t.chars().count() <= 20) || (k.chars().count() >= 2 && t.chars().count() <= 15 && CN_NUM.contains(c))
        }
        None => false,
    })
}

fn roman(s: &str) -> Option<u32> {
    if s.is_empty() || s.len() > 9 || !s.chars().all(|c| "IVXLCDM".contains(c)) {
        return None;
    }
    let v = |c| match c {
        'I' => 1,
        'V' => 5,
        'X' => 10,
        'L' => 50,
        'C' => 100,
        'D' => 500,
        _ => 1000,
    };
    let cs: Vec<u32> = s.chars().map(v).collect();
    let mut n = 0i64;
    for i in 0..cs.len() {
        if i + 1 < cs.len() && cs[i] < cs[i + 1] {
            n -= cs[i] as i64;
        } else {
            n += cs[i] as i64;
        }
    }
    (n > 0).then_some(n as u32)
}

/// `Chapter 12`, `CHAPTER IV.`, `Part Two: The Return`.
fn en_heading(l: &str) -> Option<u8> {
    if !l.starts_with(|c: char| c.is_ascii_alphabetic()) {
        return None;
    }
    let low = l.to_ascii_lowercase();
    for k in EN_SPECIAL {
        if let Some(t) = low.strip_prefix(k) {
            if t.is_empty() || t.starts_with(is_sep) {
                return Some(1);
            }
        }
    }
    let (level, rest) = EN_CH.iter().map(|k| (1u8, k)).chain(EN_VOL.iter().map(|k| (0u8, k))).find_map(|(lv, k)| low.strip_prefix(k).map(|r| (lv, r)))?;
    // the word must end there: "Chapterhouse" is not a heading
    let rest = rest.strip_prefix(|c: char| c.is_whitespace() || c == '.')?.trim_start();
    let num_len = rest.find(|c: char| !c.is_ascii_alphanumeric()).unwrap_or(rest.len());
    let num = &rest[..num_len];
    let orig_num = &l[l.len() - rest.len()..][..num_len];
    let ok = !num.is_empty() && (num.chars().all(|c| c.is_ascii_digit()) || roman(&orig_num.to_ascii_uppercase()).is_some() || EN_WORDS.iter().any(|w| num == *w || num.starts_with(w) && num[w.len()..].chars().all(|c| c.is_ascii_alphabetic()) && num.len() <= 14));
    if !ok {
        return None;
    }
    let tail = &rest[num_len..];
    if !(tail.is_empty() || tail.starts_with(is_sep)) {
        return None;
    }
    // "Chapter one was dull, he said." is prose
    if tail.chars().count() > 70 || tail.trim_end().ends_with([',', ';']) {
        return None;
    }
    Some(level)
}

const CN_DIGITS: &str = "〇一二三四五六七八九";

/// Value of a Chinese numeral up to the thousands ("十二", "一百零五").
fn cn_value(s: &str) -> Option<u32> {
    if s.is_empty() {
        return None;
    }
    let (mut total, mut cur) = (0u32, 0u32);
    for c in s.chars() {
        if let Some(d) = CN_DIGITS.chars().position(|x| x == c) {
            cur = d as u32;
        } else if c == '两' {
            cur = 2;
        } else if c == '零' {
            cur = 0;
        } else {
            let m = match c {
                '十' => 10,
                '百' => 100,
                '千' => 1000,
                _ => return None,
            };
            total += cur.max(if m == 10 { 1 } else { 0 }) * m;
            cur = 0;
        }
    }
    Some(total + cur)
}

/// `1.` `1、` `12 标题` `一、标题` `IV` — a numbered-list item that may be a
/// heading if they form a sequence.
fn seq_candidate(l: &str) -> Option<u32> {
    if l.chars().count() > 30 || prose(l) {
        return None;
    }
    let d = l.find(|c: char| !c.is_ascii_digit()).unwrap_or(l.len());
    if d > 0 && d <= 4 {
        let n: u32 = l[..d].parse().ok()?;
        let t = &l[d..];
        return (t.is_empty() || t.starts_with(['.', '、', '．', ' ', '\u{3000}', ')', '）'])).then_some(n);
    }
    let c = l.chars().take_while(|c| CN_DIGITS.contains(*c) || "十百两零".contains(*c)).count();
    if c > 0 {
        let head: String = l.chars().take(c).collect();
        let t = &l[head.len()..];
        if t.starts_with('、') || t.is_empty() {
            return cn_value(&head);
        }
        return None;
    }
    let r = l.trim_end_matches('.');
    if r.len() == l.len() || r.len() + 1 == l.len() {
        return roman(r);
    }
    None
}

fn classify(l: &str) -> Option<Kind> {
    let n = l.chars().count();
    if n == 0 || n > 80 {
        return None;
    }
    if n <= 40 && !prose(l) {
        if let Some(lv) = cn_numbered(l) {
            return Some(Kind::Primary(lv));
        }
        if cn_special(l) {
            return Some(Kind::Primary(1));
        }
    }
    if let Some(lv) = en_heading(l) {
        return Some(Kind::Primary(lv));
    }
    seq_candidate(l).map(Kind::Seq)
}

/// Clean TOC label from a heading line.
fn label(l: &str) -> String {
    let mut s = String::with_capacity(l.len());
    let mut sp = false;
    for c in l.chars() {
        if c.is_whitespace() || c == '\u{3000}' {
            sp = true;
        } else {
            if sp && !s.is_empty() {
                s.push(' ');
            }
            sp = false;
            s.push(c);
        }
    }
    s
}

fn first_line_title(text: &str, max: usize) -> String {
    let l = text.lines().map(trim).find(|l| !l.is_empty()).unwrap_or("");
    let mut t: String = label(l).chars().take(max).collect();
    if l.chars().count() > max {
        t.push('…');
    }
    t
}

fn is_cjk(text: &str) -> bool {
    let (mut han, mut other) = (0, 0);
    for c in text.chars().take(20_000) {
        if ('\u{3040}'..='\u{9fff}').contains(&c) || ('\u{ac00}'..='\u{d7af}').contains(&c) {
            han += 1;
        } else if c.is_alphabetic() {
            other += 1;
        }
    }
    han * 2 > other
}

/// Detect sections in `text` (see module docs).
pub fn split(text: &str) -> Vec<Section> {
    let mut cands = Vec::new();
    let mut pos = 0;
    for raw in text.split_inclusive('\n') {
        let l = trim(raw);
        if !l.is_empty() {
            if let Some(kind) = classify(l) {
                cands.push(Cand { start: pos, end: pos + raw.len(), title: label(l), kind });
            }
        }
        pos += raw.len();
    }
    let primary: Vec<Cand> = cands.iter().filter(|c| matches!(c.kind, Kind::Primary(_))).map(|c| Cand { title: c.title.clone(), ..*c }).collect();
    let heads = if primary.len() >= 2 { primary } else { sequence(cands) };
    let heads = drop_toc(text, heads);
    let mut out = Vec::new();
    let cjk = is_cjk(text);
    if heads.is_empty() {
        fixed(text, 0, text.len(), cjk, &mut out);
        return out;
    }
    if text[..heads[0].start].trim().chars().any(|c| !c.is_whitespace() && c != '\u{3000}') {
        let t = first_line_title(&text[..heads[0].start], 24);
        push_split(&mut out, Section { title: t, level: 1, start: 0, body: 0, end: heads[0].start, heading: false }, text);
    } else if heads[0].start > 0 {
        // blank lines before the first heading belong to it
    }
    let has_vol = heads.iter().any(|h| h.kind == Kind::Primary(0));
    for (i, h) in heads.iter().enumerate() {
        let start = if i == 0 && out.is_empty() { 0 } else { h.start };
        let end = heads.get(i + 1).map(|n| n.start).unwrap_or(text.len());
        let level = match h.kind {
            Kind::Primary(0) => 0,
            _ if has_vol => 1,
            _ => 1,
        };
        push_split(&mut out, Section { title: h.title.clone(), level, start, body: h.end, end, heading: true }, text);
    }
    out
}

/// Numbered candidates → the longest run counting up from 1 (allowing
/// non-heading lines in between); at least three.
fn sequence(cands: Vec<Cand>) -> Vec<Cand> {
    let seq: Vec<Cand> = cands.into_iter().filter(|c| matches!(c.kind, Kind::Seq(_))).collect();
    let mut best: Vec<usize> = Vec::new();
    for (i, c) in seq.iter().enumerate() {
        if c.kind != Kind::Seq(1) {
            continue;
        }
        let mut chain = vec![i];
        let mut want = 2;
        for (j, d) in seq.iter().enumerate().skip(i + 1) {
            if d.kind == Kind::Seq(want) {
                chain.push(j);
                want += 1;
            }
        }
        if chain.len() > best.len() {
            best = chain;
        }
    }
    if best.len() < 3 {
        return Vec::new();
    }
    let keep: std::collections::HashSet<usize> = best.into_iter().collect();
    seq.into_iter().enumerate().filter(|(i, _)| keep.contains(i)).map(|(_, c)| Cand { kind: Kind::Primary(1), ..c }).collect()
}

/// Drop runs of ≥3 headings with (almost) nothing between them: a table of
/// contents at the top of the file.
fn drop_toc(text: &str, heads: Vec<Cand>) -> Vec<Cand> {
    let empty = |i: usize| -> bool {
        let end = heads.get(i + 1).map(|n| n.start).unwrap_or(text.len());
        text[heads[i].end..end].chars().filter(|c| !c.is_whitespace() && *c != '\u{3000}').take(3).count() < 3
    };
    let mut drop = vec![false; heads.len()];
    let mut i = 0;
    while i < heads.len() {
        let mut j = i;
        while j < heads.len() && empty(j) {
            j += 1;
        }
        if j - i >= 3 {
            for d in &mut drop[i..j] {
                *d = true;
            }
        }
        i = j + 1;
    }
    heads.into_iter().zip(drop).filter(|(_, d)| !d).map(|(h, _)| h).collect()
}

/// Line boundary at or after `at` (or `end`).
fn line_after(text: &str, mut at: usize, end: usize) -> usize {
    while at < end && !text.is_char_boundary(at) {
        at += 1;
    }
    if at >= end {
        return end;
    }
    match text[at..end].find('\n') {
        Some(i) => at + i + 1,
        None => end,
    }
}

fn fixed(text: &str, start: usize, end: usize, cjk: bool, out: &mut Vec<Section>) {
    let mut s = start;
    let mut n = 1;
    while s < end {
        let mut e = line_after(text, (s + PART).min(end), end);
        // no newline for a long way: cut at a char boundary
        if e - s > MAX_SECTION {
            e = s + PART;
            while !text.is_char_boundary(e) {
                e += 1;
            }
        }
        let title = if cjk { format!("第 {n} 部分") } else { format!("Part {n}") };
        out.push(Section { title, level: 1, start: s, body: s, end: e, heading: false });
        s = e;
        n += 1;
    }
    if out.is_empty() {
        out.push(Section { title: if cjk { "正文".into() } else { "Text".into() }, level: 1, start, body: start, end, heading: false });
    }
}

/// Push a section, cutting a very long one into continuation parts.
fn push_split(out: &mut Vec<Section>, s: Section, text: &str) {
    if s.end - s.start <= MAX_SECTION {
        out.push(s);
        return;
    }
    let mut a = s.body;
    let mut first = true;
    let mut k = 2;
    while a < s.end {
        let mut e = line_after(text, (a + PART).min(s.end), s.end);
        if e - a > MAX_SECTION {
            e = a + PART;
            while !text.is_char_boundary(e) {
                e += 1;
            }
        }
        if s.end - e < PART / 4 {
            e = s.end;
        }
        if first {
            out.push(Section { end: e, ..s.clone() });
            first = false;
        } else {
            out.push(Section { title: format!("{} ({k})", s.title), level: s.level.max(1), start: a, body: a, end: e, heading: false });
            k += 1;
        }
        a = e;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn headings() {
        let yes = ["第一章", "第一章 风起云涌", "第12章：重逢", "第１２章", "第一百零八回 忠义堂", "正文 第三章 夜雨", "第二卷 江湖", "第十节", "楔子", "序章 开端", "番外一 小时候", "番外篇", "后记", "尾声", "完本感言", "第一章风起", "Chapter 1", "CHAPTER IV", "Chapter Twelve", "Chapter 3: The Road", "Part II", "BOOK ONE", "Prologue", "EPILOGUE", "Chapter XXI."];
        for y in yes {
            assert!(matches!(classify(y), Some(Kind::Primary(_))), "{y}");
        }
        let no = ["第一次见到他的时候，天已经黑了。", "第一章写得太长了，编辑说要删。", "第三个人走了进来", "Chapterhouse Dune", "Chapter one was dull, he said,", "Part of the problem was the weather.", "第一节课上完了。", "序列号", "The Book of Sand is a story by Borges, written in 1975, about an infinite book"];
        for n in no {
            assert!(!matches!(classify(n), Some(Kind::Primary(_))), "{n}");
        }
        assert_eq!(classify("第二卷 江湖"), Some(Kind::Primary(0)));
        assert_eq!(classify("Part II"), Some(Kind::Primary(0)));
        assert_eq!(classify("一、出发"), Some(Kind::Seq(1)));
        assert_eq!(classify("十二、归来"), Some(Kind::Seq(12)));
        assert_eq!(classify("3. Home"), Some(Kind::Seq(3)));
        assert_eq!(classify("XIV"), Some(Kind::Seq(14)));
        assert_eq!(cn_value("一百零五"), Some(105));
        assert_eq!(cn_value("二十"), Some(20));
    }
}
