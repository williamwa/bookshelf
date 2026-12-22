//! Boolean query language (F-207 smart shelves; also the main search box).
//!
//! A superset of [`crate::search`]'s syntax:
//!
//! * `a b` / `a AND b` / `a & b` — both; `a OR b` / `a | b` — either;
//!   `NOT a` / `-a` — negation; parentheses group: `(tag:sf OR tag:fantasy) -author:x`
//! * every leaf of the instant search works as before (`title:` `author:`
//!   `tag:` `series:` `publisher:` `isbn:` `format:` `rating:`, phrases,
//!   `field:=exact`), plus
//! * `rating:3..5` (stars, inclusive)
//! * `lang:zh` / `language:eng` (ISO 639-1/2 codes, English names, 中文/英文…)
//! * dates — `added:` (`date:`), `pubdate:` (`published:`), `modified:`:
//!   `added:2024`, `added:2024-03`, `pubdate:>=1990`, `pubdate:1900..1950`,
//!   `added:<30d` (newer than 30 days; `d w m y` units), `added:>1y` (older),
//!   `added:today`. An unknown publication date never matches a range.
//! * `status:reading|want|done|unread|none` — reading status from the app's
//!   user data ([`Ctx::reading`]). `unread` = neither reading nor done.
//! * `cover:true|false`, and `author|tag|series|publisher|format|isbn|lang|pubdate:true|false`
//!   (has a value / is empty)
//! * custom columns (Calibre custom columns, Bookshelf `custom_field`s; the
//!   label without `#`): `#genre:sf` (substring), `#genre:=SF` (exact),
//!   `#pages:>=300`, `#myrating:>=4` (stars), `#read:true|false` (bool columns:
//!   true / false-or-empty; other columns: has a value / is empty),
//!   `#bought:>=2020-01` (date columns; same date syntax as `added:`).
//!   An unknown column matches nothing.
//!
//! Operators are upper case (`OR`, `AND`, `NOT`), so `war and peace` still
//! searches three words. Evaluation returns the same per-row *tiers* as the
//! instant search: AND = worst tier, OR = best tier, NOT = tier 0 when the
//! operand does not match. A query with no operators and no new fields takes
//! the [`Library::search_tiers`] path unchanged.

use std::collections::HashMap;

use crate::search::{self, Clause, NO, PREFIX};
use crate::{Library, NONE};

#[derive(Debug, Clone, PartialEq)]
pub enum DateField {
    Added,
    Pub,
    Modified,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Has {
    Author,
    Tag,
    Series,
    Publisher,
    Format,
    Isbn,
    Lang,
    Pubdate,
    Cover,
    Rating,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Status {
    Reading,
    Want,
    Done,
    Unread,
    None,
}

/// A date bound, resolved against [`Ctx::now_unix`] at evaluation time.
#[derive(Debug, Clone, PartialEq)]
pub enum DateSpec {
    /// `[lo, hi)` in [`crate::parse_ts`] units; `i64::MIN`/`MAX` for open ends.
    Abs(i64, i64),
    /// Newer than `secs` ago (`newer = true`) or older.
    Age { secs: i64, newer: bool },
}

#[derive(Debug, Clone, PartialEq)]
pub enum Leaf {
    /// An instant-search clause (never negated; negation is [`Node::Not`]).
    Clause(Clause),
    /// Canonical language codes (any of).
    Lang(String),
    Date(DateField, DateSpec),
    /// Rating range in stars, inclusive.
    RatingRange(f64, f64),
    Status(Status),
    Has(Has, bool),
    /// A custom column (lower-case label without `#`) and the test.
    Custom(String, CustomTest),
}

/// Test on a custom column's values; how a value is read depends on the
/// column's datatype at evaluation time.
#[derive(Debug, Clone, PartialEq)]
pub enum CustomTest {
    /// `true` / `false`
    Has(bool),
    /// Raw value: a comparison (`>=4`, `<2020`), an exact `=x` or a substring.
    Value { raw: String, exact: bool },
}

#[derive(Debug, Clone, PartialEq)]
pub enum Node {
    All,
    Leaf(Leaf),
    And(Vec<Node>),
    Or(Vec<Node>),
    Not(Box<Node>),
}

#[derive(Debug, Clone)]
pub struct Query {
    pub root: Node,
    /// No operators, parentheses or new fields: plain instant search.
    simple: bool,
    text: String,
}

/// Reading state of one book (from the app's user data).
#[derive(Debug, Clone, Default)]
pub struct ReadState {
    pub status: Option<String>,
    pub fraction: f64,
}

/// Evaluation context.
#[derive(Default)]
pub struct Ctx<'a> {
    /// Seconds since the Unix epoch ("now" for relative dates).
    pub now_unix: i64,
    /// Book key (uuid, or `id:<n>`) → reading state. `None` = unknown: every
    /// book counts as unread.
    pub reading: Option<&'a HashMap<String, ReadState>>,
}

impl Ctx<'_> {
    pub fn now() -> i64 {
        std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0)
    }
}

