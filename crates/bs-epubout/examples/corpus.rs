//! Corpus check for the M3 exit criterion proxy (we have no Kobo device): run `prepare` with
//! metadata + cover + KEPUB on every `*.epub` under the given directories and verify the output.
//!
//! `cargo run --release -p bs-epubout --example corpus -- DIR… [--limit N]`
//! (defaults to `data/corpus`, `bench/corpus`, `bench/tmp` of the current repo when no DIR is given)
//!
//! Per book: "clean" = prepare succeeded with zero warnings; "valid" = output is a zip with
//! `mimetype` first+stored, OPF well-formed and re-readable with the new title, and every
//! XHTML/HTML entry in the output well-formed. A "regression" is an entry that was well-formed in
//! the input but not in the output (must be 0; input-broken files are copied unchanged).
use std::io::Read;
use std::path::{Path, PathBuf};
use std::time::Instant;

use bs_epubout::{prepare, xml_well_formed, OutMeta, Options};

fn walk(p: &Path, out: &mut Vec<PathBuf>) {
    let Ok(rd) = std::fs::read_dir(p) else { return };
    for e in rd.flatten() {
        let p = e.path();
        if p.is_dir() {
            walk(&p, out);
        } else if p.extension().is_some_and(|x| x.eq_ignore_ascii_case("epub")) && !p.to_string_lossy().ends_with(".kepub.epub") {
            out.push(p);
        }
    }
}

fn entries(p: &Path) -> anyhow::Result<Vec<(String, Vec<u8>, zip::CompressionMethod)>> {
    let mut z = zip::ZipArchive::new(std::fs::File::open(p)?)?;
    let mut v = Vec::new();
    for i in 0..z.len() {
        let mut f = z.by_index(i)?;
        let mut b = Vec::new();
        f.read_to_end(&mut b)?;
        v.push((f.name()?.into_owned(), b, f.compression()));
    }
    Ok(v)
}

fn is_html(n: &str) -> bool {
    let n = n.to_ascii_lowercase();
    n.ends_with(".xhtml") || n.ends_with(".html") || n.ends_with(".htm")
}

fn main() -> anyhow::Result<()> {
    let mut dirs: Vec<PathBuf> = Vec::new();
    let mut limit = usize::MAX;
    let mut args = std::env::args().skip(1);
    while let Some(a) = args.next() {
        if a == "--limit" {
            limit = args.next().and_then(|s| s.parse().ok()).unwrap_or(usize::MAX);
        } else {
            dirs.push(a.into());
        }
    }
    if dirs.is_empty() {
        dirs = ["data/corpus", "bench/corpus", "bench/tmp"].iter().map(PathBuf::from).collect();
    }
    let mut books = Vec::new();
    for d in &dirs {
        walk(d, &mut books);
    }
    books.sort();
    books.truncate(limit);
    let tmp = tempfile::tempdir()?;
    let cover: &[u8] = b"\xFF\xD8\xFF\xE0\x00\x10JFIF\x00corpus-cover\xFF\xD9";
    let (mut n, mut clean, mut valid, mut failed, mut regress, mut docs, mut docs_ok, mut in_broken) = (0, 0, 0, 0, 0, 0, 0, 0);
    let mut times: Vec<f64> = Vec::new();
    let mut warn_kinds: std::collections::BTreeMap<String, usize> = Default::default();
    for (i, b) in books.iter().enumerate() {
        n += 1;
        let dst = tmp.path().join(format!("{i}.kepub.epub"));
        let meta = OutMeta { title: format!("Corpus Title {i}"), authors: vec!["Corpus Author".into()], series: Some("Corpus".into()), series_index: Some(1.0), uuid: Some(format!("uuid-{i}")), isbn: Some("9783161484100".into()), tags: vec!["t".into()], ..Default::default() };
        let t = Instant::now();
        let rep = match prepare(b, &dst, &meta, Some(cover), &Options { kepub: true }) {
            Ok(r) => r,
            Err(e) => {
                failed += 1;
                println!("FAIL  {}: {e}", b.display());
                continue;
            }
        };
        times.push(t.elapsed().as_secs_f64() * 1e3);
        if rep.warnings.is_empty() {
            clean += 1;
        }
        for w in &rep.warnings {
            let k = w.split(':').next().unwrap_or("").to_string();
            let k = if k == "kepub" { format!("kepub: {}", w.rsplit(": ").nth(1).unwrap_or("").chars().take(60).collect::<String>()) } else { k };
            *warn_kinds.entry(k).or_default() += 1;
        }
        let (src_e, out_e) = (entries(b)?, entries(&dst)?);
        let mut ok = out_e.first().is_some_and(|e| e.0 == "mimetype" && e.2 == zip::CompressionMethod::Stored);
        let re = bs_library::extract::epub(&dst);
        ok &= re.as_ref().and_then(|m| m.title.clone()).as_deref() == Some(meta.title.as_str());
        let mut problems = Vec::new();
        for (name, data, _) in &out_e {
            let is_opf = name.to_ascii_lowercase().ends_with(".opf");
            if !is_html(name) && !is_opf {
                continue;
            }
            let out_txt = String::from_utf8_lossy(data);
            let out_ok = xml_well_formed(&out_txt).is_ok();
            let in_ok = src_e.iter().find(|e| &e.0 == name).map(|e| xml_well_formed(&String::from_utf8_lossy(&e.1)).is_ok());
            if is_html(name) {
                docs += 1;
                docs_ok += out_ok as usize;
                in_broken += (in_ok == Some(false)) as usize;
            }
            if !out_ok {
                ok = false;
                if in_ok != Some(false) {
                    regress += 1;
                    problems.push(format!("{name}: {}", xml_well_formed(&out_txt).unwrap_err()));
                }
            }
            // span ids unique per document
            let mut ids: Vec<&str> = out_txt.match_indices("id=\"kobo.").map(|(p, _)| &out_txt[p + 4..p + 4 + out_txt[p + 4..].find('"').unwrap_or(0)]).collect();
            let total = ids.len();
            ids.sort_unstable();
            ids.dedup();
            if ids.len() != total {
                ok = false;
                problems.push(format!("{name}: duplicate kobo span ids"));
            }
        }
        valid += ok as usize;
        let short = b.file_name().unwrap().to_string_lossy();
        println!("{} {:>8.1} ms  {:>3} warn  {short}{}", if ok { "ok  " } else { "BAD " }, times.last().unwrap(), rep.warnings.len(), if problems.is_empty() { String::new() } else { format!("  {problems:?}") });
        let _ = std::fs::remove_file(&dst);
    }
    times.sort_by(|a, b| a.partial_cmp(b).unwrap());
    let pct = |x: usize| if n == 0 { 0.0 } else { 100.0 * x as f64 / n as f64 };
    let q = |f: f64| times.get(((times.len() as f64 - 1.0) * f).round() as usize).copied().unwrap_or(0.0);
    println!("\nbooks {n}: prepare ok {} ({:.1}%), zero warnings {clean} ({:.1}%), output valid {valid} ({:.1}%), errors {failed}", n - failed, pct(n - failed), pct(clean), pct(valid));
    println!("xhtml docs {docs}: well-formed after {docs_ok}, input already broken {in_broken}, regressions {regress}");
    println!("time/book ms: mean {:.1}  p50 {:.1}  p95 {:.1}  max {:.1}", times.iter().sum::<f64>() / times.len().max(1) as f64, q(0.5), q(0.95), q(1.0));
    println!("warnings: {warn_kinds:?}");
    Ok(())
}
