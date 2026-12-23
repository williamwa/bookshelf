//! E-readers connected as USB mass storage (F-301 Kobo, F-303 Kindle USB, F-307 device page).
//!
//! * [`scan`] — cheap detection of mounted readers: one `read_dir` of the mount
//!   folders (macOS `/Volumes`, Linux `/media/$USER`, `/run/media/$USER`, Windows
//!   drive letters) and a few `stat`s per volume. No deep walk, no writes.
//! * [`list_books`] — books on a device: a walk of the book folders plus, for Kobo,
//!   the `content` table of `.kobo/KoboReader.sqlite` (read from a temp copy).
//! * [`send_file`] / [`delete_book`] — the only two operations that write to a device.
//!   Sending copies to a hidden temp name next to the target and renames; no sidecars.
//! * [`kobo`] — reading progress and highlights from the Kobo database.
//! * [`kindle`] — `documents/My Clippings.txt` parser (many locales, lenient).
//! * [`eject()`] — unmount / eject a reader so it can be unplugged (macOS, Linux, Windows).
//! * [`Matcher`] — maps a device book back to a library book (uuid → ISBN → title + author).
//!
//! Kindle over MTP (2024+ models, F-304) is not supported: those devices are not
//! mounted as a file system. [`scan`] still recognises them on every OS from the
//! USB bus ([`mtp`], [`usb`]: vendor 0x1949 with an MTP interface) and reports them
//! as `Kind::Mtp`, `supported: false`, so the UI can point to Send to Kindle.

mod eject;
pub mod kindle;
pub mod kobo;
pub mod kobo_loc;
mod matcher;
pub mod mtp;
pub mod usb;

pub use eject::{eject, EjectError};
pub use matcher::{LibBook, Matcher};

use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::io::Read;
use std::path::{Component, Path, PathBuf};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    Kobo,
    Kindle,
    /// Kindle (or other) over MTP: seen, not supported (F-304).
    Mtp,
}

/// A connected reader.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Device {
    /// Stable id: `kobo-<serial>` when the serial is known, else `<kind>-<hash of mount path>`.
    pub id: String,
    pub kind: Kind,
    /// Display name (model when known).
    pub name: String,
    pub model: Option<String>,
    pub serial: Option<String>,
    pub firmware: Option<String>,
    /// Mount point.
    pub root: PathBuf,
    pub free: Option<u64>,
    pub total: Option<u64>,
    /// Shelfmere can send/list/import (false for MTP).
    pub supported: bool,
    /// Formats the device reads natively, preferred first.
    pub formats: Vec<String>,
}

/// FNV-1a 64: stable across Rust versions (ids that end up in stored data).
pub fn fnv64(s: &str) -> u64 {
    let mut h: u64 = 0xcbf29ce484222325;
    for b in s.as_bytes() {
        h ^= *b as u64;
        h = h.wrapping_mul(0x100000001b3);
    }
    h
}

// ---------------------------------------------------------------- detection

/// Folders that may be the mount point of a reader. One `read_dir` per
/// mount folder; nothing below the mount points is touched.
pub fn mount_candidates() -> Vec<PathBuf> {
    let mut v = Vec::new();
    fn add_children(v: &mut Vec<PathBuf>, d: &Path) {
        if let Ok(rd) = std::fs::read_dir(d) {
            for e in rd.flatten() {
                v.push(e.path());
            }
        }
    }
    #[cfg(target_os = "macos")]
    add_children(&mut v, Path::new("/Volumes"));
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        let user = std::env::var("USER").unwrap_or_default();
        if !user.is_empty() {
            add_children(&mut v, &Path::new("/media").join(&user));
            add_children(&mut v, &Path::new("/run/media").join(&user));
        }
        // some distros mount straight under /media
        add_children(&mut v, Path::new("/media"));
    }
    #[cfg(windows)]
    {
        let mask = unsafe { win::GetLogicalDrives() };
        // skip A:/B: (floppy probes can block) and C:
        for i in 3..26u32 {
            if mask & (1 << i) != 0 {
                v.push(PathBuf::from(format!("{}:\\", (b'A' + i as u8) as char)));
            }
        }
    }
    // tests / invisible screenshots: extra folders whose children are treated like mount points
    if let Some(extra) = std::env::var_os("BS_DEVICE_DIRS") {
        for d in std::env::split_paths(&extra) {
            add_children(&mut v, &d);
        }
    }
    v.sort();
    v.dedup();
    v
}

/// Detect readers: mounted volumes, then Kindles on the USB bus over MTP (unsupported, F-304).
pub fn scan() -> Vec<Device> {
    let mut v: Vec<Device> = mount_candidates().iter().filter_map(|p| probe(p)).collect();
    let kindles = v.iter().filter(|d| d.kind == Kind::Kindle).count();
    v.extend(mtp::scan(kindles));
    v
}

