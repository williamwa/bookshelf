//! M0 spike ④: PDFium (via pdfium-render, dynamically loaded) for PDF cover
//! thumbnails and text extraction. The shared library is not linked at build
//! time; `tools/pdfium/fetch.sh` puts a pinned prebuilt copy in data/pdfium/.

use anyhow::{Context, Result};
use pdfium_render::prelude::*;
use std::path::{Path, PathBuf};

pub fn default_lib_dir() -> PathBuf {
    if let Ok(d) = std::env::var("PDFIUM_DIR") {
        return d.into();
    }
    let plat = match (std::env::consts::OS, std::env::consts::ARCH) {
        ("macos", "aarch64") => "mac-arm64",
        ("macos", _) => "mac-x64",
        ("windows", _) => "win-x64",
        _ => "linux-x64",
    };
    // workspace-relative: crates/bs-pdf/../../data/pdfium/<plat>/lib (bin on Windows)
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let sub = if cfg!(windows) { "bin" } else { "lib" };
    root.join("data/pdfium").join(plat).join(sub)
}

pub fn load(dir: &Path) -> Result<Pdfium> {
    let b = Pdfium::bind_to_library(Pdfium::pdfium_platform_library_name_at_path(dir))
        .map_err(|e| anyhow::anyhow!("bind pdfium in {}: {e:?}", dir.display()))?;
    Ok(Pdfium::new(b))
}

/// Render page `idx` to fit `w`×`h` (aspect kept).
pub fn render(doc: &PdfDocument, idx: i32, w: i32, h: i32) -> Result<image::DynamicImage> {
    let page = doc.pages().get(idx).map_err(|e| anyhow::anyhow!("page {idx}: {e:?}"))?;
    let cfg = PdfRenderConfig::new().set_target_width(w).set_maximum_height(h).render_form_data(true);
    let bmp = page.render_with_config(&cfg).map_err(|e| anyhow::anyhow!("render: {e:?}"))?;
    bmp.as_image().map_err(|e| anyhow::anyhow!("as_image: {e:?}"))
}

/// Cover thumbnail: page 0 rendered at `w` px wide, JPEG-encoded.
pub fn cover_jpeg(doc: &PdfDocument, w: i32) -> Result<Vec<u8>> {
    let img = render(doc, 0, w, w * 2)?.to_rgb8();
    let mut out = Vec::new();
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, 82).encode_image(&img).context("jpeg")?;
    Ok(out)
}

/// All text, pages separated by form feed.
pub fn text(doc: &PdfDocument) -> Result<String> {
    let mut s = String::new();
    for p in doc.pages().iter() {
        let t = p.text().map_err(|e| anyhow::anyhow!("text: {e:?}"))?;
        s.push_str(&t.all());
        s.push('\u{c}');
    }
    Ok(s)
}

static GLOBAL: std::sync::OnceLock<Option<Pdfium>> = std::sync::OnceLock::new();

/// Process-wide PDFium (bound once; `thread_safe` serialises calls). `None`
/// when the shared library isn't available: callers fall back gracefully.
pub fn global() -> Option<&'static Pdfium> {
    GLOBAL
        .get_or_init(|| {
            let t = std::time::Instant::now();
            let r = bind();
            eprintln!("[pdf] PDFium bind {} in {:.0}ms", if r.is_some() { "ok" } else { "failed" }, t.elapsed().as_secs_f64() * 1000.0);
            r
        })
        .as_ref()
}

/// Whether [`global`] has bound PDFium in this process (startup-path check).
pub fn loaded() -> bool {
    GLOBAL.get().is_some()
}

fn bind() -> Option<Pdfium> {
    let mut dirs = vec![default_lib_dir()];
    if let Some(exe_dir) = std::env::current_exe().ok().and_then(|e| e.parent().map(Path::to_path_buf)) {
        dirs.insert(0, exe_dir.join("../Frameworks"));
        dirs.insert(0, exe_dir);
    }
    dirs.iter().find_map(|d| load(d).ok()).or_else(|| {
        eprintln!("[pdf] PDFium not found (looked in {dirs:?}); PDF covers/metadata disabled");
        None
    })
}

/// Document info dictionary fields worth showing; junk values are dropped.
#[derive(Debug, Default, Clone)]
pub struct Info {
    pub title: Option<String>,
    pub author: Option<String>,
    pub subject: Option<String>,
    pub keywords: Option<String>,
    pub created: Option<String>,
}

fn clean(v: Option<String>) -> Option<String> {
    let v: String = v?.chars().filter(|c| !c.is_control()).collect();
    let v = v.trim().to_string();
    let l = v.to_lowercase();
    let junk = v.is_empty()
        || l == "untitled"
        || l == "unknown"
        || l.contains("http") || l.contains("www.") || l.contains("微信") || l.contains("公众号")
        || l.starts_with("microsoft word")
        || l.starts_with("microsoft powerpoint")
        || [".doc", ".docx", ".pdf", ".indd", ".tex", ".dvi", ".qxd", ".ps"].iter().any(|e| l.ends_with(e));
    (!junk).then_some(v)
}

pub fn info(p: &Pdfium, path: &Path) -> Result<Info> {
    let doc = p.load_pdf_from_file(path, None).map_err(|e| anyhow::anyhow!("{}: {e:?}", path.display()))?;
    let m = doc.metadata();
    let get = |t| clean(m.get(t).map(|x| x.value().to_string()));
    Ok(Info {
        title: get(PdfDocumentMetadataTagType::Title),
        author: get(PdfDocumentMetadataTagType::Author),
        subject: get(PdfDocumentMetadataTagType::Subject),
        keywords: get(PdfDocumentMetadataTagType::Keywords),
        created: get(PdfDocumentMetadataTagType::CreationDate),
    })
}

/// Page-1 cover of the PDF at `path`, `w` px wide, as JPEG.
pub fn cover_file(p: &Pdfium, path: &Path, w: i32) -> Result<Vec<u8>> {
    let doc = p.load_pdf_from_file(path, None).map_err(|e| anyhow::anyhow!("{}: {e:?}", path.display()))?;
    cover_jpeg(&doc, w)
}
