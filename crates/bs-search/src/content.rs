//! Full-text index of book content (F-208): one Tantivy index per library,
//! built on demand, kept in the library's cache directory and safe to delete.
//!
//! * Text: EPUB (per spine item, so a hit knows its section), TXT, (X)HTML,
//!   FB2, and PDF through a caller-supplied hook (one section per page; the
//!   app plugs PDFium in). CJK is segmented with jieba ([`crate::CleanJieba`]:
//!   Traditional→Simplified, folded), OCR-style spaced CJK is normalised.
//! * Documents are ~4 KiB chunks: `key` (book key: uuid or `id:<n>`), `book`
//!   (the library's numeric id, fast field), `sec` (section / page index),
//!   `txt` (stored for snippets).
//! * `manifest.json` records per book the fingerprint of the indexed file
//!   (format, path, size, mtime), so [`ContentIndex::update`] only touches new,
//!   changed and removed books. It is rewritten (atomically) after every
//!   Tantivy commit, so a cancelled or crashed build keeps what was committed
//!   and the next run continues from there.
//! * A schema/manifest version mismatch or an unreadable index is wiped and
//!   rebuilt from scratch.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Mutex;
use std::time::Instant;

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use tantivy::collector::{Count, DocSetCollector, TopDocs};
use tantivy::query::{BooleanQuery, Occur, Query, TermQuery};
use tantivy::schema::{Field, IndexRecordOption, Schema, TextFieldIndexing, TextOptions, Value, FAST, STORED, STRING};
use tantivy::{doc, Index, IndexReader, IndexWriter, ReloadPolicy, TantivyDocument, Term};

use crate::{analyzer, text, tokens};

/// Bump when the schema, chunking or extraction changes meaningfully.
pub const VERSION: u32 = 1;
const MANIFEST: &str = "manifest.json";
const CHUNK: usize = 4096;
/// Per-book text cap (a 32 MiB book is ~10 million characters).
const MAX_TEXT: usize = 32 << 20;
const MAX_FILE: u64 = 1 << 30;
const COMMIT_BOOKS: usize = 200;
const COMMIT_SECS: f64 = 20.0;

/// One book to index: its best content file.
#[derive(Clone, Debug)]
pub struct DocSrc {
    pub key: String,
    pub book: u64,
    /// Upper-case format ("EPUB").
    pub format: String,
    pub path: PathBuf,
}

/// Formats the index reads, best first.
pub const FORMATS: &[&str] = &["EPUB", "KEPUB", "TXT", "MD", "HTML", "HTM", "XHTML", "FB2", "PDF"];

/// The best indexable file among `files` (format, path); PDFs only when
/// `pdf` is true (a text extractor is available).
pub fn pick<'a>(files: &'a [(String, PathBuf)], pdf: bool) -> Option<&'a (String, PathBuf)> {
    FORMATS
        .iter()
        .filter(|f| pdf || **f != "PDF")
        .find_map(|f| files.iter().find(|(x, _)| x.eq_ignore_ascii_case(f)))
}

/// PDF text per page.
pub type PdfHook = dyn Fn(&Path) -> Result<Vec<String>> + Send + Sync;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct Entry {
    pub fp: String,
    pub chunks: u32,
    /// "ok" | "empty" (no text: scanned PDF, images only) | "error"
    pub state: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub err: Option<String>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
struct Manifest {
    version: u32,
    books: HashMap<String, Entry>,
}

#[derive(Clone, Debug, Default, Serialize)]
pub struct Progress {
    pub done: usize,
    pub total: usize,
    pub failed: usize,
    pub bytes: u64,
    pub elapsed_ms: f64,
}

#[derive(Clone, Debug, Default, Serialize)]
pub struct UpdateStats {
    pub added: usize,
    pub removed: usize,
    pub unchanged: usize,
    pub failed: usize,
    pub empty: usize,
    pub chunks: u64,
    pub bytes: u64,
    pub cancelled: bool,
    pub ms: f64,
}

pub struct UpdateOpts<'a> {
    pub threads: usize,
    pub cancel: &'a AtomicBool,
    pub pdf: Option<&'a PdfHook>,
    pub progress: &'a mut dyn FnMut(&Progress),
}

