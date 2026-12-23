//! Synthetic Calibre library generator (Bookshelf M0, DESIGN.md §9.2).
//!
//! Writes a real Calibre-format library: `metadata.db` (schema captured from Calibre, see
//! `schema/capture.sh`) plus the `Author/Title (id)/` folder tree with `cover.jpg`,
//! `metadata.opf` and book files reused from corpus-core (APFS clone / hardlink / copy).
//!
//! Deterministic: same `--seed` + same inputs => byte-identical metadata.db rows.
//! This is our own writer based on observing the public library format; no Calibre code.

use anyhow::{bail, Context, Result};
use clap::Parser;
use rand::prelude::*;
use rand_chacha::ChaCha8Rng;
use rayon::prelude::*;
use rusqlite::{functions::FunctionFlags, params, Connection};
use serde::Deserialize;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::Instant;

mod cover;
mod names;

const SCHEMA_SQL: &str = include_str!("../schema/calibre-9.21.sql");

#[derive(Parser, Debug)]
#[command(about = "Generate a synthetic Calibre library")]
struct Args {
    /// Output library directory (must not exist, or use --force)
    #[arg(long)]
    out: PathBuf,
    /// Number of books
    #[arg(long, default_value_t = 50_000)]
    count: usize,
    #[arg(long, default_value_t = 42)]
    seed: u64,
    /// Open Library sample JSONL (tools/ol-sample). If absent, metadata is fully generated.
    #[arg(long)]
    ol_sample: Option<PathBuf>,
    /// Directory with real book files to reuse (data/corpus). If absent, no book files.
    #[arg(long)]
    files: Option<PathBuf>,
    /// How real files are placed: clone (APFS clonefile via std::fs::copy / copy elsewhere), hardlink, copy, none
    #[arg(long, default_value = "clone")]
    link_mode: String,
    /// Fraction of extra synthetic Chinese records (OL has few CJK-script titles)
    #[arg(long, default_value_t = 0.06)]
    cjk_ratio: f64,
    /// Fraction of books that have a cover
    #[arg(long, default_value_t = 0.92)]
    cover_ratio: f64,
    /// Skip cover generation (has_cover=0 everywhere); for quick metadata-only libs
    #[arg(long)]
    no_covers: bool,
    /// TTF/TTC font used to render titles on covers (auto-detected if omitted)
    #[arg(long)]
    font: Option<PathBuf>,
    #[arg(long)]
    force: bool,
    /// Deliberate duplicates within the library (a later book made the same book as an earlier
    /// one: same title + authors, or same ISBN), from their own RNG so everything else is
    /// unchanged; default count/1000
    #[arg(long)]
    self_dups: Option<usize>,
}

#[derive(Deserialize, Clone, Default)]
#[serde(default)]
struct Rec {
    olid: String,
    title: String,
    subtitle: String,
    authors: Vec<String>,
    by_statement: String,
    publishers: Vec<String>,
    pubdate: String,
    isbns: Vec<String>,
    oclc: String,
    languages: Vec<String>,
    subjects: Vec<String>,
    series: String,
    pages: i64,
    description: String,
}

struct Book {
    id: i64,
    title: String,
    authors: Vec<String>,
    publisher: Option<String>,
    pubdate: String,
    timestamp: String,
    last_modified: String,
    isbn: Option<String>,
    oclc: Option<String>,
    olid: Option<String>,
    lang: Option<String>,
    tags: Vec<String>,
    series: Option<(String, f64)>,
    rating: Option<i64>,
    comments: Option<String>,
    path: String,
    file_stem: String,
    formats: Vec<usize>, // indexes into corpus files
    has_cover: bool,
    pages: i64,
}

#[derive(Clone)]
struct CorpusFile {
    path: PathBuf,
    format: String, // Calibre upper-case format
    ext: String,
    size: u64,
}

