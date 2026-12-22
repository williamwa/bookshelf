//! OCR text normalisation (M0 report §4.3; roadmap M1 "扫描 PDF 的 OCR 文本规范化"):
//! a Chinese word in a scanned PDF's OCR text layer must be found by full-text search.

use bs_search::Tv;
use std::path::{Path, PathBuf};
use tantivy::doc;

/// Word that only occurs letter-spaced ("本 人") in the scanned sample's OCR layer.
const WORD: &str = "本人";

fn tmp(name: &str) -> PathBuf {
    std::env::temp_dir().join(format!("bs-search-ocr-{}-{name}", std::process::id()))
}

/// Index `text` once through `Tv::add` (normalised) and once raw; return hit counts.
fn hits(text: &str, word: &str, name: &str) -> (usize, usize) {
    let dir = tmp(name);
    let (tv, w) = Tv::create(&dir.join("norm"), true).unwrap();
    tv.add(&w, 1, text).unwrap();
    tv.finish(w, false).unwrap();
    let norm = tv.search_top(word, 10, true).unwrap().0;
    // control: what M0 indexed (no normalisation)
    let (raw, w) = Tv::create(&dir.join("raw"), true).unwrap();
    w.add_document(doc!(raw.txt => text, raw.book => 1u64)).unwrap();
    raw.finish(w, false).unwrap();
    let before = raw.search_top(word, 10, false).unwrap().0;
    let _ = std::fs::remove_dir_all(&dir);
    (before, norm)
}

#[test]
fn scanned_excerpt_word_found() {
    let text = std::fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/nlc-ocr-p39.txt")).unwrap();
    assert!(text.contains("本 人") && !text.contains(WORD), "fixture must hold the spaced form only");
    let (before, after) = hits(&text, WORD, "excerpt");
    assert_eq!(before, 0, "without normalisation the spaced OCR word is not found");
    assert_eq!(after, 1, "normalised OCR text must be found by {WORD}");
}

#[test]
fn synthetic_ocr_sentence() {
    let (before, after) = hits("Ch 3  被 遗 忘 的 图 书 馆 里 发 光 的 地 图 。", "图书馆", "synth");
    assert_eq!(before, 0);
    assert_eq!(after, 1);
}

/// End to end on the real scanned PDF: PDFium text layer → normalise → Tantivy.
/// Skips (passes with a note) when the corpus or PDFium isn't present.
#[test]
fn scanned_pdf_word_found() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let pdf = root.join("data/corpus/nlc-jingdian-shiwen-v9-text.pdf");
    let Some(p) = pdf.exists().then(bs_pdf::global).flatten() else {
        eprintln!("skip: {} or PDFium missing", pdf.display());
        return;
    };
    let doc = p.load_pdf_from_file(&pdf, None).unwrap();
    let text = bs_pdf::text(&doc).unwrap();
    let spaced = text.matches("本 人").count();
    assert!(spaced > 0 && !text.contains(WORD), "sample text layer changed? spaced={spaced}");
    let (before, after) = hits(&text, WORD, "pdf");
    eprintln!("scanned PDF: {} chars, '本 人' ×{spaced}; hits before {before}, after {after}", text.chars().count());
    assert_eq!(before, 0);
    assert_eq!(after, 1);
}
