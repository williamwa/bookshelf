//! Bookshelf M0 spike shell.
//!
//! * `cover://localhost/<book id>` — thumbnail protocol (async, thread pool,
//!   on-disk thumbnail cache, `Cache-Control: immutable`).
//! * `book://localhost/<file name>` — serves corpus files to foliate-js.
//! * commands: `lib_window` (sorted/filtered window of rows), `bench_config`,
//!   `bench_report`, `ann_save`/`ann_load` (highlight persistence for spike ③).
//!
//! Environment (all optional; used by bench/run.py):
//!   BS_LIB        Calibre library dir           (default data/synth/lib-50k)
//!   BS_CORPUS     corpus dir for book://         (default data/corpus)
//!   BS_THUMBS     thumbnail cache dir            (default <tmp>/bookshelf-m0-thumbs)
//!   BS_BENCH      bench mode: startup|scroll|search|hl-write|hl-verify
//!   BS_BENCH_OUT  where bench_report writes JSON
//!   BS_T0_MS      harness spawn time (unix ms) for end-to-end cold start
//!   BS_ANN        annotation store file          (default <tmp>/bookshelf-m0-ann.json)
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use bs_calibre::{sort::Key, Library};
use serde::Serialize;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Instant, SystemTime, UNIX_EPOCH};
use tauri::http::{header, Response, StatusCode};
use tauri::Manager;

fn env_path(k: &str, default: impl Into<PathBuf>) -> PathBuf {
    std::env::var_os(k).map(PathBuf::from).unwrap_or_else(|| default.into())
}

fn now_ms() -> f64 {
    SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_secs_f64() * 1000.0
}

struct Loaded {
    lib: Arc<Library>,
    load_ms: f64,
    ready_at_ms: f64,
}

#[derive(Default)]
struct View {
    sorts: HashMap<String, Arc<Vec<u32>>>,
    key: (String, String),
    rows: Arc<Vec<u32>>,
}

struct AppState {
    loaded: Mutex<Option<Result<Arc<Loaded>, String>>>,
    cv: Condvar,
    view: Mutex<View>,
    thumbs: PathBuf,
    corpus: PathBuf,
    ann: PathBuf,
    main_ms: f64,
}

impl AppState {
    fn wait_lib(&self) -> Result<Arc<Loaded>, String> {
        let mut g = self.loaded.lock().unwrap();
        while g.is_none() {
            g = self.cv.wait(g).unwrap();
        }
        g.as_ref().unwrap().clone()
    }
}

#[derive(Serialize)]
struct RowDto {
    id: i64,
    title: String,
    authors: String,
    cover: bool,
}

#[derive(Serialize)]
struct WindowResp {
    total: usize,
    offset: usize,
    rows: Vec<RowDto>,
    rust_ms: f64,
}

fn sort_key(s: &str) -> Key {
    match s {
        "title" => Key::TitleIcu,
        "author" => Key::AuthorIcu,
        "pubdate" => Key::Pubdate,
        _ => Key::Added,
    }
}

/// The UI only ever asks for a window `(sort, query, offset, limit)`.
#[tauri::command]
async fn lib_window(
    state: tauri::State<'_, Arc<AppState>>,
    sort: String,
    query: String,
    offset: usize,
    limit: usize,
) -> Result<WindowResp, String> {
    let t = Instant::now();
    let l = state.wait_lib()?;
    let lib = &l.lib;
    let mut v = state.view.lock().unwrap();
    let key = (sort.clone(), query.trim().to_string());
    if v.key != key || v.rows.is_empty() {
        let perm = match v.sorts.get(&sort) {
            Some(p) => p.clone(),
            None => {
                let coll = bs_calibre::sort::collator("zh");
                let p = Arc::new(lib.sorted(sort_key(&sort), &coll));
                v.sorts.insert(sort.clone(), p.clone());
                p
            }
        };
        v.rows = if key.1.is_empty() {
            perm
        } else {
            let mut hit = vec![false; lib.len()];
            for r in lib.search(&key.1) {
                hit[r as usize] = true;
            }
            Arc::new(perm.iter().copied().filter(|&r| hit[r as usize]).collect())
        };
        v.key = key;
    }
    let total = v.rows.len();
    let rows = v.rows[offset.min(total)..(offset + limit).min(total)]
        .iter()
        .map(|&r| {
            let r = r as usize;
            let authors = lib
                .authors
                .of(r)
                .iter()
                .map(|&a| lib.dict_authors.name.get(a as usize))
                .collect::<Vec<_>>()
                .join(" & ");
            RowDto { id: lib.ids[r], title: lib.title.get(r).to_string(), authors, cover: lib.has_cover[r] }
        })
        .collect();
    Ok(WindowResp { total, offset, rows, rust_ms: t.elapsed().as_secs_f64() * 1000.0 })
}

