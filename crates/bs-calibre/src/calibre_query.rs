//! Calibre search syntax → our query language ([`crate::query`]).
//!
//! Used when a Calibre library is migrated (F-202): saved searches and
//! virtual libraries become smart shelves. Calibre's language differs from
//! ours in the details:
//!
//! | Calibre | ours |
//! |---|---|
//! | `and` / `or` / `not` (any case) | `AND` / `OR` / `NOT` |
//! | `tags:` `authors:` `formats:` `languages:` | `tag:` `author:` `format:` `lang:` |
//! | `identifiers:isbn:978…` | `isbn:978…` |
//! | `title:"=Exact"` | `title:="Exact"` |
//! | `title:"~regex"` | literal / `^x$` / `a\|b` regexes become substring / exact / OR; others are unsupported |
//! | `date:>10daysago`, `date:>=today` | `added:<10d`, `added:today` |
//! | `date:` `pubdate:` `last_modified:` | `added:` `pubdate:` `modified:` |
//! | `rating:>=4`, `cover:false`, `#col:…` | same |
//! | `search:name`, `vl:name` | expanded inline (with a cycle guard) |
//!
//! Anything we can't express (`comments:`, `ondevice:`, `size:`, unknown
//! custom columns, complex regexes …) is **dropped** — treated as "no
//! constraint", so the shelf shows a superset of what Calibre showed — and
//! listed in [`Converted::unsupported`]. Approximations are listed in
//! [`Converted::approx`]. Reasons are short Chinese strings from a fixed set
//! (the UI translates them).

use serde::Serialize;

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Issue {
    /// The Calibre fragment, as written.
    pub part: String,
    pub reason: String,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct Converted {
    /// Expression in our language ("" when nothing could be converted).
    pub query: String,
    /// Parts that were dropped.
    pub unsupported: Vec<Issue>,
    /// Parts converted only approximately.
    pub approx: Vec<Issue>,
}

impl Converted {
    pub fn is_exact(&self) -> bool {
        self.unsupported.is_empty() && self.approx.is_empty()
    }
}

/// What a query may refer to.
#[derive(Default, Clone, Copy)]
pub struct ConvertCtx<'a> {
    /// Saved searches (name, Calibre expression), for `search:name`.
    pub searches: &'a [(String, String)],
    /// Virtual libraries (name, Calibre expression), for `vl:name`.
    pub vls: &'a [(String, String)],
    /// Custom columns that exist on our side as (Calibre label, our field key),
    /// both without `#`; `None` = accept any label unchanged.
    pub custom: Option<&'a [(String, String)]>,
}

/// Issue reasons: UI codes (`E:CQ_…`), translated by the frontend (app/src/errors.js).
pub const R_FIELD: &str = "E:CQ_R_FIELD";
pub const R_REGEX: &str = "E:CQ_R_REGEX";
pub const R_DATE: &str = "E:CQ_R_DATE";
pub const R_REL_DATE: &str = "E:CQ_R_REL_DATE";
pub const R_CUSTOM: &str = "E:CQ_R_CUSTOM";
pub const R_SEARCH: &str = "E:CQ_R_SEARCH";
pub const R_CYCLE: &str = "E:CQ_R_CYCLE";
pub const R_IDENT: &str = "E:CQ_R_IDENT";
pub const R_VALUE: &str = "E:CQ_R_VALUE";
pub const A_TAG_TREE: &str = "E:CQ_A_TAG_TREE";
pub const A_REGEX: &str = "E:CQ_A_REGEX";
pub const A_YESTERDAY: &str = "E:CQ_A_YESTERDAY";
pub const A_PARENS: &str = "E:CQ_A_PARENS";
pub const A_IDENT: &str = "E:CQ_A_IDENT";
pub const A_TODAY_EQ: &str = "E:CQ_A_TODAY_EQ";

// ---------------------------------------------------------------- lexer

#[derive(Debug, Clone, PartialEq)]
enum Tok {
    L,
    R,
    And,
    Or,
    Not,
    Word(String),
}

