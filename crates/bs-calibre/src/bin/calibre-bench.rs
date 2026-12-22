//! Spike ① benchmark: one process = one cold-ish start.
//! Prints a JSON object to stdout (consumed by bench/run.py).
//!
//!   calibre-bench --lib data/synth/lib-50k [--search-iters 50] [--sorts]

use anyhow::Result;
use bs_calibre::{sort::Key, Library};
use serde_json::json;
use std::path::PathBuf;
use std::time::Instant;

const QUERIES: &[&str] = &[
    // Latin: keystroke prefixes as the user types
    "s", "sh", "she", "sher", "sherl", "sherlock",
    "the", "love", "history of", "war peace", "dickens", "zzzzqx",
    // CJK
    "红", "红楼", "红楼梦", "西游", "鲁迅", "小说", "中国", "张",
];

/// New in M1 (F-104/F-105): traditional, pinyin and field syntax. Timed with
/// `search_ranked` over the "added" order, as `lib_window` does.
const QUERIES_M1: &[&str] = &[
    "紅樓夢", "張", "hlm", "hongloumeng", "lx", "luxun", "zh",
    "author:dickens", "title:history", "tag:fiction", "-tag:fiction love", "\"history of\" -dickens", "rating:>=4", "isbn:978",
];

fn pctl(v: &mut [f64], p: f64) -> f64 {
    v.sort_by(|a, b| a.partial_cmp(b).unwrap());
    let i = ((v.len() as f64 - 1.0) * p).round() as usize;
    v[i]
}

#[cfg(unix)]
fn max_rss_bytes() -> u64 {
    let mut ru: libc::rusage = unsafe { std::mem::zeroed() };
    unsafe { libc::getrusage(libc::RUSAGE_SELF, &mut ru) };
    let v = ru.ru_maxrss as u64;
    if cfg!(target_os = "macos") { v } else { v * 1024 }
}

/// Peak working set (Windows equivalent of max RSS), via kernel32 directly to
/// avoid a windows-sys dependency for one call.
#[cfg(windows)]
fn max_rss_bytes() -> u64 {
    #[repr(C)]
    #[derive(Default)]
    struct ProcessMemoryCounters {
        cb: u32,
        page_fault_count: u32,
        peak_working_set_size: usize,
        working_set_size: usize,
        quota_peak_paged_pool_usage: usize,
        quota_paged_pool_usage: usize,
        quota_peak_non_paged_pool_usage: usize,
        quota_non_paged_pool_usage: usize,
        pagefile_usage: usize,
        peak_pagefile_usage: usize,
    }
    #[link(name = "kernel32")]
    extern "system" {
        fn GetCurrentProcess() -> isize;
        fn K32GetProcessMemoryInfo(process: isize, counters: *mut ProcessMemoryCounters, cb: u32) -> i32;
    }
    let mut c = ProcessMemoryCounters { cb: std::mem::size_of::<ProcessMemoryCounters>() as u32, ..Default::default() };
    let ok = unsafe { K32GetProcessMemoryInfo(GetCurrentProcess(), &mut c, c.cb) };
    if ok != 0 { c.peak_working_set_size as u64 } else { 0 }
}

