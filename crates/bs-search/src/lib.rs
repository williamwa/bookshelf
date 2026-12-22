//! Body-text search: [`content`] is the per-library full-text index (F-208).
//!
//! The rest is the M0 spike ⑤: metadata and body search engines side by side.
//!
//! * `Fts`  — SQLite FTS5 (`trigram` or `unicode61`), the DESIGN.md choice for
//!   metadata long-text fallback.
//! * `Tv`   — Tantivy with a jieba tokenizer (CJK word segmentation), the
//!   DESIGN.md choice for book body text.
//! * the in-memory substring index lives in `bs-calibre`.

pub mod content;
pub mod text;

use anyhow::Result;
use rand::{Rng, SeedableRng};
use rusqlite::{params, Connection};
use std::collections::HashSet;
use std::path::Path;
use std::time::Instant;
use tantivy::collector::{Count, DocSetCollector, TopDocs};
use tantivy::query::{BooleanQuery, Occur, Query, RegexQuery, TermQuery};
use tantivy::schema::{IndexRecordOption, Schema, TextFieldIndexing, TextOptions, Value, FAST, STORED};
use tantivy::tokenizer::{TextAnalyzer, Token, TokenStream, Tokenizer};
use tantivy::{doc, Index, IndexReader, IndexWriter, TantivyDocument, Term};

pub fn ms_since(t: Instant) -> f64 {
    t.elapsed().as_secs_f64() * 1000.0
}

// ---------------------------------------------------------------- tokenizer

/// jieba (search mode) + fold, dropping whitespace/punctuation tokens.
///
/// The text is converted Traditional->Simplified *before* segmentation
/// (`t2s_same_len` keeps byte offsets), so jieba's simplified dictionary
/// segments 孫悟空 the same way as 孙悟空; each token is then fully folded.
#[derive(Clone, Default)]
pub struct CleanJieba(tantivy_jieba::JiebaTokenizer, String);

/// Tokens are buffered and sorted by offset: jieba's search mode emits the
/// sub-words of a compound *before* the compound (中华, 华人, …, 中华人民共和国),
/// and tantivy's snippet generator assumes non-decreasing offsets (otherwise
/// it underflows a highlight range and panics).
pub struct CleanStream<'a> {
    toks: Vec<Token>,
    i: usize,
    tok: Token,
    _text: std::marker::PhantomData<&'a str>,
}

impl TokenStream for CleanStream<'_> {
    fn advance(&mut self) -> bool {
        let Some(t) = self.toks.get_mut(self.i) else { return false };
        self.tok = std::mem::take(t);
        self.i += 1;
        true
    }
    fn token(&self) -> &Token {
        &self.tok
    }
    fn token_mut(&mut self) -> &mut Token {
        &mut self.tok
    }
}

impl Tokenizer for CleanJieba {
    type TokenStream<'a> = CleanStream<'a>;
    fn token_stream<'a>(&'a mut self, text: &'a str) -> CleanStream<'a> {
        self.1 = bs_calibre::fold::t2s_same_len(text).into_owned();
        let mut inner = self.0.token_stream(&self.1);
        let mut toks = Vec::new();
        while inner.advance() {
            let t = inner.token();
            if t.text.chars().any(|c| c.is_alphanumeric()) {
                let mut t = t.clone();
                t.text = bs_calibre::fold(&t.text);
                toks.push(t);
            }
        }
        toks.sort_by_key(|t| (t.offset_from, t.offset_to));
        CleanStream { toks, i: 0, tok: Token::default(), _text: std::marker::PhantomData }
    }
}

pub fn analyzer() -> TextAnalyzer {
    TextAnalyzer::builder(CleanJieba::default()).build()
}

pub fn tokens(text: &str) -> Vec<String> {
    let mut a = analyzer();
    let mut s = a.token_stream(text);
    let mut v = Vec::new();
    while s.advance() {
        if !v.contains(&s.token().text) {
            v.push(s.token().text.clone());
        }
    }
    v
}

fn regex_escape(s: &str) -> String {
    let mut o = String::with_capacity(s.len() * 2);
    for c in s.chars() {
        if "\\.+*?()|[]{}^$#&-~\"".contains(c) {
            o.push('\\');
        }
        o.push(c);
    }
    o
}

// ---------------------------------------------------------------- FTS5

pub struct Fts {
    pub conn: Connection,
    pub tokenizer: String,
}

fn fts_quote(t: &str) -> String {
    format!("\"{}\"", t.replace('"', "\"\""))
}