// ---------------------------------------------------------------- tokens

#[derive(Debug, Clone, PartialEq)]
enum Tok {
    L,
    R,
    Or,
    And,
    Not,
    Word(String),
}

fn tokenize(q: &str) -> Vec<Tok> {
    let cs: Vec<char> = q.chars().collect();
    let n = cs.len();
    let mut i = 0;
    let mut out = Vec::new();
    while i < n {
        let c = cs[i];
        if c.is_whitespace() {
            i += 1;
            continue;
        }
        if c == '(' {
            out.push(Tok::L);
            i += 1;
            continue;
        }
        if c == ')' {
            out.push(Tok::R);
            i += 1;
            continue;
        }
        if c == '-' && i + 1 < n && !cs[i + 1].is_whitespace() {
            out.push(Tok::Not);
            i += 1;
            continue;
        }
        // a word: up to whitespace or a paren, quoted spans kept whole
        let s = i;
        while i < n && !cs[i].is_whitespace() && cs[i] != '(' && cs[i] != ')' {
            if cs[i] == '"' {
                i += 1;
                while i < n && cs[i] != '"' {
                    i += 1;
                }
            }
            i += 1;
        }
        let w: String = cs[s..i.min(n)].iter().collect();
        out.push(match w.as_str() {
            "OR" | "|" | "||" => Tok::Or,
            "AND" | "&" | "&&" => Tok::And,
            "NOT" => Tok::Not,
            _ => Tok::Word(w),
        });
    }
    out
}

// ---------------------------------------------------------------- parser

struct P {
    toks: Vec<Tok>,
    i: usize,
    depth: usize,
}

impl P {
    fn peek(&self) -> Option<&Tok> {
        self.toks.get(self.i)
    }
    fn or(&mut self) -> Result<Node, String> {
        let mut kids = vec![self.and()?];
        while self.peek() == Some(&Tok::Or) {
            self.i += 1;
            if matches!(self.peek(), None | Some(Tok::R) | Some(Tok::Or)) {
                return Err("E:Q_OR_MISSING".into());
            }
            kids.push(self.and()?);
        }
        Ok(if kids.len() == 1 { kids.pop().unwrap() } else { Node::Or(kids) })
    }
    fn and(&mut self) -> Result<Node, String> {
        let mut kids = Vec::new();
        loop {
            match self.peek() {
                None | Some(Tok::Or) => break,
                Some(Tok::R) => {
                    if self.depth == 0 {
                        return Err("E:Q_EXTRA_PAREN".into());
                    }
                    break;
                }
                Some(Tok::And) => {
                    self.i += 1;
                    continue;
                }
                _ => kids.push(self.unary()?),
            }
        }
        if kids.is_empty() {
            return Err("E:Q_MISSING".into());
        }
        Ok(if kids.len() == 1 { kids.pop().unwrap() } else { Node::And(kids) })
    }
    fn unary(&mut self) -> Result<Node, String> {
        match self.toks.get(self.i).cloned() {
            Some(Tok::Not) => {
                self.i += 1;
                if matches!(self.peek(), None | Some(Tok::R) | Some(Tok::Or) | Some(Tok::And)) {
                    return Err("E:Q_NOT_MISSING".into());
                }
                Ok(Node::Not(Box::new(self.unary()?)))
            }
            Some(Tok::L) => {
                self.i += 1;
                if self.peek() == Some(&Tok::R) {
                    self.i += 1;
                    return Ok(Node::All);
                }
                self.depth += 1;
                let n = self.or()?;
                self.depth -= 1;
                if self.peek() != Some(&Tok::R) {
                    return Err("E:Q_PAREN_MISSING".into());
                }
                self.i += 1;
                Ok(n)
            }
            Some(Tok::Word(w)) => {
                self.i += 1;
                leaf(&w)
            }
            _ => Err("E:Q_MISSING".into()),
        }
    }
}