/// Is `root` the mount point of a supported reader? A few `stat`s and at most
/// two small file reads; never writes.
pub fn probe(root: &Path) -> Option<Device> {
    let kobo = root.join(".kobo");
    if kobo.is_dir() && (kobo.join("KoboReader.sqlite").is_file() || kobo.join("version").is_file()) {
        let v = std::fs::read_to_string(kobo.join("version")).ok().map(|s| kobo::parse_version(&s)).unwrap_or_default();
        let (free, total) = disk_space(root);
        let model = v.model.clone();
        return Some(Device {
            id: match &v.serial {
                Some(s) => format!("kobo-{s}"),
                None => format!("kobo-{:012x}", fnv64(&root.to_string_lossy()) & 0xffff_ffff_ffff),
            },
            kind: Kind::Kobo,
            name: model.clone().unwrap_or_else(|| "Kobo eReader".into()),
            model,
            serial: v.serial,
            firmware: v.firmware,
            root: root.to_path_buf(),
            free,
            total,
            supported: true,
            formats: ["KEPUB", "EPUB", "PDF", "CBZ", "TXT"].map(String::from).to_vec(),
        });
    }
    let (sys, docs) = (root.join("system"), root.join("documents"));
    if sys.is_dir() && docs.is_dir() && (sys.join("version.txt").is_file() || docs.join("My Clippings.txt").is_file()) {
        let fw = read_small(&sys.join("version.txt"), 4096).map(|s| kindle::parse_version(&s)).unwrap_or_default();
        let (free, total) = disk_space(root);
        return Some(Device {
            id: format!("kindle-{:012x}", fnv64(&root.to_string_lossy()) & 0xffff_ffff_ffff),
            kind: Kind::Kindle,
            name: "Kindle".into(),
            model: None,
            serial: None,
            firmware: fw,
            root: root.to_path_buf(),
            free,
            total,
            supported: true,
            formats: ["AZW3", "MOBI", "AZW", "PDF", "TXT"].map(String::from).to_vec(),
        });
    }
    None
}

fn read_small(p: &Path, max: u64) -> Option<String> {
    let mut s = Vec::new();
    std::fs::File::open(p).ok()?.take(max).read_to_end(&mut s).ok()?;
    Some(String::from_utf8_lossy(&s).into_owned())
}

/// (free, total) bytes of the volume holding `p`.
pub fn disk_space(p: &Path) -> (Option<u64>, Option<u64>) {
    #[cfg(unix)]
    {
        use std::os::unix::ffi::OsStrExt;
        let Ok(c) = std::ffi::CString::new(p.as_os_str().as_bytes()) else { return (None, None) };
        let mut s: libc::statvfs = unsafe { std::mem::zeroed() };
        if unsafe { libc::statvfs(c.as_ptr(), &mut s) } != 0 {
            return (None, None);
        }
        #[allow(clippy::unnecessary_cast)]
        (Some(s.f_bavail as u64 * s.f_frsize as u64), Some(s.f_blocks as u64 * s.f_frsize as u64))
    }
    #[cfg(windows)]
    {
        use std::os::windows::ffi::OsStrExt;
        let w: Vec<u16> = p.as_os_str().encode_wide().chain(Some(0)).collect();
        let (mut free, mut total, mut tfree) = (0u64, 0u64, 0u64);
        if unsafe { win::GetDiskFreeSpaceExW(w.as_ptr(), &mut free, &mut total, &mut tfree) } == 0 {
            return (None, None);
        }
        (Some(free), Some(total))
    }
    #[cfg(not(any(unix, windows)))]
    {
        let _ = p;
        (None, None)
    }
}

#[cfg(windows)]
mod win {
    #[link(name = "kernel32")]
    extern "system" {
        pub fn GetLogicalDrives() -> u32;
        pub fn GetDiskFreeSpaceExW(dir: *const u16, free_to_caller: *mut u64, total: *mut u64, total_free: *mut u64) -> i32;
    }
}

/// Calibre's `ebook-convert` if installed (F-305 owns conversion; devices only
/// need it for EPUB → AZW3 when sending to a Kindle over USB).
pub fn find_ebook_convert() -> Option<PathBuf> {
    let exe = if cfg!(windows) { "ebook-convert.exe" } else { "ebook-convert" };
    if let Some(path) = std::env::var_os("PATH") {
        for d in std::env::split_paths(&path) {
            let p = d.join(exe);
            if p.is_file() {
                return Some(p);
            }
        }
    }
    let home = std::env::var_os("HOME").map(PathBuf::from).unwrap_or_default();
    let fixed = [
        PathBuf::from("/Applications/calibre.app/Contents/MacOS/ebook-convert"),
        home.join("Applications/calibre.app/Contents/MacOS/ebook-convert"),
        PathBuf::from(r"C:\Program Files\Calibre2\ebook-convert.exe"),
        PathBuf::from(r"C:\Program Files (x86)\Calibre2\ebook-convert.exe"),
        PathBuf::from("/opt/calibre/ebook-convert"),
        PathBuf::from("/usr/bin/ebook-convert"),
    ];
    fixed.into_iter().find(|p| p.is_file())
}

// ---------------------------------------------------------------- books on a device

