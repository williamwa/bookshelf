//! Kindle over USB (F-303): `system/version.txt` and `documents/My Clippings.txt`.
//!
//! My Clippings.txt is an append-only log in the device's UI language:
//!
//! ```text
//! Title (Author)
//! - Your Highlight on page 12 | Location 123-125 | Added on Monday, January 1, 2024 10:00:00 AM
//!
//! the highlighted text
//! ==========
//! ```
//!
//! Parsing is lenient: an entry we can't classify is a highlight, an entry
//! without a location still imports, a date we can't read is None. Editing a
//! highlight on the device appends a new entry, so a highlight whose range and
//! text are contained in another one of the same book is dropped; a note is
//! merged into the highlight it is attached to (same end location).

use serde::Serialize;

/// `Kindle 5.16.2.1.1 (4144840003)` → `5.16.2.1.1`.
pub fn parse_version(s: &str) -> Option<String> {
    s.split_whitespace().find(|t| t.starts_with(|c: char| c.is_ascii_digit()) && t.contains('.')).map(String::from)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum ClipKind {
    Highlight,
    Note,
    Bookmark,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Clipping {
    pub title: String,
    pub authors: Vec<String>,
    pub kind: ClipKind,
    pub page: Option<u32>,
    pub loc: Option<(u64, u64)>,
    /// unix ms, the device's local time read as UTC.
    pub created: Option<i64>,
    pub text: String,
}

const BOOKMARK: &[&str] = &["bookmark", "书签", "書籤", "书签", "ブックマーク", "lesezeichen", "signet", "marcador", "segnalibro", "закладк", "favorito"];
const NOTE: &[&str] = &["note", "笔记", "筆記", "メモ", "notiz", "nota", "заметк", "anotação"];
const LOCATION: &[&str] = &["location", "loc.", "位置", "position", "emplacement", "posición", "posizione", "posição", "положение", "позиция"];
const PAGE: &[&str] = &["page", "页", "頁", "ページ", "seite", "página", "pagina", "страниц"];

/// Split `Title (Author)` (last parenthesised group, ASCII or full-width).
pub fn split_title(line: &str) -> (String, Vec<String>) {
    let l = line.trim_start_matches('\u{feff}').trim();
    let close = if l.ends_with(')') { Some(('(', ')')) } else if l.ends_with('）') { Some(('（', '）')) } else { None };
    if let Some((o, c)) = close {
        // walk back to the matching open bracket
        let mut depth = 0;
        for (i, ch) in l.char_indices().rev() {
            if ch == c {
                depth += 1;
            } else if ch == o {
                depth -= 1;
                if depth == 0 {
                    let title = l[..i].trim();
                    let auth = &l[i + o.len_utf8()..l.len() - c.len_utf8()];
                    if title.is_empty() {
                        break;
                    }
                    let authors = auth.split([';', '&']).map(|a| a.trim().to_string()).filter(|a| !a.is_empty()).collect();
                    return (title.to_string(), authors);
                }
            }
        }
    }
    (l.to_string(), vec![])
}

fn num_after(s: &str) -> Option<(u64, u64)> {
    // first number (or range a-b) in s
    let b = s.as_bytes();
    let start = b.iter().position(|c| c.is_ascii_digit())?;
    let mut i = start;
    while i < b.len() && b[i].is_ascii_digit() {
        i += 1;
    }
    let a: u64 = s[start..i].parse().ok()?;
    let mut j = i;
    while j < b.len() && (b[j] == b' ' || b[j] == b'-' || b[j] == b'~') {
        j += 1;
    }
    let k0 = j;
    while j < b.len() && b[j].is_ascii_digit() {
        j += 1;
    }
    let e = if j > k0 && s[i..k0].contains(['-', '~']) { s[k0..j].parse().unwrap_or(a) } else { a };
    Some((a, e.max(a)))
}

fn find_kw<'a>(seg: &'a str, kws: &[&str]) -> Option<&'a str> {
    let low = seg.to_lowercase();
    kws.iter().find_map(|k| low.find(k).map(|p| p + k.len())).and_then(|p| low.get(p..)).map(|_| seg)
}

