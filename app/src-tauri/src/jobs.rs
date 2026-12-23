//! F-210 activity centre: one registry for every background job (import,
//! migration, full-text indexing, inbox scan, online lookups, metadata
//! auto-fetch). An adapter layer — the slices keep their own events
//! (`import-progress`, `migrate-done`, `fts-progress`, `inbox-changed`) and
//! additionally report here via [`start`] / [`progress`] / [`finish`].
//!
//! The UI reads `jobs_list` once and then follows `job-update` (one job,
//! progress throttled to 4/s). History (last 200 jobs) persists in
//! `<data dir>/activity.json`; jobs still running when the app quit come back
//! as `interrupted` (an import/migration can then be resumed with retry).
//! A long job that finishes while the window is unfocused raises a system
//! notification when the user enabled it (prefs `notify_system`).

use super::bookshelf::{self, active, blocking, St};
use super::{now_ms, AppState};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Mutex;
use std::time::{Duration, Instant};
use tauri::{Emitter, Manager};

const KEEP: usize = 200;
const MAX_ERRORS: usize = 50;
/// A job at least this long gets a "finished" notification.
pub const LONG_MS: f64 = 5000.0;

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Job {
    pub id: u64,
    /// "import" | "migrate" | "fts" | "inbox-scan" | "online-lookup" | "autofetch" | "restore"
    pub kind: String,
    /// Library registry id / display name / folder the job runs in.
    pub lib: String,
    pub lib_name: String,
    pub lib_path: String,
    /// The library's own job id (import / migrate: `job` table).
    pub ext: Option<i64>,
    /// "running" | "done" | "failed" | "cancelled" | "interrupted"
    pub state: String,
    pub done: usize,
    pub total: usize,
    pub failed: usize,
    /// What is being worked on now (file name, book title).
    pub current: String,
    pub started: f64,
    pub ended: Option<f64>,
    /// Why the whole job failed.
    pub error: Option<String>,
    /// Per-item failures (at most 50): "item: message".
    pub errors: Vec<String>,
    /// Kind-specific result (counts, the migration summary, …).
    pub summary: Option<Value>,
    pub cancellable: bool,
    /// Migration source (resume / retry).
    pub source: Option<String>,
}

impl Job {
    pub fn terminal(&self) -> bool {
        self.state != "running"
    }
}

#[derive(Default)]
struct Reg {
    jobs: Vec<Job>,
    next: u64,
    emitted: HashMap<u64, Instant>,
    cancels: HashMap<u64, Box<dyn Fn() + Send>>,
}

static REG: Mutex<Option<Reg>> = Mutex::new(None);

fn path() -> PathBuf {
    bs_calibre::attach::default_data_dir().join("activity.json")
}

fn with<T>(f: impl FnOnce(&mut Reg) -> T) -> T {
    let mut g = REG.lock().unwrap();
    let r = g.get_or_insert_with(|| {
        let mut jobs: Vec<Job> = std::fs::read(path()).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
        for j in jobs.iter_mut().filter(|j| j.state == "running") {
            j.state = "interrupted".into();
            j.cancellable = false;
        }
        let next = jobs.iter().map(|j| j.id).max().unwrap_or(0) + 1;
        Reg { jobs, next, ..Default::default() }
    });
    f(r)
}

fn save(jobs: &[Job]) {
    let f = path();
    if let Some(d) = f.parent() {
        let _ = std::fs::create_dir_all(d);
    }
    let tmp = f.with_extension("json.tmp");
    if std::fs::write(&tmp, serde_json::to_vec(jobs).unwrap_or_default()).is_ok() {
        let _ = std::fs::rename(&tmp, &f);
    }
}

fn persist() {
    let jobs = with(|r| r.jobs.clone());
    save(&jobs);
}

fn emit(app: &tauri::AppHandle, j: &Job) {
    let _ = app.emit("job-update", j);
}

/// The active library as (id, name, path) for a new job.
pub fn lib_of(st: &AppState) -> (String, String, String) {
    st.active.lock().unwrap().entry.as_ref().map(|e| (e.id.clone(), e.name.clone(), e.path.display().to_string())).unwrap_or_default()
}

/// Register a running job (or restart the entry of the same library job:
/// an import resumed / retried keeps its line). Returns the registry id.
pub fn start(app: &tauri::AppHandle, kind: &str, lib: (String, String, String), ext: Option<i64>, cancel: Option<Box<dyn Fn() + Send>>) -> u64 {
    let j = with(|r| {
        let at = ext.and_then(|x| r.jobs.iter().position(|j| j.kind == kind && j.lib == lib.0 && j.ext == Some(x)));
        let mut j = match at {
            Some(i) => r.jobs.remove(i),
            None => {
                r.next += 1;
                Job { id: r.next - 1, kind: kind.into(), ext, ..Default::default() }
            }
        };
        (j.lib, j.lib_name, j.lib_path) = lib;
        j.state = "running".into();
        j.started = now_ms();
        j.ended = None;
        j.error = None;
        j.errors.clear();
        j.summary = None;
        j.current.clear();
        j.cancellable = cancel.is_some();
        if let Some(c) = cancel {
            r.cancels.insert(j.id, c);
        }
        r.jobs.insert(0, j.clone());
        r.jobs.truncate(KEEP);
        j
    });
    emit(app, &j);
    persist();
    j.id
}

