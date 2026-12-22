//! F-211 auto-update scaffolding (tauri-plugin-updater). Inert until a
//! release build is given a minisign public key and an endpoint:
//!
//! - compile time: `BS_UPDATER_PUBKEY` (contents of the `.key.pub` file from
//!   `tauri signer generate`) and `BS_UPDATER_ENDPOINT`, e.g.
//!   `https://github.com/<owner>/bookshelf/releases/download/updater-{{channel}}/latest.json`
//!   (`{{channel}}` → `stable` | `beta`; `{{target}}`, `{{arch}}`,
//!   `{{current_version}}` are filled in by the plugin), or
//! - a `plugins.updater` block (`pubkey`, `endpoints`) in `tauri.conf.json`.
//!
//! Without both the plugin is not registered at all and the Settings page
//! says updates are not configured. See docs/DECISIONS-FOR-WILLIAM.md.

use serde::Serialize;
use std::sync::{Mutex, OnceLock};
use tauri::Emitter;

/// Endpoint template (with `{{channel}}`), set when configured.
static ENDPOINT: OnceLock<String> = OnceLock::new();
static LAST: Mutex<Option<(f64, Option<Info>)>> = Mutex::new(None);

fn env_nonempty(v: Option<&'static str>) -> Option<String> {
    v.map(str::trim).filter(|s| !s.is_empty()).map(String::from)
}

/// Decide whether updates are configured and, if the key/endpoint came from
/// the build environment, put them into the context's plugin config (the
/// plugin refuses to start without a `pubkey`). Returns `true` when the
/// plugin should be registered.
pub fn configure<R: tauri::Runtime>(ctx: &mut tauri::Context<R>) -> bool {
    let plugins = &mut ctx.config_mut().plugins.0;
    let from_conf = plugins.get("updater").and_then(|u| {
        let key = u["pubkey"].as_str().filter(|s| !s.trim().is_empty())?;
        let ep = u["endpoints"].get(0)?.as_str()?.to_string();
        Some((key.to_string(), ep))
    });
    let from_env = env_nonempty(option_env!("BS_UPDATER_PUBKEY")).zip(env_nonempty(option_env!("BS_UPDATER_ENDPOINT")));
    let Some((key, ep)) = from_conf.or(from_env) else {
        plugins.remove("updater");
        return false;
    };
    let first = ep.replace("{{channel}}", "stable");
    plugins.insert("updater".into(), serde_json::json!({ "pubkey": key, "endpoints": [first] }));
    let _ = ENDPOINT.set(ep);
    true
}

pub fn configured() -> bool {
    ENDPOINT.get().is_some()
}

#[derive(Clone, Serialize)]
pub struct Info {
    version: String,
    notes: Option<String>,
    date: Option<String>,
}

#[derive(Serialize)]
pub struct Status {
    configured: bool,
    version: String,
    channel: String,
    auto_check: bool,
    /// ms since epoch of the last check this session, and what it found.
    last_check: Option<f64>,
    available: Option<Info>,
}

#[tauri::command]
pub fn update_status(app: tauri::AppHandle) -> Status {
    let p = crate::prefs::get();
    let last = LAST.lock().unwrap().clone();
    Status { configured: configured(), version: app.package_info().version.to_string(), channel: p.update_channel, auto_check: p.update_auto_check, last_check: last.as_ref().map(|l| l.0), available: last.and_then(|l| l.1) }
}

fn updater(app: &tauri::AppHandle) -> Result<tauri_plugin_updater::Updater, String> {
    use tauri_plugin_updater::UpdaterExt;
    let ep = ENDPOINT.get().ok_or("E:UPDATER_UNCONFIGURED")?;
    let ch = if crate::prefs::get().update_channel == "beta" { "beta" } else { "stable" };
    let url = tauri::Url::parse(&ep.replace("{{channel}}", ch)).map_err(|e| e.to_string())?;
    app.updater_builder().endpoints(vec![url]).map_err(|e| e.to_string())?.build().map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn update_check(app: tauri::AppHandle) -> Result<Option<Info>, String> {
    let u = updater(&app)?;
    let r = u.check().await.map_err(|e| e.to_string())?;
    let info = r.map(|u| Info { version: u.version, notes: u.body, date: u.date.map(|d| d.to_string()) });
    *LAST.lock().unwrap() = Some((crate::now_ms(), info.clone()));
    Ok(info)
}

/// Download, verify (minisign) and install the update, then restart.
#[tauri::command]
pub async fn update_install(app: tauri::AppHandle) -> Result<(), String> {
    let u = updater(&app)?;
    let Some(up) = u.check().await.map_err(|e| e.to_string())? else { return Err("E:UP_TO_DATE".into()) };
    let a = app.clone();
    let mut got = 0usize;
    up.download_and_install(
        move |n, total| {
            got += n;
            let _ = a.emit("update-progress", (got, total));
        },
        || {},
    )
    .await
    .map_err(|e| e.to_string())?;
    app.restart();
}

/// Startup: check once in the background when configured and enabled.
pub fn auto_check(app: &tauri::AppHandle) {
    if !configured() || !crate::prefs::get().update_auto_check || std::env::var_os("BS_BENCH").is_some() {
        return;
    }
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        tokio_sleep(60).await;
        match update_check(app.clone()).await {
            Ok(Some(i)) => {
                let _ = app.emit("update-available", i);
            }
            Ok(None) => {}
            Err(e) => eprintln!("[update] check failed: {e}"),
        }
    });
}

async fn tokio_sleep(secs: u64) {
    let _ = tauri::async_runtime::spawn_blocking(move || std::thread::sleep(std::time::Duration::from_secs(secs))).await;
}