/// A book on a device.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct DeviceBook {
    /// Path relative to the device root (`/`-separated); empty for Kobo store books (no file we can see).
    pub path: String,
    /// Kobo `content.ContentID` (books the device has indexed).
    pub content_id: Option<String>,
    pub title: String,
    pub authors: Vec<String>,
    /// Upper-case format ("KEPUB" for `.kepub.epub`).
    pub fmt: String,
    pub size: u64,
    /// Kobo `___PercentRead` (0–100).
    pub progress: Option<f64>,
    /// Kobo `ReadStatus`: 0 unread, 1 reading, 2 finished.
    pub read_status: Option<i64>,
    /// Kobo `DateLastRead` (as stored, ISO-like).
    pub last_read: Option<String>,
    /// Kobo store purchase (kept by the Kobo, no deletable file).
    pub store: bool,
    /// Identifiers found in the file (EPUB `dc:identifier` values, ISBN from metadata).
    pub idents: Vec<String>,
    pub isbn: Option<String>,
}

/// Book file extensions we list / may delete (lower case; `kepub.epub` is checked separately).
const BOOK_EXT: &[&str] = &["epub", "pdf", "cbz", "cbr", "txt", "mobi", "azw", "azw3", "azw4", "prc", "kfx", "fb2", "rtf", "html", "htm", "docx"];

/// Format of a book file name, or None if it is not a book.
pub fn format_of(name: &str) -> Option<String> {
    let l = name.to_lowercase();
    if l.ends_with(".kepub.epub") || l.ends_with(".kepub") {
        return Some("KEPUB".into());
    }
    let ext = l.rsplit_once('.')?.1;
    BOOK_EXT.contains(&ext).then(|| ext.to_uppercase())
}

/// Files the device itself keeps among the books (never listed, never deleted).
fn is_device_file(name: &str) -> bool {
    let l = name.to_lowercase();
    l == "my clippings.txt" || l.starts_with("my clippings")
}

/// Metadata read from a book file on a device, cached by (size, mtime).
#[derive(Debug, Clone, Default)]
pub struct FileMeta {
    pub title: String,
    pub authors: Vec<String>,
    pub idents: Vec<String>,
    pub isbn: Option<String>,
}

#[derive(Default)]
pub struct MetaCache {
    m: HashMap<PathBuf, (u64, i64, FileMeta)>,
}

impl MetaCache {
    fn get(&mut self, p: &Path, fmt: &str, size: u64, mtime: i64) -> FileMeta {
        if let Some((s, t, m)) = self.m.get(p) {
            if *s == size && *t == mtime {
                return m.clone();
            }
        }
        let m = file_meta(p, fmt);
        self.m.insert(p.to_path_buf(), (size, mtime, m.clone()));
        m
    }
}

fn file_meta(p: &Path, fmt: &str) -> FileMeta {
    let efmt = if fmt == "KEPUB" { "EPUB" } else { fmt };
    let name = p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let stem = name.strip_suffix(".kepub.epub").map(String::from).unwrap_or_else(|| p.file_stem().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default());
    let raw = bs_library::extract::extract(efmt, p);
    // our own naming ("Title - Author", see target_rel) wins over the generic filename guess
    let ours = raw.title.is_none().then(|| stem.rsplit_once(" - ")).flatten().map(|(t, a)| (t.trim().to_string(), a.trim().trim_end_matches(" et al").to_string()));
    let mut m = bs_library::extract::finalize(efmt, &stem, raw);
    if let Some((t, a)) = ours.filter(|(t, a)| !t.is_empty() && !a.is_empty()) {
        m.title = Some(t);
        m.authors = vec![a];
    }
    let isbn = m.identifiers.iter().find(|x| x.0 == "isbn").map(|x| x.1.clone());
    let idents = if efmt == "EPUB" { epub_identifiers(p) } else { vec![] };
    FileMeta { title: m.title.unwrap_or(stem), authors: m.authors, idents, isbn }
}

/// All `dc:identifier` values of an EPUB (raw, `urn:uuid:` stripped). The
/// library's extractor keeps only well-known schemes; matching a sent book
/// back needs the uuid identifier too.
pub fn epub_identifiers(p: &Path) -> Vec<String> {
    let inner = || -> Option<Vec<String>> {
        let mut z = zip::ZipArchive::new(std::fs::File::open(p).ok()?).ok()?;
        let mut container = String::new();
        z.by_name("META-INF/container.xml").ok()?.take(1 << 20).read_to_string(&mut container).ok()?;
        let i = container.find("full-path=")? + 10;
        let q = container[i..].chars().next()?;
        let rest = &container[i + 1..];
        let opf_path = &rest[..rest.find(q)?];
        let mut opf = String::new();
        z.by_name(opf_path).ok()?.take(8 << 20).read_to_string(&mut opf).ok()?;
        let mut out = Vec::new();
        let mut s = opf.as_str();
        while let Some(i) = s.find("identifier") {
            // an opening tag `<dc:identifier …>` / `<identifier …>`
            let before = &s[..i];
            s = &s[i + 10..];
            if !(before.ends_with('<') || before.ends_with(":")) || before.ends_with("</") || before.ends_with("/dc:") {
                continue;
            }
            let Some(gt) = s.find('>') else { break };
            if s[..gt].ends_with('/') {
                continue;
            }
            let body = &s[gt + 1..];
            let Some(lt) = body.find('<') else { break };
            let v = body[..lt].trim();
            let v = v.strip_prefix("urn:uuid:").unwrap_or(v);
            if !v.is_empty() {
                out.push(xml_unescape(v));
            }
        }
        Some(out)
    };
    inner().unwrap_or_default()
}

