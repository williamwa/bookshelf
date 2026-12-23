//! E-readers over USB (F-301 Kobo, F-303 Kindle, F-307 devices page) on top
//! of [`bs_device`].
//!
//! * Detection is a cheap scan of the mount points; a watcher thread (started
//!   by the first `devices_list`) rescans every 3 s and emits
//!   `devices-changed` when the set of connected devices changes.
//! * `<data dir>/devices.json` remembers devices seen before (shown offline,
//!   "forget" removes them) and which library book each file we sent is, so
//!   a sent book maps back even when its metadata can't be read.
//! * Sending and importing notes are jobs in the activity registry
//!   ([`crate::jobs`]): "device-send" / "device-notes", with progress and
//!   cancel. One operation per device at a time.
//! * The device is written to only by send / delete; reading the Kobo
//!   database works on a temp copy.

use super::{authors_of, AppState};
use crate::jobs;
use crate::userdata::{now_ms, Ann, BookRef, Store};
use bs_calibre::Library;
use bs_device::{Device, DeviceBook, Kind, LibBook, Matcher, MetaCache, SendPlan};
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use tauri::Emitter;

type St<'a> = tauri::State<'a, Arc<AppState>>;

// ---------------------------------------------------------------- manifest

#[derive(Serialize, Deserialize, Default, Clone)]
struct Known {
    name: String,
    kind: Option<Kind>,
    model: Option<String>,
    last_seen: i64,
    books: Option<usize>,
}

#[derive(Serialize, Deserialize, Clone)]
struct Sent {
    /// Library registry id and book uuid.
    lib: String,
    book: String,
    at: i64,
}

#[derive(Serialize, Deserialize, Default)]
struct Manifest {
    #[serde(default)]
    known: BTreeMap<String, Known>,
    /// device id → device-relative path → book.
    #[serde(default)]
    sent: BTreeMap<String, BTreeMap<String, Sent>>,
}

fn manifest_path() -> PathBuf {
    bs_calibre::attach::default_data_dir().join("devices.json")
}

/// Library uuid → row.
type UuidRows = Arc<HashMap<String, usize>>;
struct Reg {
    man: Option<Manifest>,
    cache: MetaCache,
    /// (library gen, lib id) → matcher + uuid → row.
    matcher: Option<(u64, Arc<Matcher>, UuidRows)>,
    busy: HashSet<String>,
    watching: bool,
}

static REG: OnceLock<Mutex<Reg>> = OnceLock::new();

fn reg<T>(f: impl FnOnce(&mut Reg) -> T) -> T {
    let m = REG.get_or_init(|| Mutex::new(Reg { man: None, cache: MetaCache::default(), matcher: None, busy: HashSet::new(), watching: false }));
    f(&mut m.lock().unwrap())
}

fn with_man<T>(save: bool, f: impl FnOnce(&mut Manifest) -> T) -> T {
    reg(|r| {
        let m = r.man.get_or_insert_with(|| std::fs::read(manifest_path()).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default());
        let out = f(m);
        if save {
            let p = manifest_path();
            let _ = std::fs::create_dir_all(p.parent().unwrap());
            let tmp = p.with_extension("json.tmp");
            if std::fs::write(&tmp, serde_json::to_vec_pretty(m).unwrap_or_default()).is_ok() {
                let _ = std::fs::rename(&tmp, &p);
            }
        }
        out
    })
}

/// Marks a device busy for the life of the guard.
struct Busy(String);

impl Busy {
    fn take(id: &str) -> Result<Busy, String> {
        if reg(|r| r.busy.insert(id.to_string())) {
            Ok(Busy(id.to_string()))
        } else {
            Err("E:DEVICE_BUSY".into())
        }
    }
}

impl Drop for Busy {
    fn drop(&mut self) {
        reg(|r| r.busy.remove(&self.0));
    }
}

// ---------------------------------------------------------------- devices

#[derive(Serialize, Clone, PartialEq)]
pub struct DeviceDto {
    id: String,
    kind: Kind,
    name: String,
    model: Option<String>,
    serial: Option<String>,
    firmware: Option<String>,
    root: String,
    free: Option<u64>,
    total: Option<u64>,
    supported: bool,
    formats: Vec<String>,
    /// Folder on the device that sent books go into ("" while offline).
    dir: &'static str,
    connected: bool,
    last_seen: Option<i64>,
    books: Option<usize>,
    busy: bool,
}

fn dto(d: &Device, k: Option<&Known>, busy: bool) -> DeviceDto {
    DeviceDto {
        id: d.id.clone(),
        kind: d.kind,
        name: d.name.clone(),
        model: d.model.clone(),
        serial: d.serial.clone(),
        firmware: d.firmware.clone(),
        root: d.root.display().to_string(),
        free: d.free,
        total: d.total,
        supported: d.supported,
        formats: d.formats.clone(),
        dir: bs_device::send_dir(d),
        connected: true,
        last_seen: k.map(|k| k.last_seen),
        books: k.and_then(|k| k.books),
        busy,
    }
}

/// Connected devices first, then remembered ones (offline). Updates last-seen.
fn list() -> Vec<DeviceDto> {
    let found = bs_device::scan();
    let now = now_ms();
    let busy = reg(|r| r.busy.clone());
    with_man(!found.is_empty(), |m| {
        let mut out = Vec::new();
        for d in &found {
            if d.supported {
                let k = m.known.entry(d.id.clone()).or_default();
                k.name = d.name.clone();
                k.kind = Some(d.kind);
                k.model = d.model.clone();
                k.last_seen = now;
            }
            out.push(dto(d, m.known.get(&d.id), busy.contains(&d.id)));
        }
        for (id, k) in &m.known {
            if !found.iter().any(|d| &d.id == id) {
                out.push(DeviceDto {
                    id: id.clone(),
                    kind: k.kind.unwrap_or(Kind::Kobo),
                    name: k.name.clone(),
                    model: k.model.clone(),
                    serial: None,
                    firmware: None,
                    root: String::new(),
                    free: None,
                    total: None,
                    supported: true,
                    formats: vec![],
                    dir: "",
                    connected: false,
                    last_seen: Some(k.last_seen),
                    books: k.books,
                    busy: false,
                });
            }
        }
        out
    })
}

