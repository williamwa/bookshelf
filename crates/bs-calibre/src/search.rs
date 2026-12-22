//! Instant metadata search (F-104, F-105): query syntax, match tiers, pinyin.
//!
//! ## Match semantics (ADR-0006, M1 rule "词首优先 + 子串兜底")
//!
//! Every text term is matched as a **substring** of the folded field text
//! ([`crate::fold`]). Each matching book gets a *tier*:
//!
//! | tier | when |
//! |---|---|
//! | 0 `PREFIX` | the term starts at a word start: start of a field, after a non-alphanumeric char, or at a script change (Latin↔CJK). Inside a run of CJK text only the run start counts (红楼 → 红楼梦 is tier 0, 楼梦 → 红楼梦 is tier 1) |
//! | 1 `SUBSTR` | matched anywhere else |
//! | 2 `PINYIN` | no text match, but the term (≥2 ASCII letters) matches the pinyin of the title, an author or the series |
//!
//! A book's tier for the whole query is the worst tier over its positive
//! terms; results are shown tier 0, then 1, then 2, each in the current sort
//! order ([`rank`]). Field filters (`rating:`, `format:`) don't affect the tier.
//!
//! ## Query syntax (common subset of Calibre's)
//!
//! * bare words are ANDed: `dickens london`
//! * `"quoted phrase"` matches the phrase as one substring
//! * `-term`, `-field:value` negate
//! * fields: `title:` `author(s):` `tag(s):` `series:` `publisher:` `isbn:`
//!   `format(s):` `rating:`; `field:=value` / `field:="two words"` is an exact
//!   (whole field value) match
//! * `rating:4`, `rating:>=4`, `rating:<3`, `rating:true|false` (stars, as in
//!   Calibre; stored ratings are 0–10)
//! * an unknown `xx:` prefix is plain text (`re:zero` searches for "re:zero");
//!   a field with an empty value (`author:` while typing) is ignored
//! * `OR`, parentheses, dates, languages, reading status: see [`crate::query`]
//!   (a superset evaluated on top of this module); custom columns `#x:` not yet
//!
//! ## Pinyin
//!
//! Built at load time for titles (per book) and author / series names (per
//! dictionary entry), only for text that contains Han characters. Format:
//! syllables separated by `' '`, alternative readings by `'/'` (at most two
//! per character: 长 = `zhang/chang`), runs of consecutive Han characters by
//! `'|'`. A term matches if, starting at any syllable of a run, it can be
//! consumed by taking a non-empty prefix of each following syllable in turn —
//! so full pinyin (`hongloumeng`), initials (`hlm`) and mixtures (`hongloum`,
//! `hlmeng`) all match 红楼梦.

use crate::fold::{fold, fold_into, is_cjk, is_han};
use crate::{Library, StrCol, NONE};
use memchr::memmem::Finder;

pub const NO: u8 = u8::MAX;
pub const PREFIX: u8 = 0;
pub const SUBSTR: u8 = 1;
pub const PINYIN: u8 = 2;

const SEG: u8 = 0x1f; // field separator inside a row of the haystack
const REC: u8 = 0x1e; // row terminator

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Field {
    Any,
    Title,
    Author,
    Tag,
    Series,
    Publisher,
    Isbn,
    Rating,
    Format,
}

