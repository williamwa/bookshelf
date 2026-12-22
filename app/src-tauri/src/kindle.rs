//! F-302 Send to Kindle by e-mail: settings (`<data dir>/kindle.json`, the
//! SMTP password in the OS keychain), "test connection", and the send job
//! (activity kind `kindle-send`). The logic lives in `bs_send::kindle`.
//!
//! Mail goes through the user's own SMTP account only — no relay of ours.

use super::bookshelf::{blocking, St};
use super::{dict_opt, hardening, jobs, AppState};
use bs_send::kindle::{self as k, Smtp};
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

const SERVICE: &str = "Bookshelf";
const TIMEOUT: Duration = Duration::from_secs(60);

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    /// `…@kindle.com` addresses (lower-case, unique).
    pub addresses: Vec<String>,
    pub smtp: Option<Smtp>,
}

#[derive(Serialize)]
pub struct ConfigDto {
    #[serde(flatten)]
    c: Config,
    has_password: bool,
    presets: Vec<k::Preset>,
    max_bytes: u64,
}

static LOCK: Mutex<()> = Mutex::new(());

fn path() -> PathBuf {
    bs_calibre::attach::default_data_dir().join("kindle.json")
}

pub fn load() -> Config {
    std::fs::read(path()).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
}

fn save(c: &Config) -> Result<(), String> {
    let f = path();
    if let Some(d) = f.parent() {
        std::fs::create_dir_all(d).map_err(|e| e.to_string())?;
    }
    let tmp = f.with_extension("json.tmp");
    std::fs::write(&tmp, serde_json::to_vec_pretty(c).unwrap_or_default()).map_err(|e| e.to_string())?;
    std::fs::rename(&tmp, &f).map_err(|e| e.to_string())
}

/// Keychain account of an SMTP login.
fn account(s: &Smtp) -> String {
    format!("smtp:{}@{}", s.username.trim(), s.host.trim().to_lowercase())
}

fn entry(s: &Smtp) -> Result<keyring::Entry, String> {
    keyring::Entry::new(SERVICE, &account(s)).map_err(|e| format!("E:KEYCHAIN_UNAVAILABLE|{}", serde_json::json!({"error": e.to_string()})))
}

fn password(s: &Smtp) -> Result<Option<String>, String> {
    match entry(s)?.get_password() {
        Ok(p) => Ok(Some(p)),
        Err(keyring::Error::NoEntry) => Ok(None),
        Err(e) => Err(format!("E:KEYCHAIN_READ|{}", serde_json::json!({"error": e.to_string()}))),
    }
}

fn dto(c: Config) -> ConfigDto {
    let has_password = c.smtp.as_ref().filter(|s| !s.username.trim().is_empty() && !s.host.trim().is_empty()).is_some_and(|s| matches!(password(s), Ok(Some(_))));
    ConfigDto { c, has_password, presets: k::presets(), max_bytes: k::MAX_BYTES }
}

#[tauri::command]
pub async fn kindle_config_get() -> Result<ConfigDto, String> {
    blocking(|| Ok(dto(load()))).await
}

/// Replace the address list and/or the SMTP account (`None` keeps it as is).
/// `password`: `Some("")` removes the stored password, `Some(p)` stores it.
#[tauri::command]
pub async fn kindle_config_set(addresses: Option<Vec<String>>, smtp: Option<Smtp>, password: Option<String>) -> Result<ConfigDto, String> {
    blocking(move || {
        let _g = LOCK.lock().unwrap();
        let mut c = load();
        if let Some(list) = addresses {
            let mut out: Vec<String> = Vec::new();
            for a in list {
                let a = k::kindle_address(&a).map_err(|e| e.to_string())?;
                if !out.contains(&a) {
                    out.push(a);
                }
            }
            c.addresses = out;
        }
        if let Some(mut s) = smtp {
            s.host = s.host.trim().to_string();
            s.username = s.username.trim().to_string();
            s.from = s.from.trim().to_string();
            s.validate().map_err(|e| e.to_string())?;
            // a changed login leaves the old keychain item behind: remove it
            if let Some(old) = &c.smtp {
                if account(old) != account(&s) && password.is_none() {
                    if let Ok(Some(p)) = self::password(old) {
                        entry(&s)?.set_password(&p).map_err(|e| format!("E:KEYCHAIN_WRITE|{}", serde_json::json!({"error": e.to_string()})))?;
                    }
                }
                if account(old) != account(&s) {
                    let _ = entry(old).and_then(|e| e.delete_credential().map_err(|e| e.to_string()));
                }
            }
            c.smtp = Some(s);
        }
        if let Some(p) = password {
            let s = c.smtp.as_ref().ok_or("E:SMTP_HOST_FIRST")?;
            if p.is_empty() {
                match entry(s)?.delete_credential() {
                    Ok(()) | Err(keyring::Error::NoEntry) => {}
                    Err(e) => return Err(format!("E:KEYCHAIN_DELETE|{}", serde_json::json!({"error": e.to_string()}))),
                }
            } else {
                entry(s)?.set_password(&p).map_err(|e| format!("E:KEYCHAIN_WRITE|{}", serde_json::json!({"error": e.to_string()})))?;
            }
        }
        save(&c)?;
        Ok(dto(c))
    })
    .await
}