/// Parse `q`. Errors (unbalanced parentheses, a dangling operator) are short
/// Chinese messages for the shelf editor. An empty query matches everything.
pub fn parse(q: &str) -> Result<Query, String> {
    let toks = tokenize(q);
    // the instant search knows `-x` but not the `NOT` keyword
    let simple = toks.iter().all(|t| matches!(t, Tok::Word(_) | Tok::Not)) && !q.split_whitespace().any(|w| w == "NOT");
    if toks.is_empty() {
        return Ok(Query { root: Node::All, simple: true, text: q.to_string() });
    }
    let mut p = P { toks, i: 0, depth: 0 };
    let root = p.or()?;
    if p.i < p.toks.len() {
        return Err("E:Q_EXTRA_PAREN".into());
    }
    let root = simplify(root);
    let simple = simple && only_clauses(&root);
    Ok(Query { root, simple, text: q.to_string() })
}

fn only_clauses(n: &Node) -> bool {
    match n {
        Node::All => true,
        Node::Leaf(Leaf::Clause(_)) => true,
        Node::Leaf(_) => false,
        Node::Not(k) => matches!(**k, Node::Leaf(Leaf::Clause(_)) | Node::All),
        Node::And(ks) => ks.iter().all(only_clauses),
        Node::Or(_) => false,
    }
}

/// Drop `All` operands of AND, collapse single-child groups.
fn simplify(n: Node) -> Node {
    match n {
        Node::And(ks) => {
            let mut v: Vec<Node> = ks.into_iter().map(simplify).filter(|k| *k != Node::All).collect();
            match v.len() {
                0 => Node::All,
                1 => v.pop().unwrap(),
                _ => Node::And(v),
            }
        }
        Node::Or(ks) => {
            let v: Vec<Node> = ks.into_iter().map(simplify).collect();
            if v.contains(&Node::All) {
                Node::All
            } else {
                Node::Or(v)
            }
        }
        Node::Not(k) => Node::Not(Box::new(simplify(*k))),
        x => x,
    }
}

fn boolish(v: &str) -> Option<bool> {
    match v.to_ascii_lowercase().as_str() {
        "true" | "yes" => Some(true),
        "false" | "no" => Some(false),
        _ => None,
    }
}