fn xml_unescape(s: &str) -> String {
    s.replace("&lt;", "<").replace("&gt;", ">").replace("&quot;", "\"").replace("&apos;", "'").replace("&amp;", "&")
}

/// Folders of a device that hold books, relative to the root.
fn book_dirs(d: &Device) -> Vec<PathBuf> {
    match d.kind {
        Kind::Kindle => vec![d.root.join("documents")],
        Kind::Kobo => vec![d.root.clone()],
        Kind::Mtp => vec![],
    }
}

const MAX_FILES: usize = 50_000;
const MAX_DEPTH: usize = 8;

/// Book files under `dir` (skips hidden folders and Kindle `.sdr` sidecar folders).
fn walk(dir: &Path, depth: usize, out: &mut Vec<(PathBuf, std::fs::Metadata)>) {
    if depth > MAX_DEPTH || out.len() >= MAX_FILES {
        return;
    }
    let Ok(rd) = std::fs::read_dir(dir) else { return };
    for e in rd.flatten() {
        let name = e.file_name().to_string_lossy().into_owned();
        if name.starts_with('.') {
            continue;
        }
        let Ok(ft) = e.file_type() else { continue };
        if ft.is_dir() {
            let l = name.to_lowercase();
            if l.ends_with(".sdr") || (depth == 0 && matches!(l.as_str(), "system" | "$recycle.bin" | "system volume information")) {
                continue;
            }
            walk(&e.path(), depth + 1, out);
        } else if ft.is_file() && format_of(&name).is_some() && !is_device_file(&name) {
            if let Ok(md) = e.metadata() {
                out.push((e.path(), md));
            }
        }
    }
}

fn rel_of(root: &Path, p: &Path) -> String {
    p.strip_prefix(root).unwrap_or(p).components().map(|c| c.as_os_str().to_string_lossy().into_owned()).collect::<Vec<_>>().join("/")
}

fn mtime(md: &std::fs::Metadata) -> i64 {
    md.modified().ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map_or(0, |d| d.as_secs() as i64)
}

/// Books on a device: files plus (Kobo) the device's own book table, which
/// also has reading progress and the store purchases.
pub fn list_books(d: &Device, cache: &mut MetaCache) -> Result<Vec<DeviceBook>> {
    if !d.supported {
        return Ok(vec![]);
    }
    let mut files = Vec::new();
    for dir in book_dirs(d) {
        walk(&dir, 0, &mut files);
    }
    let kobo_rows = if d.kind == Kind::Kobo && d.root.join(".kobo/KoboReader.sqlite").is_file() {
        kobo::read_db(&d.root).map(|db| db.books).unwrap_or_else(|e| {
            eprintln!("[device] {}: {e:#}", d.root.display());
            vec![]
        })
    } else {
        vec![]
    };
    let by_path: HashMap<String, &kobo::KoboBook> = kobo_rows.iter().filter_map(|b| kobo::content_path(&b.content_id).map(|p| (p, b))).collect();
    let mut out = Vec::with_capacity(files.len());
    let mut seen = std::collections::HashSet::new();
    for (p, md) in files {
        let rel = rel_of(&d.root, &p);
        let name = p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let fmt = format_of(&name).unwrap_or_default();
        let k = by_path.get(&rel).copied();
        let fm = cache.get(&p, &fmt, md.len(), mtime(&md));
        let (title, authors) = match k {
            // the Kobo DB wins, but an empty Attribution (sideloaded oddities) falls back to the file's authors
            Some(k) if !k.title.is_empty() => (k.title.clone(), Some(kobo::split_authors(&k.attribution)).filter(|a| !a.is_empty()).unwrap_or(fm.authors)),
            _ => (fm.title, fm.authors),
        };
        seen.insert(rel.clone());
        out.push(DeviceBook {
            path: rel,
            content_id: k.map(|k| k.content_id.clone()),
            title,
            authors,
            fmt,
            size: md.len(),
            progress: k.map(|k| k.percent),
            read_status: k.map(|k| k.read_status),
            last_read: k.and_then(|k| k.last_read.clone()),
            store: false,
            idents: fm.idents,
            isbn: fm.isbn,
        });
    }
    for k in &kobo_rows {
        match kobo::content_path(&k.content_id) {
            Some(p) if seen.contains(&p) => continue,
            // indexed by the device but deleted since (or on an SD card): not listed
            Some(_) => continue,
            None => {}
        }
        // store book (ContentID is a uuid; the file lives in .kobo/kepub/)
        out.push(DeviceBook {
            path: String::new(),
            content_id: Some(k.content_id.clone()),
            title: k.title.clone(),
            authors: kobo::split_authors(&k.attribution),
            fmt: "KEPUB".into(),
            size: k.size.unwrap_or(0).max(0) as u64,
            progress: Some(k.percent),
            read_status: Some(k.read_status),
            last_read: k.last_read.clone(),
            store: true,
            ..Default::default()
        });
    }
    out.sort_by(|a, b| a.title.to_lowercase().cmp(&b.title.to_lowercase()).then(a.path.cmp(&b.path)));
    Ok(out)
}