fn main() -> Result<()> {
    let args = Args::parse();
    let t0 = Instant::now();
    if args.out.exists() {
        if args.force {
            std::fs::remove_dir_all(&args.out)?;
        } else {
            bail!("{} exists (use --force)", args.out.display());
        }
    }
    std::fs::create_dir_all(&args.out)?;
    let mut rng = ChaCha8Rng::seed_from_u64(args.seed);

    // ---- metadata source
    let mut pool: Vec<Rec> = Vec::new();
    if let Some(p) = &args.ol_sample {
        let text = std::fs::read_to_string(p).with_context(|| format!("read {}", p.display()))?;
        for line in text.lines() {
            if let Ok(r) = serde_json::from_str::<Rec>(line) {
                pool.push(r);
            }
        }
        eprintln!("loaded {} Open Library records", pool.len());
    }
    let corpus = load_corpus(args.files.as_deref())?;
    eprintln!("reusing {} real files", corpus.len());

    let mut books = build_books(&args, &pool, &corpus, &mut rng);
    let self_dups = add_self_dups(&args, &mut books);
    eprintln!("planned {} books in {:?}", books.len(), t0.elapsed());

    // ---- write metadata.db
    let t_db = Instant::now();
    write_db(&args, &books, &mut rng)?;
    eprintln!("metadata.db written in {:?}", t_db.elapsed());

    // ---- folders, files, covers, OPFs (parallel)
    let t_fs = Instant::now();
    let font = cover::load_font(args.font.as_deref());
    if font.is_none() && !args.no_covers {
        eprintln!("warning: no font found, covers will have no text");
    }
    let errors = Mutex::new(Vec::<String>::new());
    books.par_iter().for_each(|b| {
        if let Err(e) = write_book_dir(&args, b, &corpus, font.as_ref()) {
            errors.lock().unwrap().push(format!("{}: {e:#}", b.id));
        }
    });
    let errors = errors.into_inner().unwrap();
    if !errors.is_empty() {
        bail!("{} book dirs failed, first: {}", errors.len(), errors[0]);
    }
    eprintln!("book folders written in {:?}", t_fs.elapsed());

    let report = serde_json::json!({
        "generator": "bookshelf synth-library 0.0.1",
        "calibre_schema": "9.21 (user_version 28)",
        "count": books.len(),
        "seed": args.seed,
        "ol_sample": args.ol_sample.as_ref().map(|p| p.display().to_string()),
        "cjk_ratio": args.cjk_ratio,
        "link_mode": args.link_mode,
        "covers": books.iter().filter(|b| b.has_cover).count(),
        "files": books.iter().map(|b| b.formats.len()).sum::<usize>(),
        "self_dups": self_dups,
        "elapsed_s": t0.elapsed().as_secs_f64(),
    });
    // Report goes *next to* the library, never inside it.
    let report_path = args.out.with_extension("gen.json");
    std::fs::write(&report_path, serde_json::to_vec_pretty(&report)?)?;
    eprintln!("done in {:?}; report {}", t0.elapsed(), report_path.display());
    Ok(())
}

fn load_corpus(dir: Option<&Path>) -> Result<Vec<CorpusFile>> {
    let Some(dir) = dir else { return Ok(vec![]) };
    let mut out = vec![];
    let mut entries: Vec<_> = std::fs::read_dir(dir)?.filter_map(|e| e.ok()).map(|e| e.path()).collect();
    entries.sort();
    for p in entries {
        let name = p.file_name().unwrap().to_string_lossy().to_lowercase();
        let (format, ext) = if name.ends_with("-kf8.mobi") {
            ("AZW3", "azw3")
        } else if name.ends_with(".epub") {
            ("EPUB", "epub")
        } else if name.ends_with(".mobi") {
            ("MOBI", "mobi")
        } else if name.ends_with(".pdf") {
            ("PDF", "pdf")
        } else if name.ends_with(".cbz") {
            ("CBZ", "cbz")
        } else {
            continue;
        };
        // keep the 70 MB comic PDF out of the rotation: it would dominate any IO benchmark
        if name.contains("little-nemo") {
            continue;
        }
        let size = p.metadata()?.len();
        out.push(CorpusFile { path: p, format: format.into(), ext: ext.into(), size });
    }
    Ok(out)
}

fn lang_code(ol: &str) -> &str {
    // Open Library uses MARC (ISO 639-2/B) codes; Calibre stores ISO 639-3.
    match ol {
        "chi" => "zho",
        "fre" => "fra",
        "ger" => "deu",
        "dut" => "nld",
        "gre" => "ell",
        "per" => "fas",
        "cze" => "ces",
        "rum" => "ron",
        "arm" => "hye",
        "baq" => "eus",
        "bur" => "mya",
        "geo" => "kat",
        "ice" => "isl",
        "mac" => "mkd",
        "may" => "msa",
        "slo" => "slk",
        "tib" => "bod",
        "wel" => "cym",
        "alb" => "sqi",
        other => other,
    }
}

fn year_of(s: &str) -> Option<i32> {
    let b = s.as_bytes();
    for i in 0..b.len().saturating_sub(3) {
        if b[i..i + 4].iter().all(|c| c.is_ascii_digit()) {
            let y: i32 = s[i..i + 4].parse().ok()?;
            if (1400..=2026).contains(&y) {
                return Some(y);
            }
        }
    }
    None
}

fn ts(rng: &mut ChaCha8Rng, from_year: i32, to_year: i32) -> String {
    let y = rng.gen_range(from_year..=to_year);
    format!(
        "{y:04}-{:02}-{:02} {:02}:{:02}:{:02}+00:00",
        rng.gen_range(1..=12),
        rng.gen_range(1..=28),
        rng.gen_range(0..24),
        rng.gen_range(0..60),
        rng.gen_range(0..60)
    )
}

/// Calibre-like path component sanitising (our own rules: strip reserved chars, trim, cap length).
fn sanitize(s: &str, max_chars: usize) -> String {
    use unicode_normalization::UnicodeNormalization;
    let mut out: String = s
        .nfc()
        .map(|c| match c {
            '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|' => '_',
            c if c.is_control() => '_',
            c => c,
        })
        .take(max_chars)
        .collect();
    out = out.trim().trim_end_matches('.').trim().to_string();
    if out.is_empty() {
        "Unknown".into()
    } else {
        out
    }
}

