//! `bslib` — command-line access to a Bookshelf library (tests, benchmarks,
//! the crash test). Output is JSON on stdout where useful.

use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::time::Instant;

use anyhow::Result;
use bs_library::{Durability, Library, Options};
use clap::{Parser, Subcommand};

#[derive(Parser)]
#[command(about = "Bookshelf library tool")]
struct Cli {
    /// Use synchronous=NORMAL instead of FULL (for measurement).
    #[arg(long, global = true)]
    normal: bool,
    #[command(subcommand)]
    cmd: Cmd,
}

#[derive(Subcommand)]
enum Cmd {
    /// Create an empty library.
    Create { root: PathBuf },
    /// Show what importing would do (JSON).
    Preview { root: PathBuf, inputs: Vec<PathBuf> },
    /// Import files/folders/ZIPs; prints progress lines and a JSON summary.
    Import {
        root: PathBuf,
        inputs: Vec<PathBuf>,
        #[arg(long, default_value_t = 4)]
        threads: usize,
        /// Print one line per finished book (the crash test reads these).
        #[arg(long)]
        verbose: bool,
    },
    /// Resume interrupted import jobs.
    Resume {
        root: PathBuf,
        #[arg(long, default_value_t = 4)]
        threads: usize,
    },
    /// Consistency check; exit code 1 on problems.
    Check { root: PathBuf },
    /// List live books (JSON lines: id, title, authors, formats).
    List { root: PathBuf },
    /// Build the in-memory index and print its timing.
    Index { root: PathBuf },
    /// Write `n` distinct EPUBs (title/identifier rewritten) derived from the
    /// EPUBs in `src` into `out`, for throughput tests.
    GenCorpus { src: PathBuf, out: PathBuf, n: usize },
    /// Library doctor (F-212): list problems (JSON on stdout, one line per
    /// issue on stderr); exit code 1 when errors/warnings remain.
    Doctor {
        root: PathBuf,
        /// Also verify every file's sha256 and run a full integrity_check.
        #[arg(long)]
        deep: bool,
        /// Apply fixes: issue ids, or `all` (every issue that has a fix,
        /// except `restore`, which is its own command).
        #[arg(long, num_args = 1..)]
        fix: Vec<String>,
    },
    /// Rebuild library.db from the books' metadata.opf sidecars (the old
    /// database is moved to .bookshelf/backup/). The library must be closed.
    Restore { root: PathBuf },
    /// Migrate a Calibre library (read-only) into a Bookshelf library
    /// (created when missing). Re-runs are incremental; an interrupted
    /// migration of the same source is resumed. Prints a JSON summary on
    /// stdout and the human-readable report on stderr.
    Migrate {
        calibre: PathBuf,
        target: PathBuf,
        /// Also write the full JSON report here.
        #[arg(long)]
        report: Option<PathBuf>,
        #[arg(long, default_value_t = 4)]
        threads: usize,
        /// Only show what would happen (JSON preview).
        #[arg(long)]
        dry_run: bool,
        /// Print one line per finished book (the crash test reads these).
        #[arg(long)]
        verbose: bool,
        /// Do not print the human-readable report.
        #[arg(long)]
        quiet: bool,
        /// Import Calibre books already in the library (same uuid, ISBN, or title + authors) instead of skipping them.
        #[arg(long)]
        import_duplicates: bool,
    },
}

fn opts(normal: bool) -> Options {
    Options { durability: if normal { Durability::Normal } else { Durability::Full }, device: None }
}

