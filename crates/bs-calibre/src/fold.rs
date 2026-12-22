//! Search folding, applied identically to the index and to the query:
//!
//! * case: Unicode lowercase;
//! * accents: Latin/Greek/Cyrillic letters lose combining marks (é → e,
//!   ö → o); kana dakuten and Hangul are left alone;
//! * width: full-width ASCII (Ａ１！) → ASCII, U+3000 → space;
//! * Chinese: **Traditional → Simplified, character level**, from OpenCC's
//!   `TSCharacters` + `STCharacters` tables (Apache-2.0, vendored under
//!   `data/opencc`, see `SOURCE.txt`), closed transitively, plus
//!   `data/fold-extra.txt`. So 孫悟空 and 孙悟空 fold to the same string and
//!   either form finds the other.
//!
//! Out of scope (documented in docs/M1-PROGRESS.md): phrase-level regional
//! vocabulary (软件/軟體, 鼠标/滑鼠) — that needs OpenCC's phrase tables and
//! changes string lengths per word, not per character.

use std::collections::HashMap;
use std::sync::OnceLock;

const TS: &str = include_str!("../data/opencc/TSCharacters.txt");
const ST: &str = include_str!("../data/opencc/STCharacters.txt");
const EXTRA: &str = include_str!("../data/fold-extra.txt");

/// Dense range for the common case (CJK Ext-A + URO); everything else goes
/// through the small hash map.
const LO: u32 = 0x3400;
const HI: u32 = 0xA000;

struct Table {
    /// `dense[c - LO]` = folded char, or 0 for "unchanged".
    dense: Vec<u32>,
    other: HashMap<char, char>,
}

impl Table {
    fn get(&self, c: char) -> Option<char> {
        let u = c as u32;
        if (LO..HI).contains(&u) {
            let v = self.dense[(u - LO) as usize];
            (v != 0).then(|| char::from_u32(v).unwrap())
        } else {
            self.other.get(&c).copied()
        }
    }
}

fn parse(src: &str) -> impl Iterator<Item = (char, Vec<char>)> + '_ {
    src.lines().filter(|l| !l.starts_with('#') && !l.trim().is_empty()).filter_map(|l| {
        let (k, v) = l.split_once('\t')?;
        let mut k = k.chars();
        let key = k.next()?;
        if k.next().is_some() {
            return None; // character tables only; ignore anything longer
        }
        let vals = v.split(' ').filter_map(|s| {
            let mut cs = s.chars();
            let c = cs.next()?;
            cs.next().is_none().then_some(c)
        });
        Some((key, vals.collect()))
    })
}

/// trad → simp map, built once. Rules:
/// 1. TSCharacters: key → first candidate (skip identity: the char is already
///    a valid simplified form, e.g. 乾 in 乾隆 lists 干 first, 㑮 lists itself).
/// 2. STCharacters: for simp → [trad…], every trad not yet mapped maps to simp
///    (covers variants TS doesn't list). TS wins on conflict.
/// 3. fold-extra.txt overrides.
/// 4. Transitive closure (薴 → 苧 → 苎), so folding is idempotent.
fn build() -> Table {
    let mut m: HashMap<char, char> = HashMap::with_capacity(6000);
    for (k, vs) in parse(TS) {
        if let Some(&v) = vs.first() {
            if v != k {
                m.insert(k, v);
            }
        }
    }
    for (s, ts) in parse(ST) {
        for t in ts {
            if t != s && !m.contains_key(&t) && !m.contains_key(&s) {
                m.insert(t, s);
            }
        }
    }
    for (k, vs) in parse(EXTRA) {
        if let Some(&v) = vs.first() {
            m.insert(k, v);
        }
    }
    // closure; tables have no cycles, but bound the walk anyway
    let keys: Vec<char> = m.keys().copied().collect();
    for k in keys {
        let mut v = m[&k];
        for _ in 0..4 {
            match m.get(&v) {
                Some(&w) if w != v && w != k => v = w,
                _ => break,
            }
        }
        m.insert(k, v);
    }
    let mut dense = vec![0u32; (HI - LO) as usize];
    let mut other = HashMap::new();
    for (k, v) in m {
        let u = k as u32;
        if (LO..HI).contains(&u) {
            dense[(u - LO) as usize] = v as u32;
        } else {
            other.insert(k, v);
        }
    }
    Table { dense, other }
}