// ---------------------------------------------------------------- send / delete

/// A file name safe on FAT32/exFAT/NTFS: no reserved characters, no control
/// characters, no trailing dot/space, at most `max` chars.
pub fn safe_name(s: &str, max: usize) -> String {
    let mut out: String = s
        .chars()
        .map(|c| if c.is_control() || matches!(c, '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*') { '_' } else { c })
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    if out.chars().count() > max {
        out = out.chars().take(max).collect();
    }
    let out = out.trim_end_matches(['.', ' ']).trim_start_matches(['.', ' ']).to_string();
    let reserved = ["CON", "PRN", "AUX", "NUL", "COM1", "COM2", "COM3", "COM4", "LPT1", "LPT2", "LPT3"];
    if out.is_empty() || reserved.contains(&out.to_uppercase().as_str()) {
        format!("_{out}")
    } else {
        out
    }
}

/// Folder for books on a Kobo.
const KOBO_DIR: &str = "Shelfmere";
/// … and its name before the app was renamed (2026-12).
const KOBO_DIR_OLD: &str = "Bookshelf";

/// The folder of a device that sent books go into. A Kobo that already has our old
/// `Bookshelf` folder keeps it: a Kobo knows a book by its path, so sending it to a new
/// folder would leave two copies and lose the reading progress on the device.
pub fn send_dir(d: &Device) -> &'static str {
    match d.kind {
        Kind::Kindle => "documents",
        _ if d.root.join(KOBO_DIR_OLD).is_dir() => KOBO_DIR_OLD,
        _ => KOBO_DIR,
    }
}

/// Where a book is put on a device (relative path): `<dir>/<Title> - <Author>.<ext>`,
/// `dir` from [`send_dir`]. Stable: the same book gets the
/// same name, so sending again replaces it. `taken(rel)` says whether a path
/// already holds a *different* book (then a short id is added).
pub fn target_rel(dir: &str, title: &str, authors: &[String], ext: &str, uuid: &str, taken: impl Fn(&str) -> bool) -> String {
    let a = authors.first().map(|a| if authors.len() > 1 { format!("{a} et al") } else { a.clone() }).unwrap_or_default();
    let base = if a.is_empty() { title.to_string() } else { format!("{title} - {a}") };
    let base = safe_name(&base, 100);
    let rel = format!("{dir}/{base}.{ext}");
    if !taken(&rel) {
        return rel;
    }
    let short: String = uuid.chars().filter(|c| c.is_ascii_alphanumeric()).take(8).collect();
    format!("{dir}/{base} ({short}).{ext}")
}

/// How a library book goes to a device.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SendPlan {
    /// Copy this library format as is.
    Copy(String),
    /// EPUB → `bs_epubout::prepare(kepub)` → `.kepub.epub` (Kobo).
    Kepub,
    /// EPUB → `bs_epubout::prepare` → `ebook-convert` → AZW3 (Kindle).
    ConvertAzw3,
    /// Kindle, only EPUB in the library, no `ebook-convert` found.
    NeedsConverter,
    /// No format the device can read.
    Unsupported,
}

/// Pick the library format to send. `fmts`: the book's formats (upper case).
pub fn plan_send(kind: Kind, fmts: &[String], has_converter: bool) -> SendPlan {
    let has = |f: &str| fmts.iter().any(|x| x == f);
    let first = |order: &[&str]| order.iter().find(|f| has(f)).map(|f| SendPlan::Copy(f.to_string()));
    match kind {
        Kind::Kobo => {
            if has("KEPUB") {
                SendPlan::Copy("KEPUB".into())
            } else if has("EPUB") {
                SendPlan::Kepub
            } else {
                first(&["PDF", "CBZ", "CBR", "MOBI", "TXT", "RTF", "HTML"]).unwrap_or(SendPlan::Unsupported)
            }
        }
        Kind::Kindle => {
            if let Some(p) = first(&["AZW3", "AZW", "MOBI"]) {
                return p;
            }
            let epub = has("EPUB") || has("KEPUB");
            if epub && has_converter {
                return SendPlan::ConvertAzw3;
            }
            first(&["PDF", "TXT"]).unwrap_or(if epub { SendPlan::NeedsConverter } else { SendPlan::Unsupported })
        }
        Kind::Mtp => SendPlan::Unsupported,
    }
}

/// Resolve a device-relative path, refusing anything that could leave the
/// device root or touch the device's own folders.
pub fn device_path(d: &Device, rel: &str) -> Result<PathBuf> {
    let p = Path::new(rel);
    if rel.is_empty() || p.is_absolute() || p.components().any(|c| !matches!(c, Component::Normal(_))) {
        bail!("bad device path: {rel}");
    }
    let first = p.components().next().map(|c| c.as_os_str().to_string_lossy().to_lowercase()).unwrap_or_default();
    if first.starts_with('.') || first == "system" {
        bail!("refused: {rel} is a device system folder");
    }
    Ok(d.root.join(p))
}