fn main() -> Result<()> {
    let cli = Cli::parse();
    let o = opts(cli.normal);
    match cli.cmd {
        Cmd::Create { root } => {
            Library::create(&root, o)?;
            println!("{}", serde_json::json!({ "created": root }));
        }
        Cmd::Preview { root, inputs } => {
            let lib = Library::open(&root, o)?;
            let p = lib.preview(&inputs)?;
            println!("{}", serde_json::to_string_pretty(&p)?);
        }
        Cmd::Import { root, inputs, threads, verbose } => {
            let lib = Library::open(&root, o)?;
            let t0 = Instant::now();
            let job = lib.create_import_job(&inputs)?;
            let plan_ms = t0.elapsed().as_secs_f64() * 1000.0;
            let t1 = Instant::now();
            let out = std::io::stdout();
            let p = lib.run_job(job, threads, &|p| {
                if verbose && p.state == "running" && !p.current.is_empty() {
                    let mut o = out.lock();
                    let _ = writeln!(o, "progress {} {}/{}", p.current, p.done, p.total);
                    let _ = o.flush();
                }
            })?;
            let run_s = t1.elapsed().as_secs_f64();
            println!(
                "{}",
                serde_json::json!({
                    "job": job, "progress": p, "plan_ms": plan_ms, "run_s": run_s,
                    "books_per_s": p.imported as f64 / run_s.max(1e-9),
                    "durability": if cli.normal { "NORMAL" } else { "FULL" },
                })
            );
        }
        Cmd::Resume { root, threads } => {
            let lib = Library::open(&root, o)?;
            for job in lib.resumable_jobs()? {
                let p = lib.run_job(job, threads, &|_| {})?;
                println!("{}", serde_json::json!({ "resumed": job, "progress": p }));
            }
        }
        Cmd::Check { root } => {
            let lib = Library::open(&root, o)?;
            let problems = lib.check()?;
            println!("{}", serde_json::json!({ "books": lib.book_count()?, "problems": problems }));
            if !problems.is_empty() {
                std::process::exit(1);
            }
        }
        Cmd::List { root } => {
            let lib = Library::open(&root, o)?;
            let idx = lib.index()?;
            for r in 0..idx.len() {
                let authors: Vec<&str> = idx.authors.of(r).iter().map(|&a| idx.dict_authors.name.get(a as usize)).collect();
                let formats: Vec<String> = idx.format_files(r)?.into_iter().map(|f| f.0).collect();
                println!("{}", serde_json::json!({ "id": idx.ids[r], "title": idx.title.get(r), "authors": authors, "formats": formats, "cover": idx.cover_path(r) }));
            }
        }
        Cmd::Index { root } => {
            let lib = Library::open(&root, o)?;
            let t0 = Instant::now();
            let idx = lib.index()?;
            println!("{}", serde_json::json!({ "books": idx.len(), "ms": t0.elapsed().as_secs_f64() * 1000.0, "timings": idx.timings }));
        }
        Cmd::Doctor { root, deep, fix } => {
            let mut rep = bs_library::doctor::examine(&root, deep)?;
            if !fix.is_empty() {
                let lib = Library::open(&root, o)?;
                // opening already finished interrupted work (staging, trash moves)
                rep = lib.doctor(deep)?;
                let ids: Vec<String> = if fix.iter().any(|f| f == "all") {
                    rep.issues.iter().filter(|i| i.fix.as_deref().is_some_and(|f| f != "restore")).map(|i| i.id.clone()).collect()
                } else {
                    fix
                };
                let fr = lib.doctor_fix(&ids, deep)?;
                for r in &fr.results {
                    eprintln!("{} {} {}", if r.ok { "fixed" } else { "FAILED" }, r.id, r.message);
                }
                println!("{}", serde_json::json!({ "fix": fr }));
                rep = lib.doctor(deep)?;
            }
            for i in &rep.issues {
                eprintln!("[{}] {} — {}{}", i.severity, i.id, i.message, i.fix.as_deref().map(|f| format!(" (fix: {f})")).unwrap_or_default());
            }
            println!("{}", serde_json::to_string_pretty(&rep)?);
            if rep.issues.iter().any(|i| i.severity != "info") {
                std::process::exit(1);
            }
        }
        Cmd::Restore { root } => {
            let rep = bs_library::restore::restore(&root)?;
            println!("{}", serde_json::to_string_pretty(&rep)?);
        }
        Cmd::GenCorpus { src, out, n } => gen_corpus(&src, &out, n)?,
        Cmd::Migrate { calibre, target, report, threads, dry_run, verbose, quiet, import_duplicates } => {
            let lib = if bs_library::is_library(&target) { Library::open(&target, o)? } else { Library::create(&target, o)? };
            if dry_run {
                println!("{}", serde_json::to_string_pretty(&lib.migrate_preview(&calibre)?)?);
                return Ok(());
            }
            let t0 = Instant::now();
            let job = match lib.unfinished_migration(&calibre)? {
                Some(j) => j,
                None => lib.create_migrate_job_with(&calibre, bs_library::migrate::MigrateOptions { import_duplicates })?,
            };
            let plan_s = t0.elapsed().as_secs_f64();
            let t1 = Instant::now();
            let out = std::io::stdout();
            let p = lib.run_job(job, threads, &|p| {
                if verbose && p.state == "running" && !p.current.is_empty() {
                    let mut o = out.lock();
                    let _ = writeln!(o, "progress {} {}/{}", p.current, p.done, p.total);
                    let _ = o.flush();
                }
            })?;
            let run_s = t1.elapsed().as_secs_f64();
            let t2 = Instant::now();
            let rep = lib.migrate_report(job)?;
            let report_s = t2.elapsed().as_secs_f64();
            if let Some(path) = &report {
                std::fs::write(path, serde_json::to_string_pretty(&rep)?)?;
            }
            if !quiet {
                eprintln!("{}", rep.summary());
            }
            println!(
                "{}",
                serde_json::json!({
                    "job": job, "progress": p, "plan_s": plan_s, "run_s": run_s, "report_s": report_s,
                    "new": rep.new, "updated": rep.updated, "unchanged": rep.unchanged, "conflicts": rep.conflicts, "failed": rep.failed,
                    "deleted_in_source": rep.deleted_in_source.len(), "self_duplicates": rep.self_duplicates.len(), "coverage_percent": rep.coverage.percent,
                    "checked": rep.coverage.checked, "matched": rep.coverage.matched,
                })
            );
        }
    }
    Ok(())
}