fn lex(q: &str) -> Vec<Tok> {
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
        let s = i;
        while i < n && !cs[i].is_whitespace() && cs[i] != '(' && cs[i] != ')' {
            if cs[i] == '"' {
                i += 1;
                while i < n && cs[i] != '"' {
                    if cs[i] == '\\' {
                        i += 1;
                    }
                    i += 1;
                }
            }
            i += 1;
        }
        let w: String = cs[s..i.min(n)].iter().collect();
        out.push(match w.to_ascii_lowercase().as_str() {
            "and" => Tok::And,
            "or" => Tok::Or,
            "not" => Tok::Not,
            _ => Tok::Word(w),
        });
    }
    out
}

// ---------------------------------------------------------------- AST

#[derive(Debug, Clone, PartialEq)]
enum N {
    /// Our syntax, ready to emit.
    Leaf(String),
    And(Vec<N>),
    Or(Vec<N>),
    Not(Box<N>),
    /// Unsupported: no constraint.
    Drop,
}

struct Conv<'a> {
    ctx: ConvertCtx<'a>,
    toks: Vec<Tok>,
    i: usize,
    out: Converted,
    /// saved-search / vl names being expanded (cycle guard)
    stack: Vec<String>,
}

impl Conv<'_> {
    fn peek(&self) -> Option<&Tok> {
        self.toks.get(self.i)
    }
    fn unsupported(&mut self, part: &str, reason: &str) -> N {
        self.out.unsupported.push(Issue { part: part.to_string(), reason: reason.to_string() });
        N::Drop
    }
    fn approx(&mut self, part: &str, reason: &str) {
        let i = Issue { part: part.to_string(), reason: reason.to_string() };
        if !self.out.approx.contains(&i) {
            self.out.approx.push(i);
        }
    }
    fn or(&mut self, depth: usize) -> N {
        let mut kids = vec![self.and(depth)];
        while self.peek() == Some(&Tok::Or) {
            self.i += 1;
            kids.push(self.and(depth));
        }
        if kids.len() == 1 {
            kids.pop().unwrap()
        } else {
            N::Or(kids)
        }
    }
    fn and(&mut self, depth: usize) -> N {
        let mut kids = Vec::new();
        loop {
            match self.peek() {
                None | Some(Tok::Or) => break,
                Some(Tok::R) => {
                    if depth == 0 {
                        // stray ')': skip it
                        self.approx(")", A_PARENS);
                        self.i += 1;
                        continue;
                    }
                    break;
                }
                Some(Tok::And) => {
                    self.i += 1;
                }
                _ => kids.push(self.unary(depth)),
            }
        }
        match kids.len() {
            0 => N::Drop,
            1 => kids.pop().unwrap(),
            _ => N::And(kids),
        }
    }
    fn unary(&mut self, depth: usize) -> N {
        match self.toks.get(self.i).cloned() {
            Some(Tok::Not) => {
                self.i += 1;
                if matches!(self.peek(), None | Some(Tok::R) | Some(Tok::Or) | Some(Tok::And)) {
                    return N::Drop;
                }
                N::Not(Box::new(self.unary(depth)))
            }
            Some(Tok::L) => {
                self.i += 1;
                let n = self.or(depth + 1);
                if self.peek() == Some(&Tok::R) {
                    self.i += 1;
                } else {
                    self.approx("(", A_PARENS);
                }
                n
            }
            Some(Tok::Word(w)) => {
                self.i += 1;
                self.leaf(&w)
            }
            _ => {
                self.i += 1;
                N::Drop
            }
        }
    }

    /// Expand `search:name` / `vl:name`.
    fn expand(&mut self, part: &str, name: &str, vl: bool) -> N {
        let name = name.strip_prefix('=').unwrap_or(name);
        let list = if vl { self.ctx.vls } else { self.ctx.searches };
        let found = list.iter().find(|(n, _)| n == name).or_else(|| list.iter().find(|(n, _)| n.eq_ignore_ascii_case(name)));
        let Some((n, q)) = found.cloned() else { return self.unsupported(part, R_SEARCH) };
        let key = format!("{}:{n}", if vl { "vl" } else { "search" });
        if self.stack.contains(&key) {
            return self.unsupported(part, R_CYCLE);
        }
        let saved = (std::mem::replace(&mut self.toks, lex(&q)), self.i);
        self.i = 0;
        self.stack.push(key);
        let node = self.or(0);
        self.stack.pop();
        (self.toks, self.i) = saved;
        node
    }

    fn leaf(&mut self, w: &str) -> N {
        let (field, raw) = split_field(w);
        let val = unquote(raw);
        let Some(field) = field else {
            // bare term: all metadata fields
            let v = val.strip_prefix('=').unwrap_or(&val);
            if let Some(re) = v.strip_prefix('~') {
                return self.regex(w, "", re);
            }
            if v.is_empty() {
                return N::Drop;
            }
            return N::Leaf(fmt_val(v));
        };
        let f = field.to_lowercase();
        if let Some(label) = f.strip_prefix('#') {
            return self.custom(w, label, &val);
        }
        let ours = match f.as_str() {
            "title" => "title",
            "author" | "authors" => "author",
            "tag" | "tags" => "tag",
            "series" => "series",
            "publisher" | "publishers" => "publisher",
            "format" | "formats" => "format",
            "language" | "languages" => "lang",
            "identifier" | "identifiers" | "isbn" => return self.ident(w, &f, &val),
            "rating" => return self.rating(w, &val),
            "date" | "timestamp" => return self.date(w, "added", &val),
            "pubdate" | "published" => return self.date(w, "pubdate", &val),
            "last_modified" | "modified" => return self.date(w, "modified", &val),
            "cover" => {
                return match boolish(&val) {
                    Some(b) => N::Leaf(format!("cover:{b}")),
                    None => self.unsupported(w, R_VALUE),
                }
            }
            "search" => return self.expand(w, &val, false),
            "vl" => return self.expand(w, &val, true),
            _ if KNOWN_UNSUPPORTED.contains(&f.as_str()) => return self.unsupported(w, R_FIELD),
            // an unknown location: Calibre would complain; we search the text
            _ => return N::Leaf(fmt_val(&format!("{field}:{val}"))),
        };
        if let Some(b) = boolish(&val) {
            if ours == "title" {
                return if b { N::Leaf(String::new()) } else { self.unsupported(w, R_VALUE) };
            }
            return N::Leaf(format!("{ours}:{b}"));
        }
        if let Some(re) = val.strip_prefix('~') {
            return self.regex(w, ours, re);
        }
        let (exact, v) = match val.strip_prefix('=') {
            Some(r) => (true, r.to_string()),
            None => (false, val.clone()),
        };
        if v.is_empty() {
            return N::Drop;
        }
        if ours == "lang" {
            return N::Leaf(format!("lang:{}", fmt_val(&v)));
        }
        if ours == "tag" && v.starts_with('.') && v.len() > 1 {
            // hierarchical: the tag and its children
            let t = &v[1..];
            self.approx(w, A_TAG_TREE);
            return N::Or(vec![N::Leaf(format!("tag:={}", fmt_val(t))), N::Leaf(format!("tag:{}", fmt_val(&format!("{t}."))))]);
        }
        N::Leaf(format!("{ours}:{}{}", if exact { "=" } else { "" }, fmt_val(&v)))
    }

    fn regex(&mut self, part: &str, field: &str, re: &str) -> N {
        let pre = if field.is_empty() { String::new() } else { format!("{field}:") };
        let lit = |s: &str| -> Option<String> {
            let mut o = String::new();
            let mut it = s.chars();
            while let Some(c) = it.next() {
                if c == '\\' {
                    let d = it.next()?;
                    if d.is_alphanumeric() {
                        return None; // \d, \w, \b …
                    }
                    o.push(d);
                } else if ".*+?[](){}|^$".contains(c) {
                    return None;
                } else {
                    o.push(c);
                }
            }
            Some(o)
        };
        let re = re.strip_prefix("(?i)").unwrap_or(re);
        if let Some(l) = lit(re) {
            if l.is_empty() {
                return N::Drop;
            }
            return N::Leaf(format!("{pre}{}", fmt_val(&l)));
        }
        if let Some(inner) = re.strip_prefix('^').and_then(|r| r.strip_suffix('$')) {
            if let Some(l) = lit(inner).filter(|l| !l.is_empty()) {
                if field.is_empty() {
                    self.approx(part, A_REGEX);
                    return N::Leaf(fmt_val(&l));
                }
                return N::Leaf(format!("{pre}={}", fmt_val(&l)));
            }
        }
        // ^(a|b)$ → exact alternatives
        if let Some(inner) = re.strip_prefix("^(").and_then(|r| r.strip_suffix(")$")).filter(|b| b.contains('|') && !field.is_empty()) {
            let alts: Option<Vec<String>> = inner.split('|').map(|a| lit(a).filter(|l| !l.is_empty())).collect();
            if let Some(alts) = alts {
                return N::Or(alts.into_iter().map(|a| N::Leaf(format!("{pre}={}", fmt_val(&a)))).collect());
            }
        }
        let anchored = re.strip_prefix('^').or_else(|| re.strip_suffix('$'));
        if let Some(l) = anchored.and_then(lit).filter(|l| !l.is_empty()) {
            self.approx(part, A_REGEX);
            return N::Leaf(format!("{pre}{}", fmt_val(&l)));
        }
        // a|b|c of literals (optionally in one group)
        let body = re.strip_prefix('(').and_then(|r| r.strip_suffix(')')).filter(|b| !b.contains(['(', ')'])).unwrap_or(re);
        if body.contains('|') {
            let alts: Option<Vec<String>> = body.split('|').map(|a| lit(a).filter(|l| !l.is_empty())).collect();
            if let Some(alts) = alts {
                return N::Or(alts.into_iter().map(|a| N::Leaf(format!("{pre}{}", fmt_val(&a)))).collect());
            }
        }
        self.unsupported(part, R_REGEX)
    }

    fn ident(&mut self, part: &str, f: &str, val: &str) -> N {
        if f == "isbn" {
            return match boolish(val) {
                Some(b) => N::Leaf(format!("isbn:{b}")),
                None => N::Leaf(format!("isbn:{}", fmt_val(val.trim_start_matches('=')))),
            };
        }
        if let Some(b) = boolish(val) {
            self.approx(part, A_IDENT);
            return N::Leaf(format!("isbn:{b}"));
        }
        let v = val.trim_start_matches('=');
        let (scheme, id) = v.split_once(':').unwrap_or((v, ""));
        if !scheme.eq_ignore_ascii_case("isbn") {
            return self.unsupported(part, R_IDENT);
        }
        let id = id.trim_start_matches('=');
        if id.is_empty() || boolish(id) == Some(true) {
            return N::Leaf("isbn:true".into());
        }
        if boolish(id) == Some(false) {
            return N::Leaf("isbn:false".into());
        }
        if id.starts_with('~') {
            return self.unsupported(part, R_REGEX);
        }
        N::Leaf(format!("isbn:{}", fmt_val(id)))
    }

    fn rating(&mut self, part: &str, val: &str) -> N {
        if let Some(b) = boolish(val) {
            return N::Leaf(format!("rating:{b}"));
        }
        let v = val.trim().trim_start_matches('=');
        let v = if val.trim().starts_with("=") && !v.starts_with(['<', '>']) { v } else { val.trim() };
        let num = v.trim_start_matches(['<', '>', '=']).trim_end_matches(['*', '★']);
        if num.parse::<f64>().is_err() {
            return self.unsupported(part, R_VALUE);
        }
        N::Leaf(format!("rating:{v}"))
    }

    /// Date values: `true`/`false`, `[op]YYYY[-MM[-DD]]`, `[op]today|yesterday|Nunitsago`.
    fn date(&mut self, part: &str, field: &str, val: &str) -> N {
        if let Some(b) = boolish(val) {
            return match (field, b) {
                ("pubdate", _) => N::Leaf(format!("pubdate:{b}")),
                (_, true) => N::Leaf(String::new()),
                _ => self.unsupported(part, R_VALUE),
            };
        }
        let v = val.trim();
        if v.starts_with("!=") {
            return self.unsupported(part, R_VALUE);
        }
        let (op, rest) = ["<=", ">=", "<", ">", "="].iter().find_map(|o| v.strip_prefix(o).map(|r| (*o, r.trim()))).unwrap_or(("", v));
        let rel = rest.to_ascii_lowercase().replace(['_', ' '], "");
        if rel == "today" {
            return N::Leaf(match op {
                "" | "=" | ">=" => format!("{field}:today"),
                "<" => format!("{field}:>today"),
                // <= today / > today: everything up to now / nothing in the future
                "<=" => String::new(),
                _ => return self.unsupported(part, R_REL_DATE),
            });
        }
        if rel == "yesterday" {
            return match op {
                "" | "=" | ">=" => {
                    self.approx(part, A_YESTERDAY);
                    N::Leaf(format!("{field}:<2d"))
                }
                ">" => N::Leaf(format!("{field}:today")),
                "<" => {
                    self.approx(part, A_YESTERDAY);
                    N::Leaf(format!("{field}:>2d"))
                }
                _ => self.unsupported(part, R_REL_DATE),
            };
        }
        if let Some((n, unit)) = rel_ago(&rel) {
            return match op {
                ">" | ">=" => N::Leaf(format!("{field}:<{n}{unit}")),
                "<" | "<=" => N::Leaf(format!("{field}:>{n}{unit}")),
                _ => {
                    // exactly that day: approximate with "newer than N+1 and older than N"
                    self.approx(part, A_TODAY_EQ);
                    N::And(vec![N::Leaf(format!("{field}:<{}{unit}", n + 1)), N::Leaf(format!("{field}:>{n}{unit}"))])
                }
            };
        }
        if rel.ends_with("ago") || rel == "thismonth" || rel == "thisyear" {
            return self.unsupported(part, R_REL_DATE);
        }
        if !abs_date_ok(rest) {
            return self.unsupported(part, R_DATE);
        }
        N::Leaf(format!("{field}:{op}{rest}"))
    }

    fn custom(&mut self, part: &str, label: &str, val: &str) -> N {
        let mut label = label.to_lowercase();
        if label.is_empty() || !label.chars().all(|c| c.is_alphanumeric() || c == '_') {
            return self.unsupported(part, R_FIELD);
        }
        if let Some(known) = self.ctx.custom {
            match known.iter().find(|(k, _)| k.trim_start_matches('#').eq_ignore_ascii_case(&label)) {
                Some((_, key)) => label = key.trim_start_matches('#').to_lowercase(),
                None => return self.unsupported(part, R_CUSTOM),
            }
        }
        if let Some(b) = boolish(val) {
            return N::Leaf(format!("#{label}:{b}"));
        }
        if let Some(re) = val.strip_prefix('~') {
            return self.regex(part, &format!("#{label}"), re);
        }
        let v = val.trim();
        if v.is_empty() {
            return N::Drop;
        }
        let rel = v.trim_start_matches(['<', '>', '=']).to_ascii_lowercase();
        if rel.ends_with("ago") || rel == "today" || rel == "yesterday" || rel == "thismonth" {
            return self.unsupported(part, R_REL_DATE);
        }
        if v.starts_with("!=") {
            return self.unsupported(part, R_VALUE);
        }
        N::Leaf(format!("#{label}:{}", fmt_custom(v)))
    }
}

