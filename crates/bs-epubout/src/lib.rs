//! Outgoing EPUB pipeline (ADR-0012). The library file is never modified: `prepare`
//! writes a new file at `dst`. Used by device sending (Kobo/Kindle USB) and Send to Kindle.
//!
//! STABLE API — other crates/app code call exactly these items. Keep the signatures.
use std::path::Path;

#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize)]
pub struct OutMeta {
    pub title: String,
    pub authors: Vec<String>,
    pub series: Option<String>,
    pub series_index: Option<f64>,
    pub language: Option<String>,
    pub publisher: Option<String>,
    pub description: Option<String>,
    pub tags: Vec<String>,
    pub isbn: Option<String>,
    /// Bookshelf book id, written as an extra identifier so a book on a device can be matched back.
    pub uuid: Option<String>,
}

#[derive(Debug, Clone, Default)]
pub struct Options {
    /// Convert to KEPUB (Kobo): span-wrap text so Kobo's reader gives stats/highlights. Output name should end `.kepub.epub`.
    pub kepub: bool,
}

#[derive(Debug, Clone, Default, serde::Serialize)]
pub struct Report {
    pub bytes: u64,
    pub metadata_written: bool,
    pub cover_written: bool,
    pub kepub: bool,
    /// Non-fatal problems (e.g. an XHTML file that could not be parsed and was copied unchanged).
    pub warnings: Vec<String>,
}

/// Copy `src` EPUB to `dst`, writing `meta` and `cover` (JPEG/PNG bytes) into the OPF, optionally converting to KEPUB.
/// SKELETON: currently copies the file unchanged. Real implementation: m3/epubout worker.
pub fn prepare(src: &Path, dst: &Path, _meta: &OutMeta, _cover: Option<&[u8]>, opts: &Options) -> anyhow::Result<Report> {
    let bytes = std::fs::copy(src, dst)?;
    Ok(Report { bytes, kepub: false, warnings: if opts.kepub { vec!["kepub: not implemented yet".into()] } else { vec![] }, ..Default::default() })
}