impl Field {
    fn parse(name: &str) -> Option<Field> {
        Some(match name.to_ascii_lowercase().as_str() {
            "title" => Field::Title,
            "author" | "authors" => Field::Author,
            "tag" | "tags" => Field::Tag,
            "series" => Field::Series,
            "publisher" => Field::Publisher,
            "isbn" => Field::Isbn,
            "rating" => Field::Rating,
            "format" | "formats" => Field::Format,
            _ => return None,
        })
    }
    fn pinyin(self) -> bool {
        matches!(self, Field::Any | Field::Title | Field::Author | Field::Series)
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Cmp {
    Eq,
    Lt,
    Le,
    Gt,
    Ge,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Clause {
    pub neg: bool,
    pub field: Field,
    /// Folded value (without the leading `=` of an exact match).
    pub text: String,
    pub exact: bool,
    pub phrase: bool,
    /// `rating:` comparison, in stars.
    pub num: Option<(Cmp, f64)>,
}

impl Clause {
    fn is_empty(&self) -> bool {
        match self.field {
            Field::Rating => self.num.is_none(),
            _ => self.text.is_empty(),
        }
    }
}

/// Parse a query string into clauses (see module docs). Never fails: anything
/// unrecognised is text.
pub fn parse(q: &str) -> Vec<Clause> {
    let cs: Vec<char> = q.chars().collect();
    let n = cs.len();
    let mut i = 0;
    let mut out = Vec::new();
    while i < n {
        while i < n && cs[i].is_whitespace() {
            i += 1;
        }
        if i >= n {
            break;
        }
        let mut neg = false;
        if cs[i] == '-' && i + 1 < n && !cs[i + 1].is_whitespace() {
            neg = true;
            i += 1;
        }
        // field prefix: [A-Za-z]+ ':'
        let mut field = Field::Any;
        let mut j = i;
        while j < n && cs[j].is_ascii_alphabetic() {
            j += 1;
        }
        if j > i && j < n && cs[j] == ':' {
            let name: String = cs[i..j].iter().collect();
            if let Some(f) = Field::parse(&name) {
                field = f;
                i = j + 1;
            }
        }
        // `field:="exact phrase"`
        let mut exact = false;
        if !matches!(field, Field::Any | Field::Rating) && i + 1 < n && cs[i] == '=' && cs[i + 1] == '"' {
            exact = true;
            i += 1;
        }
        // value: quoted phrase or bare token
        let (raw, phrase) = if i < n && cs[i] == '"' {
            let s = i + 1;
            let mut e = s;
            while e < n && cs[e] != '"' {
                e += 1;
            }
            i = (e + 1).min(n);
            (cs[s..e].iter().collect::<String>(), true)
        } else {
            let s = i;
            while i < n && !cs[i].is_whitespace() {
                i += 1;
            }
            (cs[s..i].iter().collect::<String>(), false)
        };
        let mut c = Clause { neg, field, text: String::new(), exact, phrase, num: None };
        match field {
            Field::Rating => c.num = parse_rating(raw.trim()),
            Field::Any => c.text = fold(raw.trim()),
            _ => {
                let v = raw.trim();
                let v = match v.strip_prefix('=') {
                    Some(rest) => {
                        c.exact = true;
                        rest
                    }
                    None => v,
                };
                c.text = fold(v.trim());
                if field == Field::Isbn {
                    c.text = norm_isbn(&c.text);
                }
            }
        }
        if !c.is_empty() {
            out.push(c);
        }
    }
    out
}

fn parse_rating(v: &str) -> Option<(Cmp, f64)> {
    match v.to_ascii_lowercase().as_str() {
        "true" | "yes" => return Some((Cmp::Gt, 0.0)),
        "false" | "no" => return Some((Cmp::Eq, 0.0)),
        _ => {}
    }
    let (op, rest) = if let Some(r) = v.strip_prefix(">=") {
        (Cmp::Ge, r)
    } else if let Some(r) = v.strip_prefix("<=") {
        (Cmp::Le, r)
    } else if let Some(r) = v.strip_prefix('>') {
        (Cmp::Gt, r)
    } else if let Some(r) = v.strip_prefix('<') {
        (Cmp::Lt, r)
    } else if let Some(r) = v.strip_prefix('=') {
        (Cmp::Eq, r)
    } else {
        (Cmp::Eq, v)
    };
    let x: f64 = rest.trim().trim_end_matches(['*', '★']).parse().ok()?;
    Some((op, x))
}

/// ISBN digits only (hyphens and spaces dropped; a trailing X kept, folded).
fn norm_isbn(s: &str) -> String {
    s.chars().filter(|c| c.is_ascii_digit() || *c == 'x' || *c == 'X').map(|c| c.to_ascii_lowercase()).collect()
}

fn looks_like_isbn(t: &str) -> bool {
    t.len() >= 5 && t.chars().all(|c| c.is_ascii_digit() || c == '-') && t.chars().filter(|c| c.is_ascii_digit()).count() >= 5
}

// ---------------------------------------------------------------- pinyin

/// Pinyin keys, built at load ([`Pinyin::build`]). Entries without Han text
/// are empty strings (4 bytes each in the offsets array).
#[derive(Default)]
pub struct Pinyin {
    /// per book row: title
    pub title: StrCol,
    /// rows whose title has pinyin (scan list)
    pub title_rows: Vec<u32>,
    /// per `dict_authors` entry
    pub authors: StrCol,
    pub author_ids: Vec<u32>,
    /// per `dict_series` entry
    pub series: StrCol,
    pub series_ids: Vec<u32>,
}

impl Pinyin {
    pub fn heap_bytes(&self) -> usize {
        self.title.heap_bytes()
            + self.authors.heap_bytes()
            + self.series.heap_bytes()
            + (self.title_rows.capacity() + self.author_ids.capacity() + self.series_ids.capacity()) * 4
    }
}

/// Pinyin key of `s` (see module docs); empty if `s` has no Han characters.
pub fn pinyin_key(s: &str, out: &mut String) {
    use pinyin::ToPinyinMulti;
    let start = out.len();
    let mut in_run = false;
    let mut any = false;
    for c in s.chars() {
        let c = if is_han(c) { crate::fold::t2s(c) } else { c };
        let multi = if is_han(c) { c.to_pinyin_multi() } else { None };
        match multi {
            Some(m) => {
                if in_run {
                    out.push(' ');
                } else if any {
                    out.push('|');
                }
                in_run = true;
                any = true;
                let mut first: Option<&str> = None;
                for (k, p) in m.into_iter().enumerate() {
                    let p = p.plain();
                    if k >= 2 && first.is_some() {
                        break;
                    }
                    if first == Some(p) {
                        continue;
                    }
                    if first.is_some() {
                        out.push('/');
                    }
                    first.get_or_insert(p);
                    out.extend(p.chars().map(|c| match c {
                        'ü' => 'v',
                        'ê' => 'e',
                        c => c,
                    }));
                }
            }
            None => in_run = false,
        }
    }
    if !any {
        out.truncate(start);
    }
}

/// Does the ASCII lowercase term `q` match pinyin key `key`?
pub fn pinyin_match(q: &[u8], key: &str) -> bool {
    if q.is_empty() {
        return false;
    }
    for run in key.as_bytes().split(|&b| b == b'|') {
        let mut s = 0;
        loop {
            if !run[s..].is_empty() && starts(q, &run[s..]) {
                return true;
            }
            match run[s..].iter().position(|&b| b == b' ') {
                Some(p) => s += p + 1,
                None => break,
            }
        }
    }
    false
}

/// `s` begins at a syllable start: consume `q` with a non-empty prefix of
/// each syllable in turn (any listed reading).
fn starts(q: &[u8], s: &[u8]) -> bool {
    let end = s.iter().position(|&b| b == b' ').unwrap_or(s.len());
    let rest = if end < s.len() { &s[end + 1..] } else { &[][..] };
    for alt in s[..end].split(|&b| b == b'/') {
        let max = alt.len().min(q.len());
        for k in (1..=max).rev() {
            if alt[..k] == q[..k] {
                if k == q.len() {
                    return true;
                }
                if !rest.is_empty() && starts(&q[k..], rest) {
                    return true;
                }
            }
        }
    }
    false
}

fn pinyin_term(t: &str) -> bool {
    t.len() >= 2 && t.bytes().all(|b| b.is_ascii_lowercase())
}

// ---------------------------------------------------------------- haystack

impl Library {
    /// Folded search text per row:
    /// `title SEG author… SEG tag… SEG series SEG publisher REC`
    /// (one segment per author / tag; series and publisher always present,
    /// possibly empty), so a match position maps back to its field
    /// ([`Library::field_at`]). Also builds the pinyin keys.
    pub(crate) fn build_haystack(&mut self) {
        let n = self.len();
        let mut h = StrCol::with_capacity(n, n * 96);
        let mut tmp = String::with_capacity(256);
        for r in 0..n {
            tmp.clear();
            fold_into(self.title.get(r), &mut tmp);
            tmp.push('\u{1f}');
            for &a in self.authors.of(r) {
                fold_into(self.dict_authors.name.get(a as usize), &mut tmp);
                tmp.push('\u{1f}');
            }
            for &t in self.tags.of(r) {
                fold_into(self.dict_tags.name.get(t as usize), &mut tmp);
                tmp.push('\u{1f}');
            }
            if self.series[r] != NONE {
                fold_into(self.dict_series.name.get(self.series[r] as usize), &mut tmp);
            }
            tmp.push('\u{1f}');
            if self.publisher[r] != NONE {
                fold_into(self.dict_publishers.name.get(self.publisher[r] as usize), &mut tmp);
            }
            // a SEG/REC inside a name would shift fields; names never contain
            // control characters in practice, but keep the layout safe
            if tmp.bytes().filter(|&b| b == SEG || b == REC).count() != self.authors.of(r).len() + self.tags.of(r).len() + 2 {
                let mut fixed = String::with_capacity(tmp.len());
                self.rebuild_row_clean(r, &mut fixed);
                tmp = fixed;
            }
            tmp.push('\u{1e}'); // a match can never span two books
            h.push(&tmp);
        }
        self.haystack = h;
        self.build_pinyin();
    }

    fn rebuild_row_clean(&self, r: usize, out: &mut String) {
        let clean = |s: &str, out: &mut String| fold_into(&s.replace(['\u{1e}', '\u{1f}'], " "), out);
        clean(self.title.get(r), out);
        out.push('\u{1f}');
        for &a in self.authors.of(r) {
            clean(self.dict_authors.name.get(a as usize), out);
            out.push('\u{1f}');
        }
        for &t in self.tags.of(r) {
            clean(self.dict_tags.name.get(t as usize), out);
            out.push('\u{1f}');
        }
        if self.series[r] != NONE {
            clean(self.dict_series.name.get(self.series[r] as usize), out);
        }
        out.push('\u{1f}');
        if self.publisher[r] != NONE {
            clean(self.dict_publishers.name.get(self.publisher[r] as usize), out);
        }
    }

    fn build_pinyin(&mut self) {
        let mut py = Pinyin::default();
        let mut tmp = String::new();
        let n = self.len();
        py.title = StrCol::with_capacity(n, 0);
        for r in 0..n {
            tmp.clear();
            pinyin_key(self.title.get(r), &mut tmp);
            if !tmp.is_empty() {
                py.title_rows.push(r as u32);
            }
            py.title.push(&tmp);
        }
        let dict = |d: &crate::Dict, col: &mut StrCol, ids: &mut Vec<u32>| {
            let mut tmp = String::new();
            for i in 0..d.name.len() {
                tmp.clear();
                pinyin_key(d.name.get(i), &mut tmp);
                if !tmp.is_empty() {
                    ids.push(i as u32);
                }
                col.push(&tmp);
            }
        };
        dict(&self.dict_authors, &mut py.authors, &mut py.author_ids);
        dict(&self.dict_series, &mut py.series, &mut py.series_ids);
        py.title.shrink();
        py.authors.shrink();
        py.series.shrink();
        self.pinyin = py;
    }

    /// Field of the haystack segment index `seg` of row `r`.
    fn field_of_seg(&self, r: usize, seg: usize) -> Field {
        let na = self.authors.of(r).len();
        let nt = self.tags.of(r).len();
        match seg {
            0 => Field::Title,
            s if s <= na => Field::Author,
            s if s <= na + nt => Field::Tag,
            s if s == na + nt + 1 => Field::Series,
            _ => Field::Publisher,
        }
    }

    /// Field of byte position `p` within row `r`'s haystack bytes `row`.
    pub fn field_at(&self, r: usize, row: &[u8], p: usize) -> Field {
        self.field_of_seg(r, memchr::memchr_iter(SEG, &row[..p]).count())
    }

    /// The searchable text of one row (folded), fields separated by spaces.
    pub fn haystack_text(&self, row: usize) -> String {
        self.haystack.get(row).trim_end_matches('\u{1e}').replace('\u{1f}', " ")
    }

    fn row_bytes(&self, r: usize) -> &[u8] {
        let ends = &self.haystack.ends;
        let start = if r == 0 { 0 } else { ends[r - 1] as usize };
        &self.haystack.buf.as_bytes()[start..ends[r] as usize]
    }
}

fn prev_char(b: &[u8], p: usize) -> Option<char> {
    if p == 0 {
        return None;
    }
    let mut s = p - 1;
    while s > 0 && (b[s] & 0xC0) == 0x80 {
        s -= 1;
    }
    std::str::from_utf8(&b[s..p]).ok()?.chars().next()
}

fn first_char(b: &[u8], p: usize) -> Option<char> {
    let e = (p + 4).min(b.len());
    let s = &b[p..e];
    // valid prefix of up to 4 bytes
    let len = match s.first()? {
        x if *x < 0x80 => 1,
        x if *x >= 0xF0 => 4,
        x if *x >= 0xE0 => 3,
        _ => 2,
    };
    std::str::from_utf8(s.get(..len)?).ok()?.chars().next()
}

/// Word start rule (module docs): field start, after a non-alphanumeric
/// char, or at a CJK/non-CJK script change.
fn word_start(b: &[u8], p: usize) -> bool {
    match prev_char(b, p) {
        None => true,
        Some(pc) => {
            if !pc.is_alphanumeric() {
                return true;
            }
            let fc = first_char(b, p).unwrap_or(' ');
            is_cjk(pc) != is_cjk(fc)
        }
    }
}

// ---------------------------------------------------------------- evaluation

/// A clause prepared against one library.
pub(crate) struct Prepared<'a> {
    c: &'a Clause,
    finder: Option<Finder<'a>>,
    /// rows matched by ISBN (tier by prefix/substring), for `isbn:` and
    /// digit-only bare terms
    isbn: Option<Vec<u8>>,
    py_authors: Vec<bool>,
    py_series: Vec<bool>,
    py_title: bool,
    fmt_mask: u16,
}

impl Library {
    pub(crate) fn prepare<'a>(&self, c: &'a Clause) -> Prepared<'a> {
        let mut p = Prepared { c, finder: None, isbn: None, py_authors: vec![], py_series: vec![], py_title: false, fmt_mask: 0 };
        match c.field {
            Field::Any | Field::Title | Field::Author | Field::Tag | Field::Series | Field::Publisher => {
                p.finder = Some(Finder::new(c.text.as_bytes()));
                if c.field.pinyin() && !c.exact && pinyin_term(&c.text) {
                    let q = c.text.as_bytes();
                    let scan = |col: &StrCol, ids: &[u32], len: usize| -> Vec<bool> {
                        let mut v = vec![false; len];
                        for &i in ids {
                            v[i as usize] = pinyin_match(q, col.get(i as usize));
                        }
                        v
                    };
                    if matches!(c.field, Field::Any | Field::Author) {
                        p.py_authors = scan(&self.pinyin.authors, &self.pinyin.author_ids, self.dict_authors.name.len());
                    }
                    if matches!(c.field, Field::Any | Field::Series) {
                        p.py_series = scan(&self.pinyin.series, &self.pinyin.series_ids, self.dict_series.name.len());
                    }
                    p.py_title = matches!(c.field, Field::Any | Field::Title);
                }
                if c.field == Field::Any && looks_like_isbn(&c.text) {
                    p.isbn = Some(self.isbn_tiers(&norm_isbn(&c.text), false));
                }
            }
            Field::Isbn => p.isbn = Some(self.isbn_tiers(&c.text, c.exact)),
            Field::Format => {
                for (i, f) in self.format_names.iter().enumerate().take(16) {
                    let f = f.to_ascii_lowercase();
                    if if c.exact { f == c.text } else { f.contains(&c.text) } {
                        p.fmt_mask |= 1 << i;
                    }
                }
            }
            Field::Rating => {}
        }
        p
    }

