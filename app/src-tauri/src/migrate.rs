//! Calibre → Bookshelf migration in the app (M2 slice 3, F-202).
//!
//! The engine is [`bs_library::migrate`]; this module runs it on the active
//! Bookshelf library. Progress arrives as `import-progress` events (same
//! shape and throttling as imports, so the wall fills while it runs); when
//! the job ends, the reading data is merged into `userdata.db` and
//! `migrate-done` carries the report:
//!
//! * highlights / bookmarks / last-read positions mapped from Calibre's
//!   viewer (`calibre_annotation` rows) are written for the new book keys;
//!   existing data wins (same annotation id kept, progress only if none);
//! * reading data the app already kept for the *Calibre* library (key
//!   `(calibre lib id, calibre book uuid)`) is carried to the new keys.
//!
//! Cancel with `shelf_import_cancel(job)`; starting the same source again
//! resumes an interrupted migration.

use super::bookshelf::{active, blocking, e, reload, threads};
use super::userdata::{Ann, BookRef};
use super::{detect, expand_home, AppState};
use bs_library::import::Progress;
use bs_library::migrate::{MigratePreview, MigrateReport, PendingAnn};
use bs_library::Library as Shelf;
use serde::Serialize;
use std::collections::HashSet;
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tauri::Emitter;

type St<'a> = tauri::State<'a, Arc<AppState>>;

/// Migration jobs running in this process (a second start of the same
/// source must not run the job twice).
static RUNNING: Mutex<Option<HashSet<i64>>> = Mutex::new(None);

#[derive(Clone, Serialize)]
pub struct ReportDto {
    report: MigrateReport,
    /// Human-readable summary (Chinese).
    summary: String,
    /// Reading data merged into userdata by this call.
    merged: Merged,
}

#[derive(Clone, Default, Serialize)]
pub struct Merged {
    annotations: usize,
    positions: usize,
    /// annotations carried over from the app's own data for the Calibre library
    carried: usize,
}

fn check_source(source: &str) -> Result<std::path::PathBuf, String> {
    let p = expand_home(source);
    if !p.join("metadata.db").is_file() {
        return Err(format!("E:NOT_CALIBRE_LIBRARY|{}", serde_json::json!({"path": p.display().to_string()})));
    }
    Ok(p)
}

/// What migrating the Calibre library at `source` into the active Bookshelf
/// library would do. Never writes to either library's data (a WAL-mode
/// `metadata.db` is snapshotted into the target's `.bookshelf/migrate/`).
#[tauri::command]
pub async fn shelf_migrate_preview(state: St<'_>, source: String) -> Result<MigratePreview, String> {
    let st = state.inner().clone();
    blocking(move || {
        let src = check_source(&source)?;
        active(&st)?.migrate_preview(&src).map_err(e)
    })
    .await
}

/// Plan (or resume) a migration into the active Bookshelf library and run
/// it in the background. Returns the job id at once. New Calibre books
/// already in the library (same uuid, ISBN, or title + authors) are skipped
/// and listed in the report unless `import_duplicates`.
#[tauri::command]
pub async fn shelf_migrate_start(app: tauri::AppHandle, state: St<'_>, source: String, import_duplicates: Option<bool>) -> Result<i64, String> {
    let st = state.inner().clone();
    blocking(move || {
        let src = check_source(&source)?;
        let shelf = active(&st)?;
        let job = match shelf.unfinished_migration(&src).map_err(e)? {
            Some(j) => j,
            None => shelf.create_migrate_job_with(&src, bs_library::migrate::MigrateOptions { import_duplicates: import_duplicates.unwrap_or(false) }).map_err(e)?,
        };
        {
            let mut g = RUNNING.lock().unwrap();
            if !g.get_or_insert_with(HashSet::new).insert(job) {
                return Ok(job); // already running: the UI just follows its events
            }
        }
        run(app, st, shelf, job, src);
        Ok(job)
    })
    .await
}

/// Run `job` again (activity centre retry); no-op when it is already running.
pub(crate) fn resume(app: tauri::AppHandle, st: Arc<AppState>, shelf: Arc<Shelf>, job: i64, src: std::path::PathBuf) -> Result<(), String> {
    {
        let mut g = RUNNING.lock().unwrap();
        if !g.get_or_insert_with(HashSet::new).insert(job) {
            return Ok(());
        }
    }
    run(app, st, shelf, job, src);
    Ok(())
}

