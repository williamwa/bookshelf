//! Manual driver: `cargo run --release -p bs-epubout --example prepare -- IN.epub OUT.epub [--kepub] [--title T] [--author A]… [--cover img.jpg]`
use bs_epubout::{prepare, OutMeta, Options};

fn main() -> anyhow::Result<()> {
    let mut args = std::env::args().skip(1);
    let (src, dst) = (args.next().expect("IN.epub"), args.next().expect("OUT.epub"));
    let mut meta = OutMeta::default();
    let mut opts = Options::default();
    let mut cover = None;
    while let Some(a) = args.next() {
        match a.as_str() {
            "--kepub" => opts.kepub = true,
            "--title" => meta.title = args.next().unwrap_or_default(),
            "--author" => meta.authors.push(args.next().unwrap_or_default()),
            "--series" => meta.series = args.next(),
            "--index" => meta.series_index = args.next().and_then(|s| s.parse().ok()),
            "--uuid" => meta.uuid = args.next(),
            "--cover" => cover = Some(std::fs::read(args.next().unwrap_or_default())?),
            x => anyhow::bail!("unknown argument {x}"),
        }
    }
    let t = std::time::Instant::now();
    let rep = prepare(src.as_ref(), dst.as_ref(), &meta, cover.as_deref(), &opts)?;
    println!("{}", serde_json::to_string_pretty(&rep)?);
    eprintln!("{:.1} ms", t.elapsed().as_secs_f64() * 1e3);
    Ok(())
}