fn clean_subject(s: &str) -> String {
    s.split(" -- ").next().unwrap_or(s).trim().trim_end_matches('.').to_string()
}

fn build_books(args: &Args, pool: &[Rec], corpus: &[CorpusFile], rng: &mut ChaCha8Rng) -> Vec<Book> {
    let mut books = Vec::with_capacity(args.count);
    let mut series_run: Option<(String, Vec<String>, f64, usize)> = None; // name, authors, idx, remaining
    for i in 0..args.count {
        let id = (i + 1) as i64;
        let synth_cjk = pool.is_empty() || rng.gen_bool(args.cjk_ratio.clamp(0.0, 1.0));
        let mut rec = if synth_cjk {
            names::cjk_record(rng)
        } else if pool.is_empty() {
            names::latin_record(rng)
        } else {
            let r = pool[i % pool.len()].clone();
            r
        };
        if !synth_cjk && !pool.is_empty() && i >= pool.len() {
            // stress tier beyond the sample size: same record, distinct edition
            rec.title = format!("{} (vol. {})", rec.title, i / pool.len() + 1);
        }
        if rec.authors.is_empty() {
            rec.authors = if !rec.by_statement.is_empty() && rng.gen_bool(0.5) {
                vec![rec.by_statement.trim_end_matches('.').chars().take(60).collect()]
            } else {
                vec!["Unknown".into()]
            };
        }
        let mut authors: Vec<String> = rec.authors.iter().take(4).map(|a| a.replace('|', ",")).collect();
        let mut seen_a = std::collections::HashSet::new();
        authors.retain(|a| seen_a.insert(a.to_lowercase()));
        let mut title = rec.title.trim().to_string();
        if !rec.subtitle.is_empty() && rng.gen_bool(0.3) {
            title = format!("{title}: {}", rec.subtitle.trim());
        }
        title = title.chars().take(250).collect();

        // series: OL series string, else runs of consecutive books by the same author
        let mut series = None;
        if let Some((name, s_authors, idx, remaining)) = series_run.as_mut() {
            if *remaining > 0 {
                authors = s_authors.clone();
                *idx += 1.0;
                *remaining -= 1;
                series = Some((name.clone(), *idx));
            }
        }
        if series.is_none() {
            series_run = None;
            if !rec.series.is_empty() {
                series = Some((rec.series.chars().take(120).collect(), rng.gen_range(1..12) as f64));
            } else if rng.gen_bool(0.05) {
                let name = names::series_name(rng, &title);
                let n = rng.gen_range(2..9);
                series_run = Some((name.clone(), authors.clone(), 1.0, n - 1));
                series = Some((name, 1.0));
            }
        }

        let mut tags: Vec<String> = rec.subjects.iter().map(|s| clean_subject(s)).filter(|s| !s.is_empty()).take(4).collect();
        if rng.gen_bool(0.35) {
            tags.push(names::GENRES[rng.gen_range(0..names::GENRES.len())].to_string());
        }
        tags.sort();
        let mut seen_t = std::collections::HashSet::new();
        tags.retain(|t| seen_t.insert(t.to_lowercase()));

        let year = year_of(&rec.pubdate).unwrap_or_else(|| rng.gen_range(1850..2026));
        let pubdate = format!("{year:04}-{:02}-15 00:00:00+00:00", rng.gen_range(1..=12));
        let timestamp = ts(rng, 2011, 2026);
        let last_modified = timestamp.clone();
        let comments = if !rec.description.is_empty() {
            Some(format!("<p>{}</p>", html_escape(&rec.description)))
        } else if rng.gen_bool(0.25) {
            Some(format!("<p>{}</p>", names::blurb(rng, &title)))
        } else {
            None
        };
        let lang = rec.languages.first().map(|l| lang_code(l).to_string());
        let formats = if corpus.is_empty() {
            vec![]
        } else {
            let n = match rng.gen_range(0..100) {
                0..=4 => 0,
                5..=84 => 1,
                85..=97 => 2,
                _ => 3,
            };
            let mut f: Vec<usize> = (0..n).map(|_| rng.gen_range(0..corpus.len())).collect();
            f.sort();
            let mut seen = std::collections::HashSet::new();
            f.retain(|i| seen.insert(corpus[*i].format.clone()));
            f
        };
        let first_author = authors[0].clone();
        let path = format!("{}/{} ({})", sanitize(&first_author, 100), sanitize(&title, 42), id);
        let file_stem = sanitize(&format!("{} - {}", title.chars().take(42).collect::<String>(), first_author), 80);
        books.push(Book {
            id,
            title,
            authors,
            publisher: rec.publishers.first().cloned(),
            pubdate,
            timestamp,
            last_modified,
            isbn: rec.isbns.first().cloned(),
            oclc: (!rec.oclc.is_empty()).then(|| rec.oclc.clone()),
            olid: (!rec.olid.is_empty()).then(|| rec.olid.clone()),
            lang,
            tags,
            series,
            rating: rng.gen_bool(0.3).then(|| rng.gen_range(1..=5) * 2),
            comments,
            path,
            file_stem,
            formats,
            has_cover: !args.no_covers && rng.gen_bool(args.cover_ratio),
            pages: if rec.pages > 0 { rec.pages } else { rng.gen_range(60..900) },
        });
    }
    books
}

