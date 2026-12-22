//! Outgoing EPUB pipeline (ADR-0012). The library file is never modified: `prepare`
//! writes a new file at `dst`. Used by device sending (Kobo/Kindle USB) and Send to Kindle.
//!
//! STABLE API — other crates/app code call exactly these items. Keep the signatures.
//!
//! Metadata semantics: `OutMeta` fields that are empty/`None` leave the book's existing
//! value untouched (we can't tell "unknown" from "cleared"); non-empty fields replace it.
//! The package's `unique-identifier` element is never touched (font obfuscation keys on it).
use std::collections::{HashMap, HashSet};
use std::io::{BufReader, BufWriter, Read, Write};
use std::path::Path;

pub mod cfi;
mod kepub;
mod opf;
mod util;

pub use util::xml_well_formed;

#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize)]
pub struct OutMeta {
    pub title: String,
    pub authors: Vec<String>,
    pub series: Option<String>,
    pub series_index: Option<f64>,
    pub language: Option<String>,
    pub publisher: Option<String>,
    pub description: Option<String>,
    pub tags: Vec<String>,
    pub isbn: Option<String>,
    /// Bookshelf book id, written as an extra identifier so a book on a device can be matched back.
    pub uuid: Option<String>,
    /// The library is the source of truth: an empty `tags` / `series` / `publisher` / `description`
    /// removes what the file has (otherwise empty means "leave the file's value"). Title, authors and
    /// language are never removed (the package needs them).
    #[serde(default)]
    pub replace: bool,
}

#[derive(Debug, Clone, Default)]
pub struct Options {
    /// Convert to KEPUB (Kobo): span-wrap text so Kobo's reader gives stats/highlights. Output name should end `.kepub.epub`.
    pub kepub: bool,
}

#[derive(Debug, Clone, Default, serde::Serialize)]
pub struct Report {
    pub bytes: u64,
    pub metadata_written: bool,
    pub cover_written: bool,
    pub kepub: bool,
    /// Non-fatal problems (e.g. an XHTML file that could not be parsed and was copied unchanged).
    pub warnings: Vec<String>,
}

const MAX_OPF: u64 = 16 << 20;
const MAX_XHTML: u64 = 64 << 20;

/// Convert a single XHTML content document to KEPUB markup (see the `kepub` module docs for the rules).
/// `Err` carries the reason the document should be left unchanged.
pub fn kepubify_xhtml(src: &str) -> Result<String, String> {
    kepub::convert(src)
}

fn read_entry<R: Read + std::io::Seek>(z: &mut zip::ZipArchive<R>, name: &str, max: u64) -> anyhow::Result<Vec<u8>> {
    let f = z.by_name(name)?;
    if f.size() > max {
        anyhow::bail!("{name}: too large ({} bytes)", f.size());
    }
    let mut v = Vec::with_capacity(f.size() as usize);
    f.take(max + 1).read_to_end(&mut v)?;
    Ok(v)
}

/// UTF-8 text of an XML file (BOM stripped). `None` if it is not UTF-8.
fn utf8(b: Vec<u8>) -> Option<String> {
    let b = if b.starts_with(&[0xEF, 0xBB, 0xBF]) { b[3..].to_vec() } else { b };
    String::from_utf8(b).ok()
}

fn rootfile(container: &str) -> Option<String> {
    use quick_xml::events::Event;
    let mut r = quick_xml::Reader::from_str(container);
    let mut first = None;
    loop {
        match r.read_event() {
            Ok(Event::Start(e)) | Ok(Event::Empty(e)) if e.local_name().as_ref() == "rootfile" => {
                let mut path = None;
                let mut mt = None;
                for a in e.attributes().flatten() {
                    let v = a.normalized_value(quick_xml::XmlVersion::Explicit1_0).map(|v| v.into_owned()).unwrap_or_default();
                    match a.key.local_name().as_ref() {
                        "full-path" => path = Some(v),
                        "media-type" => mt = Some(v),
                        _ => {}
                    }
                }
                if let Some(p) = path {
                    if mt.as_deref() == Some("application/oebps-package+xml") {
                        return Some(p);
                    }
                    first.get_or_insert(p);
                }
            }
            Ok(Event::Eof) | Err(_) => return first,
            _ => {}
        }
    }
}

