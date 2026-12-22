//! Reader preferences (typography, theme, layout): one global set plus
//! optional per-book overrides ("仅本书"), kept in `<data dir>/reader-prefs.json`.
//!
//! Not in localStorage: the WebView's storage is shared by every process of
//! the app identifier (bench runs included) and isn't covered by `BS_DATA_DIR`.
//! Books are keyed like reading data: `(library id, book uuid)`.

use super::AppState;
use serde::Serialize;
use serde_json::{Map, Value};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

type St<'a> = tauri::State<'a, Arc<AppState>>;

/// Serialises read-modify-write of the prefs file.
static LOCK: Mutex<()> = Mutex::new(());

fn prefs_path() -> PathBuf {
    bs_calibre::attach::default_data_dir().join("reader-prefs.json")
}

/// `lib/uuid` of a book of the active library.
fn book_key(st: &AppState, id: i64) -> Result<String, String> {
    let lib_id = st.active.lock().unwrap().entry.as_ref().map(|e| e.id.clone()).filter(|s| !s.is_empty()).ok_or("E:NO_LIBRARY")?;
    let l = st.wait_lib()?;
    let r = l.lib.ids.binary_search(&id).map_err(|_| format!("no book {id}"))?;
    let uuid = l.lib.uuid.get(r);
    Ok(format!("{lib_id}/{}", if uuid.is_empty() { format!("id:{id}") } else { uuid.to_string() }))
}

#[derive(Default, Serialize, Debug, PartialEq)]
pub struct Prefs {
    pub global: Option<Value>,
    pub book: Option<Value>,
}

fn load(p: &Path) -> Map<String, Value> {
    std::fs::read(p).ok().and_then(|b| serde_json::from_slice::<Value>(&b).ok()).and_then(|v| v.as_object().cloned()).unwrap_or_default()
}

fn save(p: &Path, m: &Map<String, Value>) -> Result<(), String> {
    if let Some(d) = p.parent() {
        std::fs::create_dir_all(d).map_err(|e| e.to_string())?;
    }
    let tmp = p.with_extension("json.tmp");
    std::fs::write(&tmp, serde_json::to_vec_pretty(m).map_err(|e| e.to_string())?).map_err(|e| e.to_string())?;
    std::fs::rename(&tmp, p).map_err(|e| e.to_string())
}

fn get_in(p: &Path, key: Option<&str>) -> Prefs {
    let _g = LOCK.lock().unwrap();
    let m = load(p);
    let book = key.and_then(|k| m.get("books")?.get(k).cloned()).filter(|v| v.is_object());
    Prefs { global: m.get("global").cloned().filter(|v| v.is_object()), book }
}

/// `key` None → global prefs; Some → that book's override (`prefs` None removes it).
fn set_in(p: &Path, key: Option<&str>, prefs: Option<Value>) -> Result<(), String> {
    if let Some(v) = &prefs {
        if !v.is_object() {
            return Err("prefs must be an object".into());
        }
    }
    let _g = LOCK.lock().unwrap();
    let mut m = load(p);
    match key {
        None => {
            match prefs {
                Some(v) => m.insert("global".into(), v),
                None => m.remove("global"),
            };
        }
        Some(k) => {
            let books = m.entry("books").or_insert_with(|| Value::Object(Map::new()));
            if !books.is_object() {
                *books = Value::Object(Map::new());
            }
            let b = books.as_object_mut().unwrap();
            match prefs {
                Some(v) => b.insert(k.to_string(), v),
                None => b.remove(k),
            };
        }
    }
    save(p, &m)
}

#[tauri::command]
pub async fn reader_prefs_get(state: St<'_>, id: Option<i64>) -> Result<Prefs, String> {
    let st = state.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        // a book that can't be resolved (no library yet) just has no override
        let key = id.and_then(|id| book_key(&st, id).ok());
        Ok(get_in(&prefs_path(), key.as_deref()))
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
pub async fn reader_prefs_set(state: St<'_>, id: Option<i64>, prefs: Option<Value>) -> Result<(), String> {
    let st = state.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        let key = id.map(|id| book_key(&st, id)).transpose()?;
        set_in(&prefs_path(), key.as_deref(), prefs)
    })
    .await
    .map_err(|e| e.to_string())?
}

/// Where the native window buttons (macOS traffic lights) are, in CSS px from the
/// window's top-left, and whether they're hidden / the window is in native
/// fullscreen. The reader uses it to keep its top bar and text clear of them
/// (and the e2e probe to check it). `null` off macOS.
#[derive(Serialize, Debug, Clone, Copy)]
pub struct WindowButtons {
    pub hidden: bool,
    pub fullscreen: bool,
    /// vertical centre of the close button
    pub center_y: f64,
    /// right edge of the zoom button
    pub right_x: f64,
}

#[tauri::command]
pub async fn reader_traffic_lights(window: tauri::WebviewWindow) -> Result<Option<WindowButtons>, String> {
    #[cfg(target_os = "macos")]
    {
        let (tx, rx) = std::sync::mpsc::channel();
        let w = window.clone();
        window
            .run_on_main_thread(move || {
                use objc2_app_kit::{NSWindow, NSWindowButton, NSWindowStyleMask};
                let out = (|| {
                    let ptr = w.ns_window().ok()?;
                    // SAFETY: Tauri hands out the live NSWindow of this webview window; we
                    // only read geometry, on the main thread (AppKit's requirement).
                    let ns: &NSWindow = unsafe { &*(ptr as *const NSWindow) };
                    let close = ns.standardWindowButton(NSWindowButton::CloseButton)?;
                    let zoom = ns.standardWindowButton(NSWindowButton::ZoomButton)?;
                    let win_h = ns.frame().size.height;
                    let c = close.convertRect_toView(close.bounds(), None);
                    let z = zoom.convertRect_toView(zoom.bounds(), None);
                    Some(WindowButtons {
                        hidden: close.isHidden(),
                        fullscreen: ns.styleMask().contains(NSWindowStyleMask::FullScreen),
                        // window coordinates are bottom-up
                        center_y: win_h - (c.origin.y + c.size.height / 2.0),
                        right_x: z.origin.x + z.size.width,
                    })
                })();
                let _ = tx.send(out);
            })
            .map_err(|e| e.to_string())?;
        rx.recv_timeout(std::time::Duration::from_secs(2)).map_err(|e| e.to_string())
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = window;
        Ok(None)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn global_and_book_overrides() {
        let dir = std::env::temp_dir().join(format!("bs-reader-prefs-{}", std::process::id()));
        let p = dir.join("reader-prefs.json");
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(get_in(&p, Some("l/a")), Prefs::default());
        set_in(&p, None, Some(json!({"fs": 20}))).unwrap();
        set_in(&p, Some("l/a"), Some(json!({"theme": "dark"}))).unwrap();
        assert_eq!(get_in(&p, Some("l/a")), Prefs { global: Some(json!({"fs": 20})), book: Some(json!({"theme": "dark"})) });
        assert_eq!(get_in(&p, Some("l/b")).book, None);
        set_in(&p, Some("l/a"), None).unwrap();
        assert_eq!(get_in(&p, Some("l/a")).book, None);
        assert!(set_in(&p, None, Some(json!(3))).is_err());
        // corrupt file → defaults, and the next write replaces it
        std::fs::write(&p, b"{oops").unwrap();
        assert_eq!(get_in(&p, None), Prefs::default());
        set_in(&p, None, Some(json!({"fs": 18}))).unwrap();
        assert_eq!(get_in(&p, None).global, Some(json!({"fs": 18})));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