#[derive(Clone, Debug, Default, Serialize)]
pub struct Stats {
    pub version: u32,
    /// Books with an entry (any state).
    pub books: usize,
    pub ok: usize,
    pub empty: usize,
    pub failed: usize,
    pub chunks: u64,
    pub bytes: u64,
}

/// A piece of snippet text; `hl` = matched term.
#[derive(Clone, Debug, Serialize, PartialEq)]
pub struct Seg {
    pub t: String,
    pub hl: bool,
}

#[derive(Clone, Debug, Serialize)]
pub struct Hit {
    pub sec: u32,
    pub snippet: Vec<Seg>,
}

#[derive(Clone, Debug, Serialize)]
pub struct BookHits {
    pub key: String,
    pub book: u64,
    pub score: f32,
    /// Matching chunks of this book among the top results.
    pub chunks: u32,
    pub hits: Vec<Hit>,
}

#[derive(Clone, Debug, Default, Serialize)]
pub struct Found {
    pub books: Vec<BookHits>,
    /// Distinct matching books (exact).
    pub total_books: usize,
    pub total_chunks: usize,
    /// Query tokens after segmentation (for highlighting elsewhere).
    pub terms: Vec<String>,
    pub ms: f64,
}

pub struct ContentIndex {
    dir: PathBuf,
    index: Index,
    reader: IndexReader,
    f_key: Field,
    f_book: Field,
    f_sec: Field,
    f_txt: Field,
    manifest: Mutex<Manifest>,
    writing: AtomicBool,
}

fn schema() -> (Schema, [Field; 4]) {
    let mut sb = Schema::builder();
    let key = sb.add_text_field("key", STRING | STORED);
    let book = sb.add_u64_field("book", FAST | STORED);
    let sec = sb.add_u64_field("sec", STORED);
    let opts = TextOptions::default()
        .set_indexing_options(TextFieldIndexing::default().set_tokenizer("jieba").set_index_option(IndexRecordOption::WithFreqsAndPositions))
        .set_stored();
    let txt = sb.add_text_field("txt", opts);
    (sb.build(), [key, book, sec, txt])
}

fn write_atomic(path: &Path, bytes: &[u8]) -> Result<()> {
    let tmp = path.with_extension("json.part");
    {
        use std::io::Write;
        let mut f = std::fs::File::create(&tmp)?;
        f.write_all(bytes)?;
        f.sync_all()?;
    }
    std::fs::rename(&tmp, path)?;
    Ok(())
}

/// Fingerprint of a source file: format, path, size, mtime.
pub fn fingerprint(d: &DocSrc) -> Option<String> {
    let m = std::fs::metadata(&d.path).ok()?;
    let mt = m.modified().ok()?.duration_since(std::time::UNIX_EPOCH).map(|x| x.as_nanos()).unwrap_or(0);
    Some(format!("{}|{}|{}|{}", d.format.to_ascii_uppercase(), d.path.display(), m.len(), mt))
}

impl ContentIndex {
    /// Open the index in `dir`, creating it (or recreating it when it is
    /// from another version or unreadable).
    pub fn open(dir: &Path) -> Result<ContentIndex> {
        std::fs::create_dir_all(dir).with_context(|| format!("create {}", dir.display()))?;
        match Self::try_open(dir) {
            Ok(Some(ix)) => return Ok(ix),
            Ok(None) => {}
            Err(_) => {}
        }
        // fresh
        for e in std::fs::read_dir(dir)?.flatten() {
            let p = e.path();
            let _ = if p.is_dir() { std::fs::remove_dir_all(&p) } else { std::fs::remove_file(&p) };
        }
        let (sch, [key, book, sec, txt]) = schema();
        let index = Index::create_in_dir(dir, sch)?;
        let m = Manifest { version: VERSION, books: HashMap::new() };
        write_atomic(&dir.join(MANIFEST), &serde_json::to_vec(&m)?)?;
        Self::finish_open(dir, index, [key, book, sec, txt], m)
    }

