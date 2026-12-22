//! A plain folder of ebook files (no Calibre `metadata.db`) as a read-only
//! library, built into the same in-memory [`Library`] index so sorting,
//! search, the cover wall and the reader work unchanged.
//!
//! Same hard rule as [`crate::attach`]: **nothing inside the folder is ever
//! created, modified or deleted**. Extracted covers and the metadata cache
//! live in the sidecar directory (`<data dir>/folders/<hash of path>/`).
//!
//! * Files with the same path minus extension are one book with several
//!   formats (Calibre-style).
//! * EPUB metadata (title, creators, publisher, date, language, subjects,
//!   description, series, identifiers, cover) is read from the OPF.
//! * Other formats go through an optional hook (the app reads PDF metadata
//!   with PDFium) and fall back to the file name.
//! * Book ids are a hash of the relative path (stable across rescans and
//!   restarts, < 2^53 so they survive JSON/JS).

use crate::{Dict, Library, Links, LoadTimings, StrCol, NONE};
use anyhow::{Context, Result};
use rayon::prelude::*;
use std::collections::HashMap;
use std::hash::{Hash, Hasher};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::time::{Instant, UNIX_EPOCH};

/// Extensions recognised as books (lowercase).
pub const EXTS: &[&str] = &["epub", "kepub", "pdf", "mobi", "azw", "azw3", "fb2", "cbz", "txt", "djvu"];

/// Preference order for the file metadata/cover are read from.
const PRIMARY: &[&str] = &["EPUB", "KEPUB", "AZW3", "MOBI", "AZW", "FB2", "PDF", "CBZ", "DJVU", "TXT"];

const MAX_DEPTH: usize = 12;

/// Folder-specific per-row data (a Calibre library reads these lazily from its db).
pub struct FolderData {
    /// (FORMAT, absolute path, size) per row.
    pub files: Vec<Vec<(String, PathBuf, u64)>>,
    pub comments: Vec<Option<String>>,
    /// Calibre-style (timestamp, pubdate, last_modified) strings.
    pub dates: Vec<(String, String, String)>,
    /// Cover image in the sidecar. For PDFs it may not exist yet: the app
    /// renders page 1 there on first request.
    pub covers: Vec<Option<PathBuf>>,
    /// Format the metadata/cover came from, per row.
    pub primary: Vec<String>,
}

#[derive(Clone, Default, Debug, serde::Serialize, serde::Deserialize)]
pub struct Meta {
    pub title: Option<String>,
    pub authors: Vec<String>,
    pub publisher: Option<String>,
    pub pubdate: Option<String>,
    pub languages: Vec<String>,
    pub description: Option<String>,
    pub tags: Vec<String>,
    pub series: Option<String>,
    pub series_index: Option<f64>,
    pub identifiers: Vec<(String, String)>,
    /// File name of the extracted cover inside `<sidecar>/covers`.
    pub cover: Option<String>,
}

/// Metadata hook for formats this crate doesn't parse: `(FORMAT, file)`.
pub type Extra<'a> = &'a (dyn Fn(&str, &Path) -> Option<Meta> + Sync);

#[derive(Clone, Debug)]
pub struct FileEntry {
    /// Path relative to the root, `/`-separated.
    pub rel: String,
    pub abs: PathBuf,
    pub fmt: String,
    pub size: u64,
    pub mtime_ns: u128,
}

fn mtime_ns(m: &std::fs::Metadata) -> u128 {
    m.modified().ok().and_then(|t| t.duration_since(UNIX_EPOCH).ok()).map_or(0, |d| d.as_nanos())
}

fn is_hidden(name: &std::ffi::OsStr) -> bool {
    name.to_string_lossy().starts_with('.')
}

/// Recursively list book files under `root` (hidden entries and symlinked
/// directories are skipped; nothing is opened for writing).
pub fn scan(root: &Path) -> Result<Vec<FileEntry>> {
    let md = std::fs::metadata(root).with_context(|| format!("{}", root.display()))?;
    anyhow::ensure!(md.is_dir(), "{} is not a folder", root.display());
    let mut out = Vec::new();
    let mut stack = vec![(root.to_path_buf(), 0usize)];
    while let Some((dir, depth)) = stack.pop() {
        let Ok(rd) = std::fs::read_dir(&dir) else { continue };
        for e in rd.flatten() {
            let name = e.file_name();
            if is_hidden(&name) {
                continue;
            }
            let Ok(ft) = e.file_type() else { continue };
            let p = e.path();
            if ft.is_dir() {
                if depth < MAX_DEPTH {
                    stack.push((p, depth + 1));
                }
                continue;
            }
            // regular files and symlinks to files
            let Some(ext) = p.extension().map(|x| x.to_string_lossy().to_lowercase()) else { continue };
            if !EXTS.contains(&ext.as_str()) {
                continue;
            }
            let Ok(m) = std::fs::metadata(&p) else { continue };
            if !m.is_file() {
                continue;
            }
            let rel = p.strip_prefix(root).unwrap_or(&p).to_string_lossy().replace('\\', "/");
            out.push(FileEntry { rel, abs: p, fmt: ext.to_uppercase(), size: m.len(), mtime_ns: mtime_ns(&m) });
        }
    }
    out.sort_by(|a, b| a.rel.cmp(&b.rel));
    Ok(out)
}