/// "Test connection": log in to `smtp` (the stored password unless one is given).
#[tauri::command]
pub async fn kindle_test(smtp: Smtp, password: Option<String>) -> Result<(), String> {
    blocking(move || {
        let pw = match password.filter(|p| !p.is_empty()) {
            Some(p) => p,
            None => self::password(&smtp)?.ok_or("E:PASSWORD_FIRST")?,
        };
        k::test_connection(&smtp, &pw, Duration::from_secs(20)).map_err(|e| e.to_string())
    })
    .await
}

/// Export metadata of row `r` for `bs_epubout::prepare` (send to Kindle, devices, KEPUB conversion).
pub(crate) fn out_meta(lib: &bs_calibre::Library, r: usize) -> bs_epubout::OutMeta {
    let names = |links: &bs_calibre::Links, d: &bs_calibre::Dict| -> Vec<String> { links.of(r).iter().map(|&i| d.name.get(i as usize).to_string()).collect() };
    let series = dict_opt(&lib.dict_series, lib.series[r]);
    bs_epubout::OutMeta {
        title: lib.title.get(r).to_string(),
        authors: lib.authors.of(r).iter().map(|&a| lib.dict_authors.name.get(a as usize).to_string()).collect(),
        series_index: series.as_ref().map(|_| lib.series_index[r]),
        series,
        language: names(&lib.languages, &lib.dict_languages).into_iter().next(),
        publisher: dict_opt(&lib.dict_publishers, lib.publisher[r]),
        description: lib.comments(r).ok().flatten(),
        tags: names(&lib.tags, &lib.dict_tags),
        isbn: isbn(lib, r),
        uuid: Some(lib.uuid.get(r).to_string()).filter(|s| !s.is_empty()),
        // what the library says wins: tags/series removed in Bookshelf don't linger in the sent file
        replace: true,
    }
}

pub(crate) fn isbn(lib: &bs_calibre::Library, r: usize) -> Option<String> {
    lib.identifiers.iter().find(|x| x.0 as usize == r && x.1.eq_ignore_ascii_case("isbn")).map(|x| x.2.clone())
}

/// A fresh temp dir for one job (removed by the caller).
pub(crate) fn temp_dir(tag: &str) -> Result<PathBuf, String> {
    static N: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let d = std::env::temp_dir().join(format!("bookshelf-{tag}-{}-{}", std::process::id(), N.fetch_add(1, Ordering::Relaxed)));
    std::fs::create_dir_all(&d).map_err(|e| e.to_string())?;
    Ok(d)
}

/// The file to attach for row `r`: the best accepted format; EPUB goes through
/// `bs_epubout::prepare` (metadata + cover written) into `tmp`.
fn attachment(lib: &bs_calibre::Library, r: usize, tmp: &Path) -> Result<(PathBuf, String), String> {
    let files = lib.format_files(r).map_err(|e| e.to_string())?;
    let fmts: Vec<&str> = files.iter().map(|f| f.0.as_str()).collect();
    let Some(fmt) = k::pick_format(fmts.iter().copied()) else {
        return Err(match fmts.iter().find(|f| f.starts_with("MOBI") || f.starts_with("AZW") || **f == "PRC") {
            Some(f) => k::unsupported_reason(f),
            None if fmts.is_empty() => "E:BOOK_NO_FILES".into(),
            None => format!("E:KINDLE_NO_FORMAT|{}", serde_json::json!({"fmts": fmts.join(", ")})),
        });
    };
    let (_, p, _) = files.iter().find(|f| f.0 == fmt).unwrap();
    let p = hardening::library_file(lib, p)?;
    let size = std::fs::metadata(&p).map_err(|e| format!("{}: {e}", p.display()))?.len();
    k::check_size(size).map_err(|e| e.to_string())?;
    if fmt != "EPUB" {
        return Ok((p, fmt.to_string()));
    }
    let out = tmp.join(format!("{}.epub", lib.ids[r]));
    let cover = lib.cover_path(r).and_then(|c| std::fs::read(c).ok());
    bs_epubout::prepare(&p, &out, &out_meta(lib, r), cover.as_deref(), &bs_epubout::Options::default()).map_err(|e| format!("E:PREPARE_EPUB|{}", serde_json::json!({"error": format!("{e:#}")})))?;
    Ok((out, "EPUB".into()))
}