impl Fts {
    /// Create a fresh FTS5 db at `path`. `tokenizer` e.g. "trigram" or "unicode61 remove_diacritics 2".
    /// Columns: txt (indexed), book (UNINDEXED).
    pub fn create(path: &Path, tokenizer: &str) -> Result<Self> {
        let _ = std::fs::remove_file(path);
        let conn = Connection::open(path)?;
        conn.execute_batch(&format!(
            "PRAGMA journal_mode=OFF; PRAGMA synchronous=OFF; PRAGMA cache_size=-262144;
             CREATE VIRTUAL TABLE t USING fts5(txt, book UNINDEXED, tokenize='{tokenizer}');"
        ))?;
        Ok(Self { conn, tokenizer: tokenizer.into() })
    }

    pub fn insert_all<'a>(&mut self, rows: impl Iterator<Item = (i64, i64, &'a str)>) -> Result<()> {
        let tx = self.conn.transaction()?;
        {
            let mut st = tx.prepare("INSERT INTO t(rowid, txt, book) VALUES (?,?,?)")?;
            for (rowid, book, txt) in rows {
                st.execute(params![rowid, txt, book])?;
            }
        }
        tx.commit()?;
        Ok(())
    }

    pub fn optimize(&self) -> Result<()> {
        self.conn.execute_batch("INSERT INTO t(t) VALUES('optimize');")?;
        Ok(())
    }

    fn is_trigram(&self) -> bool {
        self.tokenizer.starts_with("trigram")
    }

    /// Metadata-style search: every term must match as a substring (trigram) or
    /// token prefix (unicode61). Returns all matching rowids.
    /// Trigram cannot MATCH terms shorter than 3 chars; those use LIKE, which
    /// FTS5 can only accelerate for >= 3 chars, i.e. it degrades to a scan.
    pub fn search_ids(&self, q: &str) -> Result<(Vec<i64>, &'static str)> {
        let terms: Vec<String> = q.split_whitespace().map(bs_calibre::fold).collect();
        if terms.is_empty() {
            return Ok((vec![], "empty"));
        }
        let (sql, binds, path): (String, Vec<String>, &str) = if self.is_trigram() {
            if terms.iter().all(|t| t.chars().count() >= 3) {
                let m = terms.iter().map(|t| fts_quote(t)).collect::<Vec<_>>().join(" AND ");
                ("SELECT rowid FROM t WHERE t MATCH ?1".into(), vec![m], "match")
            } else {
                let w = (1..=terms.len()).map(|i| format!("txt LIKE ?{i}")).collect::<Vec<_>>().join(" AND ");
                let b = terms.iter().map(|t| format!("%{}%", t.replace('%', "").replace('_', ""))).collect();
                (format!("SELECT rowid FROM t WHERE {w}"), b, "like-scan")
            }
        } else {
            let m = terms.iter().map(|t| format!("{}*", fts_quote(t))).collect::<Vec<_>>().join(" AND ");
            ("SELECT rowid FROM t WHERE t MATCH ?1".into(), vec![m], "prefix")
        };
        let mut st = self.conn.prepare_cached(&sql)?;
        let ids = st
            .query_map(rusqlite::params_from_iter(binds.iter()), |r| r.get(0))?
            .collect::<rusqlite::Result<Vec<i64>>>()?;
        Ok((ids, path))
    }

    /// Body-style search: top `k` by bm25 with a snippet.
    pub fn search_top(&self, q: &str, k: usize) -> Result<(usize, Vec<(i64, String)>, &'static str)> {
        let terms: Vec<String> = q.split_whitespace().map(bs_calibre::fold).collect();
        let short = self.is_trigram() && terms.iter().any(|t| t.chars().count() < 3);
        if short {
            // No index support: LIKE scan, no ranking. Bounded to k rows.
            let w = (1..=terms.len()).map(|i| format!("txt LIKE ?{i}")).collect::<Vec<_>>().join(" AND ");
            let b: Vec<String> = terms.iter().map(|t| format!("%{t}%")).collect();
            let mut st = self.conn.prepare_cached(&format!("SELECT book, substr(txt, 1, 80) FROM t WHERE {w} LIMIT {k}"))?;
            let v = st
                .query_map(rusqlite::params_from_iter(b.iter()), |r| Ok((r.get(0)?, r.get(1)?)))?
                .collect::<rusqlite::Result<Vec<(i64, String)>>>()?;
            return Ok((v.len(), v, "like-scan"));
        }
        let m = terms.iter().map(|t| fts_quote(t)).collect::<Vec<_>>().join(" AND ");
        let mut st = self.conn.prepare_cached(&format!(
            "SELECT book, snippet(t, 0, '[', ']', '…', 16) FROM t WHERE t MATCH ?1 ORDER BY rank LIMIT {k}"
        ))?;
        let v = st.query_map([&m], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<rusqlite::Result<Vec<(i64, String)>>>()?;
        let total: i64 = self.conn.query_row("SELECT count(*) FROM t WHERE t MATCH ?1", [&m], |r| r.get(0))?;
        Ok((total as usize, v, "match"))
    }
}