fn after_kw(seg: &str, kws: &[&str]) -> Option<(u64, u64)> {
    let low = seg.to_lowercase();
    let (k, p) = kws.iter().filter_map(|k| low.find(k).map(|p| (k.len(), p))).min_by_key(|x| x.1)?;
    // "Location 12-14" / "位置 #12"; CJK pages put the number first: "第 3 页"
    num_after(low.get(p + k..)?).or_else(|| {
        let pre = low.get(..p)?;
        let e = pre.rfind(|c: char| c.is_ascii_digit())? + 1;
        let st = pre[..e].char_indices().rev().find(|c| !c.1.is_ascii_digit()).map_or(0, |(i, c)| i + c.len_utf8());
        pre[st..e].parse().ok().map(|n| (n, n))
    })
}

/// Days-from-civil (proleptic Gregorian) → unix ms.
pub fn civil_ms(y: i64, m: i64, d: i64, h: i64, mi: i64, s: i64) -> Option<i64> {
    if !(1..=12).contains(&m) || !(1..=31).contains(&d) || !(0..24).contains(&h) || !(0..60).contains(&mi) || !(0..=60).contains(&s) {
        return None;
    }
    let y2 = if m <= 2 { y - 1 } else { y };
    let era = if y2 >= 0 { y2 } else { y2 - 399 } / 400;
    let yoe = y2 - era * 400;
    let mp = (m + 9) % 12;
    let doy = (153 * mp + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146_097 + doe - 719_468;
    Some(((days * 24 + h) * 60 + mi) * 60_000 + s * 1000)
}

const MONTHS: &[(&str, i64)] = &[
    ("january", 1), ("february", 2), ("march", 3), ("april", 4), ("may", 5), ("june", 6), ("july", 7), ("august", 8), ("september", 9), ("october", 10), ("november", 11), ("december", 12),
    ("januar", 1), ("februar", 2), ("märz", 3), ("mai", 5), ("juni", 6), ("juli", 7), ("oktober", 10), ("dezember", 12),
    ("janvier", 1), ("février", 2), ("mars", 3), ("avril", 4), ("juin", 6), ("juillet", 7), ("août", 8), ("septembre", 9), ("octobre", 10), ("novembre", 11), ("décembre", 12),
    ("enero", 1), ("febrero", 2), ("marzo", 3), ("abril", 4), ("mayo", 5), ("junio", 6), ("julio", 7), ("agosto", 8), ("septiembre", 9), ("setiembre", 9), ("octubre", 10), ("noviembre", 11), ("diciembre", 12),
    ("gennaio", 1), ("febbraio", 2), ("aprile", 4), ("maggio", 5), ("giugno", 6), ("luglio", 7), ("settembre", 9), ("ottobre", 10), ("dicembre", 12),
    ("janeiro", 1), ("fevereiro", 2), ("março", 3), ("maio", 5), ("junho", 6), ("julho", 7), ("setembro", 9), ("outubro", 10), ("dezembro", 12),
];

fn month_of(w: &str) -> Option<i64> {
    let w = w.trim_end_matches('.');
    MONTHS.iter().find(|(n, _)| *n == w).map(|(_, m)| *m).or_else(|| {
        // English/German abbreviations: "Jan", "Sept", "Okt"
        if w.chars().count() >= 3 && w.is_ascii() {
            MONTHS[..20].iter().find(|(n, _)| n.starts_with(w)).map(|(_, m)| *m)
        } else {
            None
        }
    })
}

/// Lenient date of the "Added on …" part, any supported language.
pub fn parse_date(s: &str) -> Option<i64> {
    let low = s.to_lowercase();
    let pm = ["pm", "p.m.", "下午", "午後", "晚上"].iter().any(|k| low.contains(k));
    let am = ["am", "a.m.", "上午", "午前", "凌晨", "早上"].iter().any(|k| low.contains(k));
    // time h:mm(:ss)
    let mut time = (0, 0, 0);
    let mut rest = low.clone();
    let colon = low.char_indices().find(|&(i, c)| c == ':' && low[..i].ends_with(|d: char| d.is_ascii_digit())).map(|(i, _)| i);
    if let Some(p) = colon {
        let st = low[..p].rfind(|c: char| !c.is_ascii_digit()).map(|i| i + low[i..].chars().next().map_or(1, |c| c.len_utf8())).unwrap_or(0);
        let en = low[p..].find(|c: char| !(c.is_ascii_digit() || c == ':')).map(|i| p + i).unwrap_or(low.len());
        let t: Vec<i64> = low[st..en].split(':').map(|x| x.parse().unwrap_or(0)).collect();
        time = (t.first().copied().unwrap_or(0), t.get(1).copied().unwrap_or(0), t.get(2).copied().unwrap_or(0));
        rest = format!("{} {}", &low[..st], &low[en..]);
    }
    if pm && time.0 < 12 {
        time.0 += 12;
    } else if am && time.0 == 12 {
        time.0 = 0;
    }
    let (y, m, d);
    if rest.contains('年') && rest.contains('月') {
        // search 日 after 月 and 月 after 年 ("作成日: 2023年11月3日")
        let y_at = rest.find(|c: char| c.is_ascii_digit()).unwrap_or(0);
        let num_before = |ch: char| -> Option<i64> {
            let p = y_at + rest[y_at..].find(ch)?;
            let pre = &rest[..p];
            let st = pre.rfind(|c: char| !c.is_ascii_digit()).map(|i| i + pre[i..].chars().next().map_or(1, |c| c.len_utf8())).unwrap_or(0);
            pre[st..].trim().parse().ok()
        };
        y = num_before('年')?;
        m = num_before('月')?;
        d = num_before('日').unwrap_or(1);
    } else {
        let words: Vec<&str> = rest.split(|c: char| c.is_whitespace() || c == ',' || c == '/' || c == '-').filter(|w| !w.is_empty()).collect();
        let nums: Vec<i64> = words.iter().filter_map(|w| w.trim_end_matches('.').parse().ok()).collect();
        y = *nums.iter().find(|n| **n >= 1990 && **n < 3000)?;
        let small: Vec<i64> = nums.iter().copied().filter(|n| *n < 1000).collect();
        match words.iter().find_map(|w| month_of(w)) {
            Some(mm) => {
                m = mm;
                d = *small.first()?;
            }
            // numeric only (e.g. 2024-01-05 / 05.01.2024): y-m-d if year first, else d-m-y
            None => {
                let first_is_year = nums.first() == Some(&y);
                let sm: Vec<i64> = words.iter().flat_map(|w| w.split('.')).filter_map(|x| x.parse::<i64>().ok()).filter(|n| *n < 1000).collect();
                let (a, b) = (*sm.first()?, *sm.get(1)?);
                if first_is_year { (m, d) = (a, b) } else { (m, d) = (b, a) }
            }
        }
    }
    civil_ms(y, m, d, time.0, time.1, time.2)
}

fn parse_entry(block: &str) -> Option<Clipping> {
    let mut lines = block.lines().map(|l| l.trim_start_matches('\u{feff}')).skip_while(|l| l.trim().is_empty());
    let title_line = lines.next()?;
    let meta = lines.next()?.trim();
    let text: Vec<&str> = lines.collect();
    let text = text.join("\n").trim().to_string();
    let (title, authors) = split_title(title_line);
    if title.is_empty() {
        return None;
    }
    let meta = meta.trim_start_matches(['-', ' ']);
    let segs: Vec<&str> = meta.split('|').map(str::trim).collect();
    let first = segs.first().copied().unwrap_or("").to_lowercase();
    let kind = if BOOKMARK.iter().any(|k| first.contains(k)) {
        ClipKind::Bookmark
    } else if NOTE.iter().any(|k| first.contains(k)) {
        ClipKind::Note
    } else {
        ClipKind::Highlight
    };
    let mut loc = None;
    let mut page = None;
    // date: the last segment, when it has a 4-digit year (a single-segment line has none)
    let date_seg = if segs.len() > 1 { segs.last().copied() } else { None };
    for s in &segs[..segs.len() - usize::from(date_seg.is_some())] {
        if loc.is_none() && find_kw(s, LOCATION).is_some() {
            loc = after_kw(s, LOCATION);
        }
        if page.is_none() && find_kw(s, PAGE).is_some() {
            page = after_kw(s, PAGE).map(|(a, _)| a as u32);
        }
    }
    Some(Clipping { title, authors, kind, page, loc, created: date_seg.and_then(parse_date), text })
}

/// Parse the whole file (a leading BOM or BOMs at entry starts are fine).
pub fn parse_clippings(s: &str) -> Vec<Clipping> {
    s.split("==========").filter_map(parse_entry).collect()
}

/// One importable annotation (a highlight with its note merged in, a
/// standalone note, or a bookmark) for a book `(title, authors)`.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct KindleAnn {
    pub id: String,
    pub title: String,
    pub authors: Vec<String>,
    /// "hl" | "bookmark"
    pub kind: &'static str,
    pub text: String,
    pub note: String,
    pub loc: Option<(u64, u64)>,
    pub page: Option<u32>,
    pub created: Option<i64>,
}