/// Make the last few books duplicates of earlier ones, Calibre-user style (the same book
/// added twice, another edition with the same ISBN). Own RNG; only the last books change
/// (row ids of authors / link tables can only shift after them) and only in fields no later
/// RNG draw depends on (the earlier book has the same script: blurbs and series names are
/// drawn per script), so every other book is byte-identical.
/// Returns `[earlier id, later id, "title_authors" | "isbn"]`.
fn add_self_dups(args: &Args, books: &mut [Book]) -> Vec<(i64, i64, &'static str)> {
    let n = books.len();
    let want = args.self_dups.unwrap_or(n / 1000).min(n / 4);
    let mut rng = ChaCha8Rng::seed_from_u64(args.seed ^ 0x5e1f_d0b5);
    let cjk = |t: &str| t.chars().any(|c| c as u32 >= 0x2E80);
    let mut out = Vec::new();
    for j in n - want..n {
        let Some(i) = (0..50).map(|_| rng.gen_range(0..n - want)).find(|&i| cjk(&books[i].title) == cjk(&books[j].title)) else { continue };
        let src = (books[i].title.clone(), books[i].authors.clone(), books[i].series.clone(), books[i].isbn.clone());
        let b = &mut books[j];
        let why = if out.len() % 2 == 1 && src.3.is_some() {
            b.isbn = src.3;
            "isbn"
        } else {
            (b.title, b.authors, b.series) = (src.0, src.1, src.2);
            "title_authors"
        };
        b.path = format!("{}/{} ({})", sanitize(&b.authors[0], 100), sanitize(&b.title, 42), b.id);
        b.file_stem = sanitize(&format!("{} - {}", b.title.chars().take(42).collect::<String>(), b.authors[0]), 80);
        out.push((books[i].id, books[j].id, why));
    }
    out
}

fn html_escape(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;")
}

fn author_sort(name: &str) -> String {
    if name.chars().any(|c| c as u32 >= 0x2E80) || !name.contains(' ') {
        return name.to_string();
    }
    let mut parts: Vec<&str> = name.split_whitespace().collect();
    let last = parts.pop().unwrap();
    format!("{last}, {}", parts.join(" "))
}

fn title_sort(t: &str) -> String {
    for art in ["The ", "A ", "An "] {
        if let Some(rest) = t.strip_prefix(art) {
            return format!("{rest}, {}", art.trim());
        }
    }
    t.to_string()
}

