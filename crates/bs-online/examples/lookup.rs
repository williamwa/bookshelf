//! Manual live check (hits the network; not part of the tests):
//! `cargo run -p bs-online --example lookup -- [isbn] [title] [author]`
use bs_online::*;

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let q = Query { isbn: a.first().filter(|s| !s.is_empty()).cloned(), title: a.get(1).cloned(), authors: a.get(2).cloned().into_iter().collect() };
    let http = Cached::new(NetHttp::new(), std::env::temp_dir().join("bs-online-probe"));
    let gb = GoogleBooks { key: std::env::var("GOOGLE_BOOKS_KEY").ok() };
    let ps: [&dyn Provider; 2] = [&OpenLibrary, &gb];
    let t = std::time::Instant::now();
    let r = lookup(&http, &ps, &q);
    for c in &r.candidates {
        println!("{:.2} {:<11} {:<6} {} / {} / {:?} / {:?} / {:?}", c.score, c.source, c.matched_by, c.title, c.authors.join(" & "), c.pubdate, c.isbn, c.languages);
    }
    for e in &r.errors {
        println!("error {}: {}", e.0, e.1);
    }
    if let Some(u) = r.candidates.iter().find_map(|c| c.cover_url.clone()) {
        match fetch_cover(&http, &u) {
            Ok(b) => println!("cover {u}: {} bytes", b.len()),
            Err(e) => println!("cover {u}: {e:#}"),
        }
    }
    println!("{:?}", t.elapsed());
}