    fn try_open(dir: &Path) -> Result<Option<ContentIndex>> {
        if !dir.join("meta.json").is_file() || !dir.join(MANIFEST).is_file() {
            return Ok(None);
        }
        let m: Manifest = serde_json::from_slice(&std::fs::read(dir.join(MANIFEST))?)?;
        if m.version != VERSION {
            return Ok(None);
        }
        let index = Index::open_in_dir(dir)?;
        let s = index.schema();
        let f = |n: &str| s.get_field(n);
        let fields = [f("key")?, f("book")?, f("sec")?, f("txt")?];
        if s != schema().0 {
            return Ok(None);
        }
        Ok(Some(Self::finish_open(dir, index, fields, m)?))
    }

    fn finish_open(dir: &Path, index: Index, [f_key, f_book, f_sec, f_txt]: [Field; 4], m: Manifest) -> Result<ContentIndex> {
        index.tokenizers().register("jieba", analyzer());
        let reader = index.reader_builder().reload_policy(ReloadPolicy::Manual).try_into()?;
        Ok(ContentIndex { dir: dir.to_path_buf(), index, reader, f_key, f_book, f_sec, f_txt, manifest: Mutex::new(m), writing: AtomicBool::new(false) })
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    /// Delete an index directory (the caller drops any open [`ContentIndex`]
    /// on it first).
    pub fn delete(dir: &Path) -> Result<()> {
        if dir.exists() {
            std::fs::remove_dir_all(dir)?;
        }
        Ok(())
    }

    pub fn is_writing(&self) -> bool {
        self.writing.load(Ordering::Relaxed)
    }

    pub fn stats(&self) -> Stats {
        let m = self.manifest.lock().unwrap();
        let count = |s: &str| m.books.values().filter(|e| e.state == s).count();
        Stats {
            version: VERSION,
            books: m.books.len(),
            ok: count("ok"),
            empty: count("empty"),
            failed: count("error"),
            chunks: self.reader.searcher().num_docs(),
            bytes: crate::dir_size(&self.dir),
        }
    }

    /// Per-book manifest entry.
    pub fn entry(&self, key: &str) -> Option<Entry> {
        self.manifest.lock().unwrap().books.get(key).cloned()
    }

    /// (books to (re)index, keys to remove) for the library's current `docs`.
    pub fn plan<'a>(&self, docs: &'a [DocSrc]) -> (Vec<(&'a DocSrc, String)>, Vec<String>) {
        let m = self.manifest.lock().unwrap();
        let mut todo = Vec::new();
        let live: HashSet<&str> = docs.iter().map(|d| d.key.as_str()).collect();
        for d in docs {
            let Some(fp) = fingerprint(d) else { continue };
            if m.books.get(&d.key).map(|e| &e.fp) != Some(&fp) {
                todo.push((d, fp));
            }
        }
        let gone = m.books.keys().filter(|k| !live.contains(String::as_str(k))).cloned().collect();
        (todo, gone)
    }

    fn save(&self, m: &Manifest) -> Result<()> {
        write_atomic(&self.dir.join(MANIFEST), &serde_json::to_vec(m)?)
    }

    /// Bring the index in line with `docs` (the library's books with their
    /// best content file): index new and changed books, drop removed ones.
    /// Extraction runs on `threads` threads; commits every ~200 books or
    /// 20 s. Cancelling commits what is done and returns.
    pub fn update(&self, docs: &[DocSrc], o: UpdateOpts) -> Result<UpdateStats> {
        anyhow::ensure!(!self.writing.swap(true, Ordering::SeqCst), "全文索引正在更新");
        struct Reset<'a>(&'a AtomicBool);
        impl Drop for Reset<'_> {
            fn drop(&mut self) {
                self.0.store(false, Ordering::SeqCst);
            }
        }
        let _reset = Reset(&self.writing);
        let t0 = Instant::now();
        let (todo, gone) = self.plan(docs);
        let mut st = UpdateStats { unchanged: docs.len() - todo.len(), ..Default::default() };
        if todo.is_empty() && gone.is_empty() {
            st.ms = t0.elapsed().as_secs_f64() * 1000.0;
            return Ok(st);
        }
        let threads = o.threads.max(1);
        let mut w: IndexWriter = self.index.writer_with_num_threads(threads, threads * 40 << 20)?;
        let known: HashSet<String> = self.manifest.lock().unwrap().books.keys().cloned().collect();
        for k in &gone {
            w.delete_term(Term::from_field_text(self.f_key, k));
        }
        st.removed = gone.len();
        let total = todo.len();
        let mut prog = Progress { total, ..Default::default() };
        (o.progress)(&prog);

