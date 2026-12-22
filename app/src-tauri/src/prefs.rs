//! App-wide preferences the Rust side needs (M2 slice 7), in
//! `<data dir>/app-prefs.json`: the UI language (sort collation follows it,
//! pinyin for zh), system notifications for finished jobs, opt-in local crash
//! reports, and the update channel / auto-check (inert until an updater
//! endpoint + key are configured, see `crash.rs` / `updates.rs`).

use super::{hardening, now_ms, AppState, Loaded};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, OnceLock};
use tauri::Emitter;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Prefs {
    /// UI language code from the frontend registry (`zh`, `en`, `ar`, …).
    pub ui_lang: String,
    /// System notification when a long job finishes while the window is unfocused.
    pub notify_system: bool,
    /// Write local crash reports (panics, frontend errors). Off by default.
    pub crash_reports: bool,
    /// "stable" | "beta"
    pub update_channel: String,
    pub update_auto_check: bool,
}

impl Default for Prefs {
    fn default() -> Self {
        Prefs { ui_lang: "zh".into(), notify_system: false, crash_reports: false, update_channel: "stable".into(), update_auto_check: false }
    }
}

fn path() -> PathBuf {
    bs_calibre::attach::default_data_dir().join("app-prefs.json")
}

fn cell() -> &'static Mutex<Prefs> {
    static P: OnceLock<Mutex<Prefs>> = OnceLock::new();
    P.get_or_init(|| Mutex::new(std::fs::read(path()).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()))
}

pub fn get() -> Prefs {
    cell().lock().unwrap().clone()
}

fn save(p: &Prefs) {
    let f = path();
    if let Some(d) = f.parent() {
        let _ = std::fs::create_dir_all(d);
    }
    let tmp = f.with_extension("json.tmp");
    if std::fs::write(&tmp, serde_json::to_vec_pretty(p).unwrap_or_default()).is_ok() {
        let _ = std::fs::rename(&tmp, &f);
    }
}

/// Collation locale for title/author sorting (follows the UI language).
pub fn sort_locale() -> String {
    bs_calibre::sort::sort_locale(&cell().lock().unwrap().ui_lang)
}

#[tauri::command]
pub fn prefs_get() -> Prefs {
    get()
}

/// Merge `patch` (a partial `Prefs` object) and save. Unknown keys are ignored.
#[tauri::command]
pub fn prefs_set(app: tauri::AppHandle, state: tauri::State<'_, Arc<AppState>>, patch: Value) -> Result<Prefs, String> {
    let (old, new) = {
        let mut p = cell().lock().unwrap();
        let mut v = serde_json::to_value(&*p).map_err(|e| e.to_string())?;
        if let (Some(o), Some(src)) = (v.as_object_mut(), patch.as_object()) {
            for (k, x) in src {
                if o.contains_key(k) {
                    o.insert(k.clone(), x.clone());
                }
            }
        }
        let n: Prefs = serde_json::from_value(v).map_err(|e| e.to_string())?;
        let old = std::mem::replace(&mut *p, n.clone());
        (old, n)
    };
    if old != new {
        save(&new);
    }
    if bs_calibre::sort::sort_locale(&old.ui_lang) != bs_calibre::sort::sort_locale(&new.ui_lang) {
        relocale(&state, &app);
    }
    if old.crash_reports != new.crash_reports {
        crate::crash::install(new.crash_reports);
    }
    Ok(new)
}

/// The UI language changed: re-publish the loaded index under a new generation
/// (same rows, fresh collation ranks) so title/author sorts follow it.
fn relocale(st: &AppState, app: &tauri::AppHandle) {
    let Some(Ok(l)) = st.loaded.get() else { return };
    let n = {
        let _a = st.active.lock().unwrap();
        // still the current index? (a switch/reload in between publishes its own)
        if !matches!(st.loaded.get(), Some(Ok(cur)) if Arc::ptr_eq(&cur, &l)) {
            return;
        }
        let n = Arc::new(Loaded { gen: st.next_gen(), lib: l.lib.clone(), added: l.added.clone(), ranks: Default::default(), load_ms: l.load_ms, ready_at_ms: now_ms() });
        st.loaded.set(Ok(n.clone()));
        n
    };
    let len = n.lib.len();
    // only a title/author order changes; the default "recently added" doesn't (no refetch at startup)
    let collated = st.view.lock().unwrap().sorts.keys().any(|k| k.contains("title") || k.contains("author"));
    std::thread::spawn(move || {
        let _busy = hardening::busy();
        n.ranks();
    });
    if collated {
        let _ = app.emit("library-changed", len);
    }
}
