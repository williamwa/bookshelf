//! Import (F-201): files, folders (recursive) and ZIP archives → books.
//!
//! * [`Library::preview`] scans, hashes and reads metadata without writing
//!   anything to the library: what would be imported, exact duplicates
//!   (sha256, against the library and within the selection), space needed.
//! * [`Library::create_import_job`] persists the plan as a `job` with one
//!   `job_item` per book; [`Library::run_job`] processes the pending items
//!   on a small thread pool and can be re-run after a crash (resume).
//! * Sources are only ever read. Files are cloned (APFS `clonefile`, Linux
//!   `FICLONE`) or copied; see the crate docs for the crash-safety protocol.
//! * Files of one book = same folder and same stem ("x.epub" + "x.pdf").
//! * A ZIP whose content is only images becomes a CBZ; otherwise supported
//!   entries are imported individually (streamed, never extracted to disk
//!   unpacked). Limits (S-2): entry count, per-entry and total size,
//!   compression ratio; entry names are never used as paths.

use std::collections::{HashMap, HashSet};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Arc;

use anyhow::{anyhow, bail, Context, Result};
use rayon::prelude::*;
use rusqlite::{params, OptionalExtension, Transaction};
use serde::{Deserialize, Serialize};

use crate::extract::{self, Meta};
use crate::{fsx, now_ms, opf, sanitize, short_id, Library, BOOKS, IMPORT_MARKER};

/// Preference order for the file metadata/cover are read from.
pub const PRIMARY: &[&str] = &["EPUB", "KEPUB", "AZW3", "MOBI", "AZW", "FB2", "PDF", "CBZ", "DJVU", "TXT"];

pub const MAX_ZIP_ENTRIES: usize = 10_000;
pub const MAX_ZIP_ENTRY: u64 = 2 << 30;
pub const MAX_ZIP_TOTAL: u64 = 8 << 30;
/// Entries above 1 MiB uncompressed must not compress better than this.
pub const MAX_ZIP_RATIO: u64 = 200;
const MAX_DEPTH: usize = 32;
const IMAGE_EXTS: &[&str] = &["jpg", "jpeg", "png", "gif", "webp", "bmp"];