/// Cheap change detector: hash of every book file's (path, size, mtime) and
/// of the directories' mtimes.
pub fn fingerprint(root: &Path) -> u64 {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    match scan(root) {
        Ok(v) => {
            for f in v {
                (f.rel, f.size, f.mtime_ns).hash(&mut h);
            }
        }
        Err(e) => e.to_string().hash(&mut h),
    }
    h.finish()
}

pub fn hash64(s: &str) -> u64 {
    // FNV-1a: stable across Rust versions (DefaultHasher is not guaranteed to be).
    let mut h: u64 = 0xcbf29ce484222325;
    for b in s.bytes() {
        h ^= b as u64;
        h = h.wrapping_mul(0x100000001b3);
    }
    h
}

/// Per-folder sidecar directory under `data_dir`.
pub fn sidecar_for(data_dir: &Path, root: &Path) -> PathBuf {
    let canon = root.canonicalize().unwrap_or_else(|_| root.to_path_buf());
    data_dir.join("folders").join(format!("{:016x}", hash64(&canon.to_string_lossy())))
}

#[derive(serde::Serialize, serde::Deserialize)]
struct CacheEntry {
    size: u64,
    mtime_ns: String,
    meta: Meta,
}

/// Unix seconds → Calibre's "YYYY-MM-DD HH:MM:SS+00:00".
pub fn fmt_unix(secs: i64) -> String {
    let days = secs.div_euclid(86400);
    let rem = secs.rem_euclid(86400);
    // civil_from_days (H. Hinnant)
    let z = days + 719468;
    let era = z.div_euclid(146097);
    let doe = z - era * 146097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    format!("{y:04}-{m:02}-{d:02} {:02}:{:02}:{:02}+00:00", rem / 3600, rem % 3600 / 60, rem % 60)
}

/// Normalise an OPF/PDF date ("2019", "2019-05", "2019-05-01T..", "D:20190501...")
/// to Calibre's format; `None` if unparseable.
pub fn norm_date(s: &str) -> Option<String> {
    let s = s.trim().trim_start_matches("D:");
    let digits: String = s.chars().filter(|c| c.is_ascii_digit()).take(8).collect();
    let (y, m, d) = match digits.len() {
        4 => (&digits[0..4], "01", "01"),
        6 => (&digits[0..4], &digits[4..6], "01"),
        8 => (&digits[0..4], &digits[4..6], &digits[6..8]),
        _ => return None,
    };
    let (mi, di): (u32, u32) = (m.parse().ok()?, d.parse().ok()?);
    if !(1..=12).contains(&mi) || !(1..=31).contains(&di) || y < "1000" {
        return None;
    }
    Some(format!("{y}-{m}-{d} 00:00:00+00:00"))
}

fn is_mobi(fmt: &str) -> bool {
    matches!(fmt, "MOBI" | "AZW" | "AZW3" | "PRC")
}

fn title_sort(t: &str) -> String {
    for a in ["The ", "A ", "An "] {
        if t.len() > a.len() && t.is_char_boundary(a.len()) && t[..a.len()].eq_ignore_ascii_case(a) {
            return format!("{}, {}", &t[a.len()..], &t[..a.len() - 1]);
        }
    }
    t.to_string()
}

/// "First Last" → "Last, First" for Latin names (Calibre's default rule);
/// CJK and single-word names are kept as is.
pub fn author_sort(a: &str) -> String {
    let parts: Vec<&str> = a.split_whitespace().collect();
    if parts.len() < 2 || a.contains(',') || !a.chars().all(|c| c.is_ascii() || c.is_alphabetic() && (c as u32) < 0x2E80) {
        return a.to_string();
    }
    format!("{}, {}", parts[parts.len() - 1], parts[..parts.len() - 1].join(" "))
}

/// Title (and maybe author) from a file name: "Title (Author Name)" or
/// "Title - Author Name"; underscores become spaces.
pub fn from_filename(stem: &str) -> (String, Option<String>) {
    let s = stem.replace('_', " ");
    let s = s.trim();
    let looks_like_name = |x: &str| {
        let w: Vec<&str> = x.split_whitespace().collect();
        (2..=4).contains(&w.len())
            && w.iter().all(|p| p.chars().next().is_some_and(|c| c.is_uppercase()) && p.chars().all(|c| c.is_alphabetic() || c == '.' || c == '-' || c == '\''))
    };
    if let Some(open) = s.rfind(" (") {
        if s.ends_with(')') {
            let inner = &s[open + 2..s.len() - 1];
            if looks_like_name(inner) {
                return (s[..open].trim().to_string(), Some(inner.to_string()));
            }
        }
    }
    if let Some((t, a)) = s.rsplit_once(" - ") {
        if looks_like_name(a.trim()) {
            return (t.trim().to_string(), Some(a.trim().to_string()));
        }
    }
    (s.to_string(), None)
}