#[tauri::command]
fn bench_config(state: tauri::State<'_, Arc<AppState>>) -> serde_json::Value {
    let l = state.loaded.lock().unwrap();
    let (load_ms, ready_at) = match l.as_ref() {
        Some(Ok(x)) => (x.load_ms, x.ready_at_ms),
        _ => (-1.0, -1.0),
    };
    serde_json::json!({
        "mode": std::env::var("BS_BENCH").unwrap_or_default(),
        "t0_ms": std::env::var("BS_T0_MS").ok().and_then(|v| v.parse::<f64>().ok()),
        "main_ms": state.main_ms,
        "lib_load_ms": load_ms,
        "lib_ready_at_ms": ready_at,
        "os": std::env::consts::OS,
        "books": std::env::var("BS_BOOKS").unwrap_or_default(),
        "params": std::env::var("BS_BENCH_PARAMS").ok().and_then(|v| serde_json::from_str::<serde_json::Value>(&v).ok()),
    })
}

#[tauri::command]
fn bench_report(app: tauri::AppHandle, report: serde_json::Value, exit: bool) -> Result<(), String> {
    let out = std::env::var("BS_BENCH_OUT").unwrap_or_else(|_| "bench-report.json".into());
    std::fs::write(&out, serde_json::to_vec_pretty(&report).unwrap()).map_err(|e| e.to_string())?;
    eprintln!("bench report written to {out}");
    if exit {
        app.exit(0);
    }
    Ok(())
}

#[tauri::command]
fn bench_log(msg: String) {
    eprintln!("[js {:.0}] {msg}", now_ms());
}

#[tauri::command]
fn ann_save(state: tauri::State<'_, Arc<AppState>>, book: String, items: serde_json::Value) -> Result<(), String> {
    let mut all: serde_json::Map<String, serde_json::Value> = std::fs::read(&state.ann)
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or_default();
    all.insert(book, items);
    std::fs::write(&state.ann, serde_json::to_vec_pretty(&all).unwrap()).map_err(|e| e.to_string())
}

#[tauri::command]
fn ann_load(state: tauri::State<'_, Arc<AppState>>, book: String) -> serde_json::Value {
    std::fs::read(&state.ann)
        .ok()
        .and_then(|b| serde_json::from_slice::<serde_json::Value>(&b).ok())
        .and_then(|v| v.get(&book).cloned())
        .unwrap_or(serde_json::Value::Null)
}

fn respond(status: StatusCode, ctype: &str, body: Vec<u8>, immutable: bool) -> Response<Vec<u8>> {
    let mut b = Response::builder()
        .status(status)
        .header(header::CONTENT_TYPE, ctype)
        .header(header::ACCESS_CONTROL_ALLOW_ORIGIN, "*");
    if immutable {
        b = b.header(header::CACHE_CONTROL, "public, max-age=31536000, immutable");
    }
    b.body(body).unwrap()
}

const THUMB_W: u32 = 280; // 2x a 140 css px tile

fn thumb_for(state: &AppState, id: i64) -> Result<Vec<u8>, String> {
    let l = state.wait_lib()?;
    let lib = &l.lib;
    let row = lib.ids.binary_search(&id).map_err(|_| format!("no book {id}"))?;
    let cache = state.thumbs.join(format!("{}-{THUMB_W}.jpg", lib.uuid.get(row)));
    if let Ok(b) = std::fs::read(&cache) {
        return Ok(b);
    }
    let src = lib.cover_path(row).ok_or("no cover")?;
    let img = image::open(&src).map_err(|e| format!("{}: {e}", src.display()))?;
    let h = (img.height() as f64 * THUMB_W as f64 / img.width() as f64).round() as u32;
    let t = img.thumbnail(THUMB_W, h).to_rgb8();
    let mut out = Vec::with_capacity(24 << 10);
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, 80).encode_image(&t).map_err(|e| e.to_string())?;
    let tmp = cache.with_extension("tmp");
    if std::fs::write(&tmp, &out).is_ok() {
        let _ = std::fs::rename(&tmp, &cache);
    }
    Ok(out)
}

