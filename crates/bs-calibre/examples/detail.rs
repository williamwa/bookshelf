//! Print format files + raw dates for the first books of a library: `detail <lib> [n]`.
fn main() -> anyhow::Result<()> {
    let a: Vec<String> = std::env::args().collect();
    let lib = bs_calibre::Library::open(std::path::Path::new(&a[1]))?;
    for r in 0..a.get(2).and_then(|s| s.parse().ok()).unwrap_or(3usize).min(lib.len()) {
        let f = lib.format_files(r)?;
        println!("{} {:?} {:?}", lib.ids[r], lib.raw_dates(r)?, f.iter().map(|x| (&x.0, x.1.exists(), x.2)).collect::<Vec<_>>());
    }
    Ok(())
}