/// Zip paths encrypted per META-INF/encryption.xml (font obfuscation or DRM): never rewritten.
fn encrypted_paths(xml: &str) -> HashSet<String> {
    use quick_xml::events::Event;
    let mut r = quick_xml::Reader::from_str(xml);
    let mut v = HashSet::new();
    loop {
        match r.read_event() {
            Ok(Event::Start(e)) | Ok(Event::Empty(e)) if e.local_name().as_ref() == "CipherReference" => {
                for a in e.attributes().flatten() {
                    if a.key.local_name().as_ref() == "URI" {
                        let u = a.normalized_value(quick_xml::XmlVersion::Explicit1_0).map(|v| v.into_owned()).unwrap_or_default();
                        v.insert(util::zip_join("", &u));
                    }
                }
            }
            Ok(Event::Eof) | Err(_) => return v,
            _ => {}
        }
    }
}

/// Copy `src` EPUB to `dst`, writing `meta` and `cover` (JPEG/PNG bytes) into the OPF, optionally converting to KEPUB.
/// `mimetype` is written first and stored; every entry we don't rewrite is copied byte-for-byte (still compressed).
/// The output is written to a temporary sibling file and renamed into place; `src` is only ever read.
pub fn prepare(src: &Path, dst: &Path, meta: &OutMeta, cover: Option<&[u8]>, opts: &Options) -> anyhow::Result<Report> {
    if src == dst || (dst.exists() && std::fs::canonicalize(src)? == std::fs::canonicalize(dst)?) {
        anyhow::bail!("prepare: destination is the source file");
    }
    let tmp = dst.with_file_name(format!(".{}.part", dst.file_name().and_then(|n| n.to_str()).unwrap_or("out.epub")));
    let r = build(src, &tmp, meta, cover, opts);
    match r {
        Ok(mut rep) => {
            std::fs::rename(&tmp, dst)?;
            rep.bytes = std::fs::metadata(dst)?.len();
            Ok(rep)
        }
        Err(e) => {
            let _ = std::fs::remove_file(&tmp);
            Err(e)
        }
    }
}