fn safe_corpus_path(root: &Path, name: &str) -> Option<PathBuf> {
    let name = name.trim_start_matches('/');
    if name.is_empty() || name.contains("..") || name.contains('/') || name.contains('\\') {
        return None;
    }
    Some(root.join(name))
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

fn main() {
    let t_main = now_ms();
    let lib_dir = env_path("BS_LIB", "data/synth/lib-50k");
    let thumbs = env_path("BS_THUMBS", std::env::temp_dir().join("bookshelf-m0-thumbs"));
    let _ = std::fs::create_dir_all(&thumbs);
    let state = Arc::new(AppState {
        loaded: Mutex::new(None),
        cv: Condvar::new(),
        view: Mutex::new(View::default()),
        thumbs,
        corpus: env_path("BS_CORPUS", "data/corpus"),
        ann: env_path("BS_ANN", std::env::temp_dir().join("bookshelf-m0-ann.json")),
        main_ms: t_main,
    });
    // Load the index on a thread started before Tauri/WebView init so the
    // two overlap (starting it in `setup` cost ~165ms of serial WebView boot).
    {
        let st = state.clone();
        std::thread::spawn(move || {
            let t = Instant::now();
            let r = Library::open(&lib_dir).map_err(|e| format!("{e:#}"));
            let load_ms = t.elapsed().as_secs_f64() * 1000.0;
            if let Ok(lib) = &r {
                if std::env::var_os("BS_BENCH").is_some() {
                    eprintln!("[lib] load {load_ms:.1}ms timings {:?}", lib.timings);
                }
                // warm the default sort so the first window is instant
                let coll = bs_calibre::sort::collator("zh");
                st.view.lock().unwrap().sorts.insert("added".into(), Arc::new(lib.sorted(Key::Added, &coll)));
            }
            *st.loaded.lock().unwrap() =
                Some(r.map(|lib| Arc::new(Loaded { lib: Arc::new(lib), load_ms, ready_at_ms: now_ms() })));
            st.cv.notify_all();
        });
    }
    let pool = Arc::new(rayon::ThreadPoolBuilder::new().num_threads(6).thread_name(|i| format!("cover-{i}")).build().unwrap());
    let pool2 = pool.clone();

    tauri::Builder::default()
        .manage(state)
        .setup(move |app| {
            // A bare (unbundled) binary started from a terminal/harness is not
            // activated on macOS; WebKit then reports visibility=hidden and
            // pauses rAF. Activate + focus so benches measure a visible window.
            #[cfg(target_os = "macos")]
            app.set_activation_policy(tauri::ActivationPolicy::Regular);
            if let Some(w) = app.get_webview_window("main") {
                let _ = w.show();
                let _ = w.set_focus();
            }
            Ok(())
        })
        .register_asynchronous_uri_scheme_protocol("cover", move |ctx, req, responder| {
            let app = ctx.app_handle().clone();
            let path = req.uri().path().trim_start_matches('/').to_string();
            pool.spawn(move || {
                let st = app.state::<Arc<AppState>>();
                let r = path.parse::<i64>().map_err(|e| e.to_string()).and_then(|id| thumb_for(&st, id));
                responder.respond(match r {
                    Ok(b) => respond(StatusCode::OK, "image/jpeg", b, true),
                    Err(e) => respond(StatusCode::NOT_FOUND, "text/plain", e.into_bytes(), false),
                });
            });
        })
        .register_asynchronous_uri_scheme_protocol("book", move |ctx, req, responder| {
            let app = ctx.app_handle().clone();
            let name = pct_decode(req.uri().path());
            pool2.spawn(move || {
                let st = app.state::<Arc<AppState>>();
                let r = safe_corpus_path(&st.corpus, &name).ok_or("bad path".to_string()).and_then(|p| std::fs::read(&p).map_err(|e| e.to_string()));
                responder.respond(match r {
                    Ok(b) => respond(StatusCode::OK, "application/octet-stream", b, false),
                    Err(e) => respond(StatusCode::NOT_FOUND, "text/plain", e.into_bytes(), false),
                });
            });
        })
        .invoke_handler(tauri::generate_handler![lib_window, bench_config, bench_report, bench_log, ann_save, ann_load])
        .run(tauri::generate_context!())
        .expect("error while running tauri application");
}