/// One leaf token (`field:value` or a bare term).
fn leaf(w: &str) -> Result<Node, String> {
    if let Some(rest) = w.strip_prefix('#') {
        if let Some(k) = rest.find(':').filter(|&k| k > 0 && rest[..k].chars().all(|c| c.is_alphanumeric() || c == '_')) {
            let label = rest[..k].to_lowercase();
            let mut val = rest[k + 1..].to_string();
            let exact = val.starts_with('=') && !val.starts_with("=>") && !val.starts_with("=<");
            if exact {
                val.remove(0);
            }
            let val = val.trim_matches('"').to_string();
            if val.is_empty() {
                return Ok(Node::All);
            }
            if !exact {
                if let Some(b) = boolish(&val) {
                    return Ok(Node::Leaf(Leaf::Custom(label, CustomTest::Has(b))));
                }
            }
            return Ok(Node::Leaf(Leaf::Custom(label, CustomTest::Value { raw: val, exact })));
        }
    }
    let (name, val) = match w.find(':') {
        Some(k) if k > 0 && w[..k].bytes().all(|b| b.is_ascii_alphabetic()) => (w[..k].to_ascii_lowercase(), w[k + 1..].trim_matches('"')),
        _ => (String::new(), ""),
    };
    let has = |h: Has| -> Option<Node> { boolish(val).map(|b| Node::Leaf(Leaf::Has(h, b))) };
    let special = match name.as_str() {
        "lang" | "language" | "languages" => {
            if let Some(n) = has(Has::Lang) {
                return Ok(n);
            }
            if val.is_empty() {
                return Ok(Node::All);
            }
            return Ok(Node::Leaf(Leaf::Lang(canon_lang(val))));
        }
        "added" | "date" | "timestamp" | "pubdate" | "published" | "modified" => {
            let f = match name.as_str() {
                "pubdate" | "published" => DateField::Pub,
                "modified" => DateField::Modified,
                _ => DateField::Added,
            };
            if f == DateField::Pub {
                if let Some(n) = has(Has::Pubdate) {
                    return Ok(n);
                }
            }
            if val.is_empty() {
                return Ok(Node::All);
            }
            return parse_date(val).map(|d| Node::Leaf(Leaf::Date(f, d))).ok_or_else(|| format!("E:Q_BAD_DATE|{}", serde_json::json!({"value": val})));
        }
        "status" | "read" => {
            if val.is_empty() {
                return Ok(Node::All);
            }
            let s = match val.to_ascii_lowercase().as_str() {
                "reading" | "在读" => Status::Reading,
                "want" | "wanted" | "想读" => Status::Want,
                "done" | "read" | "finished" | "读完" | "已读" => Status::Done,
                "unread" | "未读" => Status::Unread,
                "none" => Status::None,
                _ => return Err(format!("E:BAD_STATUS|{}", serde_json::json!({"value": val}))),
            };
            return Ok(Node::Leaf(Leaf::Status(s)));
        }
        "cover" => {
            if val.is_empty() {
                return Ok(Node::All);
            }
            return has(Has::Cover).ok_or_else(|| "E:Q_COVER_BOOL".into());
        }
        "author" | "authors" => has(Has::Author),
        "tag" | "tags" => has(Has::Tag),
        "series" => has(Has::Series),
        "publisher" => has(Has::Publisher),
        "format" | "formats" => has(Has::Format),
        "isbn" => has(Has::Isbn),
        "rating" => {
            if let Some((a, b)) = val.split_once("..") {
                let p = |s: &str, d: f64| if s.trim().is_empty() { Some(d) } else { s.trim().parse::<f64>().ok() };
                match (p(a, 0.0), p(b, 5.0)) {
                    (Some(a), Some(b)) => return Ok(Node::Leaf(Leaf::RatingRange(a, b))),
                    _ => return Err(format!("E:Q_BAD_RATING|{}", serde_json::json!({"value": val}))),
                }
            }
            None
        }
        _ => None,
    };
    if let Some(n) = special {
        return Ok(n);
    }
    let mut cs = search::parse(w);
    Ok(match cs.len() {
        0 => Node::All,
        1 => {
            let mut c = cs.pop().unwrap();
            let neg = std::mem::take(&mut c.neg);
            let n = Node::Leaf(Leaf::Clause(c));
            if neg {
                Node::Not(Box::new(n))
            } else {
                n
            }
        }
        _ => Node::And(cs.into_iter().map(|c| Node::Leaf(Leaf::Clause(c))).collect()),
    })
}