        let next = AtomicUsize::new(0);
        let (tx, rx) = std::sync::mpsc::sync_channel::<(usize, Result<Vec<String>>)>(threads * 2);
        let workers = threads.div_ceil(2).max(1);
        let cancel = o.cancel;
        let pdf = o.pdf;
        let todo_ref = &todo;
        let res: Result<()> = std::thread::scope(|sc| {
            for _ in 0..workers {
                let tx = tx.clone();
                let next = &next;
                sc.spawn(move || loop {
                    if cancel.load(Ordering::Relaxed) {
                        break;
                    }
                    let i = next.fetch_add(1, Ordering::Relaxed);
                    if i >= total {
                        break;
                    }
                    let r = extract(todo_ref[i].0, pdf);
                    if tx.send((i, r)).is_err() {
                        break;
                    }
                });
            }
            drop(tx);
            let mut pending: Vec<(String, Entry)> = Vec::new();
            let mut gone_pending = gone.clone();
            let mut last = Instant::now();
            let commit = |w: &mut IndexWriter, pending: &mut Vec<(String, Entry)>, gone: &mut Vec<String>| -> Result<()> {
                w.commit()?;
                let mut m = self.manifest.lock().unwrap();
                for k in gone.drain(..) {
                    m.books.remove(&k);
                }
                for (k, e) in pending.drain(..) {
                    m.books.insert(k, e);
                }
                self.save(&m)?;
                drop(m);
                self.reader.reload()?;
                Ok(())
            };
            for (i, r) in rx.iter() {
                let (d, fp) = &todo_ref[i];
                if known.contains(&d.key) {
                    w.delete_term(Term::from_field_text(self.f_key, &d.key));
                }
                let entry = match r {
                    Ok(secs) => {
                        let mut n = 0u32;
                        for (s, text) in secs.iter().enumerate() {
                            let text = text::normalize_cjk_spacing(text);
                            for c in chunks(&text, CHUNK) {
                                w.add_document(doc!(self.f_key => d.key.as_str(), self.f_book => d.book, self.f_sec => s as u64, self.f_txt => c))?;
                                n += 1;
                                prog.bytes += c.len() as u64;
                            }
                        }
                        st.chunks += n as u64;
                        if n == 0 {
                            st.empty += 1;
                            Entry { fp: fp.clone(), chunks: 0, state: "empty".into(), err: None }
                        } else {
                            st.added += 1;
                            Entry { fp: fp.clone(), chunks: n, state: "ok".into(), err: None }
                        }
                    }
                    Err(e) => {
                        st.failed += 1;
                        prog.failed += 1;
                        Entry { fp: fp.clone(), chunks: 0, state: "error".into(), err: Some(format!("{e:#}")) }
                    }
                };
                pending.push((d.key.clone(), entry));
                prog.done += 1;
                prog.elapsed_ms = t0.elapsed().as_secs_f64() * 1000.0;
                (o.progress)(&prog);
                if pending.len() >= COMMIT_BOOKS || last.elapsed().as_secs_f64() >= COMMIT_SECS {
                    commit(&mut w, &mut pending, &mut gone_pending)?;
                    last = Instant::now();
                }
                if cancel.load(Ordering::Relaxed) {
                    break;
                }
            }
            drop(rx); // unblocks workers still sending
            commit(&mut w, &mut pending, &mut gone_pending)?;
            Ok(())
        });
        res?;
        w.wait_merging_threads()?;
        self.reader.reload()?;
        st.cancelled = cancel.load(Ordering::Relaxed) && prog.done < total;
        st.bytes = prog.bytes;
        st.ms = t0.elapsed().as_secs_f64() * 1000.0;
        Ok(st)
    }

    fn query(&self, toks: &[String]) -> Box<dyn Query> {
        let clauses: Vec<(Occur, Box<dyn Query>)> = toks
            .iter()
            .map(|t| (Occur::Must, Box::new(TermQuery::new(Term::from_field_text(self.f_txt, t), IndexRecordOption::WithFreqs)) as Box<dyn Query>))
            .collect();
        Box::new(BooleanQuery::new(clauses))
    }

    /// Books whose content contains every term of `q`, best first: the page
    /// `[offset, offset + max_books)` of them, each with up to
    /// `hits_per_book` snippets (snippets cost ~0.2 ms each — jieba runs over
    /// the chunk again — so pages stay small).
    pub fn search(&self, q: &str, offset: usize, max_books: usize, hits_per_book: usize) -> Result<Found> {
        let t0 = Instant::now();
        let terms = tokens(&text::normalize_cjk_spacing(q));
        let mut out = Found { terms: terms.clone(), ..Default::default() };
        if terms.is_empty() {
            return Ok(out);
        }
        let s = self.reader.searcher();
        let qq = self.query(&terms);
        const TOP: usize = 2000;
        let (count, top) = s.search(&*qq, &(Count, TopDocs::with_limit(TOP).order_by_score()))?;
        out.total_chunks = count;
        let book_of = |a: tantivy::DocAddress| -> Result<u64> {
            let col = s.segment_reader(a.segment_ord).fast_fields().u64("book")?;
            Ok(col.first(a.doc_id).unwrap_or(0))
        };
        // group the top chunks by book, best score first
        let mut order: Vec<u64> = Vec::new();
        let mut groups: HashMap<u64, (f32, u32, Vec<tantivy::DocAddress>)> = HashMap::new();
        for (score, a) in &top {
            let b = book_of(*a)?;
            let g = groups.entry(b).or_insert_with(|| {
                order.push(b);
                (*score, 0, Vec::new())
            });
            g.1 += 1;
            if g.2.len() < hits_per_book {
                g.2.push(*a);
            }
        }
        out.total_books = if count > top.len() {
            let all = s.search(&*qq, &DocSetCollector)?;
            let mut set = HashSet::new();
            for a in all {
                set.insert(book_of(a)?);
            }
            set.len()
        } else {
            order.len()
        };
        let mut gen = tantivy::snippet::SnippetGenerator::create(&s, &*qq, self.f_txt)?;
        gen.set_max_num_chars(140);
        for b in order.into_iter().skip(offset).take(max_books) {
            let (score, n, addrs) = groups.remove(&b).unwrap();
            let mut hits = Vec::new();
            let mut key = String::new();
            for a in addrs {
                let d: TantivyDocument = s.doc(a)?;
                key = d.get_first(self.f_key).and_then(|v| v.as_str()).unwrap_or("").to_string();
                let sec = d.get_first(self.f_sec).and_then(|v| v.as_u64()).unwrap_or(0) as u32;
                let sn = gen.snippet_from_doc(&d);
                let snippet = if sn.fragment().is_empty() {
                    let t = d.get_first(self.f_txt).and_then(|v| v.as_str()).unwrap_or("");
                    vec![Seg { t: t.chars().take(140).collect(), hl: false }]
                } else {
                    segments(sn.fragment(), sn.highlighted())
                };
                hits.push(Hit { sec, snippet });
            }
            hits.sort_by_key(|h| h.sec);
            out.books.push(BookHits { key, book: b, score, chunks: n, hits });
        }
        out.ms = t0.elapsed().as_secs_f64() * 1000.0;
        Ok(out)
    }
}