const KNOWN_UNSUPPORTED: &[&str] = &[
    "comments", "comment", "ondevice", "marked", "size", "series_index", "series_sort", "id", "uuid", "author_sort", "title_sort", "template", "inlist", "annotations", "notes", "formats_size", "path", "sort", "all",
];

/// `[#]name:` prefix (outside quotes) → (field, value).
fn split_field(w: &str) -> (Option<&str>, &str) {
    let b = w.as_bytes();
    let mut k = 0;
    if b.first() == Some(&b'#') {
        k = 1;
    }
    let s = k;
    while k < b.len() && (b[k].is_ascii_alphanumeric() || b[k] == b'_') {
        k += 1;
    }
    if k > s && k < b.len() && b[k] == b':' && (b[s].is_ascii_alphabetic() || s == 1) {
        (Some(&w[..k]), &w[k + 1..])
    } else {
        (None, w)
    }
}

/// Strip surrounding quotes (also a quoted span in the middle, as in
/// `"=foo"` or `="foo"`) and Calibre's backslash escapes.
fn unquote(v: &str) -> String {
    let mut o = String::with_capacity(v.len());
    let mut it = v.chars().peekable();
    let mut inq = false;
    while let Some(c) = it.next() {
        match c {
            '"' => inq = !inq,
            '\\' if inq => {
                if let Some(d) = it.next() {
                    o.push(d);
                }
            }
            c => o.push(c),
        }
    }
    o
}