/// A file name that carries no title: digits/hex/uuid-ish, scanner or
/// download defaults ("scan0001", "document (3)", "download").
pub fn generated_name(t: &str) -> bool {
    let l = t.trim().to_lowercase();
    let letters = l.chars().filter(|c| c.is_alphabetic()).count();
    let cjk = l.chars().any(|c| (c as u32) >= 0x2E80);
    if cjk {
        return false;
    }
    let base = l.trim_end_matches(|c: char| c.is_ascii_digit() || " ()-_".contains(c));
    letters < 3
        || l.chars().all(|c| c.is_ascii_hexdigit() || c == '-' || c == '_' || c == ' ')
        || ["scan", "document", "download", "untitled", "book", "file", "img", "doc"].contains(&base)
}

// ---------- EPUB ----------

const MAX_XML: u64 = 4 << 20;
const MAX_COVER: u64 = 20 << 20;

fn zip_read(z: &mut zip::ZipArchive<std::fs::File>, name: &str, max: u64) -> Option<Vec<u8>> {
    let f = z.by_name(name).ok()?;
    if f.size() > max {
        return None;
    }
    let mut v = Vec::with_capacity(f.size() as usize);
    f.take(max).read_to_end(&mut v).ok()?;
    Some(v)
}

/// Resolve `href` (URL-encoded, relative to `base` dir inside the zip).
fn zip_join(base: &str, href: &str) -> String {
    let href = href.split('#').next().unwrap_or("");
    let href = pct_decode(href);
    let mut parts: Vec<&str> = if base.is_empty() { vec![] } else { base.split('/').collect() };
    for seg in href.split('/') {
        match seg {
            "" | "." => {}
            ".." => {
                parts.pop();
            }
            s => parts.push(s),
        }
    }
    parts.join("/")
}

fn pct_decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' && i + 2 < b.len() {
            if let Ok(v) = u8::from_str_radix(&s[i + 1..i + 3], 16) {
                out.push(v);
                i += 3;
                continue;
            }
        }
        out.push(b[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Minimal XML walk: calls `f(local_name, attrs, text)` for each element
/// with its direct text content (entities resolved).
fn walk_xml(xml: &str, mut f: impl FnMut(&str, &[(String, String)], &str)) {
    use quick_xml::events::Event;
    let mut r = quick_xml::Reader::from_str(xml);
    type Frame = (String, Vec<(String, String)>, String);
    let mut stack: Vec<Frame> = Vec::new();
    let attrs_of = |e: &quick_xml::events::BytesStart| -> Vec<(String, String)> {
        e.attributes()
            .flatten()
            .map(|a| {
                let k = a.key.as_ref().to_string();
                let v = a
                    .normalized_value(quick_xml::XmlVersion::Explicit1_0)
                    .map(|v| v.into_owned())
                    .unwrap_or_else(|_| a.value.to_string());
                (k, v)
            })
            .collect()
    };
    loop {
        match r.read_event() {
            Ok(Event::Start(e)) => {
                let n = e.local_name().as_ref().to_string();
                stack.push((n, attrs_of(&e), String::new()));
            }
            Ok(Event::Empty(e)) => {
                let n = e.local_name().as_ref().to_string();
                f(&n, &attrs_of(&e), "");
            }
            Ok(Event::Text(t)) => {
                if let Some(top) = stack.last_mut() {
                    top.2.push_str(&t.xml10_content());
                }
            }
            Ok(Event::CData(t)) => {
                if let Some(top) = stack.last_mut() {
                    top.2.push_str(&t.xml10_content());
                }
            }
            Ok(Event::GeneralRef(g)) => {
                if let Some(top) = stack.last_mut() {
                    if let Ok(Some(c)) = g.resolve_char_ref() {
                        top.2.push(c);
                    } else {
                        let name = g.xml10_content();
                        top.2.push_str(match name.as_ref() {
                            "amp" => "&",
                            "lt" => "<",
                            "gt" => ">",
                            "quot" => "\"",
                            "apos" => "'",
                            "nbsp" => "\u{a0}",
                            _ => "",
                        });
                    }
                }
            }
            Ok(Event::End(_)) => {
                if let Some((n, a, t)) = stack.pop() {
                    f(&n, &a, t.trim());
                }
            }
            Ok(Event::Eof) | Err(_) => break,
            _ => {}
        }
    }
}

fn attr<'a>(a: &'a [(String, String)], key: &str) -> Option<&'a str> {
    a.iter().find(|(k, _)| k == key || k.rsplit(':').next() == Some(key)).map(|(_, v)| v.as_str())
}