/// Canonical (ISO 639-2/T) code for a language name or code; unknown values
/// are returned lower-cased.
pub fn canon_lang(v: &str) -> String {
    let l = v.trim().to_lowercase();
    let c = match l.as_str() {
        "zh" | "zho" | "chi" | "chinese" | "中文" | "汉语" | "zh-cn" | "zh-tw" | "zh-hans" | "zh-hant" | "cmn" => "zho",
        "en" | "eng" | "english" | "英文" | "英语" | "en-us" | "en-gb" => "eng",
        "ja" | "jpn" | "japanese" | "日文" | "日语" => "jpn",
        "fr" | "fra" | "fre" | "french" | "法文" | "法语" => "fra",
        "de" | "deu" | "ger" | "german" | "德文" | "德语" => "deu",
        "es" | "spa" | "spanish" | "西班牙语" => "spa",
        "ru" | "rus" | "russian" | "俄文" | "俄语" => "rus",
        "ko" | "kor" | "korean" | "韩文" | "韩语" => "kor",
        "it" | "ita" | "italian" | "意大利语" => "ita",
        "pt" | "por" | "portuguese" | "葡萄牙语" => "por",
        _ => return l,
    };
    c.to_string()
}

// ---------------------------------------------------------------- dates

/// `parse_ts` units of a calendar instant.
fn enc(y: i64, mo: i64, d: i64) -> i64 {
    (((y * 12 + mo) * 31 + d) * 24) * 3600
}

/// `YYYY`, `YYYY-MM`, `YYYY-MM-DD` → `[lo, hi)`.
fn abs_range(s: &str) -> Option<(i64, i64)> {
    let parts: Vec<&str> = s.split(['-', '/', '.']).collect();
    let num = |x: &str| -> Option<i64> {
        if x.is_empty() || !x.bytes().all(|b| b.is_ascii_digit()) {
            None
        } else {
            x.parse().ok()
        }
    };
    match parts.as_slice() {
        [y] if y.len() == 4 => {
            let y = num(y)?;
            Some((enc(y, 1, 1), enc(y + 1, 1, 1)))
        }
        [y, m] if y.len() == 4 => {
            let (y, m) = (num(y)?, num(m)?);
            if !(1..=12).contains(&m) {
                return None;
            }
            Some((enc(y, m, 1), enc(y, m + 1, 1)))
        }
        [y, m, d] if y.len() == 4 => {
            let (y, m, d) = (num(y)?, num(m)?, num(d)?);
            if !(1..=12).contains(&m) || !(1..=31).contains(&d) {
                return None;
            }
            Some((enc(y, m, d), enc(y, m, d + 1)))
        }
        _ => None,
    }
}

/// `30d`, `2w`, `6m`, `1y` → seconds.
fn age_secs(s: &str) -> Option<i64> {
    let s = s.trim();
    let (n, unit) = s.split_at(s.find(|c: char| !c.is_ascii_digit())?);
    let n: i64 = n.parse().ok()?;
    let day = 86_400;
    Some(n * match unit.to_ascii_lowercase().as_str() {
        "d" | "day" | "days" | "天" => day,
        "w" | "week" | "weeks" | "周" => 7 * day,
        "m" | "month" | "months" | "月" | "个月" => 30 * day,
        "y" | "year" | "years" | "年" => 365 * day,
        _ => return None,
    })
}

fn parse_date(v: &str) -> Option<DateSpec> {
    let v = v.trim();
    if let Some((a, b)) = v.split_once("..") {
        let lo = if a.trim().is_empty() { i64::MIN } else { abs_range(a.trim())?.0 };
        let hi = if b.trim().is_empty() { i64::MAX } else { abs_range(b.trim())?.1 };
        return Some(DateSpec::Abs(lo, hi));
    }
    let (op, rest) = ["<=", ">=", "<", ">", "="]
        .iter()
        .find_map(|op| v.strip_prefix(op).map(|r| (*op, r.trim())))
        .unwrap_or(("", v));
    if matches!(rest.to_ascii_lowercase().as_str(), "today" | "今天") {
        // since the start of today: handled as an age bound at eval time
        return Some(DateSpec::Age { secs: -1, newer: !op.starts_with('>') });
    }
    if let Some(secs) = age_secs(rest) {
        return Some(DateSpec::Age { secs, newer: !op.starts_with('>') });
    }
    let (lo, hi) = abs_range(rest)?;
    Some(match op {
        ">" => DateSpec::Abs(hi, i64::MAX),
        ">=" => DateSpec::Abs(lo, i64::MAX),
        "<" => DateSpec::Abs(i64::MIN, lo),
        "<=" => DateSpec::Abs(i64::MIN, hi),
        _ => DateSpec::Abs(lo, hi),
    })
}

