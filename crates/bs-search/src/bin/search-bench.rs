//! Spike ⑤ benchmark. Prints JSON to stdout.
//!
//!   search-bench --lib data/synth/lib-2k --corpus data/corpus --work bench/tmp/search \
//!                [--body-books 5000 --body-kb 120 --fts-body-books 1000 --iters 20] [--keep]
//!
//! The indexes built in --work (100 MB+) are deleted at the end unless --keep.

use anyhow::Result;
use bs_search::{ms_since, synth_body, text::epub_text, Fts, Pools, Tv};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::time::Instant;

const META_QUERIES: &[&str] = &[
    "s", "sh", "she", "sher", "sherl", "sherlock", "the", "love", "history of", "war peace", "dickens", "zzzzqx",
    "红", "红楼", "红楼梦", "西游", "鲁迅", "小说", "中国", "张",
];

// Corpus Chinese texts are Traditional; 孙悟空/宝玉 (Simplified) probe T/S folding.
const BODY_QUERIES: &[&str] = &[
    "whale", "white whale", "elizabeth", "darcy pride", "monster", "sherlock holmes", "the",
    "luminous cartography", "quicksilver",
    "悟空", "孫悟空", "孙悟空", "寶玉", "宝玉", "狂人", "道", "发光的地图",
];

fn stats(mut v: Vec<f64>) -> Value {
    v.sort_by(|a, b| a.partial_cmp(b).unwrap());
    let p = |q: f64| v[((v.len() as f64 - 1.0) * q).round() as usize];
    json!({"p50_ms": p(0.5), "p95_ms": p(0.95), "max_ms": p(1.0)})
}

fn bench<T>(iters: usize, mut f: impl FnMut() -> Result<T>) -> Result<(T, f64, Value)> {
    let t = Instant::now();
    let first = f()?;
    let first_ms = ms_since(t);
    let mut v = Vec::with_capacity(iters);
    for _ in 0..iters {
        let t = Instant::now();
        std::hint::black_box(f()?);
        v.push(ms_since(t));
    }
    Ok((first, first_ms, stats(v)))
}

/// Everything the bench writes into the work dir.
const WORK_FILES: &[&str] = &["meta-trigram.db", "meta-unicode61.db", "meta-tantivy", "body-tantivy", "body-fts5-trigram.db"];

/// Deletes the indexes on drop, so also when the bench fails half-way. Only
/// our own names: --work may be a dir with other things in it.
struct Cleanup<'a>(&'a Path);

impl Drop for Cleanup<'_> {
    fn drop(&mut self) {
        for f in WORK_FILES {
            let p = self.0.join(f);
            let _ = if p.is_dir() { std::fs::remove_dir_all(&p) } else { std::fs::remove_file(&p) };
        }
        let _ = std::fs::remove_dir(self.0); // only if now empty
    }
}