/// Set the migration source of a job (kept for retry).
pub fn set_source(id: u64, src: &str) {
    with(|r| {
        if let Some(j) = r.jobs.iter_mut().find(|j| j.id == id) {
            j.source = Some(src.to_string());
        }
    });
}

/// Progress of a running job; emitted at most every 250ms (and always when
/// `done == total`).
pub fn progress(app: &tauri::AppHandle, id: u64, done: usize, total: usize, failed: usize, current: &str) {
    let j = with(|r| {
        let j = r.jobs.iter_mut().find(|j| j.id == id && j.state == "running")?;
        j.done = done;
        j.total = total;
        j.failed = failed;
        if j.current != current {
            j.current = current.to_string();
        }
        let j = j.clone();
        let now = Instant::now();
        let due = r.emitted.get(&id).is_none_or(|t| now.duration_since(*t) >= Duration::from_millis(250)) || done == total;
        if due {
            r.emitted.insert(id, now);
        }
        due.then_some(j)
    });
    if let Some(j) = j {
        emit(app, &j);
    }
}

/// Finish a job: `state` "done" | "failed" | "cancelled". `errors` are
/// per-item failures (capped). Persists, emits, and notifies when long.
pub fn finish(app: &tauri::AppHandle, id: u64, state: &str, error: Option<String>, errors: Vec<String>, summary: Option<Value>) {
    let j = with(|r| {
        r.cancels.remove(&id);
        r.emitted.remove(&id);
        let j = r.jobs.iter_mut().find(|j| j.id == id)?;
        j.state = state.to_string();
        j.ended = Some(now_ms());
        j.error = error;
        j.errors = errors.into_iter().take(MAX_ERRORS).collect();
        j.summary = summary;
        j.cancellable = false;
        j.current.clear();
        Some(j.clone())
    });
    let Some(j) = j else { return };
    emit(app, &j);
    persist();
    notify(app, &j);
}

/// System notification for a long job, only when the user enabled it and
/// the main window is not focused (the in-app toast covers the other case).
fn notify(app: &tauri::AppHandle, j: &Job) {
    if j.kind == "online-lookup" || j.ended.unwrap_or(0.0) - j.started < LONG_MS || !crate::prefs::get().notify_system {
        return;
    }
    if std::env::var_os("BS_BENCH").is_some() {
        return;
    }
    let focused = app.get_webview_window("main").and_then(|w| w.is_focused().ok()).unwrap_or(true);
    if focused {
        return;
    }
    use tauri_plugin_notification::NotificationExt;
    let (title, body) = text(j);
    if let Err(x) = app.notification().builder().title(title).body(body).show() {
        eprintln!("[jobs] notification: {x}");
    }
}

/// Notification strings in the UI language, pushed by the frontend (`set_notify_strings`, on start and
/// whenever the language changes): the job kind labels and the title templates with `{what}`.
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct NotifyStrings {
    pub kinds: HashMap<String, String>,
    pub other: String,
    pub done: String,
    pub done_failed: String,
    pub cancelled: String,
    pub failed: String,
}

static NOTIFY: Mutex<Option<NotifyStrings>> = Mutex::new(None);

/// Notification text. Before the frontend has sent its strings (or for a missing one): English.
fn text(j: &Job) -> (String, String) {
    let n = NOTIFY.lock().unwrap_or_else(|e| e.into_inner()).clone().unwrap_or_default();
    let or = |s: &str, d: &str| if s.is_empty() { d.to_string() } else { s.to_string() };
    let what = n.kinds.get(&j.kind).filter(|s| !s.is_empty()).cloned().unwrap_or_else(|| or(&n.other, "Background task"));
    let title = match j.state.as_str() {
        "done" if j.failed > 0 => or(&n.done_failed, "{what} finished with errors"),
        "done" => or(&n.done, "{what} finished"),
        "cancelled" => or(&n.cancelled, "{what} cancelled"),
        _ => or(&n.failed, "{what} failed"),
    }
    .replace("{what}", &what);
    // job errors are UI codes (`E:…`, translated by the frontend): the notification shows the counts instead
    let body = match &j.error {
        Some(e) if !e.contains("E:") => e.clone(),
        _ => format!("{} · {}/{}", j.lib_name, j.done, j.total),
    };
    (title, body)
}

// ---------------------------------------------------------------- commands

