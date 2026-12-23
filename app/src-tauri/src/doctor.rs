//! Library doctor in the app (F-212, Settings › 书库 › 维护): examine the
//! active Bookshelf library, apply the fixes the user ticks, and rebuild
//! library.db from the metadata.opf sidecars.

use crate::bookshelf::{active, blocking, close, e, mutate, reload, St};
use bs_library::doctor::{FixReport, Report};
use crate::jobs;
use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::Mutex;

/// Examine the active Bookshelf library. `deep` also hashes every file.
/// When it does not open (library.db missing or unreadable) the examination
/// runs on the folder alone, read-only, so the UI still shows the problem.
#[tauri::command]
pub async fn shelf_doctor(state: St<'_>, deep: bool) -> Result<Report, String> {
    let st = state.inner().clone();
    blocking(move || match active(&st) {
        Ok(s) => s.doctor(deep).map_err(e),
        Err(x) if x.starts_with("E:DB_UNREADABLE") => {
            let root = st.active.lock().unwrap().entry.as_ref().map(|x| x.path.clone()).ok_or("E:NO_LIBRARY")?;
            bs_library::doctor::examine(&root, deep).map_err(e)
        }
        Err(x) => Err(x),
    })
    .await
}

/// Apply the fixes of the given issue ids (from a run with the same `deep`).
/// Every fix is logged to `.bookshelf/reports/doctor-<ts>.jsonl`.
#[tauri::command]
pub async fn shelf_doctor_fix(app: tauri::AppHandle, state: St<'_>, ids: Vec<String>, deep: bool) -> Result<FixReport, String> {
    mutate(app, state.inner().clone(), move |s| s.doctor_fix(&ids, deep)).await
}

/// Libraries whose library.db is being rebuilt (one run per library).
static RESTORING: Mutex<Option<HashSet<PathBuf>>> = Mutex::new(None);

/// Rebuild library.db from the books' metadata.opf as a background job
/// (kind `restore`, progress per book folder; the summary is the
/// [`bs_library::restore::RestoreReport`]). The old DB is moved to
/// `.bookshelf/backup/`; no book file is touched. `path`: a library that
/// failed to open; default the active one, which is closed first and
/// reopened after. Returns the job id.
#[tauri::command]
pub async fn shelf_rebuild_db(app: tauri::AppHandle, state: St<'_>, path: Option<String>) -> Result<u64, String> {
    let st = state.inner().clone();
    blocking(move || {
        let entry = st.active.lock().unwrap().entry.clone();
        let root = match path {
            Some(p) => crate::expand_home(&p),
            None => entry.as_ref().filter(|x| x.kind == "bookshelf").map(|x| x.path.clone()).ok_or("E:NO_SHELF_LIBRARY")?,
        };
        let root = root.canonicalize().unwrap_or(root);
        if !root.join(bs_library::META_DIR).is_dir() || !root.join(bs_library::BOOKS).is_dir() {
            return Err(format!("E:NOT_SHELF_LIBRARY|{}", serde_json::json!({"path": root.display().to_string()})));
        }
        if !RESTORING.lock().unwrap().get_or_insert_with(HashSet::new).insert(root.clone()) {
            return Err("E:RESTORE_RUNNING".into());
        }
        let is_active = entry.as_ref().is_some_and(|x| x.kind == "bookshelf" && x.path == root);
        if is_active {
            close();
        }
        let lib = match crate::detect(&root) {
            Ok(x) => (x.id, x.name, x.path.display().to_string()),
            Err(_) => (String::new(), root.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default(), root.display().to_string()),
        };
        let id = jobs::start(&app, "restore", lib, None, None);
        std::thread::spawn(move || {
            let r = bs_library::restore::restore_with(&root, &|done, total, cur| jobs::progress(&app, id, done, total, 0, cur));
            RESTORING.lock().unwrap().get_or_insert_with(HashSet::new).remove(&root);
            match r {
                Ok(rep) => {
                    let errors = rep.skips.iter().map(|s| format!("E:RESTORE_SKIP_{}|{}", s.reason.to_uppercase(), serde_json::json!({"path": s.path}))).collect();
                    jobs::finish(&app, id, "done", None, errors, serde_json::to_value(&rep).ok());
                }
                Err(x) => {
                    let msg = if format!("{x:#}").contains("open in another") { "E:LIBRARY_LOCKED".to_string() } else { e(x) };
                    jobs::finish(&app, id, "failed", Some(msg), Vec::new(), None);
                }
            }
            if is_active || st.active.lock().unwrap().entry.as_ref().is_some_and(|x| x.kind == "bookshelf" && x.path == root) {
                if let Ok(s) = active(&st) {
                    reload(&st, &app, &s);
                }
            }
        });
        Ok(id)
    })
    .await
}