fn main() -> Result<()> {
    let mut lib = PathBuf::from("data/synth/lib-2k");
    let mut corpus = PathBuf::from("data/corpus");
    let mut work = PathBuf::from("bench/tmp/search");
    let (mut body_books, mut body_kb, mut fts_body_books, mut iters) = (5000u64, 120usize, 1000u64, 20usize);
    let (mut skip_meta, mut keep) = (false, false);
    let mut a = std::env::args().skip(1);
    while let Some(k) = a.next() {
        let mut v = || a.next().expect("value");
        match k.as_str() {
            "--lib" => lib = v().into(),
            "--corpus" => corpus = v().into(),
            "--work" => work = v().into(),
            "--body-books" => body_books = v().parse()?,
            "--body-kb" => body_kb = v().parse()?,
            "--fts-body-books" => fts_body_books = v().parse()?,
            "--iters" => iters = v().parse()?,
            "--skip-meta" => skip_meta = true,
            "--keep" => keep = true,
            o => anyhow::bail!("unknown arg {o}"),
        }
    }
    std::fs::create_dir_all(&work)?;
    // declared before the indexes, so dropped after they are closed (Windows)
    let _cleanup = (!keep).then(|| Cleanup(&work));
    let mut out = serde_json::Map::new();
    out.insert("bench".into(), json!("search"));

    // ------------------------------------------------ metadata
    if !skip_meta {
        let l = bs_calibre::Library::open(&lib)?;
        let n = l.len();
        // the same text the in-memory haystack uses (title/authors/tags/series/publisher)
        let rows: Vec<(i64, i64, String)> = (0..n)
            .map(|r| (r as i64, l.ids[r], l.haystack_text(r)))
            .collect();
        let mut engines = serde_json::Map::new();
        let mut fts = Vec::new();
        for tok in ["trigram", "unicode61 remove_diacritics 2"] {
            let p = work.join(format!("meta-{}.db", tok.split(' ').next().unwrap()));
            let t = Instant::now();
            let mut f = Fts::create(&p, tok)?;
            f.insert_all(rows.iter().map(|(a, b, c)| (*a, *b, c.as_str())))?;
            f.optimize()?;
            let build = ms_since(t);
            engines.insert(format!("fts5-{}", tok.split(' ').next().unwrap()), json!({"build_ms": build, "bytes": bs_search::dir_size(&p)}));
            fts.push(f);
        }
        let tdir = work.join("meta-tantivy");
        let t = Instant::now();
        let (tv, w) = Tv::create(&tdir, false)?;
        for (r, _, s) in &rows {
            tv.add(&w, *r as u64, s)?;
        }
        tv.finish(w, true)?;
        engines.insert("tantivy-jieba".into(), json!({"build_ms": ms_since(t), "bytes": bs_search::dir_size(&tdir)}));

        let mut per_q = Vec::new();
        let mut agg: std::collections::BTreeMap<&str, Vec<f64>> = Default::default();
        for q in META_QUERIES {
            let mut row = serde_json::Map::new();
            row.insert("q".into(), json!(q));
            let (h, f1, s) = bench(iters, || Ok(l.search(q).len()))?;
            row.insert("memory".into(), json!({"hits": h, "first_ms": f1, "stats": s}));
            agg.entry("memory").or_default().push(s["p95_ms"].as_f64().unwrap());
            for (name, f) in [("fts5-trigram", &fts[0]), ("fts5-unicode61", &fts[1])] {
                let ((ids, path), f1, s) = bench(iters, || f.search_ids(q))?;
                row.insert(name.into(), json!({"hits": ids.len(), "path": path, "first_ms": f1, "stats": s}));
                agg.entry(name).or_default().push(s["p95_ms"].as_f64().unwrap());
            }
            let (h, f1, s) = bench(iters, || tv.search_ids(q))?;
            row.insert("tantivy-jieba".into(), json!({"hits": h, "first_ms": f1, "stats": s}));
            agg.entry("tantivy-jieba").or_default().push(s["p95_ms"].as_f64().unwrap());
            per_q.push(Value::Object(row));
        }
        let worst: serde_json::Map<String, Value> = agg
            .into_iter()
            .map(|(k, v)| (k.to_string(), json!(v.into_iter().fold(0.0f64, f64::max))))
            .collect();
        out.insert("meta".into(), json!({"books": n, "engines": engines, "queries": per_q, "worst_p95_ms": worst}));
    }

    // ------------------------------------------------ body
    if body_books == 0 || !corpus.is_dir() {
        out.insert("body".into(), json!({"skipped": "no corpus or --body-books 0"}));
        println!("{}", serde_json::to_string_pretty(&Value::Object(out))?);
        return Ok(());
    }
    let t = Instant::now();
    let mut texts = Vec::new();
    let mut sources = Vec::new();
    for e in std::fs::read_dir(&corpus)? {
        let p = e?.path();
        let name = p.file_name().unwrap().to_string_lossy().to_string();
        if !name.ends_with(".epub") || name.starts_with("derived-") || name.starts_with("pg11-images.epub") {
            continue; // derived = duplicate text; pg11 epub2 duplicates the epub3
        }
        let zh = ["pg23962", "pg24264", "pg27166", "pg7337"].iter().any(|z| name.starts_with(z));
        match epub_text(&p) {
            Ok(t) => {
                sources.push(json!({"file": name, "zh": zh, "chars": t.chars().count()}));
                texts.push((zh, t));
            }
            Err(e) => sources.push(json!({"file": name, "error": e.to_string()})),
        }
    }
    let pools = Pools::from_texts(texts);
    let extract_ms = ms_since(t);

    let tdir = work.join("body-tantivy");
    let t = Instant::now();
    let (tv, w) = Tv::create(&tdir, true)?;
    let (bytes, chunks) = synth_body(&pools, body_books, body_kb, 16, 0.15, 7, |b, s| tv.add(&w, b, s))?;
    let gen_add_ms = ms_since(t);
    tv.finish(w, false)?;
    let tv_build = ms_since(t);
    let segs = tv.index.searchable_segment_ids()?.len();

    let fdb = work.join("body-fts5-trigram.db");
    let t = Instant::now();
    let mut f = Fts::create(&fdb, "trigram")?;
    let mut buf: Vec<(i64, i64, String)> = Vec::new();
    let (fbytes, fchunks) = synth_body(&pools, fts_body_books, body_kb, 16, 0.15, 7, |b, s| {
        buf.push((buf.len() as i64 + 1, b as i64, s.to_string()));
        Ok(())
    })?;
    f.insert_all(buf.iter().map(|(a, b, c)| (*a, *b, c.as_str())))?;
    drop(buf);
    f.optimize()?;
    let f_build = ms_since(t);

    let mut per_q = Vec::new();
    let (mut tv_worst, mut f_worst) = (0.0f64, 0.0f64);
    let biters = iters.min(10);
    for q in BODY_QUERIES {
        let ((n, top), f1, s) = bench(biters, || tv.search_top(q, 50, true))?;
        tv_worst = tv_worst.max(s["p95_ms"].as_f64().unwrap());
        let ((_, _), _, s_nosnip) = bench(biters, || tv.search_top(q, 50, false))?;
        let ((fn_, ftop, path), ff1, fs) = bench(biters.min(3), || f.search_top(q, 50))?;
        f_worst = f_worst.max(fs["p95_ms"].as_f64().unwrap());
        per_q.push(json!({
            "q": q,
            "tantivy": {"hits": n, "books_in_top50": bs_search::unique(top.iter().map(|x| x.0)), "first_ms": f1, "stats": s,
                        "stats_no_snippet": s_nosnip, "sample": top.first().map(|x| x.1.chars().take(120).collect::<String>())},
            "fts5_trigram": {"hits": fn_, "path": path, "first_ms": ff1, "stats": fs,
                             "sample": ftop.first().map(|x| x.1.chars().take(120).collect::<String>())},
        }));
    }
    out.insert("body".into(), json!({
        "sources": sources, "extract_ms": extract_ms,
        "pool_books": {"en": pools.en.len(), "zh": pools.zh.len()},
        "tantivy": {"books": body_books, "chunks": chunks, "text_mb": bytes as f64 / 1048576.0, "add_ms": gen_add_ms, "build_ms": tv_build,
                     "segments": segs, "index_mb": bs_search::dir_size(&tdir) as f64 / 1048576.0, "worst_p95_ms": tv_worst},
        "fts5_trigram": {"books": fts_body_books, "chunks": fchunks, "text_mb": fbytes as f64 / 1048576.0, "build_ms": f_build,
                          "index_mb": bs_search::dir_size(&fdb) as f64 / 1048576.0, "worst_p95_ms": f_worst},
        "queries": per_q,
    }));
    println!("{}", serde_json::to_string_pretty(&Value::Object(out))?);
    Ok(())
}