/// Format and the extension to keep, from a file name.
pub fn format_of(name: &str) -> Option<(&'static str, String)> {
    let l = name.to_lowercase();
    if l.ends_with(".kepub.epub") {
        return Some(("EPUB", "kepub.epub".into()));
    }
    let ext = l.rsplit_once('.')?.1;
    let f = match ext {
        "epub" => "EPUB",
        "kepub" => "EPUB",
        "pdf" => "PDF",
        "mobi" | "prc" => "MOBI",
        "azw" => "AZW",
        "azw3" => "AZW3",
        "fb2" => "FB2",
        "cbz" => "CBZ",
        "txt" => "TXT",
        "djvu" => "DJVU",
        _ => return None,
    };
    Some((f, ext.to_string()))
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum Origin {
    File { path: PathBuf },
    Zip { zip: PathBuf, entry: String },
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct SrcFile {
    pub origin: Origin,
    pub format: String,
    /// Extension kept in the library ("epub", "kepub.epub").
    pub ext: String,
    /// File name stem (used when metadata has no title).
    pub stem: String,
    pub size: u64,
    pub mtime_ns: i128,
    #[serde(default)]
    pub sha256: Option<String>,
}

impl SrcFile {
    pub fn display(&self) -> String {
        match &self.origin {
            Origin::File { path } => path.display().to_string(),
            Origin::Zip { zip, entry } => format!("{} › {entry}", zip.display()),
        }
    }
    fn open(&self) -> Result<Box<dyn Read>> {
        Ok(match &self.origin {
            Origin::File { path } => Box::new(std::fs::File::open(path).with_context(|| format!("open {}", path.display()))?),
            Origin::Zip { zip, entry } => {
                let mut z = zip::ZipArchive::new(std::fs::File::open(zip)?)?;
                let mut e = z.by_name(entry)?;
                anyhow::ensure!(e.size() <= MAX_ZIP_ENTRY, "entry too large");
                // read through a bounded buffer: ZipFile borrows the archive
                let mut v = Vec::with_capacity(e.size() as usize);
                (&mut e).take(MAX_ZIP_ENTRY).read_to_end(&mut v)?;
                Box::new(std::io::Cursor::new(v))
            }
        })
    }
}

#[derive(Debug, Default)]
struct Scan {
    groups: Vec<Vec<SrcFile>>,
    /// (display path, reason)
    skipped: Vec<(String, String)>,
}

#[derive(Clone, Debug, Serialize)]
pub struct DupOf {
    pub book_id: i64,
    pub title: String,
    pub in_trash: bool,
}

#[derive(Clone, Debug, Serialize)]
pub struct PreviewItem {
    pub idx: usize,
    pub title: String,
    pub authors: Vec<String>,
    pub formats: Vec<String>,
    pub size: u64,
    pub sources: Vec<String>,
    /// "new" | "duplicate" | "error"
    pub status: String,
    pub duplicate_of: Option<DupOf>,
    /// Index of the earlier item in this selection with the same file.
    pub duplicate_in_selection: Option<usize>,
    pub message: Option<String>,
    pub has_cover: bool,
}

#[derive(Clone, Debug, Serialize)]
pub struct Preview {
    pub items: Vec<PreviewItem>,
    pub new_count: usize,
    pub duplicate_count: usize,
    pub error_count: usize,
    pub skipped: Vec<(String, String)>,
    pub skipped_count: usize,
    /// Bytes of the files that would be added.
    pub bytes_new: u64,
    /// Estimated extra disk use: copies only (clones share blocks) + covers.
    pub bytes_needed: u64,
    pub clone_supported: bool,
    pub free_bytes: Option<u64>,
    pub elapsed_ms: f64,
}

#[derive(Clone, Debug, Serialize, Default)]
pub struct Progress {
    pub job_id: i64,
    pub total: usize,
    pub done: usize,
    pub imported: usize,
    pub duplicates: usize,
    pub failed: usize,
    pub current: String,
    /// "running" | "done" | "cancelled" | "failed"
    pub state: String,
}

#[derive(Clone, Debug, Serialize)]
pub struct JobInfo {
    pub id: i64,
    pub kind: String,
    pub state: String,
    pub done: i64,
    pub total: i64,
    pub created_at: i64,
    pub updated_at: i64,
    pub error: Option<String>,
}

#[derive(Clone, Debug, Serialize)]
pub struct ItemInfo {
    pub idx: i64,
    pub state: String,
    pub book_id: Option<i64>,
    pub message: Option<String>,
    pub sources: Vec<String>,
}

enum Outcome {
    Imported,
    Duplicate,
    Failed,
}

/// A book moved into `books/` (marker still in place), not committed yet.
struct Staged {
    target: PathBuf,
    full: opf::BookFull,
    /// sha256 of each file, in source order
    shas: Vec<String>,
    /// (w, h, bytes) of cover.jpg
    cover: Option<(u32, u32, usize)>,
    drm: bool,
}

// ------------------------------------------------------------------ scan

fn mtime_ns(m: &std::fs::Metadata) -> i128 {
    m.modified()
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| d.as_nanos() as i128)
        .unwrap_or(0)
}

fn stem_of(name: &str, ext: &str) -> String {
    let base = name.rsplit(['/', '\\']).next().unwrap_or(name);
    if base.len() > ext.len() + 1 && base.to_lowercase().ends_with(&format!(".{ext}")) {
        base[..base.len() - ext.len() - 1].to_string()
    } else {
        base.to_string()
    }
}

fn is_junk_name(n: &str) -> bool {
    n.starts_with('.') || n.starts_with("__MACOSX") || n == "Thumbs.db" || n == "desktop.ini"
}

/// Inspect a ZIP: (is image-only comic, supported book entries) within S-2 limits.
fn zip_entries(path: &Path) -> Result<(bool, Vec<(String, u64)>)> {
    let f = std::fs::File::open(path)?;
    let mut z = zip::ZipArchive::new(f).context("not a readable ZIP archive")?;
    anyhow::ensure!(z.len() <= MAX_ZIP_ENTRIES, "too many entries ({} > {MAX_ZIP_ENTRIES})", z.len());
    let (mut total, mut images, mut others) = (0u64, 0usize, 0usize);
    let mut books = Vec::new();
    for i in 0..z.len() {
        let e = z.by_index_raw(i)?;
        if e.is_dir() {
            continue;
        }
        let name = e.name()?.into_owned();
        let (size, csize) = (e.size(), e.compressed_size().max(1));
        anyhow::ensure!(size <= MAX_ZIP_ENTRY, "entry {name} too large");
        anyhow::ensure!(size < (1 << 20) || size / csize <= MAX_ZIP_RATIO, "entry {name} has a suspicious compression ratio (zip bomb?)");
        total += size;
        anyhow::ensure!(total <= MAX_ZIP_TOTAL, "archive expands to more than {} GiB", MAX_ZIP_TOTAL >> 30);
        let base = name.rsplit('/').next().unwrap_or(&name);
        if is_junk_name(base) || name.starts_with("__MACOSX/") || base.eq_ignore_ascii_case("ComicInfo.xml") {
            continue;
        }
        let ext = base.rsplit_once('.').map(|x| x.1.to_lowercase()).unwrap_or_default();
        if IMAGE_EXTS.contains(&ext.as_str()) {
            images += 1;
        } else {
            others += 1;
        }
        if format_of(base).is_some() {
            books.push((name, size));
        }
    }
    Ok((images > 0 && others == 0, books))
}

fn scan(inputs: &[PathBuf], exclude: &Path) -> Scan {
    let mut out = Scan::default();
    let mut files: Vec<SrcFile> = Vec::new();
    let exclude = exclude.canonicalize().unwrap_or_else(|_| exclude.to_path_buf());
    let mut seen: HashSet<PathBuf> = HashSet::new();
    let mut stack: Vec<(PathBuf, usize)> = inputs.iter().rev().map(|p| (p.clone(), 0)).collect();
    while let Some((p, depth)) = stack.pop() {
        let Ok(canon) = p.canonicalize() else {
            out.skipped.push((p.display().to_string(), "not found".into()));
            continue;
        };
        if canon.starts_with(&exclude) {
            out.skipped.push((p.display().to_string(), "inside this library".into()));
            continue;
        }
        if !seen.insert(canon.clone()) {
            continue;
        }
        let Ok(meta) = std::fs::metadata(&canon) else { continue };
        if meta.is_dir() {
            // never follow symlinked directories below the top level (loops)
            if depth > 0 && std::fs::symlink_metadata(&p).map(|m| m.file_type().is_symlink()).unwrap_or(false) {
                continue;
            }
            if depth >= MAX_DEPTH {
                continue;
            }
            let Ok(rd) = std::fs::read_dir(&p) else {
                out.skipped.push((p.display().to_string(), "cannot read folder".into()));
                continue;
            };
            let mut kids: Vec<PathBuf> = rd.flatten().filter(|e| !is_junk_name(&e.file_name().to_string_lossy())).map(|e| e.path()).collect();
            kids.sort();
            for k in kids.into_iter().rev() {
                stack.push((k, depth + 1));
            }
            continue;
        }
        let name = p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let lname = name.to_lowercase();
        if lname.ends_with(".zip") {
            match zip_entries(&p) {
                Ok((true, _)) => files.push(SrcFile {
                    origin: Origin::File { path: p.clone() },
                    format: "CBZ".into(),
                    ext: "cbz".into(),
                    stem: stem_of(&name, "zip"),
                    size: meta.len(),
                    mtime_ns: mtime_ns(&meta),
                    sha256: None,
                }),
                Ok((false, entries)) if entries.is_empty() => out.skipped.push((p.display().to_string(), "no e-books in archive".into())),
                Ok((false, entries)) => {
                    for (entry, size) in entries {
                        let base = entry.rsplit('/').next().unwrap_or(&entry).to_string();
                        let (fmt, ext) = format_of(&base).expect("filtered");
                        files.push(SrcFile {
                            stem: stem_of(&base, &ext),
                            origin: Origin::Zip { zip: p.clone(), entry },
                            format: fmt.into(),
                            ext,
                            size,
                            mtime_ns: mtime_ns(&meta),
                            sha256: None,
                        });
                    }
                }
                Err(e) => out.skipped.push((p.display().to_string(), format!("{e:#}"))),
            }
            continue;
        }
        match format_of(&name) {
            Some((fmt, ext)) => files.push(SrcFile {
                stem: stem_of(&name, &ext),
                origin: Origin::File { path: p.clone() },
                format: fmt.into(),
                ext,
                size: meta.len(),
                mtime_ns: mtime_ns(&meta),
                sha256: None,
            }),
            None => out.skipped.push((p.display().to_string(), "unsupported format".into())),
        }
    }
    // group: same folder (or archive folder) + same stem
    let mut by_key: HashMap<(String, String), usize> = HashMap::new();
    for f in files {
        let dir = match &f.origin {
            Origin::File { path } => path.parent().map(|p| p.display().to_string()).unwrap_or_default(),
            Origin::Zip { zip, entry } => format!("{}!{}", zip.display(), entry.rsplit_once('/').map_or("", |x| x.0)),
        };
        let key = (dir, f.stem.to_lowercase());
        match by_key.get(&key) {
            Some(&i) if !out.groups[i].iter().any(|g| g.format == f.format) => out.groups[i].push(f),
            _ => {
                by_key.insert(key, out.groups.len());
                out.groups.push(vec![f]);
            }
        }
    }
    out
}

fn rank(f: &str) -> usize {
    PRIMARY.iter().position(|x| *x == f).unwrap_or(99)
}

fn primary_idx(files: &[SrcFile]) -> usize {
    (0..files.len()).min_by_key(|&i| rank(&files[i].format)).unwrap_or(0)
}

pub fn title_sort(t: &str) -> String {
    for a in ["The ", "A ", "An "] {
        if t.len() > a.len() && t.is_char_boundary(a.len()) && t[..a.len()].eq_ignore_ascii_case(a) {
            return format!("{}, {}", &t[a.len()..], &t[..a.len() - 1]);
        }
    }
    t.to_string()
}

// ------------------------------------------------------------------ cover

/// Normalise any supported image to (JPEG bytes, w, h). JPEGs are kept
/// byte-identical unless huge; others are re-encoded.
pub fn cover_jpeg(bytes: &[u8]) -> Option<(Vec<u8>, u32, u32)> {
    use image::ImageReader;
    let is_jpeg = bytes.starts_with(&[0xFF, 0xD8, 0xFF]);
    let (w, h) = ImageReader::new(std::io::Cursor::new(bytes)).with_guessed_format().ok()?.into_dimensions().ok()?;
    if w == 0 || h == 0 || w > 20_000 || h > 20_000 {
        return None;
    }
    if is_jpeg && w <= 3000 && h <= 3000 {
        return Some((bytes.to_vec(), w, h));
    }
    let mut img = image::load_from_memory(bytes).ok()?;
    if w > 3000 || h > 3000 {
        img = img.resize(1600, 2400, image::imageops::FilterType::Triangle);
    }
    let rgb = img.to_rgb8();
    let mut out = Vec::new();
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, 90).encode_image(&rgb).ok()?;
    Some((out, rgb.width(), rgb.height()))
}