fn main() -> Result<()> {
    let proc_t0 = Instant::now();
    let mut lib_path = PathBuf::from("data/synth/lib-50k");
    let mut iters = 50usize;
    let mut sorts = false;
    let mut args = std::env::args().skip(1);
    while let Some(a) = args.next() {
        match a.as_str() {
            "--lib" => lib_path = args.next().expect("--lib PATH").into(),
            "--search-iters" => iters = args.next().expect("N").parse()?,
            "--sorts" => sorts = true,
            other => anyhow::bail!("unknown arg {other}"),
        }
    }

    // M1 fast path: first screen from one SQL query, before the full index.
    let t = Instant::now();
    let fast = bs_calibre::attach::first_page(&bs_calibre::open_ro(&lib_path.join("metadata.db"))?, 100)?;
    let fast_first_page_ms = t.elapsed().as_secs_f64() * 1000.0;
    let fast_ids: Vec<i64> = fast.iter().map(|r| r.id).collect();

    let lib = Library::open(&lib_path)?;
    // excludes the fast-path query above so the number stays comparable to M0
    let load_ms = proc_t0.elapsed().as_secs_f64() * 1000.0 - fast_first_page_ms;
    // "first screen ready": the default view sorted by date added, first 60 rows
    let t = Instant::now();
    let coll = bs_calibre::sort::collator("zh");
    let collator_ms = t.elapsed().as_secs_f64() * 1000.0;
    let t = Instant::now();
    let added = lib.sorted(Key::Added, &coll);
    let first: Vec<_> = added.iter().take(60).map(|&r| lib.title.get(r as usize).to_string()).collect();
    let first_screen_ms = load_ms + collator_ms + t.elapsed().as_secs_f64() * 1000.0;
    let fast_matches_full = added.iter().take(fast_ids.len()).map(|&r| lib.ids[r as usize]).eq(fast_ids.iter().copied());

    let mut sort_ms = serde_json::Map::new();
    if sorts {
        for k in [Key::TitleNocase, Key::TitleIcu, Key::AuthorIcu, Key::Added, Key::Pubdate] {
            let t = Instant::now();
            let p = lib.sorted(k, &coll);
            std::hint::black_box(&p);
            sort_ms.insert(format!("{k:?}"), json!(t.elapsed().as_secs_f64() * 1000.0));
        }
        // M1: ICU ranks precomputed once at load, then integer sorts per request
        let t = Instant::now();
        let ranks = bs_calibre::sort::Ranks::compute(&lib, &coll);
        sort_ms.insert("ranks_precompute(load)".into(), json!(t.elapsed().as_secs_f64() * 1000.0));
        for k in [Key::TitleIcu, Key::AuthorIcu] {
            let t = Instant::now();
            let p = lib.sorted_ranked(k, &ranks, &coll);
            sort_ms.insert(format!("{k:?}Ranked"), json!(t.elapsed().as_secs_f64() * 1000.0));
            assert!(p == lib.sorted(k, &coll), "ranked {k:?} differs from ICU sort");
        }
    }

    let mut search = Vec::new();
    let mut all = Vec::new();
    for q in QUERIES {
        let mut ts = Vec::with_capacity(iters);
        let mut hits = 0;
        for _ in 0..iters {
            let t = Instant::now();
            let r = lib.search(q);
            ts.push(t.elapsed().as_secs_f64() * 1000.0);
            hits = r.len();
        }
        all.extend_from_slice(&ts);
        search.push(json!({"q": q, "hits": hits, "p50_ms": pctl(&mut ts, 0.5), "p95_ms": pctl(&mut ts, 0.95)}));
    }

    let perm = lib.sorted(Key::Added, &coll);
    let mut search_m1 = Vec::new();
    let mut all_m1 = Vec::new();
    for q in QUERIES_M1 {
        let mut ts = Vec::with_capacity(iters);
        let mut hits = 0;
        for _ in 0..iters {
            let t = Instant::now();
            let r = lib.search_ranked(q, &perm);
            ts.push(t.elapsed().as_secs_f64() * 1000.0);
            hits = r.len();
        }
        all_m1.extend_from_slice(&ts);
        search_m1.push(json!({"q": q, "hits": hits, "p50_ms": pctl(&mut ts, 0.5), "p95_ms": pctl(&mut ts, 0.95)}));
    }
    let (hay_b, py_b) = lib.search_heap_bytes();

    let out = json!({
        "bench": "calibre-load",
        "lib": lib_path,
        "books": lib.len(),
        "authors": lib.dict_authors.ids.len(),
        "tags": lib.dict_tags.ids.len(),
        "custom_columns": lib.custom.len(),
        "load": lib.timings,
        "load_ms_in_process": load_ms,
        "collator_init_ms": collator_ms,
        "first_screen_ms": first_screen_ms,
        "fast_first_page_ms": fast_first_page_ms,
        "fast_first_page_matches_full_sort": fast_matches_full,
        "first_titles": &first[..3.min(first.len())],
        "sort_ms": sort_ms,
        "search": search,
        "search_all_p50_ms": pctl(&mut all.clone(), 0.5),
        "search_all_p95_ms": pctl(&mut all, 0.95),
        "search_m1": search_m1,
        "search_m1_p50_ms": pctl(&mut all_m1.clone(), 0.5),
        "search_m1_p95_ms": pctl(&mut all_m1, 0.95),
        "haystack_mb": hay_b as f64 / 1048576.0,
        "pinyin_keys_mb": py_b as f64 / 1048576.0,
        "fold_table_mb": bs_calibre::fold::table_bytes() as f64 / 1048576.0,
        "index_heap_mb": lib.heap_bytes() as f64 / 1048576.0,
        "max_rss_mb": max_rss_bytes() as f64 / 1048576.0,
    });
    println!("{}", serde_json::to_string_pretty(&out)?);
    Ok(())
}
