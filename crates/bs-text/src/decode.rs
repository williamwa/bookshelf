//! Byte → text for plain-text books: BOMs, BOM-less UTF-16, valid UTF-8,
//! then `chardetng` for legacy encodings (GB18030/GBK, Big5, Shift_JIS,
//! EUC-KR, EUC-JP, Windows-125x …), decoded with `encoding_rs`.

use encoding_rs::{Encoding, GB18030, GBK, UTF_16BE, UTF_16LE, UTF_8};

/// How much of the file the detector looks at (it is linear; this is plenty
/// for a stable guess and keeps a 50 MB file fast).
const SNIFF: usize = 1 << 20;

#[derive(Debug, Clone)]
pub struct Decoded {
    /// Line breaks normalised to `\n`, NULs and a leading BOM removed.
    pub text: String,
    /// Display name: "UTF-8", "UTF-16LE", "GB18030", "Big5", "Shift_JIS" …
    pub encoding: &'static str,
    /// Whether the file started with a byte-order mark.
    pub bom: bool,
    /// Malformed sequences were replaced with U+FFFD.
    pub lossy: bool,
}

/// The encoding of `b` and the length of its BOM.
pub fn detect(b: &[u8]) -> (&'static Encoding, usize) {
    if let Some((enc, n)) = Encoding::for_bom(b) {
        return (enc, n);
    }
    if let Some(enc) = utf16_without_bom(b) {
        return (enc, 0);
    }
    match std::str::from_utf8(b) {
        Ok(_) => return (UTF_8, 0),
        // only a truncated last character: still UTF-8
        Err(e) if e.error_len().is_none() => return (UTF_8, 0),
        Err(_) => {}
    }
    let mut det = chardetng::EncodingDetector::new();
    let n = b.len().min(SNIFF);
    det.feed(&b[..n], n == b.len());
    let enc = det.guess(None, true);
    // the GBK decoder is GB18030's; name it for what it reads
    if enc == GBK {
        return (GB18030, 0);
    }
    (enc, 0)
}

/// UTF-16 without a BOM: count units that are line breaks, spaces and
/// CJK punctuation read either way round; text has plenty of them, and the
/// bytes involved (NUL, 0x02/0x0C next to 0x30/0xFF) do not occur in
/// UTF-8 or legacy-encoded text.
fn utf16_without_bom(b: &[u8]) -> Option<&'static Encoding> {
    let s = &b[..b.len().min(64 << 10) & !1];
    if s.len() < 32 {
        return None;
    }
    const MARK: [u16; 6] = [0x000A, 0x0020, 0x3000, 0x3001, 0x3002, 0xFF0C];
    let (mut le, mut be) = (0usize, 0usize);
    for p in s.as_chunks::<2>().0 {
        le += MARK.contains(&u16::from_le_bytes(*p)) as usize;
        be += MARK.contains(&u16::from_be_bytes(*p)) as usize;
    }
    let need = (s.len() / 2 / 200).max(2);
    let enc = if le >= need && be * 2 <= le {
        UTF_16LE
    } else if be >= need && le * 2 <= be {
        UTF_16BE
    } else {
        return None;
    };
    // must decode cleanly (allow a cut last unit)
    let (_, bad) = enc.decode_without_bom_handling(&s[..s.len() - 2]);
    (!bad).then_some(enc)
}

pub fn display_name(enc: &'static Encoding) -> &'static str {
    match enc.name() {
        "gb18030" | "GBK" => "GB18030",
        n => n,
    }
}

/// Decode a whole file.
pub fn decode(b: &[u8]) -> Decoded {
    let (enc, bom) = detect(b);
    let (text, lossy) = if enc == UTF_8 {
        match std::str::from_utf8(&b[bom..]) {
            Ok(s) => (std::borrow::Cow::Borrowed(s), false),
            Err(_) => (String::from_utf8_lossy(&b[bom..]), true),
        }
    } else {
        enc.decode_without_bom_handling(&b[bom..])
    };
    Decoded { text: normalise(text), encoding: display_name(enc), bom: bom > 0, lossy }
}

/// CRLF / CR → LF, drop NULs and a stray BOM.
fn normalise(t: std::borrow::Cow<str>) -> String {
    let t: &str = t.strip_prefix('\u{feff}').unwrap_or(&t);
    if !t.contains(['\r', '\0']) {
        return t.to_string();
    }
    let mut out = String::with_capacity(t.len());
    let mut it = t.chars().peekable();
    while let Some(c) = it.next() {
        match c {
            '\r' => {
                if it.peek() == Some(&'\n') {
                    it.next();
                }
                out.push('\n');
            }
            '\0' => {}
            c => out.push(c),
        }
    }
    out
}

/// A language tag for the text (for the EPUB and the reader's line breaking).
pub fn guess_lang(text: &str, encoding: &str) -> &'static str {
    match encoding {
        "Shift_JIS" | "EUC-JP" | "ISO-2022-JP" => return "ja",
        "EUC-KR" => return "ko",
        _ => {}
    }
    let (mut han, mut kana, mut hangul, mut latin) = (0usize, 0usize, 0usize, 0usize);
    for c in text.chars().take(200_000) {
        match c as u32 {
            0x3040..=0x30FF => kana += 1,
            0xAC00..=0xD7AF => hangul += 1,
            0x4E00..=0x9FFF | 0x3400..=0x4DBF => han += 1,
            _ if c.is_ascii_alphabetic() => latin += 1,
            _ => {}
        }
    }
    if kana * 10 > han.max(1) && kana > 20 {
        "ja"
    } else if hangul > han && hangul > latin / 4 {
        "ko"
    } else if han > latin / 4 && han > 0 {
        if encoding == "Big5" { "zh-Hant" } else { "zh" }
    } else {
        "en"
    }
}
