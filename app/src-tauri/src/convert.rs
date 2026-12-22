//! F-305 format conversion with the user's own Calibre `ebook-convert`
//! (ADR-0012: separate process, never bundled). KEPUB is made by
//! `bs_epubout` instead. The result becomes another format of the same book
//! in a Bookshelf library (undoable `add_format`); Calibre libraries and
//! folders are read-only, so conversion needs a Bookshelf library.

use super::bookshelf::{self, blocking, St};
use super::{hardening, jobs, AppState};
use bs_send::convert as cv;
use serde::Serialize;
use serde_json::json;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

#[derive(Serialize)]
pub struct Info {
    /// Path of `ebook-convert`, if found.
    exe: Option<String>,
    version: Option<String>,
    targets: &'static [&'static str],
    /// Targets that don't need Calibre.
    builtin: &'static [&'static str],
}

#[tauri::command]
pub async fn convert_info() -> Result<Info, String> {
    blocking(|| {
        let exe = cv::find();
        let version = exe.as_deref().and_then(cv::version);
        Ok(Info { exe: exe.map(|p| p.display().to_string()), version, targets: cv::TARGETS, builtin: &["KEPUB"] })
    })
    .await
}

/// Convert books of the active (Bookshelf) library to `target` as one job.
/// Errors: `NOT_BOOKSHELF:<kind>` (read-only library), `CALIBRE_MISSING`.
#[tauri::command]
pub async fn convert_start(app: tauri::AppHandle, state: St<'_>, ids: Vec<i64>, target: String) -> Result<u64, String> {
    let st: Arc<AppState> = state.inner().clone();
    let target = target.trim().to_ascii_uppercase();
    if !cv::TARGETS.contains(&target.as_str()) {
        return Err(format!("E:CONVERT_TARGET_UNSUPPORTED|{}", serde_json::json!({"fmt": target})));
    }
    if ids.is_empty() {
        return Err("E:NO_SELECTION".into());
    }
    let shelf = bookshelf::active(&st)?;
    let exe = if target == "KEPUB" { None } else { Some(blocking(|| cv::find().ok_or_else(|| "CALIBRE_MISSING".to_string())).await?) };
    let lib = st.wait_lib()?.lib.clone();
    let cancel = Arc::new(AtomicBool::new(false));
    let c2 = cancel.clone();
    let job = jobs::start(&app, "convert", jobs::lib_of(&st), None, Some(Box::new(move || c2.store(true, Ordering::Relaxed))));
    std::thread::spawn(move || {
        let n = ids.len();
        let (mut ok, mut errors, mut grps) = (0usize, Vec::<String>::new(), Vec::<i64>::new());
        let tmp = match crate::kindle::temp_dir("convert") {
            Ok(t) => t,
            Err(e) => return jobs::finish(&app, job, "failed", Some(e), vec![], None),
        };
        for (i, id) in ids.iter().enumerate() {
            if cancel.load(Ordering::Relaxed) {
                break;
            }
            let Ok(r) = lib.ids.binary_search(id) else {
                errors.push(format!("#{id}: E:BOOK_GONE"));
                continue;
            };
            let title = lib.title.get(r).to_string();
            jobs::progress(&app, job, i * 100, n * 100, errors.len(), &title);
            let one = || -> Result<i64, String> {
                let files = lib.format_files(r).map_err(|e| e.to_string())?;
                let fmts: Vec<&str> = files.iter().map(|f| f.0.as_str()).collect();
                if fmts.iter().any(|f| f.eq_ignore_ascii_case(&target)) {
                    return Err(format!("E:FORMAT_EXISTS|{}", serde_json::json!({"fmt": target})));
                }
                let src = cv::pick_source(&fmts, &target).ok_or_else(|| if target == "KEPUB" { "E:KEPUB_NEEDS_EPUB".to_string() } else { format!("E:NO_CONVERTIBLE|{}", serde_json::json!({"fmts": fmts.join(", ")})) })?;
                let (_, p, _) = files.iter().find(|f| f.0 == src).unwrap();
                let p = hardening::library_file(&lib, p)?;
                let dst = tmp.join(format!("{id}.{}", cv::extension(&target)));
                match &exe {
                    None => {
                        let cover = lib.cover_path(r).and_then(|c| std::fs::read(c).ok());
                        bs_epubout::prepare(&p, &dst, &crate::kindle::out_meta(&lib, r), cover.as_deref(), &bs_epubout::Options { kepub: true }).map_err(|e| format!("{e:#}"))?;
                    }
                    Some(exe) => cv::run(exe, &p, &dst, &cancel, |pct, _| jobs::progress(&app, job, i * 100 + pct as usize, n * 100, errors.len(), &title)).map_err(|e| format!("{e:#}"))?,
                }
                let (grp, _) = shelf.add_format(*id, &dst, &target).map_err(bookshelf::e)?;
                let _ = std::fs::remove_file(&dst);
                Ok(grp)
            };
            match one() {
                Ok(g) => {
                    ok += 1;
                    grps.push(g);
                }
                Err(e) if cancel.load(Ordering::Relaxed) => {
                    let _ = e;
                    break;
                }
                Err(e) => errors.push(format!("{title}: {e}")),
            }
        }
        let _ = std::fs::remove_dir_all(&tmp);
        if ok > 0 {
            bookshelf::reload(&st, &app, &shelf);
        }
        let failed = errors.len();
        let summary = Some(json!({"converted": ok, "failed": failed, "format": target, "grp": grps.last()}));
        let (state, error) = if cancel.load(Ordering::Relaxed) {
            ("cancelled", None)
        } else if ok == 0 && failed > 0 {
            ("failed", Some(errors[0].clone()))
        } else {
            ("done", None)
        };
        jobs::finish(&app, job, state, error, errors, summary);
    });
    Ok(job)
}