// ------------------------------------------------------------------ helpers

fn dup_of(c: &rusqlite::Connection, sha: &str) -> Result<Option<DupOf>> {
    Ok(c
        .prepare_cached("SELECT b.id, b.title, b.deleted FROM file f JOIN book b ON b.id=f.book_id WHERE f.sha256=? AND f.deleted=0 LIMIT 1")?
        .query_row([sha], |r| Ok(DupOf { book_id: r.get(0)?, title: r.get(1)?, in_trash: r.get(2)? }))
        .optional()?)
}

impl Library {
    fn cached_sha(&self, f: &SrcFile) -> Option<String> {
        let Origin::File { path } = &f.origin else { return None };
        self.hashes.lock().unwrap().get(&(path.clone(), f.size, f.mtime_ns)).cloned()
    }

    fn hash_src(&self, f: &SrcFile) -> Result<String> {
        if let Some(s) = self.cached_sha(f) {
            return Ok(s);
        }
        let sha = fsx::copy_hash(f.open()?, std::io::sink())?.1;
        if let Origin::File { path } = &f.origin {
            self.hashes.lock().unwrap().insert((path.clone(), f.size, f.mtime_ns), sha.clone());
        }
        Ok(sha)
    }

    /// Metadata of a source file (zip entries are spooled to a temp file).
    fn src_meta(&self, f: &SrcFile) -> Meta {
        let hook = self.hook.lock().unwrap().clone();
        let run = |p: &Path| -> Meta {
            let m = hook.as_ref().and_then(|h| h(&f.format, p));
            m.unwrap_or_else(|| extract::extract(&f.format, p))
        };
        match &f.origin {
            Origin::File { path } => run(path),
            Origin::Zip { .. } => {
                if f.format == "TXT" {
                    return Meta::default();
                }
                let tmp = self.root().join(crate::META_DIR).join("tmp");
                let _ = std::fs::create_dir_all(&tmp);
                let p = tmp.join(format!("{}.{}", crate::new_uuid(), f.ext));
                let m = (|| -> Result<Meta> {
                    let mut w = std::fs::File::create(&p)?;
                    std::io::copy(&mut f.open()?, &mut w)?;
                    Ok(run(&p))
                })()
                .unwrap_or_default();
                let _ = std::fs::remove_file(&p);
                m
            }
        }
    }