    fn isbn_tiers(&self, q: &str, exact: bool) -> Vec<u8> {
        let mut v = vec![NO; self.len()];
        if q.is_empty() {
            return v;
        }
        for (r, ty, val) in &self.identifiers {
            if !ty.eq_ignore_ascii_case("isbn") {
                continue;
            }
            let val = norm_isbn(val);
            let t = if val.starts_with(q) && (!exact || val.len() == q.len()) {
                PREFIX
            } else if !exact && val.contains(q) {
                SUBSTR
            } else {
                continue;
            };
            let slot = &mut v[*r as usize];
            *slot = (*slot).min(t);
        }
        v
    }

    /// Best tier of a text clause within row `r` (NO if no match).
    fn text_tier(&self, p: &Prepared, r: usize) -> u8 {
        let c = p.c;
        let mut best = NO;
        if let Some(f) = &p.finder {
            let row = self.row_bytes(r);
            let tl = c.text.len();
            for at in f.find_iter(row) {
                if c.field != Field::Any && self.field_at(r, row, at) != c.field {
                    continue;
                }
                if c.exact {
                    let end = at + tl;
                    let seg_start = at == 0 || row[at - 1] == SEG;
                    let seg_end = end >= row.len() || row[end] == SEG || row[end] == REC;
                    if seg_start && seg_end {
                        return PREFIX;
                    }
                    continue;
                }
                let t = if word_start(row, at) { PREFIX } else { SUBSTR };
                best = best.min(t);
                if best == PREFIX {
                    return best;
                }
            }
        }
        if let Some(v) = &p.isbn {
            best = best.min(v[r]);
        }
        if best == NO {
            if p.py_title && pinyin_match(c.text.as_bytes(), self.pinyin.title.get(r)) {
                return PINYIN;
            }
            if !p.py_authors.is_empty() && self.authors.of(r).iter().any(|&a| p.py_authors[a as usize]) {
                return PINYIN;
            }
            if !p.py_series.is_empty() && self.series[r] != NONE && p.py_series[self.series[r] as usize] {
                return PINYIN;
            }
        }
        best
    }