fn write_db(args: &Args, books: &[Book], rng: &mut ChaCha8Rng) -> Result<()> {
    let db_path = args.out.join("metadata.db");
    let conn = Connection::open(&db_path)?;
    // Functions Calibre registers on its connections; triggers/views reference them.
    conn.create_scalar_function("title_sort", 1, FunctionFlags::SQLITE_UTF8 | FunctionFlags::SQLITE_DETERMINISTIC, |ctx| {
        let t: String = ctx.get(0)?;
        Ok(title_sort(&t))
    })?;
    let uuid_rng = Mutex::new(ChaCha8Rng::seed_from_u64(args.seed ^ 0x5eed));
    conn.create_scalar_function("uuid4", 0, FunctionFlags::SQLITE_UTF8, move |_| {
        let mut r = uuid_rng.lock().unwrap();
        Ok(uuid_from_rng(&mut r))
    })?;
    conn.create_scalar_function("books_list_filter", 1, FunctionFlags::SQLITE_UTF8, |_| Ok(1))?;
    conn.execute_batch("PRAGMA journal_mode=DELETE; PRAGMA synchronous=OFF;")?;
    conn.execute_batch(SCHEMA_SQL)?;

    let tx = conn.unchecked_transaction()?;
    tx.execute("INSERT INTO library_id(uuid) VALUES (?1)", [uuid_from_rng(rng)])?;

    let mut author_ids: HashMap<String, i64> = HashMap::new();
    let mut tag_ids: HashMap<String, i64> = HashMap::new();
    let mut series_ids: HashMap<String, i64> = HashMap::new();
    let mut pub_ids: HashMap<String, i64> = HashMap::new();
    let mut lang_ids: HashMap<String, i64> = HashMap::new();
    let mut rating_ids: HashMap<i64, i64> = HashMap::new();
    {
        let mut ins_book = tx.prepare(
            "INSERT INTO books(id,title,timestamp,pubdate,series_index,author_sort,path,has_cover,last_modified) VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9)",
        )?;
        let mut ins_author = tx.prepare("INSERT INTO authors(name,sort,link) VALUES (?1,?2,'')")?;
        let mut ins_bal = tx.prepare("INSERT INTO books_authors_link(book,author) VALUES (?1,?2)")?;
        let mut ins_tag = tx.prepare("INSERT INTO tags(name) VALUES (?1)")?;
        let mut ins_btl = tx.prepare("INSERT INTO books_tags_link(book,tag) VALUES (?1,?2)")?;
        let mut ins_series = tx.prepare("INSERT INTO series(name) VALUES (?1)")?;
        let mut ins_bsl = tx.prepare("INSERT INTO books_series_link(book,series) VALUES (?1,?2)")?;
        let mut ins_pub = tx.prepare("INSERT INTO publishers(name) VALUES (?1)")?;
        let mut ins_bpl = tx.prepare("INSERT INTO books_publishers_link(book,publisher) VALUES (?1,?2)")?;
        let mut ins_lang = tx.prepare("INSERT INTO languages(lang_code) VALUES (?1)")?;
        let mut ins_bll = tx.prepare("INSERT INTO books_languages_link(book,lang_code,item_order) VALUES (?1,?2,0)")?;
        let mut ins_rating = tx.prepare("INSERT INTO ratings(rating) VALUES (?1)")?;
        let mut ins_brl = tx.prepare("INSERT INTO books_ratings_link(book,rating) VALUES (?1,?2)")?;
        let mut ins_ident = tx.prepare("INSERT INTO identifiers(book,type,val) VALUES (?1,?2,?3)")?;
        let mut ins_comment = tx.prepare("INSERT INTO comments(book,text) VALUES (?1,?2)")?;
        let mut ins_data = tx.prepare("INSERT INTO data(book,format,uncompressed_size,name) VALUES (?1,?2,?3,?4)")?;
        let corpus = load_corpus(args.files.as_deref())?;

        for b in books {
            let asort = b.authors.iter().map(|a| author_sort(a)).collect::<Vec<_>>().join(" & ");
            ins_book.execute(params![
                b.id,
                b.title,
                b.timestamp,
                b.pubdate,
                b.series.as_ref().map(|s| s.1).unwrap_or(1.0),
                asort,
                b.path,
                b.has_cover as i64,
                b.last_modified
            ])?;
            for a in &b.authors {
                let aid = match author_ids.get(&a.to_lowercase()) {
                    Some(&id) => id,
                    None => {
                        ins_author.execute(params![a, author_sort(a)])?;
                        let id = tx.last_insert_rowid();
                        author_ids.insert(a.to_lowercase(), id);
                        id
                    }
                };
                ins_bal.execute(params![b.id, aid])?;
            }
            for t in &b.tags {
                let key = t.to_lowercase();
                let tid = match tag_ids.get(&key) {
                    Some(&id) => id,
                    None => {
                        ins_tag.execute([t])?;
                        let id = tx.last_insert_rowid();
                        tag_ids.insert(key, id);
                        id
                    }
                };
                ins_btl.execute(params![b.id, tid])?;
            }
            if let Some((s, _)) = &b.series {
                let key = s.to_lowercase();
                let sid = match series_ids.get(&key) {
                    Some(&id) => id,
                    None => {
                        ins_series.execute([s])?;
                        let id = tx.last_insert_rowid();
                        series_ids.insert(key, id);
                        id
                    }
                };
                ins_bsl.execute(params![b.id, sid])?;
            }
            if let Some(p) = &b.publisher {
                let key = p.to_lowercase();
                let pid = match pub_ids.get(&key) {
                    Some(&id) => id,
                    None => {
                        ins_pub.execute([p])?;
                        let id = tx.last_insert_rowid();
                        pub_ids.insert(key, id);
                        id
                    }
                };
                ins_bpl.execute(params![b.id, pid])?;
            }
            if let Some(l) = &b.lang {
                let lid = match lang_ids.get(l) {
                    Some(&id) => id,
                    None => {
                        ins_lang.execute([l])?;
                        let id = tx.last_insert_rowid();
                        lang_ids.insert(l.clone(), id);
                        id
                    }
                };
                ins_bll.execute(params![b.id, lid])?;
            }
            if let Some(r) = b.rating {
                let rid = match rating_ids.get(&r) {
                    Some(&id) => id,
                    None => {
                        ins_rating.execute([r])?;
                        let id = tx.last_insert_rowid();
                        rating_ids.insert(r, id);
                        id
                    }
                };
                ins_brl.execute(params![b.id, rid])?;
            }
            if let Some(v) = &b.isbn {
                ins_ident.execute(params![b.id, "isbn", v])?;
            }
            if let Some(v) = &b.oclc {
                ins_ident.execute(params![b.id, "oclc", v])?;
            }
            if let Some(v) = &b.olid {
                ins_ident.execute(params![b.id, "openlibrary", v])?;
            }
            if let Some(c) = &b.comments {
                ins_comment.execute(params![b.id, c])?;
            }
            for &fi in &b.formats {
                let f = &corpus[fi];
                ins_data.execute(params![b.id, f.format, f.size as i64, b.file_stem])?;
            }
        }
    }
    fill_custom_columns(&tx, books, rng)?;
    fill_annotations(&tx, books, rng)?;
    fill_other_format_annotations(&tx, books, &load_corpus(args.files.as_deref())?, args.seed)?;
    let saved = serde_json::json!({
        "高分科幻": "tag:\"Science Fiction\" and rating:>=4",
        "Unread long books": "#read:false and #pages:>400",
        "中文书": "languages:zho",
        "Series in progress": "series:true and #myenum:reading",
        "Recently added": "date:>30daysago",
    });
    tx.execute("UPDATE preferences SET val=?1 WHERE key='saved_searches'", [saved.to_string()])?;
    // a composite (template) column: no stored values, computed by Calibre
    tx.execute(
        "INSERT INTO custom_columns(label,name,datatype,mark_for_delete,editable,display,is_multiple,normalized) VALUES ('titleauthor','Title / Author','composite',0,0,?1,0,0)",
        [serde_json::json!({"composite_template": "{title} / {authors}", "composite_sort": "text", "make_clickable": false, "contains_html": false, "use_decorations": 0}).to_string()],
    )?;
    let vls = serde_json::json!({
        "中文图书": "languages:zho",
        "Fiction": "tag:Fiction or tag:\"Science Fiction\"",
        "Rated": "rating:>=3",
    });
    tx.execute("INSERT OR REPLACE INTO preferences(key,val) VALUES ('virtual_libraries',?1)", [vls.to_string()])?;
    tx.commit()?;
    conn.execute_batch("ANALYZE; VACUUM;")?;
    Ok(())
}