    /// Can files be cloned into this library from `src`'s volume?
    fn clone_probe(&self) -> bool {
        let st = self.staging();
        let a = st.join(format!("probe-{}", crate::new_uuid()));
        let b = a.with_extension("clone");
        let ok = std::fs::write(&a, b"x").is_ok() && fsx::try_clone(&a, &b);
        let _ = std::fs::remove_file(&a);
        let _ = std::fs::remove_file(&b);
        ok
    }

    /// What importing `inputs` would do. Read-only for the library.
    pub fn preview(&self, inputs: &[PathBuf]) -> Result<Preview> {
        let t0 = std::time::Instant::now();
        let sc = scan(inputs, self.root());
        let hashed: Vec<Vec<Result<String>>> = sc.groups.par_iter().map(|g| g.iter().map(|f| self.hash_src(f)).collect()).collect();
        let metas: Vec<Meta> = sc
            .groups
            .par_iter()
            .map(|g| {
                let p = &g[primary_idx(g)];
                extract::finalize(&p.format, &p.stem, self.src_meta(p))
            })
            .collect();
        let clone_ok = self.clone_probe();
        let c = self.conn();
        let mut first_seen: HashMap<String, usize> = HashMap::new();
        let mut items = Vec::with_capacity(sc.groups.len());
        let (mut bytes_new, mut bytes_needed) = (0u64, 0u64);
        for (i, ((g, hs), m)) in sc.groups.iter().zip(hashed).zip(metas).enumerate() {
            let mut it = PreviewItem {
                idx: i,
                title: m.title.clone().unwrap_or_default(),
                authors: m.authors.clone(),
                formats: g.iter().map(|f| f.format.clone()).collect(),
                size: g.iter().map(|f| f.size).sum(),
                sources: g.iter().map(|f| f.display()).collect(),
                status: "new".into(),
                duplicate_of: None,
                duplicate_in_selection: None,
                message: None,
                has_cover: m.cover.is_some() || g.iter().any(|f| f.format == "PDF"),
            };
            for h in &hs {
                match h {
                    Err(e) => {
                        it.status = "error".into();
                        it.message = Some(format!("{e:#}"));
                    }
                    Ok(sha) => {
                        if it.duplicate_of.is_none() {
                            it.duplicate_of = dup_of(&c, sha)?;
                        }
                        if it.duplicate_in_selection.is_none() {
                            if let Some(&j) = first_seen.get(sha) {
                                it.duplicate_in_selection = Some(j);
                            }
                        }
                    }
                }
            }
            for h in hs.iter().flatten() {
                first_seen.entry(h.clone()).or_insert(i);
            }
            if it.status != "error" && (it.duplicate_of.is_some() || it.duplicate_in_selection.is_some()) {
                it.status = "duplicate".into();
            }
            if it.status == "new" {
                bytes_new += it.size;
                for f in g {
                    let clonable = clone_ok && matches!(&f.origin, Origin::File { path } if fsx::same_volume(path, self.root()));
                    if !clonable {
                        bytes_needed += f.size;
                    }
                }
                bytes_needed += 200 << 10; // cover + OPF, generous
            }
            items.push(it);
        }
        drop(c);
        let count = |s: &str| items.iter().filter(|i| i.status == s).count();
        Ok(Preview {
            new_count: count("new"),
            duplicate_count: count("duplicate"),
            error_count: count("error"),
            skipped_count: sc.skipped.len(),
            skipped: sc.skipped.into_iter().take(200).collect(),
            items,
            bytes_new,
            bytes_needed,
            clone_supported: clone_ok,
            free_bytes: fsx::free_space(self.root()),
            elapsed_ms: t0.elapsed().as_secs_f64() * 1000.0,
        })
    }

    /// Persist an import plan for `inputs`. Groups already in the library or
    /// repeated within the selection are recorded as `duplicate` right away.
    pub fn create_import_job(&self, inputs: &[PathBuf]) -> Result<i64> {
        self.create_import_job_skip(inputs, &[])
    }

    /// Like [`Self::create_import_job`], leaving out the preview items whose
    /// `idx` is in `skip` (the user unticked them). Indices refer to the
    /// preview of the same inputs (scan order is deterministic).
    pub fn create_import_job_skip(&self, inputs: &[PathBuf], skip: &[usize]) -> Result<i64> {
        let sc = scan(inputs, self.root());
        let hashed: Vec<Vec<Option<String>>> = sc.groups.par_iter().map(|g| g.iter().map(|f| self.hash_src(f).ok()).collect()).collect();
        let now = now_ms();
        let mut c = self.conn();
        let tx = c.transaction()?;
        tx.execute(
            "INSERT INTO job(uuid, kind, payload, state, total, created_at, updated_at) VALUES (?1, 'import', ?2, 'queued', ?3, ?4, ?4)",
            params![crate::new_uuid(), serde_json::to_string(&serde_json::json!({ "inputs": inputs, "skipped": sc.skipped.len() }))?, sc.groups.len() as i64, now],
        )?;
        let job = tx.last_insert_rowid();
        let mut first: HashSet<String> = HashSet::new();
        let mut done = 0;
        for (i, (mut g, hs)) in sc.groups.into_iter().zip(hashed).enumerate() {
            let mut dup: Option<String> = None;
            let mut dup_book = None;
            for (f, h) in g.iter_mut().zip(&hs) {
                f.sha256 = h.clone();
                if let Some(h) = h {
                    if dup.is_none() {
                        if let Some(d) = dup_of(&tx, h)? {
                            dup_book = Some(d.book_id);
                            dup = Some(format!("already in library: {}", d.title));
                        } else if first.contains(h) {
                            dup = Some("repeated in this selection".into());
                        }
                    }
                }
            }
            for h in hs.iter().flatten() {
                first.insert(h.clone());
            }
            let (state, msg) = match &dup {
                _ if skip.contains(&i) => {
                    done += 1;
                    ("skipped", Some("skipped by user".to_string()))
                }
                Some(m) => {
                    done += 1;
                    ("duplicate", Some(m.clone()))
                }
                None => ("pending", None),
            };
            tx.execute(
                "INSERT INTO job_item(job_id, idx, payload, state, book_id, message) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                params![job, i as i64, serde_json::to_string(&g)?, state, dup_book, msg],
            )?;
        }
        tx.execute("UPDATE job SET done=? WHERE id=?", params![done, job])?;
        tx.commit()?;
        Ok(job)
    }