/// Report of a migration job (the latest one when `job` is absent); also
/// merges any reading data still pending.
#[tauri::command]
pub async fn shelf_migrate_report(state: St<'_>, job: Option<i64>) -> Result<Option<ReportDto>, String> {
    let st = state.inner().clone();
    blocking(move || {
        let shelf = active(&st)?;
        let Some(job) = job.or(shelf.last_migration().map_err(e)?) else { return Ok(None) };
        let merged = merge_reading(&st, &shelf, None)?;
        let report = shelf.migrate_report(job).map_err(e)?;
        Ok(Some(ReportDto { summary: report.summary(), report, merged }))
    })
    .await
}

fn run(app: tauri::AppHandle, st: Arc<AppState>, shelf: Arc<Shelf>, job: i64, src: std::path::PathBuf) {
    std::thread::Builder::new()
        .name(format!("migrate-{job}"))
        .spawn(move || {
            let last_emit = Mutex::new(Instant::now() - Duration::from_secs(1));
            let last_reload = Mutex::new((Instant::now(), 0usize));
            let s2 = shelf.clone();
            let jid = crate::jobs::start(&app, "migrate", crate::jobs::lib_of(&st), Some(job), Some(Box::new(move || s2.cancel_job(job))));
            crate::jobs::set_source(jid, &src.display().to_string());
            let r = shelf.run_job(job, threads(), &|p: &Progress| {
                crate::jobs::progress(&app, jid, p.done, p.total, p.failed, &p.current);
                if let Ok(mut t) = last_emit.try_lock() {
                    if t.elapsed() >= Duration::from_millis(100) {
                        *t = Instant::now();
                        let _ = app.emit("import-progress", p);
                    }
                }
                if let Ok(mut g) = last_reload.try_lock() {
                    if g.0.elapsed() >= Duration::from_secs(2) && p.imported > g.1 {
                        *g = (Instant::now(), p.imported);
                        reload(&st, &app, &shelf);
                    }
                }
            });
            reload(&st, &app, &shelf);
            let p = match r {
                Ok(p) => p,
                Err(x) => Progress { job_id: job, state: "failed".into(), current: format!("{x:#}"), ..Default::default() },
            };
            // the report (re-reads the source to verify coverage), then reading data
            let done = match shelf.migrate_report(job) {
                Ok(report) => {
                    let merged = merge_reading(&st, &shelf, Some((&src, &report.library_uuid))).unwrap_or_else(|x| {
                        eprintln!("[migrate] merging reading data: {x}");
                        Merged::default()
                    });
                    serde_json::json!({ "job": job, "ok": true, "report": ReportDto { summary: report.summary(), report, merged } })
                }
                Err(x) => serde_json::json!({ "job": job, "ok": false, "error": format!("{x:#}") }),
            };
            if let Some(g) = RUNNING.lock().unwrap().as_mut() {
                g.remove(&job);
            }
            let _ = app.emit("import-progress", &p);
            crate::jobs::progress(&app, jid, p.done, p.total, p.failed, "");
            let (error, summary) = if done["ok"].as_bool() == Some(true) {
                (None, Some(serde_json::json!({ "imported": p.imported, "duplicates": p.duplicates, "failed": p.failed, "text": done["report"]["summary"] })))
            } else {
                (done["error"].as_str().map(String::from).or_else(|| (p.state == "failed").then(|| p.current.clone())), None)
            };
            let errors = if p.failed > 0 { crate::jobs::item_errors(&shelf, job) } else { vec![] };
            crate::jobs::finish(&app, jid, if error.is_some() && p.state != "cancelled" { "failed" } else { &p.state }, error, errors, summary);
            let _ = app.emit("migrate-done", done);
        })
        .expect("spawn migrate thread");
}

/// Write pending Calibre reading data into userdata for the new book keys;
/// with `carry` (Calibre folder, its library uuid), also carry what the app
/// kept for that Calibre library.
fn merge_reading(st: &AppState, shelf: &Shelf, carry: Option<(&Path, &str)>) -> Result<Merged, String> {
    let lib = format!("bs-{}", shelf.uuid().map_err(e)?);
    let ud = st.ud();
    let mut m = Merged::default();
    if let Some((src, cal_uuid)) = carry {
        if let Ok(cal) = detect(src) {
            for (cal_book, bs_book) in shelf.migrated_uuids(cal_uuid).map_err(e)? {
                // only books the app has reading data for (most have none)
                let Some(snap) = ud.books_any(&cal.id, &cal_book)? else { continue };
                let to = BookRef { lib: lib.clone(), book: bs_book, bid: 0, title: snap.title, authors: snap.authors };
                m.carried += ud.copy_book(&cal.id, &cal_book, &to)?;
            }
        }
    }
    let pending = shelf.pending_annotations().map_err(e)?;
    let done = merge_pending(ud, &lib, pending, &mut m)?;
    shelf.mark_annotations_imported(&done).map_err(e)?;
    Ok(m)
}