fn table() -> &'static Table {
    static T: OnceLock<Table> = OnceLock::new();
    T.get_or_init(build)
}

/// Heap bytes of the folding table (reported with the index memory).
pub fn table_bytes() -> usize {
    let t = table();
    t.dense.capacity() * 4 + t.other.capacity() * 16
}

/// Traditional → Simplified for one character (identity if unmapped).
pub fn t2s(c: char) -> char {
    table().get(c).unwrap_or(c)
}

pub fn is_han(c: char) -> bool {
    matches!(c as u32,
        0x3400..=0x4DBF | 0x4E00..=0x9FFF | 0xF900..=0xFAFF | 0x20000..=0x3134F)
}

/// CJK scripts without word spaces (Han, kana, Hangul) — "word" boundaries
/// are script changes, see [`crate::search`].
pub fn is_cjk(c: char) -> bool {
    is_han(c) || matches!(c as u32, 0x3040..=0x30FF | 0x31F0..=0x31FF | 0xAC00..=0xD7AF | 0x1100..=0x11FF)
}

fn strip_marks(c: char, out: &mut String) {
    match c {
        'ø' => out.push('o'),
        'æ' => out.push_str("ae"),
        'œ' => out.push_str("oe"),
        'ł' => out.push('l'),
        'đ' => out.push('d'),
        'ı' => out.push('i'),
        'ß' => out.push_str("ss"),
        _ => unicode_normalization::char::decompose_canonical(c, |d| {
            if !unicode_normalization::char::is_combining_mark(d) {
                out.push(d)
            }
        }),
    }
}

/// Fold one character into `out`.
#[inline]
pub fn fold_char(c: char, out: &mut String) {
    let u = c as u32;
    if u < 0x80 {
        out.push(c.to_ascii_lowercase());
    } else if (0xFF01..=0xFF5E).contains(&u) {
        out.push(char::from_u32(u - 0xFEE0).unwrap().to_ascii_lowercase());
    } else if u == 0x3000 {
        out.push(' ');
    } else if is_han(c) {
        out.push(t2s(c));
    } else if u < 0x0590 || (0x1E00..0x2000).contains(&u) {
        // Latin, Greek, Cyrillic (+ Latin Extended Additional / Greek Extended)
        for l in c.to_lowercase() {
            if (l as u32) < 0x80 {
                out.push(l)
            } else {
                strip_marks(l, out)
            }
        }
    } else {
        out.extend(c.to_lowercase());
    }
}

/// Fold `s` for search (see module docs). Idempotent: `fold(fold(s)) == fold(s)`.
pub fn fold(s: &str) -> String {
    if s.is_ascii() {
        return s.to_ascii_lowercase();
    }
    let mut out = String::with_capacity(s.len());
    fold_into(s, &mut out);
    out
}

/// [`fold`] appending to `out` (no intermediate allocation).
pub fn fold_into(s: &str, out: &mut String) {
    if s.is_ascii() {
        out.extend(s.bytes().map(|b| b.to_ascii_lowercase() as char));
        return;
    }
    for c in s.chars() {
        fold_char(c, out);
    }
}