/// Snippet fragment + highlighted byte ranges → plain segments (no HTML;
/// the UI renders them as text).
fn segments(frag: &str, hl: &[std::ops::Range<usize>]) -> Vec<Seg> {
    let mut v = Vec::new();
    let mut at = 0;
    for r in hl {
        if r.start < at || r.end > frag.len() || !frag.is_char_boundary(r.start) || !frag.is_char_boundary(r.end) {
            continue;
        }
        if r.start > at {
            v.push(Seg { t: frag[at..r.start].to_string(), hl: false });
        }
        v.push(Seg { t: frag[r.clone()].to_string(), hl: true });
        at = r.end;
    }
    if at < frag.len() {
        v.push(Seg { t: frag[at..].to_string(), hl: false });
    }
    for s in &mut v {
        s.t = s.t.replace(['\n', '\r', '\u{c}'], " ");
    }
    v
}

/// Split `s` into pieces of at most ~`max` bytes, at a line break or space
/// when there is one in the second half of the window, else at a char
/// boundary.
pub fn chunks(s: &str, max: usize) -> Vec<&str> {
    let s = s.trim();
    let mut out = Vec::new();
    let mut rest = s;
    while !rest.is_empty() {
        if rest.len() <= max {
            out.push(rest);
            break;
        }
        let mut cut = max;
        while !rest.is_char_boundary(cut) {
            cut -= 1;
        }
        let win = &rest[..cut];
        let at = win.rfind('\n').filter(|&i| i >= max / 2).or_else(|| win.rfind([' ', '。', '！', '？']).filter(|&i| i >= max / 2));
        if let Some(i) = at {
            // keep the separator with the left piece
            let mut e = i + 1;
            while !rest.is_char_boundary(e) {
                e += 1;
            }
            cut = e;
        }
        let piece = rest[..cut].trim();
        if !piece.is_empty() {
            out.push(piece);
        }
        rest = rest[cut..].trim_start();
    }
    out
}