/// The pubdate Calibre stores for "unknown" (0101-01-01) and anything that
/// failed to parse.
fn unknown_date(ts: i64) -> bool {
    ts == i64::MIN || ts < enc(102, 1, 1)
}

// ---------------------------------------------------------------- evaluation

impl Query {
    pub fn is_all(&self) -> bool {
        self.root == Node::All
    }
    /// Does evaluation read [`Ctx::reading`]?
    pub fn needs_status(&self) -> bool {
        fn walk(n: &Node) -> bool {
            match n {
                Node::Leaf(Leaf::Status(_)) => true,
                Node::And(v) | Node::Or(v) => v.iter().any(walk),
                Node::Not(k) => walk(k),
                _ => false,
            }
        }
        walk(&self.root)
    }
    /// Does evaluation depend on the current time?
    pub fn needs_time(&self) -> bool {
        fn walk(n: &Node) -> bool {
            match n {
                Node::Leaf(Leaf::Date(_, DateSpec::Age { .. })) => true,
                Node::And(v) | Node::Or(v) => v.iter().any(walk),
                Node::Not(k) => walk(k),
                _ => false,
            }
        }
        walk(&self.root)
    }
}

/// Book key used by the app's user data: uuid, or `id:<n>`.
pub fn book_key(lib: &Library, r: usize) -> String {
    let u = lib.uuid.get(r);
    if u.is_empty() {
        format!("id:{}", lib.ids[r])
    } else {
        u.to_string()
    }
}

fn unix_to_ts(secs: i64) -> i64 {
    crate::parse_ts(&crate::folder::fmt_unix(secs))
}

impl Library {
    /// Per-row tiers for a parsed query (`None` = no constraint).
    pub fn query_tiers(&self, q: &Query, ctx: &Ctx) -> Option<Vec<u8>> {
        if q.is_all() {
            return None;
        }
        if q.simple {
            return self.search_tiers(&q.text);
        }
        Some(self.eval(&q.root, ctx))
    }

    /// Main search box: the boolean language when `q` parses, else the plain
    /// instant search (a stray parenthesis while typing never errors).
    pub fn search_tiers_ctx(&self, q: &str, ctx: &Ctx) -> Option<Vec<u8>> {
        match parse(q) {
            Ok(p) => self.query_tiers(&p, ctx),
            Err(_) => self.search_tiers(q),
        }
    }

    /// Matching rows (any tier), ascending.
    pub fn query_rows(&self, q: &Query, ctx: &Ctx) -> Vec<u32> {
        match self.query_tiers(q, ctx) {
            None => (0..self.len() as u32).collect(),
            Some(t) => t.iter().enumerate().filter(|(_, &x)| x != NO).map(|(r, _)| r as u32).collect(),
        }
    }

    fn eval(&self, n: &Node, ctx: &Ctx) -> Vec<u8> {
        let len = self.len();
        match n {
            Node::All => vec![PREFIX; len],
            Node::Leaf(l) => self.eval_leaf(l, ctx),
            Node::Not(k) => self.eval(k, ctx).into_iter().map(|t| if t == NO { PREFIX } else { NO }).collect(),
            Node::And(ks) => {
                let mut acc = self.eval(&ks[0], ctx);
                for k in &ks[1..] {
                    if acc.iter().all(|&t| t == NO) {
                        break;
                    }
                    let v = self.eval(k, ctx);
                    for (a, b) in acc.iter_mut().zip(v) {
                        *a = if *a == NO || b == NO { NO } else { (*a).max(b) };
                    }
                }
                acc
            }
            Node::Or(ks) => {
                let mut acc = self.eval(&ks[0], ctx);
                for k in &ks[1..] {
                    let v = self.eval(k, ctx);
                    for (a, b) in acc.iter_mut().zip(v) {
                        *a = (*a).min(b);
                    }
                }
                acc
            }
        }
    }