fn connected(id: &str) -> Result<Device, String> {
    bs_device::scan().into_iter().find(|d| d.id == id).ok_or_else(|| "E:DEVICE_GONE".to_string())
}

fn watch(app: tauri::AppHandle) {
    if reg(|r| std::mem::replace(&mut r.watching, true)) {
        return;
    }
    std::thread::spawn(move || {
        let key = |v: &[Device]| v.iter().map(|d| format!("{}@{}", d.id, d.root.display())).collect::<Vec<_>>();
        let mut last = key(&bs_device::scan());
        loop {
            std::thread::sleep(std::time::Duration::from_secs(3));
            let now = key(&bs_device::scan());
            if now != last {
                last = now;
                let _ = app.emit("devices-changed", list());
            }
        }
    });
}

#[tauri::command]
pub async fn devices_list(app: tauri::AppHandle) -> Result<Vec<DeviceDto>, String> {
    watch(app);
    crate::bookshelf::blocking(|| Ok(list())).await
}

/// Forget a remembered device (and which books were sent to it).
#[tauri::command]
pub fn device_forget(id: String) {
    with_man(true, |m| {
        m.known.remove(&id);
        m.sent.remove(&id);
    });
}

/// Eject (macOS diskutil / Linux udisksctl or gio / Windows volume eject): see `bs_device::eject`.
#[tauri::command]
pub async fn device_eject(id: String) -> Result<(), String> {
    crate::bookshelf::blocking(move || {
        let d = connected(&id)?;
        // no send / delete may start while the volume is being locked and ejected (Windows retries ~5 s)
        let _busy = Busy::take(&id)?;
        bs_device::eject(&d.root).map_err(|e| format!("E:EJECT_FAILED|{}", serde_json::json!({"error": e.to_string()})))
    })
    .await
}

// ---------------------------------------------------------------- matching

/// The active library: registry id + index (with its generation).
fn active(st: &AppState) -> Result<(String, Arc<super::Loaded>), String> {
    let id = jobs::lib_of(st).0;
    if id.is_empty() {
        return Err("E:NO_LIBRARY".into());
    }
    Ok((id, st.wait_lib()?))
}

fn matcher(l: &super::Loaded) -> (Arc<Matcher>, Arc<HashMap<String, usize>>) {
    if let Some((g, m, u)) = reg(|r| r.matcher.clone()) {
        if g == l.gen {
            return (m, u);
        }
    }
    let lib = &l.lib;
    let mut isbn: HashMap<u32, Vec<String>> = HashMap::new();
    for (r, t, v) in &lib.identifiers {
        if t == "isbn" {
            isbn.entry(*r).or_default().push(v.clone());
        }
    }
    let books = (0..lib.ids.len()).map(|r| LibBook {
        id: r as u32,
        uuid: lib.uuid.get(r).to_string(),
        title: lib.title.get(r).to_string(),
        authors: lib.authors.of(r).iter().map(|&a| lib.dict_authors.name.get(a as usize).to_string()).collect(),
        isbn: isbn.remove(&(r as u32)).unwrap_or_default(),
    });
    let m = Arc::new(Matcher::new(books));
    let u: Arc<HashMap<String, usize>> = Arc::new((0..lib.ids.len()).filter(|&r| !lib.uuid.get(r).is_empty()).map(|r| (lib.uuid.get(r).to_string(), r)).collect());
    reg(|r| r.matcher = Some((l.gen, m.clone(), u.clone())));
    (m, u)
}

/// Row of the library book a device book is: what we sent there, else metadata.
fn resolve(dev: &str, lib_id: &str, m: &Matcher, by_uuid: &HashMap<String, usize>, sent: &BTreeMap<String, BTreeMap<String, Sent>>, b: &DeviceBook) -> Option<(usize, &'static str)> {
    if let Some(s) = sent.get(dev).and_then(|x| x.get(&b.path)).filter(|s| s.lib == lib_id) {
        if let Some(&r) = by_uuid.get(&s.book) {
            return Some((r, "sent"));
        }
    }
    let isbn: Vec<String> = b.isbn.iter().cloned().collect();
    m.find(&b.idents, &isbn, &b.title, &b.authors).map(|(r, why)| (r as usize, why))
}

fn book_ref(lib_id: &str, lib: &Library, r: usize) -> BookRef {
    let id = lib.ids[r];
    let uuid = lib.uuid.get(r);
    BookRef { lib: lib_id.into(), book: if uuid.is_empty() { format!("id:{id}") } else { uuid.into() }, bid: id, title: lib.title.get(r).into(), authors: authors_of(lib, r) }
}

// ---------------------------------------------------------------- books on a device

#[derive(Serialize)]
pub struct DeviceBookDto {
    #[serde(flatten)]
    b: DeviceBook,
    /// Library book id when matched (in the active library).
    book_id: Option<i64>,
    /// "sent" | "uuid" | "isbn" | "title-author" | "title"
    why: Option<&'static str>,
    cover: bool,
    v: i64,
}

