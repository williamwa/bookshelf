//! Path-component sanitisation for the library layout (ADR-0010, D4).
//!
//! Rules, applied to every component we create:
//! * Unicode NFC (macOS hands out NFD names; comparisons must not depend on it).
//! * `< > : " / \ | ? *`, control characters and DEL become `_`.
//! * No leading dot (hidden files), no leading/trailing spaces, no trailing dots.
//! * Windows reserved device names (`CON`, `NUL`, `COM1`… also with an
//!   extension, any case) get a `_` appended to the stem.
//! * At most [`MAX_COMPONENT`] UTF-16 units (Windows counts in UTF-16) and 240
//!   UTF-8 bytes (ext4/APFS limit is 255 bytes); truncation never splits a
//!   character, and drops a dangling joiner/variation selector/combining mark.
//! * Whole relative paths are kept ≤ [`MAX_TOTAL`] UTF-16 units by shrinking
//!   the title part ([`book_paths`]).

use unicode_normalization::UnicodeNormalization;

/// Max UTF-16 units per path component.
pub const MAX_COMPONENT: usize = 80;
/// Max UTF-16 units of a path relative to the library root (`books/<dir>/<file>`).
pub const MAX_TOTAL: usize = 200;
const MAX_BYTES: usize = 240;

const RESERVED: &[&str] = &["CON", "PRN", "AUX", "NUL", "CONIN$", "CONOUT$"];

fn is_reserved(stem: &str) -> bool {
    let u = stem.trim_end_matches([' ', '.']).to_ascii_uppercase();
    if RESERVED.contains(&u.as_str()) {
        return true;
    }
    for p in ["COM", "LPT"] {
        if let Some(rest) = u.strip_prefix(p) {
            // COM0-9, LPT0-9 and the superscript digits ¹²³ Windows also reserves
            if matches!(rest, "0" | "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" | "¹" | "²" | "³") {
                return true;
            }
        }
    }
    false
}

fn utf16_len(s: &str) -> usize {
    s.chars().map(char::len_utf16).sum()
}

/// Characters that must not end a truncated string (they modify the previous one).
fn is_dangling(c: char) -> bool {
    matches!(c as u32,
        0x200D            // zero-width joiner
        | 0xFE00..=0xFE0F // variation selectors
        | 0x0300..=0x036F // combining diacritics
        | 0x1F3FB..=0x1F3FF // skin-tone modifiers
        | 0xE0020..=0xE007F // tag characters (flag sequences)
    )
}

/// Truncate to `max16` UTF-16 units and [`MAX_BYTES`] bytes on a char boundary.
pub fn truncate(s: &str, max16: usize) -> String {
    let mut out = String::new();
    let (mut n16, mut nb) = (0, 0);
    for c in s.chars() {
        if n16 + c.len_utf16() > max16 || nb + c.len_utf8() > MAX_BYTES {
            // don't leave half of a joined sequence behind
            while out.chars().last().is_some_and(is_dangling) {
                out.pop();
            }
            if out.ends_with('\u{200D}') {
                out.pop();
            }
            break;
        }
        n16 += c.len_utf16();
        nb += c.len_utf8();
        out.push(c);
    }
    out
}