/// Send books of the active library to `to` (Kindle addresses) as a job.
/// Returns the activity job id. Per-book failures end up in the job's errors.
#[tauri::command]
pub async fn kindle_send(app: tauri::AppHandle, state: St<'_>, ids: Vec<i64>, to: Vec<String>) -> Result<u64, String> {
    let st: Arc<AppState> = state.inner().clone();
    let (smtp, pw, to) = blocking(move || {
        let c = load();
        let smtp = c.smtp.ok_or("E:SMTP_NOT_SET")?;
        smtp.validate().map_err(|e| e.to_string())?;
        let pw = password(&smtp)?.ok_or("E:SMTP_PASSWORD_NOT_SET")?;
        let to = if to.is_empty() { c.addresses } else { to };
        if to.is_empty() {
            return Err("E:NO_KINDLE_ADDRESS".into());
        }
        let to = to.iter().map(|a| k::kindle_address(a).map_err(|e| e.to_string())).collect::<Result<Vec<_>, _>>()?;
        Ok((smtp, pw, to))
    })
    .await?;
    if ids.is_empty() {
        return Err("E:NO_SELECTION".into());
    }
    let lib = st.wait_lib()?.lib.clone();
    let cancel = Arc::new(AtomicBool::new(false));
    let c2 = cancel.clone();
    let job = jobs::start(&app, "kindle-send", jobs::lib_of(&st), None, Some(Box::new(move || c2.store(true, Ordering::Relaxed))));
    std::thread::spawn(move || {
        let total = ids.len() * to.len();
        let (mut done, mut sent, mut errors) = (0usize, 0usize, Vec::<String>::new());
        let tmp = temp_dir("kindle");
        let t = k::transport(&smtp, &pw, TIMEOUT);
        let fatal = match (&tmp, &t) {
            (Err(e), _) => Some(e.clone()),
            (_, Err(e)) => Some(e.to_string()),
            _ => None,
        };
        if let Some(e) = fatal {
            jobs::finish(&app, job, "failed", Some(e), vec![], Some(json!({"sent": 0, "failed": total, "to": to})));
            return;
        }
        let (tmp, t) = (tmp.unwrap(), t.unwrap());
        for id in &ids {
            if cancel.load(Ordering::Relaxed) {
                break;
            }
            let Ok(r) = lib.ids.binary_search(id) else {
                errors.push(format!("#{id}: E:BOOK_GONE"));
                done += to.len();
                continue;
            };
            let title = lib.title.get(r).to_string();
            jobs::progress(&app, job, done, total, errors.len(), &title);
            match attachment(&lib, r, &tmp) {
                Err(e) => {
                    errors.push(format!("{title}: {e}"));
                    done += to.len();
                }
                Ok((file, format)) => {
                    for addr in &to {
                        if cancel.load(Ordering::Relaxed) {
                            break;
                        }
                        let one = k::Outgoing { to: addr, title: &title, file: &file, format: &format };
                        match k::send(&t, smtp.from_address(), &one) {
                            Ok(()) => sent += 1,
                            Err(e) => errors.push(if to.len() > 1 { format!("{title} → {addr}: {e:#}") } else { format!("{title}: {e:#}") }),
                        }
                        done += 1;
                        jobs::progress(&app, job, done, total, errors.len(), &title);
                    }
                    if file.starts_with(&tmp) {
                        let _ = std::fs::remove_file(&file);
                    }
                }
            }
        }
        let _ = std::fs::remove_dir_all(&tmp);
        let failed = errors.len();
        let summary = Some(json!({"sent": sent, "failed": failed, "to": to, "books": ids.len()}));
        let (state, error) = if cancel.load(Ordering::Relaxed) {
            ("cancelled", None)
        } else if sent == 0 && failed > 0 {
            ("failed", Some(errors[0].clone()))
        } else {
            ("done", None)
        };
        jobs::finish(&app, job, state, error, errors, summary);
    });
    Ok(job)
}
