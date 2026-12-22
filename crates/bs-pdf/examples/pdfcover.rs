//! Render page-1 covers for PDFs: `pdfcover <out_dir> <pdf>...` (reads PDFs only).
use std::path::Path;
fn main() {
    let mut a = std::env::args().skip(1);
    let out = a.next().expect("out dir");
    let p = bs_pdf::global().expect("pdfium");
    for f in a {
        let t = std::time::Instant::now();
        let name = Path::new(&f).file_stem().unwrap().to_string_lossy().to_string();
        match bs_pdf::cover_file(p, Path::new(&f), 400) {
            Ok(b) => { std::fs::write(Path::new(&out).join(format!("{name}.jpg")), &b).unwrap();
                       println!("ok {:>5}ms {:>7}B {name}", t.elapsed().as_millis(), b.len()) }
            Err(e) => println!("ERR {name}: {e}"),
        }
    }
}