    /// Jobs that were queued or interrupted (crash) and still have work.
    pub fn resumable_jobs(&self) -> Result<Vec<i64>> {
        let c = self.conn();
        let mut s = c.prepare("SELECT id FROM job WHERE kind='import' AND state IN ('queued','running') ORDER BY id")?;
        let v = s.query_map([], |r| r.get(0))?.collect::<rusqlite::Result<_>>()?;
        Ok(v)
    }

    pub fn jobs(&self, limit: usize) -> Result<Vec<JobInfo>> {
        let c = self.conn();
        let mut s = c.prepare("SELECT id, kind, state, done, total, created_at, updated_at, error FROM job ORDER BY id DESC LIMIT ?")?;
        let v = s
            .query_map([limit as i64], |r| {
                Ok(JobInfo {
                    id: r.get(0)?,
                    kind: r.get(1)?,
                    state: r.get(2)?,
                    done: r.get(3)?,
                    total: r.get(4)?,
                    created_at: r.get(5)?,
                    updated_at: r.get(6)?,
                    error: r.get(7)?,
                })
            })?
            .collect::<rusqlite::Result<_>>()?;
        Ok(v)
    }

    pub fn job_items(&self, job: i64) -> Result<Vec<ItemInfo>> {
        let c = self.conn();
        let mut s = c.prepare("SELECT idx, state, book_id, message, payload FROM job_item WHERE job_id=? ORDER BY idx")?;
        let v = s
            .query_map([job], |r| {
                let files: Vec<SrcFile> = serde_json::from_str(&r.get::<_, String>(4)?).unwrap_or_default();
                Ok(ItemInfo { idx: r.get(0)?, state: r.get(1)?, book_id: r.get(2)?, message: r.get(3)?, sources: files.iter().map(|f| f.display()).collect() })
            })?
            .collect::<rusqlite::Result<_>>()?;
        Ok(v)
    }

    /// Put the failed items of a finished job back to `pending` (activity
    /// centre "retry failed"); run it again with [`Self::run_job`]. Returns
    /// how many items were reset.
    pub fn retry_failed(&self, job: i64) -> Result<usize> {
        let mut c = self.conn();
        let tx = c.transaction()?;
        let n = tx.execute("UPDATE job_item SET state='pending', message=NULL WHERE job_id=? AND state='failed'", [job])?;
        if n > 0 {
            tx.execute("UPDATE job SET state='queued', error=NULL, done=MAX(0, done-?1), updated_at=?2 WHERE id=?3", params![n as i64, now_ms(), job])?;
        }
        tx.commit()?;
        Ok(n)
    }

    pub fn cancel_job(&self, job: i64) {
        if let Some(f) = self.cancels.lock().unwrap().get(&job) {
            f.store(true, Ordering::SeqCst);
        }
    }

    /// Process the pending items of `job` (fresh or interrupted).
    pub fn run_job(&self, job: i64, threads: usize, progress: &(dyn Fn(&Progress) + Sync)) -> Result<Progress> {
        let cancel = Arc::new(AtomicBool::new(false));
        self.cancels.lock().unwrap().insert(job, cancel.clone());
        let kind: String = self.conn().query_row("SELECT kind FROM job WHERE id=?", [job], |r| r.get(0))?;
        let r = if kind == crate::migrate::JOB_KIND { self.run_migrate_inner(job, threads, &cancel, progress) } else { self.run_job_inner(job, threads, &cancel, progress) };
        self.cancels.lock().unwrap().remove(&job);
        if let Err(e) = &r {
            let _ = self.conn().execute("UPDATE job SET state='failed', error=?, updated_at=? WHERE id=?", params![format!("{e:#}"), now_ms(), job]);
        }
        r
    }