fn decode_text(b: &[u8]) -> Result<String> {
    if let Some(r) = b.strip_prefix(&[0xEF, 0xBB, 0xBF]) {
        return Ok(String::from_utf8_lossy(r).into_owned());
    }
    let utf16 = |r: &[u8], le: bool| -> String {
        let u: Vec<u16> = r.chunks_exact(2).map(|c| if le { u16::from_le_bytes([c[0], c[1]]) } else { u16::from_be_bytes([c[0], c[1]]) }).collect();
        String::from_utf16_lossy(&u)
    };
    if let Some(r) = b.strip_prefix(&[0xFF, 0xFE]) {
        return Ok(utf16(r, true));
    }
    if let Some(r) = b.strip_prefix(&[0xFE, 0xFF]) {
        return Ok(utf16(r, false));
    }
    match std::str::from_utf8(b) {
        Ok(s) => Ok(s.to_string()),
        Err(_) => {
            let s = String::from_utf8_lossy(b);
            let bad = s.chars().filter(|&c| c == '\u{fffd}').count();
            // GBK / Big5 text files are not decoded yet
            anyhow::ensure!(bad * 100 <= s.chars().count().max(1), "不支持的文本编码（非 UTF-8/UTF-16）");
            Ok(s.into_owned())
        }
    }
}