    /// Tier of clause `p` for row `r` (ignores negation).
    fn clause_tier(&self, p: &Prepared, r: usize) -> u8 {
        let c = p.c;
        match c.field {
            Field::Rating => {
                let (op, x) = c.num.unwrap();
                let v = self.rating[r] as f64 / 2.0;
                let ok = match op {
                    Cmp::Eq => (v - x).abs() < 0.26,
                    Cmp::Lt => v < x,
                    Cmp::Le => v <= x + 0.001,
                    Cmp::Gt => v > x,
                    Cmp::Ge => v + 0.001 >= x,
                };
                if ok {
                    PREFIX
                } else {
                    NO
                }
            }
            Field::Format => {
                if self.formats[r] & p.fmt_mask != 0 {
                    PREFIX
                } else {
                    NO
                }
            }
            Field::Isbn => p.isbn.as_ref().unwrap()[r],
            _ => self.text_tier(p, r),
        }
    }

    /// First positive clause over all rows. Text clauses scan the whole
    /// haystack arena once with SIMD memmem and only look at rows that
    /// contain the term; pinyin adds the (few) rows with Han text.
    pub(crate) fn scan_all(&self, p: &Prepared) -> Vec<u8> {
        let n = self.len();
        let mut tiers = vec![NO; n];
        match (&p.finder, p.c.field) {
            (Some(f), _) => {
                let buf = self.haystack.buf.as_bytes();
                let ends = &self.haystack.ends;
                let mut pos = 0usize;
                while pos < buf.len() {
                    let Some(off) = f.find(&buf[pos..]) else { break };
                    let at = pos + off;
                    let r = ends.partition_point(|&e| (e as usize) <= at);
                    if r >= n {
                        break;
                    }
                    tiers[r] = self.text_tier(p, r);
                    pos = ends[r] as usize;
                }
                if let Some(v) = &p.isbn {
                    for (t, &x) in tiers.iter_mut().zip(v) {
                        *t = (*t).min(x);
                    }
                }
                // pinyin-only rows (no text match)
                if p.py_title {
                    for &r in &self.pinyin.title_rows {
                        let t = &mut tiers[r as usize];
                        if *t == NO && pinyin_match(p.c.text.as_bytes(), self.pinyin.title.get(r as usize)) {
                            *t = PINYIN;
                        }
                    }
                }
                let any_a = p.py_authors.iter().any(|&b| b);
                let any_s = p.py_series.iter().any(|&b| b);
                if any_a || any_s {
                    for (r, t) in tiers.iter_mut().enumerate() {
                        if *t != NO {
                            continue;
                        }
                        if (any_a && self.authors.of(r).iter().any(|&a| p.py_authors[a as usize]))
                            || (any_s && self.series[r] != NONE && p.py_series[self.series[r] as usize])
                        {
                            *t = PINYIN;
                        }
                    }
                }
            }
            _ => {
                for (r, t) in tiers.iter_mut().enumerate() {
                    *t = self.clause_tier(p, r);
                }
            }
        }
        tiers
    }