    fn eval_leaf(&self, l: &Leaf, ctx: &Ctx) -> Vec<u8> {
        let n = self.len();
        let b = |f: &dyn Fn(usize) -> bool| -> Vec<u8> { (0..n).map(|r| if f(r) { PREFIX } else { NO }).collect() };
        match l {
            Leaf::Clause(c) => self.scan_all(&self.prepare(c)),
            Leaf::Lang(code) => {
                let mask: Vec<bool> = (0..self.dict_languages.name.len()).map(|i| canon_lang(self.dict_languages.name.get(i)) == *code).collect();
                b(&|r| self.languages.of(r).iter().any(|&i| mask[i as usize]))
            }
            Leaf::RatingRange(lo, hi) => b(&|r| {
                let v = self.rating[r] as f64 / 2.0;
                v + 0.001 >= *lo && v <= *hi + 0.001
            }),
            Leaf::Date(f, spec) => {
                let col = match f {
                    DateField::Added => &self.timestamp,
                    DateField::Pub => &self.pubdate,
                    DateField::Modified => &self.last_modified,
                };
                let (lo, hi) = match spec {
                    DateSpec::Abs(lo, hi) => (*lo, *hi),
                    DateSpec::Age { secs, newer } => {
                        let at = if *secs < 0 {
                            let now = ctx.now_unix;
                            unix_to_ts(now - now.rem_euclid(86_400))
                        } else {
                            unix_to_ts(ctx.now_unix - secs)
                        };
                        if *newer {
                            (at, i64::MAX)
                        } else {
                            (i64::MIN, at)
                        }
                    }
                };
                b(&|r| {
                    let t = col[r];
                    !unknown_date(t) && t >= lo && t < hi
                })
            }
            Leaf::Status(s) => {
                let state = |r: usize| -> (&str, f64) {
                    let Some(m) = ctx.reading else { return ("", 0.0) };
                    match m.get(&book_key(self, r)) {
                        None => ("", 0.0),
                        Some(x) => {
                            let st = x.status.as_deref().unwrap_or("");
                            let st = if st.is_empty() && x.fraction >= 0.99 {
                                "done"
                            } else if st.is_empty() && x.fraction > 0.0 {
                                "reading"
                            } else {
                                st
                            };
                            (st, x.fraction)
                        }
                    }
                };
                b(&|r| {
                    let (st, _) = state(r);
                    match s {
                        Status::Reading => st == "reading",
                        Status::Want => st == "want",
                        Status::Done => st == "done",
                        Status::Unread => st != "reading" && st != "done",
                        Status::None => st.is_empty(),
                    }
                })
            }
            Leaf::Custom(label, test) => self.eval_custom(label, test),
            Leaf::Has(h, want) => {
                let isbn: Vec<bool> = if *h == Has::Isbn {
                    let mut v = vec![false; n];
                    for (r, ty, val) in &self.identifiers {
                        if ty.eq_ignore_ascii_case("isbn") && !val.trim().is_empty() {
                            v[*r as usize] = true;
                        }
                    }
                    v
                } else {
                    Vec::new()
                };
                b(&|r| {
                    let has = match h {
                        Has::Author => !self.authors.of(r).is_empty(),
                        Has::Tag => !self.tags.of(r).is_empty(),
                        Has::Series => self.series[r] != NONE,
                        Has::Publisher => self.publisher[r] != NONE,
                        Has::Format => self.formats[r] != 0,
                        Has::Isbn => isbn[r],
                        Has::Lang => !self.languages.of(r).is_empty(),
                        Has::Pubdate => !unknown_date(self.pubdate[r]),
                        Has::Cover => self.has_cover[r],
                        Has::Rating => self.rating[r] > 0,
                    };
                    has == *want
                })
            }
        }
    }
}