#[tauri::command]
pub async fn device_books(state: St<'_>, id: String) -> Result<Vec<DeviceBookDto>, String> {
    let st = state.inner().clone();
    crate::bookshelf::blocking(move || {
        let d = connected(&id)?;
        let books = reg(|r| bs_device::list_books(&d, &mut r.cache)).map_err(|e| format!("{e:#}"))?;
        with_man(true, |m| {
            if let Some(k) = m.known.get_mut(&id) {
                k.books = Some(books.iter().filter(|b| !b.store).count());
            }
        });
        let (lib_id, l) = match active(&st) {
            Ok(x) => x,
            Err(_) => return Ok(books.into_iter().map(|b| DeviceBookDto { b, book_id: None, why: None, cover: false, v: 0 }).collect()),
        };
        let (m, u) = matcher(&l);
        let lib = &l.lib;
        Ok(with_man(false, |man| {
            books
                .into_iter()
                .map(|b| {
                    let hit = resolve(&id, &lib_id, &m, &u, &man.sent, &b);
                    DeviceBookDto { book_id: hit.map(|h| lib.ids[h.0]), why: hit.map(|h| h.1), cover: hit.is_some_and(|h| lib.has_cover[h.0]), v: hit.map_or(0, |h| lib.last_modified[h.0]), b }
                })
                .collect()
        }))
    })
    .await
}

#[tauri::command]
pub async fn device_delete(id: String, paths: Vec<String>) -> Result<usize, String> {
    crate::bookshelf::blocking(move || {
        let d = connected(&id)?;
        let _b = Busy::take(&id)?;
        let mut n = 0;
        let mut errs = Vec::new();
        for p in &paths {
            match bs_device::delete_book(&d, p) {
                Ok(()) => n += 1,
                Err(e) => errs.push(format!("{p}: {e:#}")),
            }
        }
        with_man(true, |m| {
            if let Some(s) = m.sent.get_mut(&id) {
                for p in &paths {
                    s.remove(p);
                }
            }
        });
        if errs.is_empty() {
            Ok(n)
        } else {
            Err(errs.join("\n"))
        }
    })
    .await
}

// ---------------------------------------------------------------- send

fn cover_bytes(lib: &Library, r: usize) -> Option<Vec<u8>> {
    if !lib.has_cover[r] {
        return None;
    }
    let p = lib.cover_path(r)?;
    let p = if lib.folder.is_some() { p } else { crate::hardening::calibre_file(&lib.root, &p).ok()? };
    std::fs::read(p).ok()
}

/// Run `ebook-convert in out`, killed when `cancel` is set.
fn convert(exe: &Path, src: &Path, dst: &Path, cancel: &AtomicBool) -> Result<(), String> {
    let mut c = std::process::Command::new(exe)
        .arg(src)
        .arg(dst)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .map_err(|e| format!("ebook-convert: {e}"))?;
    let mut err = c.stderr.take();
    let tail = std::thread::spawn(move || {
        let mut s = String::new();
        if let Some(e) = err.as_mut() {
            let _ = std::io::Read::read_to_string(e, &mut s);
        }
        s
    });
    loop {
        if let Some(st) = c.try_wait().map_err(|e| e.to_string())? {
            let msg = tail.join().unwrap_or_default();
            if st.success() && dst.is_file() {
                return Ok(());
            }
            let last = msg.lines().rev().find(|l| !l.trim().is_empty()).unwrap_or("").to_string();
            return Err(format!("E:CONVERT_FAILED|{}", serde_json::json!({"error": last})));
        }
        if cancel.load(Ordering::Relaxed) {
            let _ = c.kill();
            let _ = c.wait();
            return Err("CANCELLED".into());
        }
        std::thread::sleep(std::time::Duration::from_millis(150));
    }
}

/// Prepare and copy one library book. Returns (device path, report warnings).
fn send_one(d: &Device, lib: &Library, r: usize, tmp: &Path, exe: Option<&Path>, cancel: &AtomicBool, taken: &dyn Fn(&str) -> bool) -> Result<(String, Vec<String>), String> {
    let files = lib.format_files(r).map_err(|e| e.to_string())?;
    let fmts: Vec<String> = files.iter().map(|f| f.0.clone()).collect();
    let plan = bs_device::plan_send(d.kind, &fmts, exe.is_some());
    let file = |f: &str| -> Result<PathBuf, String> {
        let p = files.iter().find(|x| x.0 == f).map(|x| x.1.clone()).ok_or_else(|| format!("E:NO_FORMAT_FILE|{}", serde_json::json!({"fmt": f})))?;
        crate::hardening::library_file(lib, &p)
    };
    let meta = crate::kindle::out_meta(lib, r);
    let uuid = lib.uuid.get(r).to_string();
    let rel = |ext: &str| bs_device::target_rel(bs_device::send_dir(d), &meta.title, &meta.authors, ext, &uuid, taken);
    let epub_src = || file("EPUB").or_else(|_| file("KEPUB"));
    let (src, rel, warnings): (PathBuf, String, Vec<String>) = match plan {
        SendPlan::Copy(f) => {
            let ext = if f == "KEPUB" { "kepub.epub".to_string() } else { f.to_lowercase() };
            (file(&f)?, rel(&ext), vec![])
        }
        SendPlan::Kepub => {
            let out = tmp.join(format!("{r}.kepub.epub"));
            let rep = bs_epubout::prepare(&epub_src()?, &out, &meta, cover_bytes(lib, r).as_deref(), &bs_epubout::Options { kepub: true }).map_err(|e| format!("{e:#}"))?;
            (out, rel("kepub.epub"), rep.warnings)
        }
        SendPlan::ConvertAzw3 => {
            let mid = tmp.join(format!("{r}.epub"));
            let rep = bs_epubout::prepare(&epub_src()?, &mid, &meta, cover_bytes(lib, r).as_deref(), &bs_epubout::Options { kepub: false }).map_err(|e| format!("{e:#}"))?;
            let out = tmp.join(format!("{r}.azw3"));
            convert(exe.unwrap(), &mid, &out, cancel)?;
            (out, rel("azw3"), rep.warnings)
        }
        SendPlan::NeedsConverter => return Err("NEEDS_CONVERTER".into()),
        SendPlan::Unsupported => return Err(format!("UNSUPPORTED:{}", fmts.join("/"))),
    };
    if cancel.load(Ordering::Relaxed) {
        return Err("CANCELLED".into());
    }
    bs_device::send_file(d, &src, &rel).map_err(|e| {
        let s = format!("{e:#}");
        if s.contains("NO_SPACE") {
            "NO_SPACE".to_string()
        } else {
            s
        }
    })?;
    Ok((rel, warnings))
}