    /// Per-row tier for query `q` (`NO` = excluded), or `None` when the query
    /// has no effective clause (show everything).
    pub fn search_tiers(&self, q: &str) -> Option<Vec<u8>> {
        let clauses = parse(q);
        if clauses.is_empty() {
            return None;
        }
        let mut pos: Vec<&Clause> = clauses.iter().filter(|c| !c.neg).collect();
        // most selective first: longest text; filters (rating/format) last
        pos.sort_by_key(|c| (matches!(c.field, Field::Rating | Field::Format), std::cmp::Reverse(c.text.len())));
        let mut tiers = match pos.first() {
            Some(c) => self.scan_all(&self.prepare(c)),
            None => vec![PREFIX; self.len()],
        };
        for c in pos.iter().skip(1) {
            let p = self.prepare(c);
            for (r, t) in tiers.iter_mut().enumerate() {
                if *t != NO {
                    let x = self.clause_tier(&p, r);
                    *t = if x == NO { NO } else { (*t).max(x) };
                }
            }
        }
        for c in clauses.iter().filter(|c| c.neg) {
            let p = self.prepare(c);
            for (r, t) in tiers.iter_mut().enumerate() {
                if *t != NO && self.clause_tier(&p, r) != NO {
                    *t = NO;
                }
            }
        }
        Some(tiers)
    }