// ---------------------------------------------------------------- Tantivy

pub struct Tv {
    pub index: Index,
    pub reader: IndexReader,
    pub txt: tantivy::schema::Field,
    pub book: tantivy::schema::Field,
}

impl Tv {
    /// `stored`: keep the text for snippets (body index); metadata doesn't need it.
    pub fn create(dir: &Path, stored: bool) -> Result<(Self, IndexWriter)> {
        let _ = std::fs::remove_dir_all(dir);
        std::fs::create_dir_all(dir)?;
        let mut sb = Schema::builder();
        let mut opts = TextOptions::default().set_indexing_options(
            TextFieldIndexing::default().set_tokenizer("jieba").set_index_option(IndexRecordOption::WithFreqsAndPositions),
        );
        if stored {
            opts = opts.set_stored();
        }
        let txt = sb.add_text_field("txt", opts);
        let book = sb.add_u64_field("book", FAST | STORED);
        let index = Index::create_in_dir(dir, sb.build())?;
        index.tokenizers().register("jieba", analyzer());
        let w = index.writer(1 << 30)?;
        let reader = index.reader()?;
        Ok((Self { index, reader, txt, book }, w))
    }

    /// Text is normalised first ([`text::normalize_cjk_spacing`]: OCR'd CJK).
    pub fn add(&self, w: &IndexWriter, book: u64, txt: &str) -> Result<()> {
        let txt = text::normalize_cjk_spacing(txt).into_owned();
        w.add_document(doc!(self.txt => txt, self.book => book))?;
        Ok(())
    }

    pub fn finish(&self, mut w: IndexWriter, merge: bool) -> Result<()> {
        if merge {
            // avoid racing the background merge policy; we merge everything below
            w.set_merge_policy(Box::new(tantivy::indexer::NoMergePolicy));
        }
        w.commit()?;
        if merge {
            let ids = self.index.searchable_segment_ids()?;
            if ids.len() > 1 {
                w.merge(&ids).wait()?;
            }
        }
        w.wait_merging_threads()?;
        self.reader.reload()?;
        Ok(())
    }

    fn query(&self, q: &str, prefix_last: bool) -> Result<Box<dyn Query>> {
        let toks = tokens(&text::normalize_cjk_spacing(q));
        let mut clauses: Vec<(Occur, Box<dyn Query>)> = Vec::new();
        for (i, t) in toks.iter().enumerate() {
            let term_q: Box<dyn Query> = if prefix_last && i + 1 == toks.len() {
                Box::new(RegexQuery::from_pattern(&format!("{}.*", regex_escape(t)), self.txt)?)
            } else {
                Box::new(TermQuery::new(Term::from_field_text(self.txt, t), IndexRecordOption::WithFreqs))
            };
            clauses.push((Occur::Must, term_q));
        }
        Ok(Box::new(BooleanQuery::new(clauses)))
    }

    /// Metadata-style: all matches, last token as prefix (search-as-you-type).
    pub fn search_ids(&self, q: &str) -> Result<usize> {
        let s = self.reader.searcher();
        let qq = self.query(q, true)?;
        Ok(s.search(&qq, &DocSetCollector)?.len())
    }

    /// Body-style: total count + top-k (book, snippet).
    pub fn search_top(&self, q: &str, k: usize, snippets: bool) -> Result<(usize, Vec<(u64, String)>)> {
        let s = self.reader.searcher();
        let qq = self.query(q, false)?;
        let (n, top) = s.search(&qq, &(Count, TopDocs::with_limit(k).order_by_score()))?;
        let gen = if snippets {
            let mut g = tantivy::snippet::SnippetGenerator::create(&s, &*qq, self.txt)?;
            g.set_max_num_chars(160);
            Some(g)
        } else {
            None
        };
        let mut out = Vec::with_capacity(top.len());
        for (_score, addr) in top {
            let d: TantivyDocument = s.doc(addr)?;
            let book = d.get_first(self.book).and_then(|v| v.as_u64()).unwrap_or(0);
            let snip = gen.as_ref().map(|g| g.snippet_from_doc(&d).to_html()).unwrap_or_default();
            out.push((book, snip));
        }
        Ok((n, out))
    }
}

pub fn dir_size(p: &Path) -> u64 {
    let Ok(rd) = std::fs::read_dir(p) else {
        return std::fs::metadata(p).map(|m| m.len()).unwrap_or(0);
    };
    rd.filter_map(|e| e.ok()).map(|e| if e.path().is_dir() { dir_size(&e.path()) } else { e.metadata().map(|m| m.len()).unwrap_or(0) }).sum()
}

