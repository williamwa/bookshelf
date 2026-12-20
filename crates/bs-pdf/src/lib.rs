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