fn clean_chars(s: &str) -> String {
    s.nfc()
        .map(|c| match c {
            '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*' => '_',
            c if (c as u32) < 0x20 || c == '\u{7f}' => '_',
            // line/paragraph separators and BOM are invisible trouble in names
            '\u{2028}' | '\u{2029}' | '\u{feff}' => ' ',
            c => c,
        })
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

fn trim_ends(s: &str) -> &str {
    s.trim_start_matches(['.', ' ']).trim_end_matches(['.', ' '])
}

/// Sanitise one path component (no extension handling). Never empty.
pub fn component(s: &str, max16: usize) -> String {
    let c = clean_chars(s);
    let mut c = trim_ends(&truncate(trim_ends(&c), max16)).to_string();
    if c.is_empty() {
        c = "_".into();
    }
    let stem = c.split('.').next().unwrap_or("");
    if is_reserved(stem) {
        // insert after the stem so "con.txt" → "con_.txt"
        let at = stem.len();
        c.insert(at, '_');
        if utf16_len(&c) > max16 {
            c = truncate(&c, max16);
        }
    }
    c
}

/// Sanitise a file name `stem.ext`: the extension is kept (lowercase ASCII)
/// and the stem truncated so the whole name fits in `max16`.
pub fn file_name(stem: &str, ext: &str) -> String {
    let ext: String = ext.chars().filter(|c| c.is_ascii_alphanumeric()).collect::<String>().to_ascii_lowercase();
    let room = MAX_COMPONENT.saturating_sub(ext.len() + 1).max(1);
    let s = component(stem, room);
    if ext.is_empty() {
        s
    } else {
        format!("{s}.{ext}")
    }
}

/// First "head" of a title for a directory name: up to `max16` units, cut at a
/// word/punctuation boundary when one is near the end.
pub fn title_head(title: &str, max16: usize) -> String {
    let c = clean_chars(title);
    if utf16_len(&c) <= max16 {
        return component(&c, max16);
    }
    let t = truncate(&c, max16);
    // prefer cutting at a space or CJK/ASCII punctuation in the last third
    let cut = t
        .char_indices()
        .filter(|(_, ch)| ch.is_whitespace() || "，。：；、,.;:-—（(【[".contains(*ch))
        .map(|(i, _)| i)
        .rfind(|&i| utf16_len(&t[..i]) >= max16 * 2 / 3);
    component(cut.map_or(t.as_str(), |i| &t[..i]), max16)
}

/// Relative paths for a book: `books/<short id> <title head>` and its
/// `<Title> - <Author>.<ext>` files. Shrinks the title so every relative
/// path stays within [`MAX_TOTAL`].
pub fn book_dir(short_id: &str, title: &str) -> String {
    let head = title_head(title, 40);
    component(&format!("{short_id} {head}"), MAX_COMPONENT)
}

pub fn book_file_stem(title: &str, authors: &[String]) -> String {
    let t = if title.trim().is_empty() { "Untitled" } else { title.trim() };
    match authors.iter().map(|a| a.trim()).find(|a| !a.is_empty()) {
        Some(a) if authors.len() > 1 => format!("{t} - {a} et al"),
        Some(a) => format!("{t} - {a}"),
        None => t.to_string(),
    }
}

/// `books/<dir>/<file>` within [`MAX_TOTAL`] UTF-16 units.
pub fn book_file(dir: &str, stem: &str, ext: &str) -> String {
    let fixed = utf16_len("books/") + utf16_len(dir) + 1;
    let room = MAX_TOTAL.saturating_sub(fixed).min(MAX_COMPONENT);
    let ext_l = ext.len() + 1;
    let s = component(stem, room.saturating_sub(ext_l).max(8));
    file_name(&s, ext)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn illegal_and_trailing() {
        assert_eq!(component("a<b>c:d\"e/f\\g|h?i*j", 80), "a_b_c_d_e_f_g_h_i_j");
        assert_eq!(component("  title. . ", 80), "title");
        assert_eq!(component("...hidden", 80), "hidden");
        assert_eq!(component("line\nbreak\ttab", 80), "line_break_tab");
        assert_eq!(component("", 80), "_");
        assert_eq!(component("...", 80), "_");
        assert_eq!(component("a   b", 80), "a b");
    }

    #[test]
    fn reserved_names() {
        for r in ["CON", "con", "Nul", "aux", "COM1", "lpt9", "COM¹", "con.txt", "PRN.tar.gz", "NUL. "] {
            let c = component(r, 80);
            let stem = c.split('.').next().unwrap();
            assert!(!is_reserved(stem), "{r} -> {c}");
            assert!(c.contains('_'), "{r} -> {c}");
        }
        assert_eq!(component("con.txt", 80), "con_.txt");
        assert_eq!(file_name("CON", "epub"), "CON_.epub");
        // not reserved: longer names that start with one
        assert_eq!(component("Console", 80), "Console");
        assert_eq!(component("COM10", 80), "COM10");
    }

    #[test]
    fn nfd_to_nfc() {
        let nfd = "Cafe\u{301} Ame\u{301}lie"; // decomposed é
        let c = component(nfd, 80);
        assert_eq!(c, "Café Amélie");
        assert!(c.chars().all(|ch| !('\u{300}'..='\u{36f}').contains(&ch)));
        // Hangul in NFD (jamo) composes too
        let nfd_ko = "\u{1112}\u{1161}\u{11AB}";
        assert_eq!(component(nfd_ko, 80), "한");
    }

    #[test]
    fn cjk_and_emoji_lengths() {
        let long_cjk = "三体".repeat(60); // 120 chars
        let c = component(&long_cjk, 80);
        assert_eq!(utf16_len(&c), 80);
        assert!(c.len() <= 240);
        // emoji are 2 UTF-16 units: never split a surrogate pair
        let emoji = "📚".repeat(50);
        let c = component(&emoji, 80);
        assert_eq!(c.chars().count(), 40);
        // ZWJ family must not end in a dangling joiner
        let fam = format!("{}👨\u{200D}👩\u{200D}👧", "x".repeat(76));
        let c = component(&fam, 80);
        assert!(!c.ends_with('\u{200D}'), "{c:?}");
        // byte limit: 4-byte chars in the supplementary plane
        let rare = "𠀀".repeat(80);
        assert!(component(&rare, 200).len() <= 240);
    }

    #[test]
    fn layout_paths() {
        assert_eq!(book_dir("k3x9a2b7", "Dune: Messiah"), "k3x9a2b7 Dune_ Messiah");
        let d = book_dir("k3x9a2b7", "三体：地球往事"); // full-width colon is legal
        assert_eq!(d, "k3x9a2b7 三体：地球往事");
        let stem = book_file_stem("三体", &["刘慈欣".into()]);
        assert_eq!(book_file(&d, &stem, "EPUB"), "三体 - 刘慈欣.epub");
        let long = "A Very Long Title That Goes On ".repeat(10);
        let d = book_dir("abcdefgh", &long);
        assert!(utf16_len(&d) <= 49, "{d}");
        let f = book_file(&d, &book_file_stem(&long, &["Someone With A Long Name".into()]), "pdf");
        assert!(utf16_len(&format!("books/{d}/{f}")) <= MAX_TOTAL);
        assert!(f.ends_with(".pdf") && utf16_len(&f) <= MAX_COMPONENT);
        assert_eq!(book_file_stem("", &[]), "Untitled");
        assert_eq!(book_file_stem("X", &["A".into(), "B".into()]), "X - A et al");
    }
}