fn boolish(v: &str) -> Option<bool> {
    match v.trim().to_ascii_lowercase().as_str() {
        "true" | "yes" => Some(true),
        "false" | "no" | "empty" | "blank" => Some(false),
        _ => None,
    }
}

/// `10daysago` → (10, "d").
fn rel_ago(s: &str) -> Option<(i64, &'static str)> {
    let digits: String = s.chars().take_while(|c| c.is_ascii_digit()).collect();
    let n: i64 = digits.parse().ok()?;
    let unit = match &s[digits.len()..] {
        "daysago" | "dayago" => "d",
        "weeksago" | "weekago" => "w",
        "monthsago" | "monthago" => "m",
        "yearsago" | "yearago" => "y",
        _ => return None,
    };
    Some((n, unit))
}

fn abs_date_ok(s: &str) -> bool {
    let parts: Vec<&str> = s.split(['-', '/', '.']).collect();
    parts[0].len() == 4 && parts.len() <= 3 && parts.iter().all(|p| !p.is_empty() && p.len() <= 4 && p.bytes().all(|b| b.is_ascii_digit()))
}

/// A value in our syntax: quoted when it has spaces, parentheses or would
/// read as an operator / negation.
fn fmt_val(v: &str) -> String {
    let v: String = v.chars().filter(|&c| c != '"').collect();
    let needs = v.is_empty()
        || v.chars().any(|c| c.is_whitespace() || c == '(' || c == ')')
        || v.starts_with('-')
        || matches!(v.as_str(), "OR" | "AND" | "NOT" | "|" | "||" | "&" | "&&");
    if needs {
        format!("\"{v}\"")
    } else {
        v
    }
}