/// Internal send codes → UI error codes (`E:…`, translated by the frontend's errMsg) for the activity list.
fn err_text(e: &str) -> String {
    match e {
        "NO_SPACE" => "E:NO_SPACE".into(),
        "NEEDS_CONVERTER" => "E:NEEDS_CONVERTER".into(),
        _ if e.starts_with("UNSUPPORTED:") => format!("E:DEVICE_UNSUPPORTED|{}", serde_json::json!({"fmts": &e["UNSUPPORTED:".len()..]})),
        _ => e.into(),
    }
}

/// Send library books to a device; returns the job id at once.
#[tauri::command]
pub async fn device_send(app: tauri::AppHandle, state: St<'_>, id: String, books: Vec<i64>) -> Result<u64, String> {
    let st = state.inner().clone();
    let d = crate::bookshelf::blocking({
        let id = id.clone();
        move || connected(&id)
    })
    .await?;
    if !d.supported {
        return Err("E:MTP_UNSUPPORTED".into());
    }
    let busy = Busy::take(&id)?;
    let cancel = Arc::new(AtomicBool::new(false));
    let c2 = cancel.clone();
    let job = jobs::start(&app, "device-send", jobs::lib_of(&st), None, Some(Box::new(move || c2.store(true, Ordering::Relaxed))));
    std::thread::spawn(move || {
        let _busy = busy;
        let r = (|| -> Result<serde_json::Value, String> {
            let (lib_id, l) = active(&st)?;
            let lib = &l.lib;
            let exe = if d.kind == Kind::Kindle { bs_send::convert::find() } else { None };
            let tmp = tempfile::Builder::new().prefix("bs-send-").tempdir().map_err(|e| e.to_string())?;
            let (mut sent, mut failed, mut bytes, mut warn) = (0usize, 0usize, 0u64, 0usize);
            let mut errors = Vec::new();
            let total = books.len();
            for (i, bid) in books.iter().enumerate() {
                if cancel.load(Ordering::Relaxed) {
                    break;
                }
                let Ok(r) = lib.ids.binary_search(bid) else {
                    failed += 1;
                    continue;
                };
                let title = lib.title.get(r).to_string();
                jobs::progress(&app, job, i, total, failed, &title);
                let uuid = lib.uuid.get(r).to_string();
                // a path is taken when it holds something that isn't this book
                let taken = |rel: &str| {
                    bs_device::device_path(&d, rel).is_ok_and(|p| p.exists()) && with_man(false, |m| m.sent.get(&d.id).and_then(|s| s.get(rel)).is_none_or(|s| s.book != uuid))
                };
                match send_one(&d, lib, r, tmp.path(), exe.as_deref(), &cancel, &taken) {
                    Ok((rel, w)) => {
                        sent += 1;
                        warn += w.len();
                        bytes += bs_device::device_path(&d, &rel).ok().and_then(|p| std::fs::metadata(p).ok()).map_or(0, |m| m.len());
                        with_man(true, |m| {
                            m.sent.entry(d.id.clone()).or_default().insert(rel, Sent { lib: lib_id.clone(), book: uuid.clone(), at: now_ms() });
                        });
                    }
                    Err(e) if e == "CANCELLED" => break,
                    Err(e) => {
                        failed += 1;
                        let stop = e == "NO_SPACE";
                        errors.push(format!("{title}: {}", err_text(&e)));
                        if stop {
                            break;
                        }
                    }
                }
                jobs::progress(&app, job, i + 1, total, failed, "");
            }
            Ok(json!({ "device": d.name, "deviceId": d.id, "sent": sent, "failed": failed, "bytes": bytes, "warnings": warn, "errors": errors, "converter": exe.is_some() }))
        })();
        match r {
            Ok(s) => {
                let errors: Vec<String> = s["errors"].as_array().map(|a| a.iter().filter_map(|x| x.as_str().map(String::from)).collect()).unwrap_or_default();
                let sent = s["sent"].as_u64().unwrap_or(0);
                let state = if cancel.load(Ordering::Relaxed) {
                    "cancelled"
                } else if sent == 0 && !errors.is_empty() {
                    "failed"
                } else {
                    "done"
                };
                let err = (state == "failed").then(|| errors.first().cloned().unwrap_or_default());
                jobs::finish(&app, job, state, err, errors, Some(s));
            }
            Err(e) => jobs::finish(&app, job, "failed", Some(e), vec![], None),
        }
        let _ = app.emit("devices-changed", list());
    });
    Ok(job)
}

// ---------------------------------------------------------------- import notes

#[derive(Default, Serialize, Debug, PartialEq)]
pub struct ImportSummary {
    pub added: usize,
    pub filled: usize,
    pub skipped: usize,
    /// Device books with annotations matched to library books.
    pub books: usize,
    /// Titles with annotations not found in the library.
    pub unmatched: Vec<String>,
    /// Kobo reading states applied (reading / finished).
    pub status: usize,
    /// Bookmarks / dog-ears are not imported (no position the reader can use).
    pub bookmarks: usize,
}

