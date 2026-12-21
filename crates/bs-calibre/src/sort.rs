//! Sort permutations over the index. Two flavours of string ordering are
//! measured: Calibre-like NOCASE byte order (cheap) and ICU4X collation
//! (locale-correct, pinyin for zh), which is what the UI will want.

use crate::{Library, StrCol};
use icu_collator::options::CollatorOptions;
use icu_collator::{Collator, CollatorBorrowed};
use rayon::prelude::*;
use std::cmp::Ordering;

#[derive(Clone, Copy, Debug)]
pub enum Key {
    TitleNocase,
    TitleIcu,
    AuthorIcu,
    Added,
    Pubdate,
}

pub fn collator(locale: &str) -> CollatorBorrowed<'static> {
    let loc: icu_locale::Locale = locale.parse().unwrap_or_else(|_| icu_locale::Locale::UNKNOWN);
    Collator::try_new((&loc).into(), CollatorOptions::default()).expect("compiled collation data")
}

fn nocase(a: &str, b: &str) -> Ordering {
    a.bytes().map(|c| c.to_ascii_lowercase()).cmp(b.bytes().map(|c| c.to_ascii_lowercase()))
}

fn by_str(col: &StrCol, perm: &mut [u32], f: impl Fn(&str, &str) -> Ordering + Sync) {
    perm.par_sort_by(|&x, &y| f(col.get(x as usize), col.get(y as usize)).then(x.cmp(&y)));
}

impl Library {
    pub fn sorted(&self, key: Key, coll: &CollatorBorrowed<'_>) -> Vec<u32> {
        let mut p: Vec<u32> = (0..self.len() as u32).collect();
        match key {
            Key::TitleNocase => by_str(&self.sort, &mut p, nocase),
            Key::TitleIcu => by_str(&self.sort, &mut p, |a, b| coll.compare(a, b)),
            Key::AuthorIcu => by_str(&self.author_sort, &mut p, |a, b| coll.compare(a, b)),
            Key::Added => p.par_sort_by_key(|&r| std::cmp::Reverse(self.timestamp[r as usize])),
            Key::Pubdate => p.par_sort_by_key(|&r| std::cmp::Reverse(self.pubdate[r as usize])),
        }
        p
    }
}