/// Read OPF metadata; extract the cover to `covers_dir/<cover_stem>.<ext>`.
pub fn epub_meta(path: &Path, covers_dir: &Path, cover_stem: &str) -> Option<Meta> {
    let file = std::fs::File::open(path).ok()?;
    let mut z = zip::ZipArchive::new(file).ok()?;
    let container = String::from_utf8(zip_read(&mut z, "META-INF/container.xml", MAX_XML)?).ok()?;
    let mut opf_path = None;
    walk_xml(&container, |n, a, _| {
        if n == "rootfile" && opf_path.is_none() {
            opf_path = attr(a, "full-path").map(str::to_string);
        }
    });
    let opf_path = opf_path?;
    let opf_bytes = zip_read(&mut z, &opf_path, MAX_XML)?;
    let opf = String::from_utf8_lossy(&opf_bytes);
    let base = opf_path.rsplit_once('/').map_or("", |x| x.0).to_string();

    let mut m = Meta::default();
    let mut cover_id = None;
    let mut manifest: Vec<(String, String, String, String)> = Vec::new(); // id, href, media-type, properties
    let mut cal_series_index = None;
    walk_xml(&opf, |n, a, t| match n {
        "title" if m.title.is_none() && !t.is_empty() => m.title = Some(t.to_string()),
        "creator" if !t.trim_matches(&[';', ',', ' '][..]).is_empty() => {
            let t = t.trim_matches(&[';', ',', ' '][..]);
            let role = attr(a, "role").unwrap_or("aut");
            if role == "aut" && !m.authors.iter().any(|x| x == t) {
                m.authors.push(t.to_string())
            }
        }
        "publisher" if m.publisher.is_none() && !t.is_empty() => m.publisher = Some(t.to_string()),
        "date" if m.pubdate.is_none() => m.pubdate = norm_date(t),
        "language" if !t.is_empty() && !m.languages.iter().any(|x| x == t) => m.languages.push(t.to_string()),
        "description" if m.description.is_none() && !t.is_empty() => m.description = Some(t.to_string()),
        "subject" if !t.is_empty() => m.tags.push(t.to_string()),
        "identifier" if !t.is_empty() => {
            let scheme = attr(a, "scheme").map(str::to_lowercase);
            let (k, v) = match t.split_once(':') {
                Some((k, v)) if scheme.is_none() && matches!(k.to_lowercase().as_str(), "isbn" | "doi" | "asin") => (k.to_lowercase(), v.to_string()),
                _ => (scheme.unwrap_or_else(|| "id".into()), t.to_string()),
            };
            if !k.contains("uuid") && !k.contains("calibre") && k != "id" {
                m.identifiers.push((k, v));
            }
        }
        "meta" => {
            let name = attr(a, "name").unwrap_or("");
            let content = attr(a, "content").unwrap_or("");
            match name {
                "cover" => cover_id = Some(content.to_string()),
                "calibre:series" if !content.is_empty() => m.series = Some(content.to_string()),
                "calibre:series_index" => cal_series_index = content.parse().ok(),
                _ => {}
            }
            if attr(a, "property") == Some("belongs-to-collection") && m.series.is_none() && !t.is_empty() {
                m.series = Some(t.to_string());
            }
        }
        "item" => manifest.push((
            attr(a, "id").unwrap_or("").to_string(),
            attr(a, "href").unwrap_or("").to_string(),
            attr(a, "media-type").unwrap_or("").to_string(),
            attr(a, "properties").unwrap_or("").to_string(),
        )),
        _ => {}
    });
    if m.series.is_some() {
        m.series_index = cal_series_index.or(Some(1.0));
    }
    // cover: EPUB3 properties, EPUB2 <meta name=cover>, then a guess by name
    let is_img = |mt: &str| mt.starts_with("image/");
    let item = manifest
        .iter()
        .find(|i| i.3.split_whitespace().any(|p| p == "cover-image"))
        .or_else(|| cover_id.as_ref().and_then(|cid| manifest.iter().find(|i| &i.0 == cid && is_img(&i.2))))
        .or_else(|| manifest.iter().find(|i| is_img(&i.2) && (i.0.to_lowercase().contains("cover") || i.1.to_lowercase().contains("cover"))));
    if let Some((_, href, mt, _)) = item {
        let inner = zip_join(&base, href);
        if let Some(bytes) = zip_read(&mut z, &inner, MAX_COVER) {
            let ext = match mt.as_str() {
                "image/png" => "png",
                "image/gif" => "gif",
                "image/webp" => "webp",
                _ => "jpg",
            };
            let name = format!("{cover_stem}.{ext}");
            let dst = covers_dir.join(&name);
            let tmp = dst.with_extension("tmp");
            if std::fs::write(&tmp, &bytes).is_ok() && std::fs::rename(&tmp, &dst).is_ok() {
                m.cover = Some(name);
            }
        }
    }
    Some(m)
}

// ---------- build ----------

struct Book {
    id: i64,
    files: Vec<FileEntry>,
    primary: usize,
}

fn group(files: Vec<FileEntry>) -> Vec<Book> {
    let mut by: HashMap<String, Vec<FileEntry>> = HashMap::new();
    for f in files {
        let key = f.rel.rsplit_once('.').map_or(f.rel.as_str(), |x| x.0).to_lowercase();
        by.entry(key).or_default().push(f);
    }
    let mut used = std::collections::HashSet::new();
    let mut books: Vec<Book> = by
        .into_iter()
        .map(|(key, mut files)| {
            files.sort_by_key(|f| PRIMARY.iter().position(|p| *p == f.fmt).unwrap_or(99));
            (key, files)
        })
        .collect::<Vec<_>>()
        .into_iter()
        .map(|(key, files)| {
            let mut id = (hash64(&key) & ((1 << 53) - 1)).max(1) as i64;
            while !used.insert(id) {
                id = id % ((1 << 53) - 1) + 1;
            }
            Book { id, files, primary: 0 }
        })
        .collect();
    books.sort_by_key(|b| b.id);
    books
}