/// Import highlights/notes (and Kobo reading state) from `d` into `store`.
/// `resolve` maps a device book to a library book; `epub_of` gives the
/// library EPUB the reader opens for it, where Kobo highlights are located
/// (`bs_device::kobo_loc`): a located highlight gets the reader's CFI as its
/// position and id (like the reader's own highlights), others keep
/// `kobo-<BookmarkID>` and no position.
pub fn import_into(
    d: &Device,
    books: &[DeviceBook],
    resolve: &dyn Fn(&DeviceBook) -> Option<BookRef>,
    epub_of: &dyn Fn(&BookRef) -> Option<PathBuf>,
    store: &Store,
    cancel: &AtomicBool,
    progress: &dyn Fn(usize, usize, &str),
) -> Result<ImportSummary, String> {
    let mut s = ImportSummary::default();
    let mut unmatched = BTreeMap::new();
    let put = |b: &BookRef, a: &Ann, s: &mut ImportSummary| -> Result<(), String> {
        match store.import_ann(b, a)? {
            1 => s.added += 1,
            2 => s.filled += 1,
            _ => s.skipped += 1,
        }
        Ok(())
    };
    match d.kind {
        Kind::Kobo => {
            let db = bs_device::kobo::read_db(&d.root).map_err(|e| format!("E:DEVICE_READ|{}", serde_json::json!({"file": "KoboReader.sqlite", "error": format!("{e:#}")})))?;
            let by_cid: HashMap<&str, &DeviceBook> = books.iter().filter_map(|b| b.content_id.as_deref().map(|c| (c, b))).collect();
            let mut refs: HashMap<String, Option<BookRef>> = HashMap::new();
            let mut matched = HashSet::new();
            let mut epubs: HashMap<String, Option<bs_epubout::cfi::Epub>> = HashMap::new();
            let total = db.bookmarks.len() + books.len();
            for (i, bm) in db.bookmarks.iter().enumerate() {
                if cancel.load(Ordering::Relaxed) {
                    return Err("CANCELLED".into());
                }
                if bm.hidden {
                    continue;
                }
                if bm.kind == "dogear" || bm.text.trim().is_empty() && bm.annotation.trim().is_empty() {
                    s.bookmarks += 1;
                    continue;
                }
                let Some(db_book) = by_cid.get(bm.volume_id.as_str()) else {
                    *unmatched.entry(bm.volume_id.clone()).or_insert(0) += 1;
                    continue;
                };
                let r = refs.entry(bm.volume_id.clone()).or_insert_with(|| resolve(db_book)).clone();
                let Some(b) = r else {
                    *unmatched.entry(db_book.title.clone()).or_insert(0) += 1;
                    continue;
                };
                if i % 20 == 0 {
                    progress(i, total, &db_book.title);
                }
                matched.insert(b.book.clone());
                let loc = epubs.entry(b.book.clone()).or_insert_with(|| epub_of(&b).and_then(|p| bs_epubout::cfi::Epub::open(&p).ok())).as_mut().and_then(|e| bs_device::kobo_loc::locate(e, bm));
                let legacy = format!("kobo-{}", bm.id);
                let mut extra = json!({ "source": "kobo", "device": d.id, "chapterProgress": bm.chapter_progress, "koboId": bm.id });
                let (id, cfi, pos) = match &loc {
                    Some(l) => {
                        extra["index"] = json!(l.index);
                        (l.cfi.clone(), l.cfi.clone(), l.order)
                    }
                    None => (legacy.clone(), String::new(), bm.chapter_index.unwrap_or(0).max(0) as f64 + bm.chapter_progress.unwrap_or(0.0).clamp(0.0, 0.999)),
                };
                let a = Ann {
                    id,
                    kind: "hl".into(),
                    cfi,
                    color: bs_device::kobo::color_name(bm.color).or(Some("yellow".into())),
                    text: bm.text.trim().to_string(),
                    note: bm.annotation.trim().to_string(),
                    chapter: bm.chapter.clone().unwrap_or_default(),
                    pos,
                    fraction: None,
                    extra: Some(extra),
                    created: bm.created.as_deref().and_then(bs_device::kobo::date_ms).unwrap_or(0),
                    updated: 0,
                };
                // imported before it could be located: give that one its position
                if loc.is_some() && store.relocate_ann(&b, &legacy, &a)? {
                    s.filled += 1;
                    continue;
                }
                put(&b, &a, &mut s)?;
            }
            // reading state: finished / reading, never downgrading what the user set
            for (i, db_book) in books.iter().enumerate() {
                let st = match db_book.read_status {
                    Some(2) => "done",
                    Some(1) => "reading",
                    _ => continue,
                };
                let r = match db_book.content_id.as_ref().and_then(|c| refs.get(c)) {
                    Some(r) => r.clone(),
                    None => resolve(db_book),
                };
                let Some(b) = r else { continue };
                progress(db.bookmarks.len() + i, total, &db_book.title);
                let cur = store.reading(&b)?.status;
                let apply = match st {
                    "done" => cur.as_deref() != Some("done"),
                    _ => cur.is_none() || cur.as_deref() == Some("want"),
                };
                if apply {
                    store.set_status(&b, Some(st))?;
                    s.status += 1;
                }
            }
            s.books = matched.len();
        }
        Kind::Kindle => {
            let p = d.root.join("documents/My Clippings.txt");
            let raw = match std::fs::metadata(&p) {
                Ok(m) if m.len() > 64 << 20 => return Err("E:CLIPPINGS_TOO_BIG".into()),
                Ok(_) => std::fs::read(&p).map_err(|e| format!("E:DEVICE_READ|{}", serde_json::json!({"file": "My Clippings.txt", "error": e.to_string()})))?,
                Err(_) => vec![],
            };
            let text = String::from_utf8_lossy(&raw);
            let clips = bs_device::kindle::parse_clippings(&text);
            s.bookmarks = clips.iter().filter(|c| c.kind == bs_device::kindle::ClipKind::Bookmark).count();
            let anns = bs_device::kindle::to_anns(&clips);
            let mut refs: HashMap<(String, Vec<String>), Option<BookRef>> = HashMap::new();
            let mut matched = HashSet::new();
            let total = anns.len();
            for (i, a) in anns.iter().enumerate() {
                if cancel.load(Ordering::Relaxed) {
                    return Err("CANCELLED".into());
                }
                if a.kind == "bookmark" {
                    continue;
                }
                let r = refs
                    .entry((a.title.clone(), a.authors.clone()))
                    .or_insert_with(|| {
                        // a file on the Kindle with this title first (it may be one we sent), then metadata
                        books.iter().find(|b| b.title == a.title).and_then(resolve).or_else(|| resolve(&DeviceBook { title: a.title.clone(), authors: a.authors.clone(), ..Default::default() }))
                    })
                    .clone();
                let Some(b) = r else {
                    *unmatched.entry(a.title.clone()).or_insert(0) += 1;
                    continue;
                };
                if i % 20 == 0 {
                    progress(i, total, &a.title);
                }
                matched.insert(b.book.clone());
                let pos = a.loc.map(|l| l.0 as f64).or(a.page.map(f64::from)).unwrap_or(0.0);
                let ann = Ann {
                    id: a.id.clone(),
                    kind: "hl".into(),
                    cfi: String::new(),
                    color: Some("yellow".into()),
                    text: a.text.clone(),
                    note: a.note.clone(),
                    chapter: String::new(),
                    pos,
                    fraction: None,
                    extra: Some(json!({ "source": "kindle", "device": d.id, "loc": a.loc.map(|l| format!("{}-{}", l.0, l.1)), "page": a.page })),
                    created: a.created.unwrap_or(0),
                    updated: 0,
                };
                put(&b, &ann, &mut s)?;
            }
            s.books = matched.len();
        }
        Kind::Mtp => return Err("E:MTP_UNSUPPORTED".into()),
    }
    s.unmatched = unmatched.into_keys().filter(|k| !k.starts_with("file://")).take(50).collect();
    Ok(s)
}