fn uuid_from_rng(r: &mut ChaCha8Rng) -> String {
    let mut b = [0u8; 16];
    r.fill_bytes(&mut b);
    b[6] = (b[6] & 0x0f) | 0x40;
    b[8] = (b[8] & 0x3f) | 0x80;
    format!(
        "{:02x}{:02x}{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}{:02x}{:02x}{:02x}{:02x}",
        b[0], b[1], b[2], b[3], b[4], b[5], b[6], b[7], b[8], b[9], b[10], b[11], b[12], b[13], b[14], b[15]
    )
}

/// Fill the 20 custom columns created by schema/capture_custom_columns.py.
fn fill_custom_columns(tx: &rusqlite::Transaction, books: &[Book], rng: &mut ChaCha8Rng) -> Result<()> {
    let cols: Vec<(i64, String, String, bool)> = {
        let mut st = tx.prepare("SELECT id,label,datatype,is_multiple FROM custom_columns ORDER BY id")?;
        let rows = st.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get::<_, i64>(3)? != 0)))?;
        rows.collect::<std::result::Result<_, _>>()?
    };
    for (id, label, dt, multi) in cols {
        let normalized: bool = tx
            .query_row(
                "SELECT count(*) FROM sqlite_master WHERE name=?1",
                [format!("books_custom_column_{id}_link")],
                |r| r.get::<_, i64>(0),
            )?
            > 0;
        let fill = match label.as_str() {
            "read" | "myenum" | "shelf" => 0.6,
            "isbn13" | "source" => 0.4,
            _ => 0.15,
        };
        let mut values: HashMap<String, i64> = HashMap::new();
        for b in books {
            if !rng.gen_bool(fill) {
                continue;
            }
            let vals: Vec<String> = match dt.as_str() {
                "bool" => vec![(rng.gen_bool(0.5) as i64).to_string()],
                "int" => vec![rng.gen_range(1..2000).to_string()],
                "float" => vec![format!("{:.2}", rng.gen_range(0.0..100.0))],
                "datetime" => vec![ts(rng, 2015, 2026)],
                "rating" => vec![(rng.gen_range(1..=5) * 2).to_string()],
                "comments" => vec![format!("<p>{}</p>", names::blurb(rng, &b.title))],
                "enumeration" => {
                    let opts: &[&str] = if label == "myenum" { &["want", "reading", "done"] } else { &["en", "zh", "ja", "fr", "de"] };
                    vec![opts[rng.gen_range(0..opts.len())].to_string()]
                }
                "series" => vec![names::series_name(rng, &b.title)],
                _ if multi => (0..rng.gen_range(1..4)).map(|_| names::GENRES[rng.gen_range(0..names::GENRES.len())].to_string()).collect(),
                _ => vec![match label.as_str() {
                    "shelf" => format!("Shelf {}", rng.gen_range(1..40)),
                    "source" => ["Open Library", "Gutenberg", "Purchased", "Gift"][rng.gen_range(0..4)].to_string(),
                    "isbn13" => format!("978{:010}", rng.gen_range(0..9_999_999_999u64)),
                    _ => names::blurb(rng, &b.title).chars().take(40).collect(),
                }],
            };
            if normalized {
                for v in vals.iter().collect::<std::collections::BTreeSet<_>>() {
                    let vid = match values.get(v) {
                        Some(&x) => x,
                        None => {
                            tx.execute(&format!("INSERT INTO custom_column_{id}(value) VALUES (?1)"), [v])?;
                            let x = tx.last_insert_rowid();
                            values.insert(v.clone(), x);
                            x
                        }
                    };
                    if dt == "series" {
                        tx.execute(
                            &format!("INSERT INTO books_custom_column_{id}_link(book,value,extra) VALUES (?1,?2,?3)"),
                            params![b.id, vid, rng.gen_range(1..10) as f64],
                        )?;
                    } else {
                        tx.execute(&format!("INSERT INTO books_custom_column_{id}_link(book,value) VALUES (?1,?2)"), params![b.id, vid])?;
                    }
                }
            } else {
                tx.execute(&format!("INSERT INTO custom_column_{id}(book,value) VALUES (?1,?2)"), params![b.id, vals[0]])?;
            }
        }
    }
    Ok(())
}

