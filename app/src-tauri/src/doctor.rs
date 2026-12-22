//! Library doctor in the app (F-212, Settings › 书库 › 维护): examine the
//! active Bookshelf library, apply the fixes the user ticks, and rebuild
//! library.db from the metadata.opf sidecars.

use crate::bookshelf::{active, blocking, close, e, mutate, reload, St};
use bs_library::doctor::{FixReport, Report};
use bs_library::restore::RestoreReport;
use std::path::PathBuf;

/// Examine the active Bookshelf library. `deep` also hashes every file.
#[tauri::command]
pub async fn shelf_doctor(state: St<'_>, deep: bool) -> Result<Report, String> {
    let st = state.inner().clone();
    blocking(move || active(&st)?.doctor(deep).map_err(e)).await
}

/// Apply the fixes of the given issue ids (from a run with the same `deep`).
/// Every fix is logged to `.bookshelf/reports/doctor-<ts>.jsonl`.
#[tauri::command]
pub async fn shelf_doctor_fix(app: tauri::AppHandle, state: St<'_>, ids: Vec<String>, deep: bool) -> Result<FixReport, String> {
    mutate(app, state.inner().clone(), move |s| s.doctor_fix(&ids, deep)).await
}

/// Rebuild library.db from the books' metadata.opf (old DB kept in
/// `.bookshelf/backup/`). `path`: a library that failed to open; default the
/// active one, which is closed first and reopened after.
#[tauri::command]
pub async fn shelf_rebuild_db(app: tauri::AppHandle, state: St<'_>, path: Option<String>) -> Result<RestoreReport, String> {
    let st = state.inner().clone();
    blocking(move || {
        let entry = st.active.lock().unwrap().entry.clone();
        let is_active = |p: &PathBuf| entry.as_ref().is_some_and(|x| x.kind == "bookshelf" && x.path == *p);
        let root = match path {
            Some(p) => crate::expand_home(&p),
            None => entry.as_ref().filter(|x| x.kind == "bookshelf").map(|x| x.path.clone()).ok_or("没有打开的 Bookshelf 书库")?,
        };
        if is_active(&root) {
            close();
        }
        let r = bs_library::restore::restore(&root).map_err(e);
        if is_active(&root) {
            if let Ok(s) = active(&st) {
                reload(&st, &app, &s);
            }
        }
        r
    })
    .await
}