// ---------------------------------------------------------------- synthetic body corpus

/// Paragraph pools from real public-domain texts, by language.
pub struct Pools {
    pub en: Vec<Vec<String>>,
    pub zh: Vec<Vec<String>>,
}

impl Pools {
    pub fn from_texts(texts: Vec<(bool, String)>) -> Self {
        let mut p = Pools { en: vec![], zh: vec![] };
        for (zh, t) in texts {
            let paras: Vec<String> = t.lines().map(str::trim).filter(|l| l.chars().count() > 8).map(String::from).collect();
            if paras.len() < 50 {
                continue;
            }
            if zh { p.zh.push(paras) } else { p.en.push(paras) }
        }
        p
    }
}

pub const NEEDLES: &[(u64, &str)] = &[
    (7, "The luminous cartography of forgotten libraries was folded into the atlas."),
    (1234, "检索锚点：被遗忘的图书馆里发光的地图。"),
    (4321, "A second luminous cartography appeared, drawn in quicksilver ink."),
];

/// Deterministically synthesise `n` books of ~`kb` KiB each by stitching runs
/// of consecutive paragraphs from the pools (`zh_ratio` Chinese). Calls `emit`
/// with (book, chunk_text) for ~`chunk_kb` KiB chunks.
pub fn synth_body(pools: &Pools, n: u64, kb: usize, chunk_kb: usize, zh_ratio: f64, seed: u64, mut emit: impl FnMut(u64, &str) -> Result<()>) -> Result<(u64, u64)> {
    let mut rng = rand_chacha::ChaCha8Rng::seed_from_u64(seed);
    let (mut bytes, mut chunks) = (0u64, 0u64);
    let mut chunk = String::with_capacity(chunk_kb * 1024 + 4096);
    for book in 0..n {
        let pool = if rng.gen_bool(zh_ratio) && !pools.zh.is_empty() { &pools.zh } else { &pools.en };
        let mut size = 0usize;
        let needle = NEEDLES.iter().find(|(b, _)| *b == book).map(|(_, s)| *s);
        let mut needle_at = needle.map(|_| rng.gen_range(0..kb * 1024));
        while size < kb * 1024 {
            let src = &pool[rng.gen_range(0..pool.len())];
            let run = rng.gen_range(10..60).min(src.len());
            let start = rng.gen_range(0..=src.len() - run);
            for p in &src[start..start + run] {
                chunk.push_str(p);
                chunk.push('\n');
                size += p.len() + 1;
                if let (Some(at), Some(nd)) = (needle_at, needle) {
                    if size >= at {
                        chunk.push_str(nd);
                        chunk.push('\n');
                        needle_at = None;
                    }
                }
                if chunk.len() >= chunk_kb * 1024 {
                    emit(book, &chunk)?;
                    bytes += chunk.len() as u64;
                    chunks += 1;
                    chunk.clear();
                }
                if size >= kb * 1024 {
                    break;
                }
            }
        }
        if !chunk.is_empty() {
            emit(book, &chunk)?;
            bytes += chunk.len() as u64;
            chunks += 1;
            chunk.clear();
        }
    }
    Ok((bytes, chunks))
}

pub fn unique(v: impl IntoIterator<Item = u64>) -> usize {
    v.into_iter().collect::<HashSet<_>>().len()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn jieba_tokens() {
        let t = tokens("红楼梦 The Sherlock-Holmes，研究！");
        assert!(t.contains(&"sherlock".to_string()), "{t:?}");
        assert!(t.iter().all(|x| x.chars().any(|c| c.is_alphanumeric())), "{t:?}");
    }

    #[test]
    fn offsets_non_decreasing() {
        let mut a = analyzer();
        let mut s = a.token_stream("中華人民共和國成立，中华人民共和国");
        let mut last = 0;
        while s.advance() {
            assert!(s.token().offset_from >= last, "{:?}", s.token());
            last = s.token().offset_from;
        }
    }

    #[test]
    fn traditional_segments_like_simplified() {
        for (tr, si) in [("孫悟空大鬧天宮", "孙悟空大闹天宫"), ("紅樓夢研究", "红楼梦研究"), ("臺灣歷史", "台湾历史")] {
            assert_eq!(tokens(tr), tokens(si), "{tr} vs {si}");
        }
        // byte offsets still point into the original (traditional) text
        let mut a = analyzer();
        let text = "說 孫悟空";
        let mut s = a.token_stream(text);
        while s.advance() {
            let tk = s.token();
            assert!(text.is_char_boundary(tk.offset_from) && text.is_char_boundary(tk.offset_to));
        }
    }
}