    fn run_job_inner(&self, job: i64, threads: usize, cancel: &AtomicBool, progress: &(dyn Fn(&Progress) + Sync)) -> Result<Progress> {
        let (items, counts) = {
            let c = self.conn();
            c.execute("UPDATE job SET state='running', updated_at=? WHERE id=?", params![now_ms(), job])?;
            let mut s = c.prepare("SELECT idx, payload FROM job_item WHERE job_id=? AND state='pending' ORDER BY idx")?;
            let items: Vec<(i64, String)> = s.query_map([job], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<rusqlite::Result<_>>()?;
            let mut counts = [0usize; 5]; // imported, duplicate, failed, total, skipped
            let mut s = c.prepare("SELECT state, count(*) FROM job_item WHERE job_id=? GROUP BY state")?;
            for r in s.query_map([job], |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?)))? {
                let (st, n) = r?;
                let n = n as usize;
                match st.as_str() {
                    "done" => counts[0] += n,
                    "duplicate" => counts[1] += n,
                    "failed" => counts[2] += n,
                    "skipped" => counts[4] += n,
                    _ => {}
                }
                counts[3] += n;
            }
            (items, counts)
        };
        let imported = AtomicUsize::new(counts[0]);
        let dups = AtomicUsize::new(counts[1]);
        let failed = AtomicUsize::new(counts[2]);
        let done = AtomicUsize::new(counts[0] + counts[1] + counts[2] + counts[4]);
        let total = counts[3];
        let snap = |current: &str, state: &str| Progress {
            job_id: job,
            total,
            done: done.load(Ordering::SeqCst),
            imported: imported.load(Ordering::SeqCst),
            duplicates: dups.load(Ordering::SeqCst),
            failed: failed.load(Ordering::SeqCst),
            current: current.to_string(),
            state: state.into(),
        };
        progress(&snap("", "running"));
        let pool = rayon::ThreadPoolBuilder::new().num_threads(threads.max(1)).thread_name(|i| format!("bs-import-{i}")).build()?;
        let finish = |label: &str, o: Outcome| {
            match o {
                Outcome::Imported => imported.fetch_add(1, Ordering::SeqCst),
                Outcome::Duplicate => dups.fetch_add(1, Ordering::SeqCst),
                Outcome::Failed => failed.fetch_add(1, Ordering::SeqCst),
            };
            done.fetch_add(1, Ordering::SeqCst);
            progress(&snap(label, "running"));
        };
        pool.install(|| {
            // Same batching as migration: each book is staged and moved into
            // books/ (with its marker) using plain fsyncs, one durability
            // barrier covers the batch, then each book gets its own commit.
            // A full flush per file serialised the whole import on APFS.
            items.par_chunks(crate::migrate::NEW_BATCH).for_each(|chunk| {
                let mut staged: Vec<(i64, String, Vec<SrcFile>, Result<Staged>)> = Vec::new();
                for (idx, payload) in chunk {
                    if cancel.load(Ordering::SeqCst) {
                        break;
                    }
                    let files: Vec<SrcFile> = match serde_json::from_str(payload) {
                        Ok(f) => f,
                        Err(e) => {
                            let _ = self.finish_item(job, *idx, "failed", None, Some(&format!("bad job item: {e}")));
                            finish("", Outcome::Failed);
                            continue;
                        }
                    };
                    let label = files.first().map(|f| f.stem.clone()).unwrap_or_default();
                    match self.stage_item(job, *idx, &files) {
                        Ok(Some(s)) => staged.push((*idx, label, files, Ok(s))),
                        Ok(None) => finish(&label, Outcome::Duplicate),
                        Err(e) => staged.push((*idx, label, files, Err(e))),
                    }
                }
                if staged.iter().any(|s| s.3.is_ok()) {
                    // files, covers, OPFs, markers and renames of the whole
                    // batch durable before any of its commits
                    if let Err(e) = fsx::barrier(&self.root().join(BOOKS)) {
                        for s in staged.iter_mut() {
                            if let Ok(st) = &s.3 {
                                let _ = std::fs::remove_dir_all(&st.target);
                                s.3 = Err(anyhow!("{e:#}"));
                            }
                        }
                    }
                }
                for (idx, label, files, st) in staged {
                    let o = match st.and_then(|s| self.commit_item(job, idx, &files, s)) {
                        Ok(o) => o,
                        Err(e) => {
                            let _ = self.finish_item(job, idx, "failed", None, Some(&format!("{e:#}")));
                            Outcome::Failed
                        }
                    };
                    finish(&label, o);
                }
            })
        });
        if fsx::prof::on() {
            eprintln!("import-profile {}", fsx::prof::take());
        }
        let state = if cancel.load(Ordering::SeqCst) { "cancelled" } else { "done" };
        {
            let c = self.conn();
            if state == "cancelled" {
                c.execute("UPDATE job_item SET state='skipped', message='cancelled' WHERE job_id=? AND state='pending'", [job])?;
            }
            c.execute("UPDATE job SET state=?, updated_at=? WHERE id=?", params![state, now_ms(), job])?;
        }
        let p = snap("", state);
        progress(&p);
        Ok(p)
    }

    /// Plan + run in one go (CLI, tests).
    pub fn import(&self, inputs: &[PathBuf], threads: usize, progress: &(dyn Fn(&Progress) + Sync)) -> Result<Progress> {
        let job = self.create_import_job(inputs)?;
        self.run_job(job, threads, progress)
    }

    pub(crate) fn finish_item(&self, job: i64, idx: i64, state: &str, book: Option<i64>, msg: Option<&str>) -> Result<()> {
        let c = self.conn();
        c.execute("UPDATE job_item SET state=?, book_id=?, message=? WHERE job_id=? AND idx=?", params![state, book, msg, job, idx])?;
        c.execute("UPDATE job SET done=done+1, updated_at=? WHERE id=?", params![now_ms(), job])?;
        Ok(())
    }

    /// A book up to its rename into `books/` (still carrying its `.import`
    /// marker, so recovery drops it if the commit never happens), or `None`
    /// if it is a duplicate (recorded). Its syncs are plain fsyncs: the
    /// caller runs [`fsx::barrier`] before [`Self::commit_item`].
    fn stage_item(&self, job: i64, idx: i64, files: &[SrcFile]) -> Result<Option<Staged>> {
        let stage = self.staging().join(crate::new_uuid());
        let r = fsx::deferred(|| self.stage_item_in(job, idx, files, &stage));
        let _ = std::fs::remove_dir_all(&stage);
        r
    }

    fn stage_item_in(&self, job: i64, idx: i64, files: &[SrcFile], stage: &Path) -> Result<Option<Staged>> {
        anyhow::ensure!(!files.is_empty(), "empty item");
        // early duplicate check with known hashes (saves the copy)
        {
            let c = self.conn();
            for f in files {
                if let Some(d) = f.sha256.as_deref().map(|h| dup_of(&c, h)).transpose()?.flatten() {
                    drop(c);
                    let msg = format!("already in library: {}", d.title);
                    self.finish_item(job, idx, "duplicate", Some(d.book_id), Some(&msg))?;
                    return Ok(None);
                }
            }
        }
        std::fs::create_dir_all(stage)?;
        // 1) copy every file: .part → fsync → rename (inside staging)
        let mut copied: Vec<(usize, PathBuf, u64, String)> = Vec::new(); // (src idx, staged path, size, sha)
        for (i, f) in files.iter().enumerate() {
            let part = stage.join(format!("src-{i}.{}.part", f.ext));
            let (size, sha) = match &f.origin {
                Origin::File { path } => {
                    let known = self.cached_sha(f).or_else(|| f.sha256.clone());
                    // the hash must describe what is in the library: only trust
                    // a known hash for a clone of an unchanged source
                    let m = std::fs::metadata(path).with_context(|| format!("{}", path.display()))?;
                    let unchanged = m.len() == f.size && mtime_ns(&m) == f.mtime_ns;
                    let t = fsx::prof::start();
                    let (size, sha, _kind) = fsx::copy_into(path, &part, if unchanged { known.as_deref() } else { None })?;
                    fsx::prof::end(fsx::prof::COPY, t);
                    (size, sha)
                }
                Origin::Zip { .. } => {
                    let t = fsx::prof::start();
                    let mut w = std::fs::File::create(&part)?;
                    let (n, sha) = fsx::copy_hash(f.open()?, &mut w)?;
                    fsx::sync_file(&w)?;
                    fsx::prof::end(fsx::prof::COPY, t);
                    (n, sha)
                }
            };
            let fin = stage.join(format!("src-{i}.{}", f.ext));
            std::fs::rename(&part, &fin)?;
            copied.push((i, fin, size, sha));
        }
        // 2) metadata from the primary file (the staged copy)
        let p = primary_idx(files);
        let hook = self.hook.lock().unwrap().clone();
        let read = |i: usize| -> Meta {
            let f = &files[i];
            let path = &copied[i].1;
            hook.as_ref().and_then(|h| h(&f.format, path)).unwrap_or_else(|| extract::extract(&f.format, path))
        };
        let mut m = extract::finalize(&files[p].format, &files[p].stem, read(p));
        if m.cover.is_none() {
            for i in (0..files.len()).filter(|&i| i != p) {
                if let Some(c) = read(i).cover {
                    m.cover = Some(c);
                    break;
                }
            }
        }
        let title = m.title.clone().filter(|t| !t.trim().is_empty()).unwrap_or_else(|| files[p].stem.clone());
        let drm = m.drm;
        // 3) cover.jpg
        let t = fsx::prof::start();
        let cover = m.cover.take().and_then(|b| cover_jpeg(&b));
        fsx::prof::end(fsx::prof::COVER_READ, t);
        if let Some((jpg, _, _)) = &cover {
            let t = fsx::prof::start();
            fsx::write_atomic(&stage.join("cover.jpg"), jpg)?;
            fsx::prof::end(fsx::prof::COVER_WRITE, t);
        }
        // 4) identity + final names
        // (no scan of books/ per book, as in migration: O(n) each and done
        // under the DB lock. Only an exact-path clash takes the scanning way.)
        let t = fsx::prof::start();
        let (mut uuid, mut short) = self.fresh_id_db()?;
        let mut dir = sanitize::book_dir(&short, &title);
        if self.root().join(BOOKS).join(&dir).exists() {
            (uuid, short) = self.fresh_id()?;
            dir = sanitize::book_dir(&short, &title);
        }
        fsx::prof::end(fsx::prof::IDENTITY, t);
        let stem = sanitize::book_file_stem(&title, &m.authors);
        let mut names: Vec<String> = Vec::new();
        for (i, f) in files.iter().enumerate() {
            let mut n = sanitize::book_file(&dir, &stem, &f.ext);
            let mut k = 2;
            while names.iter().any(|x| x.eq_ignore_ascii_case(&n)) || n.eq_ignore_ascii_case("cover.jpg") || n.eq_ignore_ascii_case("metadata.opf") {
                n = sanitize::book_file(&dir, &format!("{stem} ({k})"), &f.ext);
                k += 1;
            }
            std::fs::rename(&copied[i].1, stage.join(&n))?;
            names.push(n);
        }
        let now = now_ms();
        let rel = format!("{BOOKS}/{dir}");
        let mut full = opf::BookFull {
            uuid: uuid.clone(),
            short_id: short.clone(),
            path: rel.clone(),
            title: title.clone(),
            title_sort: title_sort(&title),
            authors: m.authors.iter().map(|a| (a.clone(), bs_calibre::folder::author_sort(a))).collect(),
            series: m.series.iter().map(|(s, i)| (s.clone(), i.unwrap_or(1.0))).collect(),
            tags: m.tags.clone(),
            languages: m.languages.clone(),
            identifiers: m.identifiers.clone(),
            publisher: m.publisher.clone(),
            pubdate: m.pubdate.clone(),
            description: m.description.clone(),
            added_at: now,
            modified_at: now,
            has_cover: cover.is_some(),
            files: files
                .iter()
                .enumerate()
                .map(|(i, f)| opf::FileRec { format: f.format.clone(), name: names[i].clone(), size: copied[i].2 as i64, sha256: copied[i].3.clone(), role: "original".into() })
                .collect(),
            ..Default::default()
        };
        full.author_sort = full.authors.iter().map(|a| a.1.clone()).collect::<Vec<_>>().join(" & ");
        let t = fsx::prof::start();
        opf::write(stage, &full)?;
        fsx::prof::end(fsx::prof::OPF_WRITE, t);
        let t = fsx::prof::start();
        fsx::write_atomic(&stage.join(IMPORT_MARKER), uuid.as_bytes())?;
        fsx::prof::end(fsx::prof::MARKER, t);
        let t = fsx::prof::start();
        fsx::fsync_dir(stage);
        fsx::prof::end(fsx::prof::FSYNC_STAGE, t);
        // 5) into books/ (atomic rename); after the barrier the DB commit makes it real
        let t = fsx::prof::start();
        let target = self.root().join(&rel);
        anyhow::ensure!(!target.exists(), "{} exists", target.display());
        std::fs::rename(stage, &target).with_context(|| format!("move into {}", target.display()))?;
        fsx::prof::end(fsx::prof::RENAME_BOOKS, t);
        let shas = copied.into_iter().map(|c| c.3).collect();
        Ok(Some(Staged { target, full, shas, cover: cover.map(|c| (c.1, c.2, c.0.len())), drm }))
    }

    /// Commit one staged book (its own transaction, with its job_item); on
    /// a duplicate or an error its directory is removed again.
    fn commit_item(&self, job: i64, idx: i64, files: &[SrcFile], s: Staged) -> Result<Outcome> {
        let committed = (|| -> Result<Outcome> {
            let t = fsx::prof::start();
            let mut c = self.conn();
            fsx::prof::end(fsx::prof::DB_WAIT, t);
            let t = fsx::prof::start();
            let tx = c.transaction()?;
            for sha in &s.shas {
                if let Some(d) = dup_of(&tx, sha)? {
                    drop(tx);
                    drop(c);
                    let msg = format!("already in library: {}", d.title);
                    self.finish_item(job, idx, "duplicate", Some(d.book_id), Some(&msg))?;
                    return Ok(Outcome::Duplicate);
                }
            }
            let id = insert_book(&tx, &s.full, self.device(), files, &s.cover, s.drm)?;
            tx.execute("UPDATE job_item SET state='done', book_id=?, message=NULL WHERE job_id=? AND idx=?", params![id, job, idx])?;
            tx.execute("UPDATE job SET done=done+1, updated_at=? WHERE id=?", params![now_ms(), job])?;
            tx.commit()?;
            fsx::prof::end(fsx::prof::DB_TX, t);
            Ok(Outcome::Imported)
        })();
        match &committed {
            Ok(Outcome::Imported) => {
                let _ = std::fs::remove_file(s.target.join(IMPORT_MARKER));
            }
            _ => {
                let _ = std::fs::remove_dir_all(&s.target);
            }
        }
        committed
    }

    /// A UUIDv7 whose short id is unused in the DB (disk not scanned).
    fn fresh_id_db(&self) -> Result<(String, String)> {
        let c = self.conn();
        for _ in 0..16 {
            let u = crate::new_uuid();
            let s = short_id(&u);
            if !c.query_row("SELECT 1 FROM book WHERE short_id=?", [&s], |_| Ok(true)).optional()?.unwrap_or(false) {
                return Ok((u, s));
            }
        }
        bail!("could not allocate a book id")
    }

    /// A UUIDv7 whose short id is unused (DB and disk).
    pub(crate) fn fresh_id(&self) -> Result<(String, String)> {
        let c = self.conn();
        for _ in 0..16 {
            let u = crate::new_uuid();
            let s = short_id(&u);
            let used: bool = c.query_row("SELECT 1 FROM book WHERE short_id=?", [&s], |_| Ok(true)).optional()?.unwrap_or(false);
            let on_disk = std::fs::read_dir(self.root().join(BOOKS))
                .map(|rd| rd.flatten().any(|e| e.file_name().to_string_lossy().starts_with(&format!("{s} "))))
                .unwrap_or(false);
            if !used && !on_disk {
                return Ok((u, s));
            }
        }
        bail!("could not allocate a book id")
    }
}