/// `op` + number (`>=4`, `<2.5`, `7`).
fn num_cmp(raw: &str) -> Option<(search::Cmp, f64)> {
    use search::Cmp;
    let (op, rest) = [(">=", Cmp::Ge), ("<=", Cmp::Le), (">", Cmp::Gt), ("<", Cmp::Lt), ("=", Cmp::Eq)]
        .into_iter()
        .find_map(|(p, c)| raw.strip_prefix(p).map(|r| (c, r)))
        .unwrap_or((Cmp::Eq, raw));
    Some((op, rest.trim().trim_end_matches(['*', '★']).parse::<f64>().ok()?))
}

fn cmp_ok(op: &search::Cmp, v: f64, x: f64) -> bool {
    use search::Cmp;
    match op {
        Cmp::Eq => (v - x).abs() < 1e-9,
        Cmp::Lt => v < x,
        Cmp::Le => v <= x + 1e-9,
        Cmp::Gt => v > x,
        Cmp::Ge => v + 1e-9 >= x,
    }
}

fn truthy(v: &str) -> bool {
    matches!(v.trim().to_ascii_lowercase().as_str(), "1" | "true" | "yes")
}

impl Library {
    fn eval_custom(&self, label: &str, test: &CustomTest) -> Vec<u8> {
        let n = self.len();
        let mut out = vec![NO; n];
        let Some(col) = self.custom.iter().find(|c| c.label.trim_start_matches('#').eq_ignore_ascii_case(label)) else { return out };
        let dt = col.datatype.as_str();
        // per-row: does any value match?
        let mut any = vec![false; n];
        let value_ok: Box<dyn Fn(&str) -> bool> = match test {
            CustomTest::Has(want) => {
                if dt == "bool" {
                    let want = *want;
                    Box::new(move |v: &str| truthy(v) == want)
                } else {
                    Box::new(|v: &str| !v.trim().is_empty())
                }
            }
            CustomTest::Value { raw, exact } => match dt {
                "int" | "float" | "rating" => match num_cmp(raw) {
                    Some((op, x)) => {
                        let scale = if dt == "rating" { 0.5 } else { 1.0 };
                        Box::new(move |v: &str| v.trim().parse::<f64>().map(|y| cmp_ok(&op, y * scale, x)).unwrap_or(false))
                    }
                    None => Box::new(|_: &str| false),
                },
                "datetime" | "date" => match parse_date(raw) {
                    Some(DateSpec::Abs(lo, hi)) => Box::new(move |v: &str| {
                        let v = v.trim();
                        let t = crate::parse_ts(&if v.len() == 10 { format!("{v} 00:00:00") } else { v.to_string() });
                        !unknown_date(t) && t >= lo && t < hi
                    }),
                    _ => Box::new(|_: &str| false),
                },
                "bool" => {
                    let want = boolish(raw).unwrap_or(truthy(raw));
                    Box::new(move |v: &str| truthy(v) == want)
                }
                _ => {
                    let q = crate::fold::fold(raw);
                    let exact = *exact;
                    Box::new(move |v: &str| {
                        let f = crate::fold::fold(v);
                        if exact {
                            f == q
                        } else {
                            f.contains(&q)
                        }
                    })
                }
            },
        };
        for (r, v) in &col.values {
            let r = *r as usize;
            if r < n && !any[r] && value_ok(v) {
                any[r] = true;
            }
        }
        // `false` on a non-bool column (or a bool one): rows with no value count
        let empty_matches = match test {
            CustomTest::Has(want) => !*want,
            _ => false,
        };
        if empty_matches {
            let mut has = vec![false; n];
            for (r, v) in &col.values {
                if (*r as usize) < n && !v.trim().is_empty() {
                    has[*r as usize] = true;
                }
            }
            for r in 0..n {
                if dt == "bool" {
                    if any[r] || !has[r] {
                        out[r] = PREFIX;
                    }
                } else if !has[r] {
                    out[r] = PREFIX;
                }
            }
            return out;
        }
        for r in 0..n {
            if any[r] {
                out[r] = PREFIX;
            }
        }
        out
    }
}

#[cfg(test)]
mod tests;