/// Copy EPUBs with a rewritten OPF (unique title + identifier) so every
/// output has a distinct sha256 and its own metadata.
fn gen_corpus(src: &Path, out: &Path, n: usize) -> Result<()> {
    let mut epubs: Vec<PathBuf> = std::fs::read_dir(src)?
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|e| e == "epub") && std::fs::metadata(p).map(|m| m.len() < 3 << 20).unwrap_or(false))
        .collect();
    epubs.sort();
    anyhow::ensure!(!epubs.is_empty(), "no small EPUBs in {}", src.display());
    std::fs::create_dir_all(out)?;
    let t0 = Instant::now();
    let mut bytes = 0u64;
    for i in 0..n {
        let s = &epubs[i % epubs.len()];
        let mut z = zip::ZipArchive::new(std::fs::File::open(s)?)?;
        let dst = out.join(format!("gen-{i:05}.epub"));
        let mut w = zip::ZipWriter::new(std::fs::File::create(&dst)?);
        for k in 0..z.len() {
            let mut e = z.by_index(k)?;
            let name = e.name()?.into_owned();
            let mut buf = Vec::new();
            e.read_to_end(&mut buf)?;
            let method = if name == "mimetype" { zip::CompressionMethod::Stored } else { zip::CompressionMethod::Deflated };
            let fo = zip::write::SimpleFileOptions::default().compression_method(method);
            if name.ends_with(".opf") {
                let opf = String::from_utf8_lossy(&buf).into_owned();
                let opf = rewrite_title(&opf, i);
                buf = opf.into_bytes();
            }
            w.start_file(name.as_str(), fo)?;
            w.write_all(&buf)?;
        }
        w.finish()?;
        bytes += std::fs::metadata(&dst)?.len();
    }
    println!("{}", serde_json::json!({ "written": n, "bytes": bytes, "s": t0.elapsed().as_secs_f64() }));
    Ok(())
}

fn rewrite_title(opf: &str, i: usize) -> String {
    let mut s = opf.to_string();
    if let Some(a) = s.find("<dc:title") {
        if let Some(gt) = s[a..].find('>') {
            let at = a + gt + 1;
            s.insert_str(at, &format!("[{i:05}] "));
        }
    }
    if let Some(a) = s.find("</metadata>") {
        s.insert_str(a, &format!("<dc:identifier opf:scheme=\"bench\">bench:{i}</dc:identifier>"));
    }
    s
}