/// Copy `src` (a local file) to `rel` on the device: to a hidden temp name in
/// the target folder first, then renamed over any older copy. Returns bytes copied.
pub fn send_file(d: &Device, src: &Path, rel: &str) -> Result<u64> {
    if !d.supported {
        bail!("device not supported");
    }
    if !d.root.is_dir() {
        bail!("{} is not connected", d.name);
    }
    let dst = device_path(d, rel)?;
    let size = std::fs::metadata(src).with_context(|| src.display().to_string())?.len();
    let old = std::fs::metadata(&dst).map(|m| m.len()).unwrap_or(0);
    if let (Some(free), _) = disk_space(&d.root) {
        if free + old < size + (1 << 20) {
            bail!("NO_SPACE");
        }
    }
    let dir = dst.parent().context("no parent")?;
    std::fs::create_dir_all(dir).with_context(|| dir.display().to_string())?;
    let tmp = dir.join(format!(".{}.bs-part", dst.file_name().unwrap().to_string_lossy()));
    let r = (|| -> Result<u64> {
        let n = std::fs::copy(src, &tmp)?;
        // write access: Windows' FlushFileBuffers refuses a read-only handle (os error 5)
        std::fs::OpenOptions::new().write(true).open(&tmp)?.sync_all()?;
        std::fs::rename(&tmp, &dst)?;
        Ok(n)
    })();
    if r.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    r.with_context(|| format!("{} → {}", src.display(), dst.display()))
}

/// Delete a book file from a device (and, on a Kindle, the device's own
/// `<name>.sdr` folder of that book). Only book files can be deleted.
pub fn delete_book(d: &Device, rel: &str) -> Result<()> {
    if !d.supported {
        bail!("device not supported");
    }
    let p = device_path(d, rel)?;
    let name = p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    if format_of(&name).is_none() || is_device_file(&name) {
        bail!("refused: {rel} is not a book file");
    }
    let md = std::fs::symlink_metadata(&p).with_context(|| rel.to_string())?;
    if !md.is_file() {
        bail!("refused: {rel} is not a file");
    }
    std::fs::remove_file(&p).with_context(|| rel.to_string())?;
    if d.kind == Kind::Kindle {
        let stem = name.rsplit_once('.').map_or(name.as_str(), |x| x.0);
        let sdr = p.with_file_name(format!("{stem}.sdr"));
        if sdr.is_dir() && !std::fs::symlink_metadata(&sdr).map(|m| m.file_type().is_symlink()).unwrap_or(true) {
            let _ = std::fs::remove_dir_all(&sdr);
        }
    }
    Ok(())
}

#[cfg(test)]
mod plan_tests {
    use super::*;

    #[test]
    fn plans() {
        let f = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert_eq!(plan_send(Kind::Kobo, &f(&["PDF", "EPUB"]), false), SendPlan::Kepub);
        assert_eq!(plan_send(Kind::Kobo, &f(&["PDF", "MOBI"]), false), SendPlan::Copy("PDF".into()));
        assert_eq!(plan_send(Kind::Kobo, &f(&["AZW3"]), true), SendPlan::Unsupported);
        assert_eq!(plan_send(Kind::Kindle, &f(&["EPUB", "MOBI", "AZW3"]), true), SendPlan::Copy("AZW3".into()));
        assert_eq!(plan_send(Kind::Kindle, &f(&["EPUB", "PDF"]), true), SendPlan::ConvertAzw3);
        assert_eq!(plan_send(Kind::Kindle, &f(&["EPUB", "PDF"]), false), SendPlan::Copy("PDF".into()));
        assert_eq!(plan_send(Kind::Kindle, &f(&["EPUB"]), false), SendPlan::NeedsConverter);
        assert_eq!(plan_send(Kind::Kindle, &f(&["CBZ"]), false), SendPlan::Unsupported);
        assert_eq!(plan_send(Kind::Mtp, &f(&["PDF"]), true), SendPlan::Unsupported);
    }
}

#[cfg(test)]
pub(crate) mod testutil {
    use std::path::Path;

    pub fn kobo_tree(root: &Path) {
        std::fs::create_dir_all(root.join(".kobo")).unwrap();
        std::fs::write(root.join(".kobo/version"), "N418310012345,4.1.15,4.38.21908,4.1.15,4.1.15,00000000-0000-0000-0000-000000000387\n").unwrap();
    }

    pub fn kindle_tree(root: &Path) {
        std::fs::create_dir_all(root.join("system")).unwrap();
        std::fs::create_dir_all(root.join("documents")).unwrap();
        std::fs::write(root.join("system/version.txt"), "Kindle 5.16.2.1.1 (4144840003)\n").unwrap();
    }