fn cap(mut v: Vec<String>) -> Vec<String> {
    let mut total = 0usize;
    for (i, s) in v.iter_mut().enumerate() {
        if total + s.len() > MAX_TEXT {
            let mut k = MAX_TEXT.saturating_sub(total);
            while !s.is_char_boundary(k) {
                k -= 1;
            }
            s.truncate(k);
            let keep = i + 1;
            v.truncate(keep);
            return v;
        }
        total += s.len();
    }
    v
}

/// Text sections of one book (see module docs).
pub fn extract(d: &DocSrc, pdf: Option<&PdfHook>) -> Result<Vec<String>> {
    let len = std::fs::metadata(&d.path).with_context(|| format!("{}", d.path.display()))?.len();
    anyhow::ensure!(len <= MAX_FILE, "文件过大");
    let fmt = d.format.to_ascii_uppercase();
    let v = match fmt.as_str() {
        "EPUB" | "KEPUB" => text::epub_sections(&d.path)?,
        "TXT" | "MD" => vec![decode_text(&std::fs::read(&d.path)?)?],
        "HTML" | "HTM" | "XHTML" | "FB2" => {
            let raw = decode_text(&std::fs::read(&d.path)?)?;
            // FB2 keeps base64 images in <binary> after the body
            let raw = match raw.find("<binary") {
                Some(i) if fmt == "FB2" => &raw[..i],
                _ => &raw[..],
            };
            let mut s = String::new();
            text::html_to_text(raw, &mut s);
            vec![s]
        }
        "PDF" => match pdf {
            Some(h) => h(&d.path)?,
            None => anyhow::bail!("PDF 文本提取不可用"),
        },
        f => anyhow::bail!("不支持的格式：{f}"),
    };
    Ok(cap(v))
}

/// Minimal EPUB writer for tests and the bench (`sections` = spine items,
/// each a list of paragraphs).
pub fn write_epub(path: &Path, title: &str, sections: &[Vec<String>]) -> Result<()> {
    use std::io::Write;
    let esc = |s: &str| s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;");
    let mut w = zip::ZipWriter::new(std::fs::File::create(path)?);
    let stored = zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);
    let defl = zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);
    w.start_file("mimetype", stored)?;
    w.write_all(b"application/epub+zip")?;
    w.start_file("META-INF/container.xml", defl)?;
    w.write_all(br#"<?xml version="1.0"?><container version="1.0" xmlns="urn:oasis:names:tc:opendocument:xmlns:container"><rootfiles><rootfile full-path="OEBPS/content.opf" media-type="application/oebps-package+xml"/></rootfiles></container>"#)?;
    let mut man = String::new();
    let mut spine = String::new();
    for i in 0..sections.len() {
        man.push_str(&format!(r#"<item id="s{i}" href="Text/s{i}.xhtml" media-type="application/xhtml+xml"/>"#));
        spine.push_str(&format!(r#"<itemref idref="s{i}"/>"#));
    }
    let opf = format!(
        r#"<?xml version="1.0"?><package xmlns="http://www.idpf.org/2007/opf" version="3.0" unique-identifier="id"><metadata xmlns:dc="http://purl.org/dc/elements/1.1/"><dc:title>{}</dc:title><dc:identifier id="id">x</dc:identifier><dc:language>zh</dc:language></metadata><manifest>{man}</manifest><spine>{spine}</spine></package>"#,
        esc(title)
    );
    w.start_file("OEBPS/content.opf", defl)?;
    w.write_all(opf.as_bytes())?;
    for (i, paras) in sections.iter().enumerate() {
        let mut h = String::from(r#"<?xml version="1.0" encoding="utf-8"?><html xmlns="http://www.w3.org/1999/xhtml"><head><title>x</title></head><body>"#);
        for p in paras {
            h.push_str("<p>");
            h.push_str(&esc(p));
            h.push_str("</p>\n");
        }
        h.push_str("</body></html>");
        w.start_file(format!("OEBPS/Text/s{i}.xhtml"), defl)?;
        w.write_all(h.as_bytes())?;
    }
    w.finish()?;
    Ok(())
}

#[cfg(test)]
mod tests;