/// The frontend's notification strings in the current UI language (see [`NotifyStrings`]).
#[tauri::command]
pub fn set_notify_strings(strings: NotifyStrings) {
    *NOTIFY.lock().unwrap_or_else(|e| e.into_inner()) = Some(strings);
}

#[tauri::command]
pub fn jobs_list() -> Vec<Job> {
    with(|r| r.jobs.clone())
}

#[tauri::command]
pub fn job_cancel(id: u64) -> Result<(), String> {
    with(|r| match r.cancels.get(&id) {
        Some(f) => {
            f();
            Ok(())
        }
        None => Err("E:JOB_NOT_CANCELLABLE".into()),
    })
}

/// Drop finished jobs from the history (running ones stay).
#[tauri::command]
pub fn jobs_clear(app: tauri::AppHandle) {
    with(|r| r.jobs.retain(|j| !j.terminal()));
    persist();
    let _ = app.emit("job-update", Value::Null);
}

/// Retry a job: an import / migration re-queues its failed (and any
/// interrupted) items and runs again in its library, which must be the
/// active one; full-text indexing just runs again (it is incremental).
#[tauri::command]
pub async fn job_retry(app: tauri::AppHandle, state: St<'_>, id: u64) -> Result<(), String> {
    let st = state.inner().clone();
    let j = with(|r| r.jobs.iter().find(|j| j.id == id).cloned()).ok_or("E:JOB_NOT_FOUND")?;
    if !j.terminal() {
        return Err("E:JOB_RUNNING".into());
    }
    let active_lib = lib_of(&st).0;
    if !j.lib.is_empty() && j.lib != active_lib {
        return Err(format!("E:JOB_SWITCH_LIBRARY|{}", serde_json::json!({"name": j.lib_name})));
    }
    match j.kind.as_str() {
        "import" | "migrate" => {
            let ext = j.ext.ok_or("E:JOB_NOT_RETRYABLE")?;
            blocking(move || {
                let shelf = active(&st)?;
                shelf.retry_failed(ext).map_err(bookshelf::e)?;
                if j.kind == "import" {
                    bookshelf::run(app, st, shelf, ext);
                    Ok(())
                } else {
                    let src = j.source.ok_or("E:JOB_NO_SOURCE")?;
                    crate::migrate::resume(app, st, shelf, ext, PathBuf::from(src))
                }
            })
            .await
        }
        "fts" => crate::fts::start_build(app, st),
        "inbox-scan" => {
            blocking(move || {
                let s = active(&st)?;
                crate::inbox::scan_tracked(&app, &st, &s, None).map(|_| ())
            })
            .await
        }
        _ => Err("E:JOB_NOT_RETRYABLE".into()),
    }
}

/// Per-item failures of an import / migration straight from the library
/// (all of them, not just the 50 kept in the history).
pub fn item_errors(shelf: &bs_library::Library, ext: i64) -> Vec<String> {
    shelf
        .job_items(ext)
        .map(|v| {
            v.into_iter()
                .filter(|i| i.state == "failed")
                .map(|i| {
                    let name = i.sources.first().map(|s| std::path::Path::new(s).file_name().map_or(s.clone(), |n| n.to_string_lossy().into_owned())).unwrap_or_default();
                    format!("{name}: {}", i.message.unwrap_or_default())
                })
                .collect()
        })
        .unwrap_or_default()
}

#[tauri::command]
pub async fn job_errors(state: St<'_>, id: u64) -> Result<Vec<String>, String> {
    let st = state.inner().clone();
    let j = with(|r| r.jobs.iter().find(|j| j.id == id).cloned()).ok_or("E:JOB_NOT_FOUND")?;
    blocking(move || {
        if let (Some(ext), true) = (j.ext, j.lib == lib_of(&st).0) {
            if let Ok(s) = active(&st) {
                return Ok(item_errors(&s, ext));
            }
        }
        Ok(j.errors)
    })
    .await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn notification_text() {
        let j = Job { kind: "import".into(), state: "done".into(), failed: 2, lib_name: "L".into(), done: 9, total: 9, ..Default::default() };
        let f = Job { kind: "fts".into(), state: "failed".into(), error: Some("x".into()), ..Default::default() };
        // before the frontend sent its strings: English
        assert_eq!(text(&j), ("Background task finished with errors".into(), "L · 9/9".into()));
        set_notify_strings(NotifyStrings { kinds: HashMap::from([("fts".into(), "Full-text index".into())]), failed: "{what} failed".into(), done_failed: "{what}: fertig, mit Fehlern".into(), other: "Hintergrundaufgabe".into(), ..Default::default() });
        assert_eq!(text(&j).0, "Hintergrundaufgabe: fertig, mit Fehlern");
        assert_eq!(text(&f), ("Full-text index failed".into(), "x".into()));
        let c = Job { kind: "fts".into(), state: "cancelled".into(), ..Default::default() };
        assert_eq!(text(&c).0, "Full-text index cancelled");
    }
}