    /// A minimal EPUB with a title, author and identifiers.
    pub fn epub(path: &Path, title: &str, author: &str, uuid: &str) {
        use std::io::Write;
        let f = std::fs::File::create(path).unwrap();
        let mut z = zip::ZipWriter::new(f);
        let o = zip::write::SimpleFileOptions::default();
        z.start_file("mimetype", o).unwrap();
        z.write_all(b"application/epub+zip").unwrap();
        z.start_file("META-INF/container.xml", o).unwrap();
        z.write_all(br#"<?xml version="1.0"?><container version="1.0" xmlns="urn:oasis:names:tc:opendocument:xmlns:container"><rootfiles><rootfile full-path="OEBPS/content.opf" media-type="application/oebps-package+xml"/></rootfiles></container>"#).unwrap();
        z.start_file("OEBPS/content.opf", o).unwrap();
        write!(
            z,
            r#"<?xml version="1.0"?><package xmlns="http://www.idpf.org/2007/opf" version="2.0" unique-identifier="id"><metadata xmlns:dc="http://purl.org/dc/elements/1.1/" xmlns:opf="http://www.idpf.org/2007/opf"><dc:title>{title}</dc:title><dc:creator opf:role="aut">{author}</dc:creator><dc:identifier id="id" opf:scheme="uuid">urn:uuid:{uuid}</dc:identifier><dc:identifier opf:scheme="ISBN">9787536692930</dc:identifier><dc:language>zh</dc:language></metadata><manifest/><spine/></package>"#
        )
        .unwrap();
        z.finish().unwrap();
    }
}

#[cfg(test)]
mod tests {
    use super::testutil::*;
    use super::*;

    #[test]
    fn probe_kinds() {
        let t = tempfile::tempdir().unwrap();
        let (k, kd, none) = (t.path().join("KOBOeReader"), t.path().join("Kindle"), t.path().join("USB"));
        kobo_tree(&k);
        kindle_tree(&kd);
        std::fs::create_dir_all(none.join("documents")).unwrap();
        let d = probe(&k).unwrap();
        assert_eq!((d.kind, d.id.as_str(), d.serial.as_deref(), d.firmware.as_deref()), (Kind::Kobo, "kobo-N418310012345", Some("N418310012345"), Some("4.38.21908")));
        assert_eq!(d.name, "Kobo Elipsa");
        assert!(d.total.unwrap_or(0) > 0, "statvfs on a temp dir");
        let d = probe(&kd).unwrap();
        assert_eq!((d.kind, d.firmware.as_deref()), (Kind::Kindle, Some("5.16.2.1.1")));
        assert!(probe(&none).is_none());
        // a Kindle with only My Clippings.txt (no version.txt)
        let k2 = t.path().join("K2");
        std::fs::create_dir_all(k2.join("system")).unwrap();
        std::fs::create_dir_all(k2.join("documents")).unwrap();
        std::fs::write(k2.join("documents/My Clippings.txt"), "").unwrap();
        assert_eq!(probe(&k2).unwrap().kind, Kind::Kindle);
        // MTP Kindles come from the USB bus (mtp.rs), not from a folder
        if cfg!(not(windows)) {
            std::fs::create_dir_all(t.path().join("mtp:host=Amazon_Kindle_G0001")).unwrap();
            assert!(probe(&t.path().join("mtp:host=Amazon_Kindle_G0001")).is_none());
        }
    }

    #[test]
    fn names_and_paths() {
        assert_eq!(safe_name("三体: 地球往事 / 1?", 100), "三体_ 地球往事 _ 1_");
        assert_eq!(safe_name("..hidden..  ", 100), "hidden");
        assert_eq!(safe_name("con", 100), "_con");
        assert_eq!(safe_name(&"长".repeat(300), 100).chars().count(), 100);
        let a = vec!["刘慈欣".to_string()];
        assert_eq!(target_rel(KOBO_DIR, "三体", &a, "kepub.epub", "abcd-1234-ef", |_| false), "Shelfmere/三体 - 刘慈欣.kepub.epub");
        assert_eq!(target_rel("documents", "三体", &[], "azw3", "abcd-1234-ef", |_| true), "documents/三体 (abcd1234).azw3");
        let two = vec!["A".to_string(), "B".to_string()];
        assert_eq!(target_rel("documents", "T", &two, "pdf", "u", |_| false), "documents/T - A et al.pdf");
        assert_eq!(format_of("x.KEPUB.EPUB").as_deref(), Some("KEPUB"));
        assert_eq!(format_of("x.azw3").as_deref(), Some("AZW3"));
        assert_eq!(format_of("x.jpg"), None);
    }

    #[test]
    fn a_kobo_keeps_the_folder_from_before_the_rename() {
        let t = tempfile::tempdir().unwrap();
        let root = t.path().join("KOBOeReader");
        std::fs::create_dir_all(root.join(".kobo")).unwrap();
        std::fs::write(root.join(".kobo/version"), "N1,4.1,4.38.21908,x,y,00000000-0000-0000-0000-000000000387").unwrap();
        let d = probe(&root).unwrap();
        assert_eq!(send_dir(&d), "Shelfmere");
        // a book sent by the old app: sending it again replaces that file, no second copy
        std::fs::create_dir_all(root.join("Bookshelf")).unwrap();
        std::fs::write(root.join("Bookshelf/T - A.pdf"), b"old").unwrap();
        assert_eq!(send_dir(&d), "Bookshelf");
        let src = t.path().join("new.pdf");
        std::fs::write(&src, b"%PDF-1.4 new").unwrap();
        let rel = target_rel(send_dir(&d), "T", &["A".into()], "pdf", "u1", |_| false);
        send_file(&d, &src, &rel).unwrap();
        let books = list_books(&d, &mut MetaCache::default()).unwrap();
        assert_eq!(books.iter().map(|b| b.path.as_str()).collect::<Vec<_>>(), ["Bookshelf/T - A.pdf"]);
        assert!(!root.join("Shelfmere").exists());
        assert_eq!(std::fs::read(root.join("Bookshelf/T - A.pdf")).unwrap(), b"%PDF-1.4 new");
    }