/// Calibre `annotations` (highlights) + `last_read_positions` for ~2% of books with EPUBs.
fn fill_annotations(tx: &rusqlite::Transaction, books: &[Book], rng: &mut ChaCha8Rng) -> Result<()> {
    let mut ins = tx.prepare(
        "INSERT INTO annotations(book,format,user_type,user,timestamp,annot_id,annot_type,annot_data,searchable_text) VALUES (?1,'EPUB','local','viewer',?2,?3,'highlight',?4,?5)",
    )?;
    let mut lrp = tx.prepare("INSERT INTO last_read_positions(book,format,user,device,cfi,epoch,pos_frac) VALUES (?1,'EPUB','_','_',?2,?3,?4)")?;
    for b in books {
        if b.formats.is_empty() || !rng.gen_bool(0.02) {
            continue;
        }
        for k in 0..rng.gen_range(1..6) {
            let text = names::blurb(rng, &b.title);
            let aid = uuid_from_rng(rng);
            let cfi = format!("/{}/4/{}/1:{}", rng.gen_range(2..40) * 2, rng.gen_range(1..30) * 2, rng.gen_range(0..200));
            let when = 1.6e9 + rng.gen_range(0.0..1.5e8);
            let data = serde_json::json!({
                "type": "highlight", "uuid": aid, "highlighted_text": text,
                "start_cfi": cfi, "end_cfi": format!("{cfi}0"), "spine_index": k, "style": {"kind":"color","type":"builtin","which":"yellow"},
                "timestamp": "2025-01-01T00:00:00.000Z"
            });
            ins.execute(params![b.id, when, aid, data.to_string(), text])?;
        }
        if rng.gen_bool(0.3) {
            let aid = uuid_from_rng(rng);
            let data = serde_json::json!({
                "type": "bookmark", "uuid": aid, "title": format!("Bookmark {}", rng.gen_range(1..20)),
                "pos_type": "epubcfi", "pos": format!("epubcfi(/{}/2/4/{}:0)", rng.gen_range(1..40) * 2, rng.gen_range(1..20) * 2),
                "timestamp": "2025-02-01T00:00:00.000Z"
            });
            tx.execute(
                "INSERT INTO annotations(book,format,user_type,user,timestamp,annot_id,annot_type,annot_data,searchable_text) VALUES (?1,'EPUB','local','viewer',?2,?3,'bookmark',?4,'')",
                params![b.id, 1.6e9, aid, data.to_string()],
            )?;
        }
        lrp.execute(params![b.id, format!("epubcfi(/{}/2/4/2:0)", rng.gen_range(1..40) * 2), 1.6e9 + rng.gen_range(0.0..1.5e8), rng.gen_range(0.0..1.0)])?;
    }
    Ok(())
}

/// Calibre viewer annotations on non-EPUB formats (~3% of books that have a
/// PDF / AZW3 / MOBI / CBZ file): highlights (some with a note), a bookmark
/// now and then, and a last-read position. The Calibre viewer converts these
/// formats before showing them, so the CFIs point into its converted copy,
/// as in real libraries. Own RNG, so the rest of the library is unchanged.
fn fill_other_format_annotations(tx: &rusqlite::Transaction, books: &[Book], corpus: &[CorpusFile], seed: u64) -> Result<()> {
    let mut rng = ChaCha8Rng::seed_from_u64(seed ^ 0xa11_07e5);
    let mut ins = tx.prepare(
        "INSERT INTO annotations(book,format,user_type,user,timestamp,annot_id,annot_type,annot_data,searchable_text) VALUES (?1,?2,'local','viewer',?3,?4,?5,?6,?7)",
    )?;
    let mut lrp = tx.prepare("INSERT INTO last_read_positions(book,format,user,device,cfi,epoch,pos_frac) VALUES (?1,?2,'_','_',?3,?4,?5)")?;
    for b in books {
        let Some(fmt) = b.formats.iter().map(|&i| corpus[i].format.as_str()).find(|f| *f != "EPUB") else { continue };
        if !rng.gen_bool(0.03) {
            continue;
        }
        for k in 0..rng.gen_range(1..4) {
            let text = names::blurb(&mut rng, &b.title);
            let aid = uuid_from_rng(&mut rng);
            let cfi = format!("/2/4/{}/1:{}", rng.gen_range(1..60) * 2, rng.gen_range(0..200));
            let note = if rng.gen_bool(0.4) { format!("note {k} on {}", b.title) } else { String::new() };
            let data = serde_json::json!({
                "type": "highlight", "uuid": aid, "highlighted_text": text, "notes": note,
                "start_cfi": cfi, "end_cfi": format!("{cfi}0"), "spine_index": k, "style": {"kind":"color","type":"builtin","which":"blue"},
                "toc_family_titles": [format!("Chapter {}", k + 1)], "timestamp": "2025-03-01T00:00:00.000Z"
            });
            ins.execute(params![b.id, fmt, 1.6e9 + rng.gen_range(0.0..1.5e8), aid, "highlight", data.to_string(), format!("{text}\n{note}")])?;
        }
        if rng.gen_bool(0.3) {
            let aid = uuid_from_rng(&mut rng);
            let data = serde_json::json!({
                "type": "bookmark", "uuid": aid, "title": "Bookmark", "pos_type": "epubcfi",
                "pos": format!("epubcfi(/{}/2/4/{}:0)", rng.gen_range(1..20) * 2, rng.gen_range(1..20) * 2), "timestamp": "2025-03-02T00:00:00.000Z"
            });
            ins.execute(params![b.id, fmt, 1.6e9, aid, "bookmark", data.to_string(), ""])?;
        }
        lrp.execute(params![b.id, fmt, format!("epubcfi(/{}/2/4/2:0)", rng.gen_range(1..20) * 2), 1.6e9 + rng.gen_range(0.0..1.5e8), rng.gen_range(0.0..1.0)])?;
    }
    Ok(())
}