fn ann_id(title: &str, kind: &str, loc: Option<(u64, u64)>, page: Option<u32>, text: &str) -> String {
    format!("kindle-{:016x}", crate::fnv64(&format!("{title}\u{1f}{kind}\u{1f}{loc:?}\u{1f}{page:?}\u{1f}{text}")))
}

/// Group, dedupe and merge clippings into annotations (order preserved).
pub fn to_anns(clips: &[Clipping]) -> Vec<KindleAnn> {
    let mut out: Vec<KindleAnn> = Vec::new();
    let same_book = |a: &KindleAnn, c: &Clipping| a.title == c.title && a.authors == c.authors;
    // highlights first (dropping superseded ones), then bookmarks, then notes merged in
    let hls: Vec<&Clipping> = clips.iter().filter(|c| c.kind == ClipKind::Highlight && !c.text.is_empty()).collect();
    for (i, c) in hls.iter().enumerate() {
        let superseded = hls.iter().enumerate().any(|(j, o)| {
            j != i
                && o.title == c.title
                && o.authors == c.authors
                && o.text.contains(&c.text)
                && (o.text.len() > c.text.len() || j > i)
                && match (o.loc, c.loc) {
                    (Some(a), Some(b)) => a.0 <= b.1 && b.0 <= a.1,
                    _ => true,
                }
        });
        if superseded {
            continue;
        }
        out.push(KindleAnn { id: ann_id(&c.title, "hl", c.loc, c.page, &c.text), title: c.title.clone(), authors: c.authors.clone(), kind: "hl", text: c.text.clone(), note: String::new(), loc: c.loc, page: c.page, created: c.created });
    }
    for c in clips.iter().filter(|c| c.kind == ClipKind::Bookmark) {
        let id = ann_id(&c.title, "bookmark", c.loc, c.page, "");
        if !out.iter().any(|a| a.id == id) {
            out.push(KindleAnn { id, title: c.title.clone(), authors: c.authors.clone(), kind: "bookmark", text: String::new(), note: String::new(), loc: c.loc, page: c.page, created: c.created });
        }
    }
    for c in clips.iter().filter(|c| c.kind == ClipKind::Note && !c.text.is_empty()) {
        // attach to the highlight whose range ends at (or contains) the note location
        let target = c.loc.and_then(|(n, _)| {
            let hl = |a: &&mut KindleAnn| a.kind == "hl" && same_book(a, c) && a.note.is_empty();
            let pos = out.iter_mut().filter(hl).position(|a| a.loc.is_some_and(|l| l.1 == n));
            let pos = pos.or_else(|| out.iter_mut().filter(hl).position(|a| a.loc.is_some_and(|l| l.0 <= n && n <= l.1)));
            pos.and_then(|p| out.iter().enumerate().filter(|(_, a)| a.kind == "hl" && same_book(a, c) && a.note.is_empty()).nth(p).map(|(i, _)| i))
        });
        match target {
            Some(i) => out[i].note = c.text.clone(),
            None => {
                let id = ann_id(&c.title, "note", c.loc, c.page, &c.text);
                if !out.iter().any(|a| a.id == id) {
                    out.push(KindleAnn { id, title: c.title.clone(), authors: c.authors.clone(), kind: "hl", text: String::new(), note: c.text.clone(), loc: c.loc, page: c.page, created: c.created });
                }
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const EN: &str = "\u{feff}Dune (Herbert, Frank)
- Your Highlight on page 8 | Location 120-122 | Added on Monday, January 1, 2024 10:05:09 PM

I must not fear. Fear is the mind-killer.
==========
Dune (Herbert, Frank)
- Your Note on page 8 | Location 122 | Added on Monday, January 1, 2024 10:06:00 PM

the litany
==========
Dune (Herbert, Frank)
- Your Bookmark on page 9 | Location 130 | Added on Tuesday, 2 January 2024 07:00:00

==========
Dune (Herbert, Frank)
- Your Highlight on page 8 | Location 120-122 | Added on Monday, January 1, 2024 10:05:09 PM

I must not fear.
==========
\u{feff}Notes (no author)
- Your Highlight at location 5-6 | Added on Friday, March 8, 2024 12:30:00 AM

plain
==========
";

    #[test]
    fn english() {
        let c = parse_clippings(EN);
        assert_eq!(c.len(), 5);
        assert_eq!((c[0].title.as_str(), c[0].authors.clone()), ("Dune", vec!["Herbert, Frank".to_string()]));
        assert_eq!((c[0].kind, c[0].page, c[0].loc), (ClipKind::Highlight, Some(8), Some((120, 122))));
        assert_eq!(c[0].created, civil_ms(2024, 1, 1, 22, 5, 9));
        assert_eq!((c[1].kind, c[1].loc), (ClipKind::Note, Some((122, 122))));
        assert_eq!((c[2].kind, c[2].created), (ClipKind::Bookmark, civil_ms(2024, 1, 2, 7, 0, 0)));
        assert_eq!((c[4].title.as_str(), c[4].authors.len()), ("Notes", 1), "last group is taken as the author");
        assert_eq!((c[4].loc, c[4].created), (Some((5, 6)), civil_ms(2024, 3, 8, 0, 30, 0)));
        let a = to_anns(&c);
        // superseded short highlight dropped; note merged; bookmark kept
        let dune: Vec<&KindleAnn> = a.iter().filter(|x| x.title == "Dune").collect();
        assert_eq!(dune.len(), 2);
        assert_eq!((dune[0].text.as_str(), dune[0].note.as_str()), ("I must not fear. Fear is the mind-killer.", "the litany"));
        assert_eq!(dune[1].kind, "bookmark");
        // stable ids
        assert_eq!(to_anns(&parse_clippings(EN)), a);
    }

    #[test]
    fn locales() {
        let cases = [
            // zh-CN
            ("三体 (刘慈欣)\n- 您在第 12 页（位置 #180-182）的标注 | 添加于 2024年1月5日星期五 下午3:04:05\n\n给岁月以文明\n", ClipKind::Highlight, Some((180, 182)), civil_ms(2024, 1, 5, 15, 4, 5)),
            ("三体 (刘慈欣)\n- 您在位置 #182 的笔记 | 添加于 2024年1月5日星期五 上午12:10:00\n\n好\n", ClipKind::Note, Some((182, 182)), civil_ms(2024, 1, 5, 0, 10, 0)),
            ("三体 (刘慈欣)\n- 您在位置 #190 的书签 | 添加于 2024年1月5日星期五 上午9:00:00\n\n", ClipKind::Bookmark, Some((190, 190)), civil_ms(2024, 1, 5, 9, 0, 0)),
            // ja
            ("ノルウェイの森 (村上 春樹)\n- 位置No. 1203-1205のハイライト |作成日: 2023年11月3日金曜日 21:15:30\n\n深い森\n", ClipKind::Highlight, Some((1203, 1205)), civil_ms(2023, 11, 3, 21, 15, 30)),
            ("ノルウェイの森 (村上 春樹)\n- 位置No. 1205のメモ |作成日: 2023年11月3日金曜日 21:16:00\n\nメモです\n", ClipKind::Note, Some((1205, 1205)), civil_ms(2023, 11, 3, 21, 16, 0)),
            // de
            ("Der Process (Kafka, Franz)\n- Ihre Markierung auf Seite 5 | bei Position 70-71 | Hinzugefügt am Sonntag, 3. März 2024 08:09:10\n\nJemand musste Josef K.\n", ClipKind::Highlight, Some((70, 71)), civil_ms(2024, 3, 3, 8, 9, 10)),
            ("Der Process (Kafka, Franz)\n- Ihre Notiz bei Position 71 | Hinzugefügt am Sonntag, 3. März 2024 08:09:30\n\nnotiz\n", ClipKind::Note, Some((71, 71)), civil_ms(2024, 3, 3, 8, 9, 30)),
            ("Der Process (Kafka, Franz)\n- Ihr Lesezeichen bei Position 99 | Hinzugefügt am Sonntag, 3. März 2024 08:10:00\n\n", ClipKind::Bookmark, Some((99, 99)), civil_ms(2024, 3, 3, 8, 10, 0)),
            // fr
            ("L'Étranger (Camus, Albert)\n- Votre surlignement sur la page 3 | emplacement 40-41 | Ajouté le samedi 10 février 2024 14:00:00\n\nAujourd'hui, maman est morte.\n", ClipKind::Highlight, Some((40, 41)), civil_ms(2024, 2, 10, 14, 0, 0)),
            ("L'Étranger (Camus, Albert)\n- Votre signet à l'emplacement 50 | Ajouté le samedi 10 février 2024 14:01:00\n\n", ClipKind::Bookmark, Some((50, 50)), civil_ms(2024, 2, 10, 14, 1, 0)),
            ("L'Étranger (Camus, Albert)\n- Votre note à l'emplacement 41 | Ajouté le samedi 10 février 2024 14:02:00\n\nune note\n", ClipKind::Note, Some((41, 41)), civil_ms(2024, 2, 10, 14, 2, 0)),
            // es
            ("Cien años de soledad (García Márquez, Gabriel)\n- La subrayado en la página 1 | posición 7-9 | Añadido el lunes, 15 de abril de 2024 9:08:07\n\nMuchos años después\n", ClipKind::Highlight, Some((7, 9)), civil_ms(2024, 4, 15, 9, 8, 7)),
            ("Cien años de soledad (García Márquez, Gabriel)\n- Tu nota en la posición 9 | Añadido el lunes, 15 de abril de 2024 9:09:00\n\nnota\n", ClipKind::Note, Some((9, 9)), civil_ms(2024, 4, 15, 9, 9, 0)),
            ("Cien años de soledad (García Márquez, Gabriel)\n- Tu marcador en la posición 20 | Añadido el lunes, 15 de abril de 2024 9:10:00\n\n", ClipKind::Bookmark, Some((20, 20)), civil_ms(2024, 4, 15, 9, 10, 0)),
            // full-width parentheses, no location, unreadable date
            ("红楼梦（曹雪芹）\n- 您在第3页的标注 | 添加于 某天\n\n满纸荒唐言\n", ClipKind::Highlight, None, None),
        ];
        for (src, kind, loc, created) in cases {
            let c = parse_clippings(src);
            assert_eq!(c.len(), 1, "{src}");
            assert_eq!((c[0].kind, c[0].loc, c[0].created), (kind, loc, created), "{src}");
            assert!(!c[0].title.is_empty() && c[0].authors.len() == 1, "{src}");
        }
        let c = parse_clippings(cases[14].0);
        assert_eq!((c[0].title.as_str(), c[0].authors[0].as_str(), c[0].page), ("红楼梦", "曹雪芹", Some(3)));
        // the whole zh file merges the note into the highlight
        let zh: String = cases[..3].iter().map(|c| format!("{}==========\n", c.0)).collect();
        let a = to_anns(&parse_clippings(&zh));
        assert_eq!(a.len(), 2);
        assert_eq!((a[0].text.as_str(), a[0].note.as_str()), ("给岁月以文明", "好"));
    }

    #[test]
    fn lenient() {
        assert!(parse_clippings("").is_empty());
        assert!(parse_clippings("==========\n\n==========").is_empty());
        let c = parse_clippings("Only a title\n");
        assert!(c.is_empty());
        let c = parse_clippings("Title\n- garbage\n\ntext\n==========");
        assert_eq!((c[0].kind, c[0].loc, c[0].created, c[0].text.as_str()), (ClipKind::Highlight, None, None, "text"));
        // standalone note with no highlight → an "hl" ann with only a note
        let a = to_anns(&parse_clippings("T (A)\n- Your Note at location 5 | Added on May 1, 2024\n\nn\n=========="));
        assert_eq!((a.len(), a[0].kind, a[0].note.as_str()), (1, "hl", "n"));
        assert_eq!(parse_date("Added on Wednesday, 1 May 2024 23:59"), civil_ms(2024, 5, 1, 23, 59, 0));
        assert_eq!(parse_date("Added on Sept 3, 2024"), civil_ms(2024, 9, 3, 0, 0, 0));
        assert_eq!(parse_version("Kindle 5.16.2.1.1 (4144840003)\n").as_deref(), Some("5.16.2.1.1"));
        assert_eq!(parse_version("garbage"), None);
        assert_eq!(civil_ms(1970, 1, 1, 0, 0, 0), Some(0));
        assert_eq!(civil_ms(2000, 3, 1, 0, 0, 0), Some(951_868_800_000));
    }
}
