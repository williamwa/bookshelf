//! Index a plain book folder read-only and print what was found.
//! Usage: folder <dir> <sidecar dir>
fn main() -> anyhow::Result<()> {
    let a: Vec<String> = std::env::args().collect();
    let lib = bs_calibre::folder::open(a[1].as_ref(), a[2].as_ref(), None)?;
    println!("{} books, {:?}", lib.len(), lib.timings);
    for r in 0..lib.len() {
        let au: Vec<_> = lib.authors.of(r).iter().map(|&i| lib.dict_authors.name.get(i as usize)).collect();
        let f: Vec<_> = lib.format_files(r)?.into_iter().map(|x| x.0).collect();
        println!("{:>16} | {} | {:?} | {:?} | cover={} | {}", lib.ids[r], lib.title.get(r), au, f, lib.cover_path(r).is_some_and(|p| p.exists()), lib.raw_dates(r)?.1);
    }
    Ok(())
}