/// Scan `root` and build the index. `sidecar` holds covers and the metadata
/// cache; it must not be inside `root`.
pub fn open(root: &Path, sidecar: &Path, extra: Option<Extra>) -> Result<Library> {
    let t0 = Instant::now();
    let root_c = root.canonicalize().with_context(|| format!("{}", root.display()))?;
    if let Ok(sc) = sidecar.canonicalize() {
        anyhow::ensure!(!sc.starts_with(&root_c), "data dir must not be inside the book folder");
    }
    let covers_dir = sidecar.join("covers");
    std::fs::create_dir_all(&covers_dir).with_context(|| format!("{}", covers_dir.display()))?;
    let files = scan(root)?;
    let open_ms = t0.elapsed().as_secs_f64() * 1000.0;
    let books = group(files);

    // metadata, cached by (rel, size, mtime)
    let cache_path = sidecar.join("meta.json");
    let cache: HashMap<String, CacheEntry> =
        std::fs::read(&cache_path).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
    let t_read = Instant::now();
    let metas: Vec<(Meta, bool)> = books
        .par_iter()
        .map(|b| {
            let f = &b.files[b.primary];
            if let Some(c) = cache.get(&f.rel) {
                let cover_ok = c.meta.cover.as_ref().is_none_or(|n| covers_dir.join(n).exists());
                // MOBI/AZW3 had no extractor before (cached as empty): read the header again
                let stale_mobi = c.meta.title.is_none() && is_mobi(&f.fmt);
                if c.size == f.size && c.mtime_ns == f.mtime_ns.to_string() && cover_ok && !stale_mobi {
                    return (c.meta.clone(), false);
                }
            }
            let stem = format!("{:x}-{:x}", b.id, f.mtime_ns as u64 ^ f.size);
            let m = match f.fmt.as_str() {
                "EPUB" | "KEPUB" => epub_meta(&f.abs, &covers_dir, &stem),
                fmt => extra.and_then(|x| x(fmt, &f.abs)),
            };
            (m.unwrap_or_default(), true)
        })
        .collect();
    let read_ms = t_read.elapsed().as_secs_f64() * 1000.0;
    if metas.iter().any(|m| m.1) || cache.len() != books.len() {
        let new: HashMap<&str, CacheEntry> = books
            .iter()
            .zip(&metas)
            .map(|(b, (m, _))| {
                let f = &b.files[b.primary];
                (f.rel.as_str(), CacheEntry { size: f.size, mtime_ns: f.mtime_ns.to_string(), meta: m.clone() })
            })
            .collect();
        let tmp = cache_path.with_extension("tmp");
        if std::fs::write(&tmp, serde_json::to_vec(&new).unwrap_or_default()).is_ok() {
            let _ = std::fs::rename(&tmp, &cache_path);
        }
    }

    let t_asm = Instant::now();
    let n = books.len();
    let mut ids = Vec::with_capacity(n);
    let (mut title, mut sort, mut asort, mut path, mut uuid) =
        (StrCol::default(), StrCol::default(), StrCol::default(), StrCol::default(), StrCol::default());
    let (mut timestamp, mut pubdate, mut last_modified, mut series_index, mut has_cover) =
        (Vec::with_capacity(n), Vec::with_capacity(n), Vec::with_capacity(n), Vec::with_capacity(n), Vec::with_capacity(n));
    let (mut series, mut publisher) = (vec![NONE; n], vec![NONE; n]);
    let mut dicts: [(Dict, HashMap<String, u32>); 5] = Default::default(); // authors, tags, series, publishers, languages
    let mut pairs: [Vec<(u32, u32)>; 3] = Default::default(); // authors, tags, languages
    let mut intern = |k: usize, s: &str| -> u32 {
        let (d, m) = &mut dicts[k];
        if let Some(&i) = m.get(s) {
            return i;
        }
        let i = d.name.len() as u32;
        d.ids.push(i as i64);
        d.name.push(s);
        d.sort.push(&if k == 0 { author_sort(s) } else { s.to_string() });
        m.insert(s.to_string(), i);
        i
    };
    let mut format_names: Vec<String> = Vec::new();
    let mut formats = vec![0u16; n];
    let mut identifiers = Vec::new();
    let mut fd = FolderData { files: Vec::with_capacity(n), comments: Vec::with_capacity(n), dates: Vec::with_capacity(n), covers: Vec::with_capacity(n), primary: Vec::with_capacity(n) };

    for (r, (b, (m, _))) in books.iter().zip(&metas).enumerate() {
        let f = &b.files[b.primary];
        let stem = f.rel.rsplit('/').next().unwrap_or(&f.rel);
        let stem = stem.rsplit_once('.').map_or(stem, |x| x.0);
        let (fn_title, fn_author) = from_filename(stem);
        let meta_title = m.title.clone().filter(|t| !t.trim().is_empty());
        // EPUB metadata is usually curated; PDF/other embedded info is often
        // junk (tool names, ads, "Microsoft Word - x.doc"), while a file name
        // in a hand-kept folder is meaningful: trust it unless it looks generated.
        // MOBI/AZW3 carry the full title in the MOBI header / EXTH 503 (set by the
        // converter); a bare PalmDOC name is the 31-byte PDB name with underscores.
        let trusted = matches!(f.fmt.as_str(), "EPUB" | "KEPUB")
            || is_mobi(&f.fmt) && meta_title.as_deref().is_some_and(|t| !generated_name(t) && !t.contains('_'));
        let (t, mut authors) = if trusted {
            (meta_title.unwrap_or(fn_title), m.authors.clone())
        } else if generated_name(&fn_title) {
            (meta_title.unwrap_or(fn_title), fn_author.into_iter().chain(m.authors.clone()).take(4).collect())
        } else {
            let a = if fn_author.is_some() { fn_author.into_iter().collect() } else { m.authors.clone() };
            (fn_title, a)
        };
        authors.retain(|a| !a.trim().is_empty());
        ids.push(b.id);
        title.push(&t);
        sort.push(&title_sort(&t));
        asort.push(&authors.iter().map(|a| author_sort(a)).collect::<Vec<_>>().join(" & "));
        path.push(&f.rel);
        uuid.push(&format!("f{:x}", b.id));
        let newest = b.files.iter().map(|f| f.mtime_ns).max().unwrap_or(0);
        let secs = (newest / 1_000_000_000) as i64;
        let ts = fmt_unix(secs);
        timestamp.push(crate::parse_ts(&ts));
        last_modified.push(crate::parse_ts(&ts));
        let pd = m.pubdate.clone().unwrap_or_default();
        pubdate.push(if pd.is_empty() { i64::MIN } else { crate::parse_ts(&pd) });
        series_index.push(m.series_index.unwrap_or(1.0));
        for a in &authors {
            let i = intern(0, a);
            pairs[0].push((r as u32, i));
        }
        let mut seen = std::collections::HashSet::new();
        for tg in &m.tags {
            if seen.insert(tg.as_str()) {
                let i = intern(1, tg);
                pairs[1].push((r as u32, i));
            }
        }
        if let Some(s) = &m.series {
            series[r] = intern(2, s);
        }
        if let Some(p) = &m.publisher {
            publisher[r] = intern(3, p);
        }
        for l in &m.languages {
            let i = intern(4, l);
            pairs[2].push((r as u32, i));
        }
        for file in &b.files {
            let fi = match format_names.iter().position(|x| *x == file.fmt) {
                Some(i) => i,
                None => {
                    format_names.push(file.fmt.clone());
                    format_names.len() - 1
                }
            };
            if fi < 16 {
                formats[r] |= 1 << fi;
            }
        }
        for (k, v) in &m.identifiers {
            identifiers.push((r as u32, k.clone(), v.clone()));
        }
        // PDFs get a cover rendered lazily by the app into this path.
        let cover = match &m.cover {
            Some(name) => Some(covers_dir.join(name)),
            None if f.fmt == "PDF" => Some(covers_dir.join(format!("{:x}-{:x}-pdf.jpg", b.id, f.mtime_ns as u64 ^ f.size))),
            None => None,
        };
        has_cover.push(cover.is_some());
        fd.covers.push(cover);
        fd.files.push(b.files.iter().map(|f| (f.fmt.clone(), f.abs.clone(), f.size)).collect());
        fd.comments.push(m.description.clone());
        fd.dates.push((ts.clone(), pd, ts));
        fd.primary.push(f.fmt.clone());
    }
    let [(da, _), (dt, _), (ds, _), (dp, _), (dl, _)] = dicts;
    let [pa, pt, pl] = pairs;
    let assemble_ms = t_asm.elapsed().as_secs_f64() * 1000.0;
    let mut lib = Library {
        root: root.to_path_buf(),
        db: PathBuf::new(),
        ids,
        title,
        sort,
        author_sort: asort,
        path,
        uuid,
        timestamp,
        pubdate,
        last_modified,
        series_index,
        has_cover,
        series,
        publisher,
        rating: vec![0; n],
        authors: Links::build(n, &pa),
        tags: Links::build(n, &pt),
        languages: Links::build(n, &pl),
        formats,
        format_names,
        identifiers,
        dict_authors: da,
        dict_tags: dt,
        dict_series: ds,
        dict_publishers: dp,
        dict_languages: dl,
        custom: Vec::new(),
        haystack: StrCol::default(),
        pinyin: Default::default(),
        timings: LoadTimings::default(),
        folder: Some(fd),
    };
    let t_h = Instant::now();
    lib.build_haystack();
    let ms = |t: Instant| t.elapsed().as_secs_f64() * 1000.0;
    lib.timings = LoadTimings { open_ms, prefetch_ms: 0.0, read_ms, assemble_ms, haystack_ms: ms(t_h), total_ms: ms(t0), per_query_ms: vec![] };
    Ok(lib)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dates() {
        assert_eq!(fmt_unix(0), "1970-01-01 00:00:00+00:00");
        assert_eq!(fmt_unix(1_700_000_000), "2023-11-14 22:13:20+00:00");
        assert_eq!(norm_date("2019").as_deref(), Some("2019-01-01 00:00:00+00:00"));
        assert_eq!(norm_date("2019-05-07T00:00:00Z").as_deref(), Some("2019-05-07 00:00:00+00:00"));
        assert_eq!(norm_date("D:20200102030405").as_deref(), Some("2020-01-02 00:00:00+00:00"));
        assert_eq!(norm_date("unknown"), None);
    }

    #[test]
    fn names() {
        assert_eq!(from_filename("Naven (Gregory Bateson)"), ("Naven".into(), Some("Gregory Bateson".into())));
        assert_eq!(from_filename("Sovereign Individual V2"), ("Sovereign Individual V2".into(), None));
        assert_eq!(from_filename("Physics (2nd edition)").1, None);
        assert_eq!(from_filename("Dune - Frank Herbert").1.as_deref(), Some("Frank Herbert"));
        assert_eq!(author_sort("Gregory Bateson"), "Bateson, Gregory");
        assert_eq!(author_sort("刘慈欣"), "刘慈欣");
        assert_eq!(title_sort("The Book of Elon"), "Book of Elon, The");
        assert!(generated_name("scan0001") && generated_name("3f2a9c1e-77ab") && generated_name("document (3)"));
        assert!(!generated_name("Sovereign Individual V2") && !generated_name("李志自传") && !generated_name("Naven"));
    }

    #[test]
    fn zip_paths() {
        assert_eq!(zip_join("OEBPS", "images/cover%20a.jpg"), "OEBPS/images/cover a.jpg");
        assert_eq!(zip_join("OEBPS/text", "../img/c.jpg#x"), "OEBPS/img/c.jpg");
        assert_eq!(zip_join("", "c.jpg"), "c.jpg");
    }

    #[test]
    fn folder_library_readonly() {
        use std::io::Write;
        let root = tempfile::tempdir().unwrap();
        let side = tempfile::tempdir().unwrap();
        // a minimal EPUB with metadata + cover, a PDF-named file and a same-stem pair
        let mk_epub = |p: &Path| {
            let f = std::fs::File::create(p).unwrap();
            let mut z = zip::ZipWriter::new(f);
            let o = zip::write::SimpleFileOptions::default();
            z.start_file("mimetype", o).unwrap();
            z.write_all(b"application/epub+zip").unwrap();
            z.start_file("META-INF/container.xml", o).unwrap();
            z.write_all(br#"<?xml version="1.0"?><container xmlns="urn:oasis:names:tc:opendocument:xmlns:container"><rootfiles><rootfile full-path="OEBPS/content.opf" media-type="application/oebps-package+xml"/></rootfiles></container>"#).unwrap();
            z.start_file("OEBPS/content.opf", o).unwrap();
            z.write_all(r#"<?xml version="1.0"?><package xmlns="http://www.idpf.org/2007/opf" version="2.0"><metadata xmlns:dc="http://purl.org/dc/elements/1.1/" xmlns:opf="http://www.idpf.org/2007/opf"><dc:title>三体 &amp; More</dc:title><dc:creator opf:role="aut">刘慈欣</dc:creator><dc:creator opf:role="trl">Ken Liu</dc:creator><dc:date>2008-01</dc:date><dc:language>zh</dc:language><dc:subject>科幻</dc:subject><dc:identifier opf:scheme="ISBN">9787536692930</dc:identifier><meta name="cover" content="cov"/><meta name="calibre:series" content="地球往事"/><meta name="calibre:series_index" content="1"/></metadata><manifest><item id="cov" href="img/c%20v.jpg" media-type="image/jpeg"/></manifest></package>"#.as_bytes()).unwrap();
            z.start_file("OEBPS/img/c v.jpg", o).unwrap();
            z.write_all(b"\xff\xd8fakejpeg").unwrap();
            z.finish().unwrap();
        };
        std::fs::create_dir(root.path().join("sub")).unwrap();
        mk_epub(&root.path().join("sub/santi.epub"));
        std::fs::write(root.path().join("sub/santi.pdf"), b"%PDF-1.4").unwrap();
        std::fs::write(root.path().join("Naven (Gregory Bateson).pdf"), b"%PDF-1.4").unwrap();
        std::fs::write(root.path().join("notes.docx"), b"x").unwrap();
        std::fs::write(root.path().join(".hidden.epub"), b"x").unwrap();
        let before = snapshot(root.path());

        let lib = open(root.path(), side.path(), None).unwrap();
        assert_eq!(lib.len(), 2);
        let r = lib.title.iter_find("三体 & More").expect("epub title");
        assert_eq!(lib.authors.of(r).len(), 1);
        assert_eq!(lib.dict_authors.name.get(lib.authors.of(r)[0] as usize), "刘慈欣");
        assert_eq!(lib.dict_series.name.get(lib.series[r] as usize), "地球往事");
        assert_eq!(lib.format_files(r).unwrap().iter().map(|f| f.0.as_str()).collect::<Vec<_>>(), ["EPUB", "PDF"]);
        let cover = lib.cover_path(r).unwrap();
        assert!(cover.starts_with(side.path()) && cover.exists());
        assert_eq!(lib.raw_dates(r).unwrap().1, "2008-01-01 00:00:00+00:00");
        assert_eq!(lib.identifiers, vec![(r as u32, "isbn".into(), "9787536692930".into())]);
        let n = lib.title.iter_find("Naven").unwrap();
        assert_eq!(lib.dict_authors.name.get(lib.authors.of(n)[0] as usize), "Gregory Bateson");
        assert_eq!(lib.search("bateson"), vec![n as u32]);
        // ids are stable across rescans (and use the cache the second time)
        let lib2 = open(root.path(), side.path(), None).unwrap();
        assert_eq!(lib.ids, lib2.ids);
        assert_eq!(lib2.title.get(r), "三体 & More");
        // nothing inside the folder changed
        assert_eq!(before, snapshot(root.path()));
    }

    /// M0 §4.6: PDFium (190ms dlopen) must stay off the startup path. Opening
    /// a folder library calls the PDF hook only for files not in the cache.
    #[test]
    fn warm_open_skips_pdf_hook() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        let root = tempfile::tempdir().unwrap();
        let side = tempfile::tempdir().unwrap();
        for i in 0..3 {
            std::fs::write(root.path().join(format!("scan {i}.pdf")), b"%PDF-1.4").unwrap();
        }
        let calls = AtomicUsize::new(0);
        let hook = |_: &str, _: &Path| -> Option<Meta> {
            calls.fetch_add(1, Ordering::Relaxed);
            None
        };
        open(root.path(), side.path(), Some(&hook)).unwrap();
        assert_eq!(calls.load(Ordering::Relaxed), 3, "cold scan reads each PDF once");
        open(root.path(), side.path(), Some(&hook)).unwrap();
        assert_eq!(calls.load(Ordering::Relaxed), 3, "warm open must not touch PDFium");
        std::fs::write(root.path().join("new.pdf"), b"%PDF-1.4").unwrap();
        open(root.path(), side.path(), Some(&hook)).unwrap();
        assert_eq!(calls.load(Ordering::Relaxed), 4, "only the new file");
    }

    /// MOBI/AZW3 in a folder: the embedded (MOBI header / EXTH) title wins over
    /// a non-generated file name like `pg11-images-kf8`; a PDB-style name
    /// (underscores) does not. Entries cached before the MOBI hook existed
    /// (no title) are read again.
    #[test]
    fn mobi_title_from_header() {
        let root = tempfile::tempdir().unwrap();
        let side = tempfile::tempdir().unwrap();
        for n in ["pg11-images-kf8.mobi", "pg11.mobi", "Some Title.azw3"] {
            std::fs::write(root.path().join(n), b"BOOKMOBI").unwrap();
        }
        let empty = |_: &str, _: &Path| -> Option<Meta> { None };
        open(root.path(), side.path(), Some(&empty)).unwrap();
        let hook = |_: &str, p: &Path| -> Option<Meta> {
            let n = p.file_name()?.to_str()?;
            let title = if n.starts_with("pg11-") { "Alice's Adventures in Wonderland" } else if n == "pg11.mobi" { "Alice_s_Adventures" } else { "Embedded" };
            Some(Meta { title: Some(title.into()), authors: vec!["Lewis Carroll".into()], ..Default::default() })
        };
        let lib = open(root.path(), side.path(), Some(&hook)).unwrap();
        let titles: Vec<String> = (0..lib.len()).map(|r| lib.title.get(r).to_string()).collect();
        assert!(titles.iter().any(|t| t == "Alice's Adventures in Wonderland"), "{titles:?}");
        assert!(titles.iter().any(|t| t == "Alice_s_Adventures"), "generated file name: the embedded name is still better {titles:?}");
        assert!(titles.iter().any(|t| t == "Embedded"), "{titles:?}");
    }

    fn snapshot(p: &Path) -> Vec<(String, Vec<u8>)> {
        let mut v = Vec::new();
        let mut st = vec![p.to_path_buf()];
        while let Some(d) = st.pop() {
            for e in std::fs::read_dir(&d).unwrap().flatten() {
                if e.file_type().unwrap().is_dir() {
                    st.push(e.path());
                } else {
                    v.push((e.path().to_string_lossy().into_owned(), std::fs::read(e.path()).unwrap()));
                }
            }
        }
        v.sort();
        v
    }

    trait Find {
        fn iter_find(&self, s: &str) -> Option<usize>;
    }
    impl Find for StrCol {
        fn iter_find(&self, s: &str) -> Option<usize> {
            (0..self.len()).find(|&i| self.get(i) == s)
        }
    }
}