/// Traditional → Simplified only where the UTF-8 length is unchanged, so byte
/// offsets stay valid (used before tokenizing body text for Tantivy: jieba's
/// dictionary is simplified, and snippet offsets must point into the original).
pub fn t2s_same_len(s: &str) -> std::borrow::Cow<'_, str> {
    if s.is_ascii() {
        return s.into();
    }
    let mut out: Option<String> = None;
    for (i, c) in s.char_indices() {
        let f = if is_han(c) { t2s(c) } else { c };
        if f != c && f.len_utf8() == c.len_utf8() {
            out.get_or_insert_with(|| {
                let mut o = String::with_capacity(s.len());
                o.push_str(&s[..i]);
                o
            })
            .push(f);
        } else if let Some(o) = out.as_mut() {
            o.push(c);
        }
    }
    out.map(Into::into).unwrap_or_else(|| s.into())
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// (Traditional, Simplified). Book titles, authors and series as they
    /// appear in Taiwan/HK vs mainland editions. Character-level only.
    pub const PAIRS: &[(&str, &str)] = &[
        ("孫悟空", "孙悟空"),
        ("紅樓夢", "红楼梦"),
        ("三國演義", "三国演义"),
        ("水滸傳", "水浒传"),
        ("西遊記", "西游记"),
        ("東野圭吾", "东野圭吾"),
        ("張愛玲", "张爱玲"),
        ("魯迅", "鲁迅"),
        ("射鵰英雄傳", "射雕英雄传"),
        ("倚天屠龍記", "倚天屠龙记"),
        ("天龍八部", "天龙八部"),
        ("鹿鼎記", "鹿鼎记"),
        ("資治通鑑", "资治通鉴"),
        ("史記", "史记"),
        ("論語", "论语"),
        ("莊子", "庄子"),
        ("傳習錄", "传习录"),
        ("聊齋誌異", "聊斋志异"),
        ("圍城", "围城"),
        ("駱駝祥子", "骆驼祥子"),
        ("邊城", "边城"),
        ("傾城之戀", "倾城之恋"),
        ("三體", "三体"),
        ("黃金時代", "黄金时代"),
        ("活著", "活着"),
        ("挪威的森林", "挪威的森林"),
        ("村上春樹", "村上春树"),
        ("龍應台", "龙应台"),
        ("臺灣歷史", "台湾历史"),
        ("葉嘉瑩", "叶嘉莹"),
        ("錢鍾書", "钱钟书"),
        ("鄧小平時代", "邓小平时代"),
        ("萬曆十五年", "万历十五年"),
        ("費曼物理學講義", "费曼物理学讲义"),
        ("銀河鐵道之夜", "银河铁道之夜"),
        ("頭髮", "头发"),
        ("發現", "发现"),
        ("後來", "后来"),
        ("乾燥", "干燥"),
        ("麵包", "面包"),
        ("裡外", "里外"),
        ("嚮導", "向导"),
        ("簡體與繁體", "简体与繁体"),
        ("電腦程式設計", "电脑程式设计"),
        ("經濟學原理", "经济学原理"),
        ("歐洲藝術史", "欧洲艺术史"),
        ("戰爭與和平", "战争与和平"),
        ("罪與罰", "罪与罚"),
        ("卡拉馬助夫兄弟們", "卡拉马助夫兄弟们"),
        ("福爾摩斯", "福尔摩斯"),
    ];

    #[test]
    fn simp_trad_pairs_fold_equal() {
        assert!(PAIRS.len() >= 30);
        let mut bad = vec![];
        for (t, s) in PAIRS {
            if fold(t) != fold(s) {
                bad.push(format!("{t} -> {} vs {s} -> {}", fold(t), fold(s)));
            }
        }
        assert!(bad.is_empty(), "not folded together: {bad:?}");
    }

    #[test]
    fn idempotent_and_closed() {
        for (t, s) in PAIRS {
            assert_eq!(fold(&fold(t)), fold(t));
            assert_eq!(fold(&fold(s)), fold(s));
        }
        assert_eq!(t2s('薴'), '苎'); // 薴 → 苧 → 苎
        // every mapped char maps to a fixed point
        let tb = table();
        for (&k, &v) in &tb.other {
            assert_eq!(t2s(v), v, "{k} -> {v} not closed");
        }
        for (i, &v) in tb.dense.iter().enumerate() {
            if v != 0 {
                let c = char::from_u32(v).unwrap();
                assert_eq!(t2s(c), c, "{} -> {c} not closed", char::from_u32(LO + i as u32).unwrap());
            }
        }
    }

    #[test]
    fn case_accents_width() {
        assert_eq!(fold("Émile Zola"), "emile zola");
        assert_eq!(fold("Gödel, Escher, Bach"), "godel, escher, bach");
        assert_eq!(fold("Dostoïevski"), "dostoievski");
        assert_eq!(fold("Søren Kierkegaard"), "soren kierkegaard");
        assert_eq!(fold("ＡＢＣ１２３"), "abc123");
        assert_eq!(fold("Ολυσσέας"), "ολυσσεας");
        // kana keeps its dakuten, Hangul isn't decomposed
        assert_eq!(fold("がっこう"), "がっこう");
        assert_eq!(fold("한국어"), "한국어");
    }

    #[test]
    fn same_len_t2s_keeps_offsets() {
        let s = "他說：孫悟空";
        let f = t2s_same_len(s);
        assert_eq!(f, "他说：孙悟空");
        assert_eq!(f.len(), s.len());
        assert!(matches!(t2s_same_len("plain"), std::borrow::Cow::Borrowed(_)));
    }
}