/// Write mapped Calibre annotations into userdata under library `lib`;
/// returns the keys handled. Highlights Calibre recorded in a format whose
/// position can't be mapped (PDF, AZW3, …) arrive with `cfi = ""`: they are
/// stored as unlocated notes, like Kobo highlights that weren't located.
fn merge_pending(ud: &crate::userdata::Store, lib: &str, pending: Vec<PendingAnn>, m: &mut Merged) -> Result<Vec<(i64, String)>, String> {
    let mut done = Vec::with_capacity(pending.len());
    for p in pending {
        let b = BookRef { lib: lib.to_string(), book: p.book_uuid.clone(), bid: p.book_id, title: p.title.clone(), authors: p.authors.clone() };
        match p.kind.as_str() {
            "progress" => {
                let cfi = p.data["cfi"].as_str().unwrap_or("");
                if !cfi.is_empty() && ud.reading(&b)?.cfi.is_none() {
                    ud.progress(&b, cfi, p.data["fraction"].as_f64().unwrap_or(0.0))?;
                    m.positions += 1;
                }
            }
            _ => {
                if let Ok(a) = serde_json::from_value::<Ann>(p.data.clone()) {
                    if !ud.anns(&b.lib, &b.book)?.iter().any(|x| x.id == a.id) {
                        ud.put(&b, a)?;
                        m.annotations += 1;
                    }
                }
            }
        }
        done.push((p.book_id, p.ann_id));
    }
    Ok(done)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn pending(fmt: &str, typ: &str, d: serde_json::Value) -> PendingAnn {
        let a = bs_library::migrate::map_annotation(fmt, typ, &d, None).unwrap().unwrap();
        PendingAnn { book_id: 1, ann_id: a.id, book_uuid: "u1".into(), title: "T".into(), authors: "A".into(), kind: a.kind, data: a.data }
    }

    /// A PDF / AZW3 highlight lands in userdata as an unlocated note (no CFI,
    /// no section index), next to a located EPUB one; merging twice adds nothing.
    #[test]
    fn unlocated_calibre_highlights_become_notes() {
        let ud = crate::userdata::Store::memory();
        let mk = || {
            vec![
                pending("PDF", "highlight", json!({"uuid": "p1", "highlighted_text": "pdf text", "notes": "pdf note", "start_cfi": "/2/4/6/1:0", "end_cfi": "/2/4/6/1:8", "spine_index": 3, "toc_family_titles": ["Ch 2"], "style": {"which": "blue"}})),
                pending("AZW3", "highlight", json!({"uuid": "k1", "highlighted_text": "kf8 text", "start_cfi": "/2/4/2/1:0", "end_cfi": "/2/4/2/1:8", "spine_index": 0})),
                pending("EPUB", "highlight", json!({"uuid": "e1", "highlighted_text": "epub text", "start_cfi": "/2/4/2/1:0", "end_cfi": "/2/4/2/1:9", "spine_index": 1})),
            ]
        };
        let mut m = Merged::default();
        assert_eq!(merge_pending(&ud, "bs-x", mk(), &mut m).unwrap().len(), 3);
        assert_eq!(m.annotations, 3);
        let mut anns = ud.anns("bs-x", "u1").unwrap();
        anns.sort_by(|a, b| a.id.cmp(&b.id));
        let ids: Vec<_> = anns.iter().map(|a| (a.id.as_str(), a.cfi.as_str())).collect();
        assert_eq!(ids, [("calibre-k1", ""), ("calibre-p1", ""), ("epubcfi(/6/4!/4/2,/1:0,/1:9)", "epubcfi(/6/4!/4/2,/1:0,/1:9)")]);
        let p = &anns[1];
        assert_eq!((p.text.as_str(), p.note.as_str(), p.chapter.as_str(), p.color.as_deref()), ("pdf text", "pdf note", "Ch 2", Some("blue")));
        assert!(p.extra.as_ref().unwrap().get("index").is_none());
        // in the library-wide notes list (what Notes and export read)
        let notes = ud.notes(Some("bs-x")).unwrap();
        assert_eq!(notes.iter().filter(|n| n.ann.cfi.is_empty()).count(), 2);
        let mut m2 = Merged::default();
        merge_pending(&ud, "bs-x", mk(), &mut m2).unwrap();
        assert_eq!(m2.annotations, 0);
    }
}