/// Custom-column value: keep `=`, comparison operators unquoted.
fn fmt_custom(v: &str) -> String {
    let (pre, rest) = match v.strip_prefix('=') {
        Some(r) if !r.starts_with(['<', '>']) => ("=", r),
        _ => ("", v),
    };
    format!("{pre}{}", fmt_val(rest))
}

fn simplify(n: N) -> N {
    match n {
        N::Leaf(s) if s.is_empty() => N::Drop,
        N::And(ks) => {
            let mut v: Vec<N> = ks.into_iter().map(simplify).filter(|k| *k != N::Drop).collect();
            match v.len() {
                0 => N::Drop,
                1 => v.pop().unwrap(),
                _ => N::And(v),
            }
        }
        N::Or(ks) => {
            let mut v: Vec<N> = ks.into_iter().map(simplify).collect();
            if v.contains(&N::Drop) {
                return N::Drop;
            }
            if v.len() == 1 {
                v.pop().unwrap()
            } else {
                N::Or(v)
            }
        }
        N::Not(k) => match simplify(*k) {
            N::Drop => N::Drop,
            N::Not(x) => *x,
            k => N::Not(Box::new(k)),
        },
        x => x,
    }
}

fn emit(n: &N, out: &mut String) {
    match n {
        N::Leaf(s) => out.push_str(s),
        N::Drop => {}
        N::Not(k) => {
            out.push_str("NOT ");
            match **k {
                N::Leaf(_) | N::Not(_) => emit(k, out),
                _ => {
                    out.push('(');
                    emit(k, out);
                    out.push(')');
                }
            }
        }
        N::And(ks) => {
            for (i, k) in ks.iter().enumerate() {
                if i > 0 {
                    out.push(' ');
                }
                if matches!(k, N::Or(_)) {
                    out.push('(');
                    emit(k, out);
                    out.push(')');
                } else {
                    emit(k, out);
                }
            }
        }
        N::Or(ks) => {
            for (i, k) in ks.iter().enumerate() {
                if i > 0 {
                    out.push_str(" OR ");
                }
                if matches!(k, N::And(_)) {
                    out.push('(');
                    emit(k, out);
                    out.push(')');
                } else {
                    emit(k, out);
                }
            }
        }
    }
}