    #[test]
    fn send_list_delete() {
        let t = tempfile::tempdir().unwrap();
        let root = t.path().join("Kindle");
        kindle_tree(&root);
        let d = probe(&root).unwrap();
        let src = t.path().join("book.pdf");
        std::fs::write(&src, b"%PDF-1.4 fake").unwrap();
        let rel = target_rel(send_dir(&d), "Hello World", &["Ann Author".into()], "pdf", "u1", |_| false);
        assert_eq!(send_file(&d, &src, &rel).unwrap(), 13);
        // resend replaces, no leftovers
        assert_eq!(send_file(&d, &src, &rel).unwrap(), 13);
        let names: Vec<String> = std::fs::read_dir(root.join("documents")).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().into_owned()).collect();
        assert_eq!(names, vec!["Hello World - Ann Author.pdf".to_string()]);
        // the device's own sidecar folder goes with the book
        std::fs::create_dir_all(root.join("documents/Hello World - Ann Author.sdr")).unwrap();
        std::fs::write(root.join("documents/Hello World - Ann Author.sdr/x.pdr"), b"").unwrap();
        let mut c = MetaCache::default();
        let books = list_books(&d, &mut c).unwrap();
        assert_eq!(books.len(), 1);
        assert_eq!((books[0].title.as_str(), books[0].fmt.as_str(), books[0].path.as_str()), ("Hello World", "PDF", "documents/Hello World - Ann Author.pdf"));
        assert_eq!(books[0].authors, vec!["Ann Author".to_string()]);
        // refused paths
        assert!(delete_book(&d, "../x.pdf").is_err());
        assert!(delete_book(&d, "/etc/passwd").is_err());
        assert!(delete_book(&d, "system/version.txt").is_err());
        std::fs::write(root.join("documents/My Clippings.txt"), b"x").unwrap();
        assert!(delete_book(&d, "documents/My Clippings.txt").is_err(), "the device's clippings file is not a book");
        std::fs::write(root.join("documents/notes.jpg"), b"").unwrap();
        assert!(delete_book(&d, "documents/notes.jpg").is_err());
        delete_book(&d, &rel).unwrap();
        assert!(!root.join("documents/Hello World - Ann Author.sdr").exists());
        assert!(list_books(&d, &mut c).unwrap().is_empty());
        // send to a device that went away
        let gone = Device { root: t.path().join("nope"), ..d.clone() };
        assert!(send_file(&gone, &src, &rel).is_err());
    }

    #[test]
    fn epub_idents() {
        let t = tempfile::tempdir().unwrap();
        let p = t.path().join("a.epub");
        epub(&p, "三体", "刘慈欣", "1111-2222");
        assert_eq!(epub_identifiers(&p), vec!["1111-2222".to_string(), "9787536692930".to_string()]);
        let m = file_meta(&p, "EPUB");
        assert_eq!((m.title.as_str(), m.isbn.as_deref()), ("三体", Some("9787536692930")));
        assert!(epub_identifiers(&t.path().join("missing.epub")).is_empty());
    }

    /// Kobo send path end to end: bs-epubout's Kepub carries our book uuid, so the copy on the device matches back by uuid.
    #[test]
    fn kepub_roundtrip_matches_by_uuid() {
        let t = tempfile::tempdir().unwrap();
        let root = t.path().join("KOBOeReader");
        kobo_tree(&root);
        let d = probe(&root).unwrap();
        let src = t.path().join("src.epub");
        epub(&src, "三体", "刘慈欣", "orig-uuid");
        let out = t.path().join("out.kepub.epub");
        let meta = bs_epubout::OutMeta { title: "三体".into(), authors: vec!["刘慈欣".into()], uuid: Some("lib-uuid-42".into()), ..Default::default() };
        bs_epubout::prepare(&src, &out, &meta, None, &bs_epubout::Options { kepub: true }).unwrap();
        let rel = target_rel(send_dir(&d), "三体", &["刘慈欣".into()], "kepub.epub", "lib-uuid-42", |_| false);
        send_file(&d, &out, &rel).unwrap();
        let books = list_books(&d, &mut MetaCache::default()).unwrap();
        assert_eq!(books.len(), 1);
        assert_eq!(books[0].fmt, "KEPUB");
        assert!(books[0].idents.iter().any(|i| i == "lib-uuid-42"), "{:?}", books[0].idents);
        let m = crate::matcher::Matcher::new([crate::matcher::LibBook { id: 7, uuid: "lib-uuid-42".into(), title: "别的书名".into(), authors: vec![], isbn: vec![] }]);
        assert_eq!(m.find(&books[0].idents, &[], &books[0].title, &books[0].authors), Some((7, "uuid")));
    }

    #[test]
    fn ebook_convert_lookup_does_not_panic() {
        let _ = find_ebook_convert();
        let _ = scan();
    }
}