    /// Matching rows in row order (tiers ignored). Kept for the benches.
    pub fn search(&self, q: &str) -> Vec<u32> {
        match self.search_tiers(q) {
            None => (0..self.len() as u32).collect(),
            Some(t) => t.iter().enumerate().filter(|(_, &x)| x != NO).map(|(r, _)| r as u32).collect(),
        }
    }

    /// Matching rows ordered by tier, then by `perm` (the current sort).
    pub fn search_ranked(&self, q: &str, perm: &[u32]) -> Vec<u32> {
        match self.search_tiers(q) {
            None => perm.to_vec(),
            Some(t) => rank(perm, &t),
        }
    }
}

/// `perm` filtered to rows with a tier, tier 0 first, stable within a tier.
pub fn rank(perm: &[u32], tiers: &[u8]) -> Vec<u32> {
    let mut counts = [0usize; 3];
    for &r in perm {
        let t = tiers[r as usize];
        if t != NO {
            counts[(t as usize).min(2)] += 1;
        }
    }
    let mut out = vec![0u32; counts.iter().sum()];
    let mut at = [0, counts[0], counts[0] + counts[1]];
    for &r in perm {
        let t = tiers[r as usize];
        if t != NO {
            let k = (t as usize).min(2);
            out[at[k]] = r;
            at[k] += 1;
        }
    }
    out
}

#[cfg(test)]
mod tests;