/// Convert a Calibre search expression. Never fails: what can't be expressed
/// is dropped and reported.
pub fn convert(q: &str, ctx: ConvertCtx) -> Converted {
    let mut c = Conv { ctx, toks: lex(q), i: 0, out: Converted::default(), stack: Vec::new() };
    let mut parts = Vec::new();
    // a stray ')' at the top level ends `or()`; keep going
    while c.i < c.toks.len() {
        parts.push(c.or(0));
        if c.peek() == Some(&Tok::R) {
            c.approx(")", A_PARENS);
            c.i += 1;
        }
    }
    let root = simplify(if parts.len() == 1 { parts.pop().unwrap() } else { N::And(parts) });
    let mut s = String::new();
    emit(&root, &mut s);
    c.out.query = s;
    // our parser must accept what we produce
    debug_assert!(c.out.query.is_empty() || crate::query::parse(&c.out.query).is_ok(), "converted query does not parse: {}", c.out.query);
    c.out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cv(q: &str) -> Converted {
        convert(q, ConvertCtx::default())
    }

    /// (Calibre, ours, exact?) — real-world-style saved searches and virtual libraries.
    const TABLE: &[(&str, &str, bool)] = &[
        ("tags:fiction", "tag:fiction", true),
        ("tag:\"Science Fiction\" and rating:>=4", "tag:\"Science Fiction\" rating:>=4", true),
        ("tags:\"=Science Fiction\"", "tag:=\"Science Fiction\"", true),
        ("tags:=Fantasy", "tag:=Fantasy", true),
        ("authors:\"Terry Pratchett\" and series:Discworld", "author:\"Terry Pratchett\" series:Discworld", true),
        ("authors:pratchett or authors:gaiman", "author:pratchett OR author:gaiman", true),
        ("not tags:read", "NOT tag:read", true),
        ("tags:sf and not tags:\"=read\"", "tag:sf NOT tag:=read", true),
        ("(tags:sf or tags:fantasy) and rating:>=4", "(tag:sf OR tag:fantasy) rating:>=4", true),
        ("formats:epub and not formats:pdf", "format:epub NOT format:pdf", true),
        ("formats:=AZW3", "format:=AZW3", true),
        ("formats:false", "format:false", true),
        ("languages:zho", "lang:zho", true),
        ("languages:=eng or languages:fra", "lang:eng OR lang:fra", true),
        ("identifiers:isbn:9787536692930", "isbn:9787536692930", true),
        ("identifiers:=isbn:", "isbn:true", true),
        ("identifiers:isbn:false", "isbn:false", true),
        ("rating:5", "rating:5", true),
        ("rating:\">=4\"", "rating:>=4", true),
        ("rating:false", "rating:false", true),
        ("cover:false", "cover:false", true),
        ("date:>30daysago", "added:<30d", true),
        ("date:<\"2 weeks ago\"", "added:>2w", true),
        ("date:>=today", "added:today", true),
        ("date:<today", "added:>today", true),
        ("pubdate:>=2000 and pubdate:<2010", "pubdate:>=2000 pubdate:<2010", true),
        ("pubdate:2019-05", "pubdate:2019-05", true),
        ("pubdate:false", "pubdate:false", true),
        ("last_modified:>7daysago", "modified:<7d", true),
        ("series:true and tags:false", "series:true tag:false", true),
        ("title:\"~^the\"", "title:the", false),
        ("title:~dune", "title:dune", true),
        ("tags:\"~^(sf|fantasy)$\"", "tag:=sf OR tag:=fantasy", true),
        ("tags:\"~sf|fantasy\"", "tag:sf OR tag:fantasy", true),
        ("title:\"~^Dune$\"", "title:=Dune", true),
        ("title:\"~\\d+\"", "", false),
        ("#genre:mystery", "#genre:mystery", true),
        ("#read:true", "#read:true", true),
        ("#read:false and tags:sf", "#read:false tag:sf", true),
        ("#pages:\">=300\"", "#pages:>=300", true),
        ("#status:\"=To Read\"", "#status:=\"To Read\"", true),
        ("#myrating:>=4 OR #myrating:false", "#myrating:>=4 OR #myrating:false", true),
        ("comments:dragon", "", false),
        ("tags:sf and comments:dragon", "tag:sf", false),
        ("ondevice:true", "", false),
        ("tags:sf or ondevice:true", "", false),
        ("dune", "dune", true),
        ("\"the left hand\" le guin", "\"the left hand\" le guin", true),
        ("tags:\"=.Fiction\"", "tag:=Fiction OR tag:Fiction.", false),
        ("title:-foo", "title:\"-foo\"", true),
        ("TAGS:SF AND NOT AUTHORS:X", "tag:SF NOT author:X", true),
        ("identifiers:goodreads:123", "", false),
        ("size:>10", "", false),
        ("(tags:sf", "tag:sf", false),
        ("date:yesterday", "added:<2d", false),
        ("date:2023-01-15", "added:2023-01-15", true),
        ("date:\"15 March 2023\"", "", false),
    ];

    #[test]
    fn table() {
        let mut bad = Vec::new();
        for (cal, want, exact) in TABLE {
            let c = cv(cal);
            if c.query != *want || c.is_exact() != *exact {
                bad.push(format!("{cal:?}\n   got  {:?} exact={} unsupported={:?} approx={:?}\n   want {want:?} exact={exact}", c.query, c.is_exact(), c.unsupported, c.approx));
            }
            if !c.query.is_empty() {
                assert!(crate::query::parse(&c.query).is_ok(), "{cal} → {} must parse", c.query);
            }
        }
        assert!(bad.is_empty(), "{} mismatches:\n{}", bad.len(), bad.join("\n"));
    }

    #[test]
    fn saved_search_expansion_and_cycles() {
        let searches = vec![("Unread SF".to_string(), "tags:sf and not tags:read".to_string()), ("loop".to_string(), "search:loop2".to_string()), ("loop2".to_string(), "search:loop".to_string())];
        let vls = vec![("Chinese".to_string(), "languages:zho".to_string())];
        let ctx = ConvertCtx { searches: &searches, vls: &vls, custom: None };
        let c = convert("search:\"=Unread SF\" or vl:Chinese", ctx);
        assert_eq!(c.query, "(tag:sf NOT tag:read) OR lang:zho");
        assert!(c.is_exact());
        let c = convert("search:loop", ctx);
        assert_eq!(c.query, "");
        assert_eq!(c.unsupported[0].reason, R_CYCLE);
        let c = convert("search:nope and tags:x", ctx);
        assert_eq!(c.query, "tag:x");
        assert_eq!(c.unsupported[0].reason, R_SEARCH);
    }

    #[test]
    fn unknown_custom_columns() {
        let cols = vec![("genre".to_string(), "genre".to_string()), ("mood".to_string(), "mood2".to_string())];
        let ctx = ConvertCtx { custom: Some(&cols), ..Default::default() };
        let c = convert("#genre:x and #composite:y", ctx);
        assert_eq!(c.query, "#genre:x");
        assert_eq!(convert("#Mood:dark", ctx).query, "#mood2:dark");
        assert_eq!(c.unsupported, vec![Issue { part: "#composite:y".into(), reason: R_CUSTOM.into() }]);
    }

    #[test]
    fn semantics_on_a_library() {
        use crate::builder::{build, BookRec};
        use crate::query::{parse, Ctx};
        let rec = |id: i64, title: &str, tags: &[&str], rating: u8| BookRec {
            id,
            uuid: format!("u{id}"),
            title: title.into(),
            sort: title.into(),
            tags: tags.iter().map(|s| s.to_string()).collect(),
            rating,
            timestamp: "2024-01-01 00:00:00+00:00".into(),
            last_modified: "2024-01-01 00:00:00+00:00".into(),
            ..Default::default()
        };
        let mut lib = build("/x".into(), "/x/db".into(), vec![rec(1, "Dune", &["Science Fiction", "read"], 10), rec(2, "Emma", &["Romance"], 6), rec(3, "Neuromancer", &["Science Fiction"], 8)]);
        lib.custom.push(crate::CustomCol { label: "pages".into(), datatype: "int".into(), is_multiple: false, values: vec![(0, "412".into()), (2, "271".into())] });
        lib.custom.push(crate::CustomCol { label: "read".into(), datatype: "bool".into(), is_multiple: false, values: vec![(0, "1".into()), (1, "0".into())] });
        let ids = |cal: &str| -> Vec<i64> {
            let c = cv(cal);
            let q = parse(&c.query).unwrap();
            lib.query_rows(&q, &Ctx::default()).into_iter().map(|r| lib.ids[r as usize]).collect()
        };
        assert_eq!(ids("tags:\"=Science Fiction\" and not tags:=read"), vec![3]);
        assert_eq!(ids("rating:>=4"), vec![1, 3]);
        assert_eq!(ids("#pages:>300"), vec![1]);
        assert_eq!(ids("#pages:false"), vec![2]);
        assert_eq!(ids("#read:true"), vec![1]);
        assert_eq!(ids("#read:false"), vec![2, 3]);
        assert_eq!(ids("title:\"~^emma$\" or title:~neuro"), vec![2, 3]);
        assert_eq!(ids("#nope:x"), Vec::<i64>::new());
    }
}