fn write_book_dir(args: &Args, b: &Book, corpus: &[CorpusFile], font: Option<&cover::Font>) -> Result<()> {
    let dir = args.out.join(&b.path);
    std::fs::create_dir_all(&dir)?;
    for &fi in &b.formats {
        let f = &corpus[fi];
        let dest = dir.join(format!("{}.{}", b.file_stem, f.ext));
        match args.link_mode.as_str() {
            "clone" | "copy" => {
                std::fs::copy(&f.path, &dest)?; // macOS: fclonefileat (APFS clone) when possible
            }
            "hardlink" => std::fs::hard_link(&f.path, &dest)?,
            "none" => {}
            m => bail!("unknown link mode {m}"),
        }
    }
    if b.has_cover {
        let jpg = cover::render(b.id as u64 ^ 0x9e37_79b9, &b.title, &b.authors[0], font)?;
        std::fs::write(dir.join("cover.jpg"), jpg)?;
    }
    std::fs::write(dir.join("metadata.opf"), opf(b))?;
    Ok(())
}

fn xml_escape(s: &str) -> String {
    html_escape(s).replace('"', "&quot;")
}

fn opf(b: &Book) -> String {
    let mut m = String::new();
    m.push_str(&format!("    <dc:identifier opf:scheme=\"calibre\" id=\"calibre_id\">{}</dc:identifier>\n", b.id));
    m.push_str(&format!("    <dc:title>{}</dc:title>\n", xml_escape(&b.title)));
    for a in &b.authors {
        m.push_str(&format!(
            "    <dc:creator opf:file-as=\"{}\" opf:role=\"aut\">{}</dc:creator>\n",
            xml_escape(&author_sort(a)),
            xml_escape(a)
        ));
    }
    m.push_str(&format!("    <dc:date>{}</dc:date>\n", b.pubdate.replace(' ', "T")));
    if let Some(p) = &b.publisher {
        m.push_str(&format!("    <dc:publisher>{}</dc:publisher>\n", xml_escape(p)));
    }
    if let Some(i) = &b.isbn {
        m.push_str(&format!("    <dc:identifier opf:scheme=\"ISBN\">{}</dc:identifier>\n", xml_escape(i)));
    }
    if let Some(l) = &b.lang {
        m.push_str(&format!("    <dc:language>{l}</dc:language>\n"));
    }
    for t in &b.tags {
        m.push_str(&format!("    <dc:subject>{}</dc:subject>\n", xml_escape(t)));
    }
    if let Some(c) = &b.comments {
        m.push_str(&format!("    <dc:description>{}</dc:description>\n", xml_escape(c)));
    }
    if let Some((s, i)) = &b.series {
        m.push_str(&format!("    <meta name=\"calibre:series\" content=\"{}\"/>\n", xml_escape(s)));
        m.push_str(&format!("    <meta name=\"calibre:series_index\" content=\"{i}\"/>\n"));
    }
    if let Some(r) = b.rating {
        m.push_str(&format!("    <meta name=\"calibre:rating\" content=\"{r}\"/>\n"));
    }
    m.push_str(&format!("    <meta name=\"calibre:timestamp\" content=\"{}\"/>\n", b.timestamp.replace(' ', "T")));
    m.push_str(&format!("    <meta name=\"calibre:title_sort\" content=\"{}\"/>\n", xml_escape(&title_sort(&b.title))));
    let _ = b.pages;
    format!(
        "<?xml version='1.0' encoding='utf-8'?>\n<package xmlns=\"http://www.idpf.org/2007/opf\" unique-identifier=\"uuid_id\" version=\"2.0\">\n  <metadata xmlns:dc=\"http://purl.org/dc/elements/1.1/\" xmlns:opf=\"http://www.idpf.org/2007/opf\">\n{m}  </metadata>\n  <guide>\n{}  </guide>\n</package>\n",
        if b.has_cover { "    <reference type=\"cover\" title=\"Cover\" href=\"cover.jpg\"/>\n" } else { "" }
    )
}