/// Import highlights / notes / reading state from a device; returns the job id.
#[tauri::command]
pub async fn device_import(app: tauri::AppHandle, state: St<'_>, id: String) -> Result<u64, String> {
    let st = state.inner().clone();
    let d = crate::bookshelf::blocking({
        let id = id.clone();
        move || connected(&id)
    })
    .await?;
    if !d.supported {
        return Err("E:MTP_UNSUPPORTED".into());
    }
    let busy = Busy::take(&id)?;
    let cancel = Arc::new(AtomicBool::new(false));
    let c2 = cancel.clone();
    let job = jobs::start(&app, "device-notes", jobs::lib_of(&st), None, Some(Box::new(move || c2.store(true, Ordering::Relaxed))));
    std::thread::spawn(move || {
        let _busy = busy;
        let r = (|| -> Result<ImportSummary, String> {
            let (lib_id, l) = active(&st)?;
            let books = reg(|r| bs_device::list_books(&d, &mut r.cache)).map_err(|e| format!("{e:#}"))?;
            let (m, u) = matcher(&l);
            let sent = with_man(false, |man| man.sent.get(&d.id).cloned().map(|s| BTreeMap::from([(d.id.clone(), s)])).unwrap_or_default());
            let lib = &l.lib;
            let resolve = |b: &DeviceBook| resolve(&d.id, &lib_id, &m, &u, &sent, b).map(|(r, _)| book_ref(&lib_id, lib, r));
            // the file the reader opens (EPUB before KEPUB), so CFIs fit it
            let epub_of = |b: &BookRef| -> Option<PathBuf> {
                let r = u.get(&b.book).copied().or_else(|| lib.ids.iter().position(|&i| i == b.bid))?;
                let files = lib.format_files(r).ok()?;
                let f = files.iter().find(|x| x.0 == "EPUB").or_else(|| files.iter().find(|x| x.0 == "KEPUB"))?;
                crate::hardening::library_file(lib, &f.1).ok()
            };
            let prog = |i: usize, n: usize, cur: &str| jobs::progress(&app, job, i, n, 0, cur);
            import_into(&d, &books, &resolve, &epub_of, st.ud(), &cancel, &prog)
        })();
        match r {
            Ok(s) => {
                let total = s.added + s.filled + s.skipped;
                jobs::progress(&app, job, total, total, 0, "");
                let errors = s.unmatched.iter().map(|t| format!("{t}: E:NOT_IN_LIBRARY")).collect();
                jobs::finish(&app, job, "done", None, errors, Some(json!({ "device": d.name, "deviceId": d.id, "summary": s })));
            }
            Err(e) if e == "CANCELLED" => jobs::finish(&app, job, "cancelled", None, vec![], None),
            Err(e) => jobs::finish(&app, job, "failed", Some(e), vec![], None),
        }
    });
    Ok(job)
}