fn insert_book(tx: &Transaction, b: &opf::BookFull, device: &str, src: &[SrcFile], cover: &Option<(u32, u32, usize)>, drm: bool) -> Result<i64> {
    let now = b.added_at;
    tx.execute(
        "INSERT INTO book(uuid, short_id, path, title, title_sort, author_sort, description, publisher, pubdate, rating,
                          added_at, modified_at, updated_at, origin_device)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, 0, ?10, ?10, ?10, ?11)",
        params![b.uuid, b.short_id, b.path, b.title, b.title_sort, b.author_sort, b.description, b.publisher, b.pubdate, now, device],
    )?;
    let id = tx.last_insert_rowid();
    crate::edit::set_authors(tx, id, &b.authors.iter().map(|a| a.0.clone()).collect::<Vec<_>>(), device, now)?;
    crate::edit::set_series(tx, id, &b.series, device, now)?;
    crate::edit::set_tags(tx, id, &b.tags, device, now)?;
    crate::edit::set_languages(tx, id, &b.languages)?;
    crate::edit::set_identifiers(tx, id, &b.identifiers)?;
    for (f, s) in b.files.iter().zip(src) {
        tx.execute(
            "INSERT INTO file(uuid, book_id, format, name, size, sha256, mtime, role, drm_flag, source_path, updated_at, origin_device)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, 'original', ?8, ?9, ?10, ?11)",
            params![crate::new_uuid(), id, f.format, f.name, f.size, f.sha256, (s.mtime_ns / 1_000_000) as i64, drm, s.display(), now, device],
        )?;
    }
    if let Some((w, h, _)) = cover {
        tx.execute("INSERT INTO cover(book_id, name, w, h, source, updated_at) VALUES (?1, 'cover.jpg', ?2, ?3, 'embedded', ?4)", params![id, w, h, now])?;
    }
    Ok(id)
}

#[allow(dead_code)]
fn _assert_send_sync() {
    fn f<T: Send + Sync>() {}
    f::<Library>();
    let _ = anyhow!("");
}