fn build(src: &Path, tmp: &Path, meta: &OutMeta, cover: Option<&[u8]>, opts: &Options) -> anyhow::Result<Report> {
    let mut rep = Report::default();
    let mut z = zip::ZipArchive::new(BufReader::new(std::fs::File::open(src)?))?;
    let names: Vec<String> = (0..z.len()).map(|i| z.by_index_raw(i).map(|f| f.name().map(|n| n.into_owned()).unwrap_or_default())).collect::<Result<_, _>>()?;
    let name_set: HashSet<String> = names.iter().cloned().collect();

    // replacement contents by zip path (existing entries are replaced in place, new ones appended)
    let mut repl: HashMap<String, (Vec<u8>, bool)> = HashMap::new();

    let container = read_entry(&mut z, "META-INF/container.xml", MAX_OPF).ok().and_then(utf8);
    let opf_path = container.as_deref().and_then(rootfile);
    let cover_kind = match cover {
        Some(b) => {
            let k = util::sniff_image(b);
            if k.is_none() {
                rep.warnings.push("cover: not a JPEG/PNG/GIF image; cover not written".into());
            }
            k
        }
        None => None,
    };
    let mut spine_docs: Vec<String> = Vec::new();
    match opf_path {
        None => rep.warnings.push("no OPF found via META-INF/container.xml; metadata not written".into()),
        Some(opf_path) => {
            let opf_dir = opf_path.rsplit_once('/').map_or("", |x| x.0).to_string();
            match read_entry(&mut z, &opf_path, MAX_OPF).map(utf8) {
                Err(e) => rep.warnings.push(format!("OPF {opf_path}: {e}; metadata not written")),
                Ok(None) => rep.warnings.push(format!("OPF {opf_path}: not UTF-8; metadata not written")),
                Ok(Some(text)) => match opf::parse(&text) {
                    Err(e) => rep.warnings.push(format!("OPF {opf_path}: {e}; metadata not written")),
                    Ok(o) => {
                        let plan = opf::Plan { meta, cover: cover_kind, kepub: opts.kepub, opf_dir: &opf_dir, zip_names: &name_set };
                        let out = opf::rewrite(&text, &o, &plan);
                        rep.warnings.extend(out.warnings);
                        match xml_well_formed(&out.opf) {
                            Ok(()) => {
                                rep.metadata_written = out.metadata_written;
                                if let (Some(path), Some(b)) = (out.cover_path, cover) {
                                    repl.insert(path, (b.to_vec(), false));
                                    rep.cover_written = true;
                                }
                                repl.insert(opf_path.clone(), (out.opf.into_bytes(), true));
                            }
                            // our splice produced something unparseable: never ship that
                            Err(e) => rep.warnings.push(format!("OPF rewrite produced invalid XML ({e}); original OPF kept")),
                        }
                        let by_id: HashMap<&str, &opf::Item> = o.items.iter().map(|i| (i.id.as_str(), i)).collect();
                        for idref in &o.spine {
                            if let Some(it) = by_id.get(idref.as_str()) {
                                if matches!(it.media_type.as_str(), "application/xhtml+xml" | "text/html" | "application/xml" | "text/xml") {
                                    let p = util::zip_join(&opf_dir, &it.href);
                                    if !spine_docs.contains(&p) {
                                        spine_docs.push(p);
                                    }
                                }
                            }
                        }
                    }
                },
            }
        }
    }

    if opts.kepub {
        rep.kepub = true;
        let enc = read_entry(&mut z, "META-INF/encryption.xml", MAX_OPF).ok().and_then(utf8).map(|x| encrypted_paths(&x)).unwrap_or_default();
        if spine_docs.is_empty() {
            rep.warnings.push("kepub: no XHTML spine documents found".into());
        }
        for p in &spine_docs {
            if enc.contains(p) {
                rep.warnings.push(format!("kepub: {p} is encrypted; copied unchanged"));
                continue;
            }
            if !name_set.contains(p) {
                rep.warnings.push(format!("kepub: {p} is in the spine but missing from the archive"));
                continue;
            }
            let text = match read_entry(&mut z, p, MAX_XHTML) {
                Ok(b) => match utf8(b) {
                    Some(t) => t,
                    None => {
                        rep.warnings.push(format!("kepub: {p} is not UTF-8; copied unchanged"));
                        continue;
                    }
                },
                Err(e) => {
                    rep.warnings.push(format!("kepub: {p}: {e}; copied unchanged"));
                    continue;
                }
            };
            match kepub::convert(&text) {
                Ok(x) => {
                    repl.insert(p.clone(), (x.into_bytes(), true));
                }
                Err(e) => rep.warnings.push(format!("kepub: {p}: {e}; copied unchanged")),
            }
        }
    }

    // --- write
    let mut w = zip::ZipWriter::new(BufWriter::new(std::fs::File::create(tmp)?));
    let stored = zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);
    let deflated = zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);
    w.start_file("mimetype", stored)?;
    w.write_all(b"application/epub+zip")?;
    let mut seen: HashSet<Vec<u8>> = HashSet::new();
    seen.insert(b"mimetype".to_vec());
    for (i, name) in names.iter().enumerate() {
        let f = z.by_index_raw(i)?;
        if !seen.insert(f.name_raw().to_vec()) {
            if name != "mimetype" {
                rep.warnings.push(format!("duplicate zip entry {name} dropped"));
            }
            continue;
        }
        if let Some((data, compress)) = repl.remove(name) {
            drop(f);
            w.start_file(name.as_str(), if compress { deflated } else { stored })?;
            w.write_all(&data)?;
        } else {
            w.raw_copy_file(f)?;
        }
    }
    let mut rest: Vec<_> = repl.into_iter().collect();
    rest.sort_by(|a, b| a.0.cmp(&b.0));
    for (name, (data, compress)) in rest {
        w.start_file(name.as_str(), if compress { deflated } else { stored })?;
        w.write_all(&data)?;
    }
    let mut bw = w.finish()?;
    bw.flush()?;
    bw.into_inner().map_err(|e| e.into_error())?.sync_all()?;
    Ok(rep)
}