/// `ebook-convert` path, if found (the UI explains EPUB → Kindle).
#[tauri::command]
pub fn device_converter() -> Option<String> {
    bs_send::convert::find().map(|p| p.display().to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn kobo_device(root: &Path) -> Device {
        std::fs::create_dir_all(root.join(".kobo")).unwrap();
        std::fs::write(root.join(".kobo/version"), "N1,4.1,4.38.21908,x,y,00000000-0000-0000-0000-000000000387").unwrap();
        let c = rusqlite::Connection::open(root.join(".kobo/KoboReader.sqlite")).unwrap();
        c.execute_batch(
            "CREATE TABLE content (ContentID TEXT NOT NULL PRIMARY KEY, ContentType TEXT NOT NULL, MimeType TEXT NOT NULL, Title TEXT, Attribution TEXT,
               DateLastRead TEXT, ReadStatus INTEGER, ___FileSize INTEGER, ___PercentRead INTEGER, VolumeIndex INTEGER, ___UserID TEXT NOT NULL);
             CREATE TABLE Bookmark (BookmarkID TEXT NOT NULL PRIMARY KEY, VolumeID TEXT NOT NULL, ContentID TEXT NOT NULL, Text TEXT, Annotation TEXT,
               DateCreated TEXT, ChapterProgress REAL NOT NULL DEFAULT 0, Hidden BOOL NOT NULL DEFAULT 0, Type TEXT, Color INTEGER);
             INSERT INTO content VALUES('file:///mnt/onboard/Bookshelf/三体 - 刘慈欣.kepub.epub', '6', 'application/x-kobo-epub+zip', '三体', '刘慈欣', '2026-12-01T10:00:00Z', 2, 10, 100, -1, 'u');
             INSERT INTO content VALUES('file:///mnt/onboard/Other.epub', '6', 'application/epub+zip', 'Other', 'X', '', 1, 10, 5, -1, 'u');
             INSERT INTO Bookmark VALUES('b1', 'file:///mnt/onboard/Bookshelf/三体 - 刘慈欣.kepub.epub', 'c1', '给岁月以文明', '', '2026-12-02T08:30:00Z', 0.5, 0, 'highlight', 1);
             INSERT INTO Bookmark VALUES('b2', 'file:///mnt/onboard/Bookshelf/三体 - 刘慈欣.kepub.epub', 'c1', '弱小和无知', '傲慢才是', '2026-12-02T08:31:00Z', 0.6, 0, 'note', NULL);
             INSERT INTO Bookmark VALUES('b3', 'file:///mnt/onboard/Bookshelf/三体 - 刘慈欣.kepub.epub', 'c1', NULL, NULL, NULL, 0.7, 0, 'dogear', NULL);
             INSERT INTO Bookmark VALUES('b4', 'file:///mnt/onboard/Other.epub', 'c9', 'x', '', NULL, 0, 0, 'highlight', NULL);",
        )
        .unwrap();
        bs_device::probe(root).unwrap()
    }

    fn book(title: &str, authors: &[&str], cid: Option<&str>, st: Option<i64>) -> DeviceBook {
        DeviceBook { title: title.into(), authors: authors.iter().map(|s| s.to_string()).collect(), content_id: cid.map(String::from), read_status: st, ..Default::default() }
    }

    fn santi(b: &DeviceBook) -> Option<BookRef> {
        (b.title == "三体").then(|| BookRef { lib: "L".into(), book: "u-santi".into(), bid: 1, title: "三体".into(), authors: "刘慈欣".into() })
    }

    #[test]
    fn kobo_import_idempotent() {
        let t = tempfile::tempdir().unwrap();
        let d = kobo_device(t.path());
        let books = vec![
            book("三体", &["刘慈欣"], Some("file:///mnt/onboard/Bookshelf/三体 - 刘慈欣.kepub.epub"), Some(2)),
            book("Other", &["X"], Some("file:///mnt/onboard/Other.epub"), Some(1)),
        ];
        let store = Store::memory();
        let no = AtomicBool::new(false);
        let s = import_into(&d, &books, &santi, &|_| None, &store, &no, &|_, _, _| {}).unwrap();
        assert_eq!((s.added, s.filled, s.skipped, s.books, s.status, s.bookmarks), (2, 0, 0, 1, 1, 1));
        assert_eq!(s.unmatched, vec!["Other".to_string()]);
        let anns = store.anns("L", "u-santi").unwrap();
        assert_eq!(anns.len(), 2);
        assert_eq!((anns[0].id.as_str(), anns[0].color.as_deref(), anns[0].created), ("kobo-b1", Some("pink"), bs_device::kobo::date_ms("2026-12-02T08:30:00Z").unwrap()));
        assert_eq!(anns[1].note, "傲慢才是");
        assert_eq!(anns[0].extra.as_ref().unwrap()["source"], "kobo");
        let b = santi(&books[0]).unwrap();
        assert_eq!(store.reading(&b).unwrap().status.as_deref(), Some("done"));
        // again: nothing changes
        let s2 = import_into(&d, &books, &santi, &|_| None, &store, &no, &|_, _, _| {}).unwrap();
        assert_eq!((s2.added, s2.filled, s2.skipped, s2.status), (0, 0, 2, 0));
        assert_eq!(store.anns("L", "u-santi").unwrap(), anns);
    }

    /// A one-chapter EPUB holding the two highlighted passages of `kobo_device`.
    fn santi_epub(path: &Path) {
        use std::io::Write;
        let mut z = zip::ZipWriter::new(std::fs::File::create(path).unwrap());
        let o = zip::write::SimpleFileOptions::default();
        let files = [
            ("mimetype", "application/epub+zip"),
            ("META-INF/container.xml", r#"<?xml version="1.0"?><container version="1.0" xmlns="urn:oasis:names:tc:opendocument:xmlns:container"><rootfiles><rootfile full-path="content.opf" media-type="application/oebps-package+xml"/></rootfiles></container>"#),
            ("content.opf", r#"<?xml version="1.0"?><package xmlns="http://www.idpf.org/2007/opf" version="2.0" unique-identifier="id"><metadata xmlns:dc="http://purl.org/dc/elements/1.1/"><dc:title>三体</dc:title><dc:identifier id="id">x</dc:identifier></metadata><manifest><item id="c1" href="c1.xhtml" media-type="application/xhtml+xml"/></manifest><spine><itemref idref="c1"/></spine></package>"#),
            ("c1.xhtml", "<html xmlns=\"http://www.w3.org/1999/xhtml\"><head><title>一</title></head><body><p>给岁月以文明，而不是给文明以岁月。</p><p>弱小和无知不是生存的障碍，傲慢才是。</p></body></html>"),
        ];
        for (n, d) in files {
            z.start_file(n, o).unwrap();
            z.write_all(d.as_bytes()).unwrap();
        }
        z.finish().unwrap();
    }

    #[test]
    fn kobo_import_locates_highlights() {
        let t = tempfile::tempdir().unwrap();
        let d = kobo_device(&t.path().join("dev"));
        let file = t.path().join("santi.epub");
        santi_epub(&file);
        let books = vec![book("三体", &["刘慈欣"], Some("file:///mnt/onboard/Bookshelf/三体 - 刘慈欣.kepub.epub"), Some(2))];
        let store = Store::memory();
        let no = AtomicBool::new(false);
        let epub_of = |_: &BookRef| Some(file.clone());
        // imported before highlights could be located: no position
        import_into(&d, &books, &santi, &|_| None, &store, &no, &|_, _, _| {}).unwrap();
        let b = santi(&books[0]).unwrap();
        store.put(&b, Ann { color: Some("blue".into()), ..store.anns("L", "u-santi").unwrap()[0].clone() }).unwrap();
        // now they get the reader's CFI as position and id; the user's colour stays
        let s = import_into(&d, &books, &santi, &epub_of, &store, &no, &|_, _, _| {}).unwrap();
        assert_eq!((s.added, s.filled, s.skipped), (0, 2, 0));
        let anns = store.anns("L", "u-santi").unwrap();
        let got: Vec<_> = anns.iter().map(|a| (a.id.as_str(), a.cfi.as_str(), a.color.as_deref(), a.note.as_str())).collect();
        assert_eq!(got, vec![("epubcfi(/6/2!/4/2,/1:0,/1:6)", "epubcfi(/6/2!/4/2,/1:0,/1:6)", Some("blue"), ""), ("epubcfi(/6/2!/4/4,/1:0,/1:5)", "epubcfi(/6/2!/4/4,/1:0,/1:5)", Some("yellow"), "傲慢才是")]);
        let x = anns[1].extra.as_ref().unwrap();
        assert_eq!((x["source"].as_str(), x["koboId"].as_str(), x["index"].as_u64()), (Some("kobo"), Some("b2"), Some(0)));
        assert!(anns[0].pos < anns[1].pos);
        // again: nothing changes
        let s = import_into(&d, &books, &santi, &epub_of, &store, &no, &|_, _, _| {}).unwrap();
        assert_eq!((s.added, s.filled, s.skipped), (0, 0, 2));
        assert_eq!(store.anns("L", "u-santi").unwrap(), anns);
        // a fresh store gets them located straight away
        let fresh = Store::memory();
        let s = import_into(&d, &books, &santi, &epub_of, &fresh, &no, &|_, _, _| {}).unwrap();
        assert_eq!(s.added, 2);
        assert_eq!(fresh.anns("L", "u-santi").unwrap()[1].id, "epubcfi(/6/2!/4/4,/1:0,/1:5)");
    }

    #[test]
    fn kindle_import_idempotent() {
        let t = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(t.path().join("system")).unwrap();
        std::fs::create_dir_all(t.path().join("documents")).unwrap();
        std::fs::write(t.path().join("system/version.txt"), "Kindle 5.16.2.1.1 (1)").unwrap();
        let d = bs_device::probe(t.path()).unwrap();
        let store = Store::memory();
        let no = AtomicBool::new(false);
        // no clippings file yet: nothing to do
        let s = import_into(&d, &[], &santi, &|_| None, &store, &no, &|_, _, _| {}).unwrap();
        assert_eq!(s, ImportSummary::default());
        let clip = "\u{feff}三体 (刘慈欣)\n- 您在位置 #180-182的标注 | 添加于 2024年1月5日星期五 下午3:04:05\n\n给岁月以文明\n==========\n\
                    Unknown Book (Nobody)\n- Your Highlight at location 1-2 | Added on Monday, January 1, 2024 10:00:00 AM\n\nhi\n==========\n";
        std::fs::write(t.path().join("documents/My Clippings.txt"), clip).unwrap();
        let s = import_into(&d, &[], &santi, &|_| None, &store, &no, &|_, _, _| {}).unwrap();
        assert_eq!((s.added, s.books, s.unmatched.clone()), (1, 1, vec!["Unknown Book".to_string()]));
        // a note added on the device later is merged into the imported highlight
        let more = format!("{clip}三体 (刘慈欣)\n- 您在位置 #182 的笔记 | 添加于 2024年1月6日星期六 上午9:00:00\n\n好\n==========\n");
        std::fs::write(t.path().join("documents/My Clippings.txt"), more).unwrap();
        let s = import_into(&d, &[], &santi, &|_| None, &store, &no, &|_, _, _| {}).unwrap();
        assert_eq!((s.added, s.filled), (0, 1));
        let a = &store.anns("L", "u-santi").unwrap()[0];
        assert_eq!((a.text.as_str(), a.note.as_str(), a.pos), ("给岁月以文明", "好", 180.0));
        let s = import_into(&d, &[], &santi, &|_| None, &store, &no, &|_, _, _| {}).unwrap();
        assert_eq!((s.added, s.filled, s.skipped), (0, 0, 1));
    }
}
