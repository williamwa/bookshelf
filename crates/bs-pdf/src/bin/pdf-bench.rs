//! Spike ④ benchmark: for each PDF, open / cover / first page / random page
//! jump / full text extraction timings. JSON to stdout.
//!   pdf-bench [--out-dir bench/tmp/pdf] file.pdf...

use anyhow::Result;
use serde_json::json;
use std::time::Instant;

fn ms(t: Instant) -> f64 {
    t.elapsed().as_secs_f64() * 1000.0
}

fn main() -> Result<()> {
    let mut out_dir = std::path::PathBuf::from("bench/tmp/pdf");
    let mut files = Vec::new();
    let mut a = std::env::args().skip(1);
    while let Some(x) = a.next() {
        if x == "--out-dir" { out_dir = a.next().expect("dir").into() } else { files.push(x) }
    }
    std::fs::create_dir_all(&out_dir)?;
    let t = Instant::now();
    let pdfium = bs_pdf::load(&bs_pdf::default_lib_dir())?;
    let bind_ms = ms(t);
    let mut res = Vec::new();
    for f in &files {
        let name = std::path::Path::new(f).file_stem().unwrap().to_string_lossy().to_string();
        let t = Instant::now();
        let doc = match pdfium.load_pdf_from_file(f, None) {
            Ok(d) => d,
            Err(e) => { res.push(json!({"file": f, "error": format!("{e:?}")})); continue; }
        };
        let open_ms = ms(t);
        let pages = doc.pages().len();
        let t = Instant::now();
        let jpg = bs_pdf::cover_jpeg(&doc, 400)?;
        let cover_ms = ms(t);
        std::fs::write(out_dir.join(format!("{name}-cover.jpg")), &jpg)?;
        // reading-view sized render (2x a ~800x1100 viewport)
        let t = Instant::now();
        let p0 = bs_pdf::render(&doc, 0, 1600, 2200)?;
        let first_page_ms = ms(t);
        let mut jumps = Vec::new();
        for k in [pages / 2, pages.saturating_sub(1), pages / 3] {
            let t = Instant::now();
            let _ = bs_pdf::render(&doc, k, 1600, 2200)?;
            jumps.push(ms(t));
        }
        let t = Instant::now();
        let text = bs_pdf::text(&doc)?;
        let text_ms = ms(t);
        std::fs::write(out_dir.join(format!("{name}.txt")), &text)?;
        let cjk = text.chars().filter(|c| ('\u{4e00}'..='\u{9fff}').contains(c)).count();
        let needles: Vec<_> = ["luminous cartography of forgotten libraries", "被遗忘的图书馆里发光的地图"]
            .iter().map(|n| json!({"needle": n, "found": text.contains(n)})).collect();
        res.push(json!({
            "file": f, "pages": pages, "bytes": std::fs::metadata(f)?.len(),
            "open_ms": open_ms, "cover_ms": cover_ms, "cover_bytes": jpg.len(),
            "first_page_ms": first_page_ms, "first_page_px": [p0.width(), p0.height()],
            "jump_ms": jumps, "text_ms": text_ms, "text_ms_per_page": text_ms / pages.max(1) as f64,
            "chars": text.chars().count(), "cjk_chars": cjk, "needles": needles,
            "text_head": text.chars().filter(|c| !c.is_control()).take(80).collect::<String>(),
        }));
    }
    println!("{}", serde_json::to_string_pretty(&json!({"bench": "pdf", "pdfium_bind_ms": bind_ms, "files": res}))?);
    Ok(())
}
