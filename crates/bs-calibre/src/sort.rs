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

/// Dense collation ranks for the string sort keys, computed once per index
/// (M0 §4.6: ICU sorting per request was slow and jittery). Sorting by
/// `(rank, row)` gives exactly the permutation of [`Library::sorted`] with
/// the ICU key, but each comparison is two integer compares.
#[derive(Debug, Default)]
pub struct Ranks {
    pub title: Vec<u32>,
    pub author: Vec<u32>,
}

fn dense_ranks(col: &StrCol, coll: &CollatorBorrowed<'_>) -> Vec<u32> {
    let mut p: Vec<u32> = (0..col.len() as u32).collect();
    by_str(col, &mut p, |a, b| coll.compare(a, b));
    let mut rank = vec![0u32; col.len()];
    let mut r = 0u32;
    for w in 0..p.len() {
        if w > 0 && coll.compare(col.get(p[w - 1] as usize), col.get(p[w] as usize)) != Ordering::Equal {
            r += 1;
        }
        rank[p[w] as usize] = r;
    }
    rank
}

impl Ranks {
    pub fn compute(lib: &Library, coll: &CollatorBorrowed<'_>) -> Self {
        let (title, author) = rayon::join(|| dense_ranks(&lib.sort, coll), || dense_ranks(&lib.author_sort, coll));
        Self { title, author }
    }
    fn of(&self, key: Key) -> Option<&[u32]> {
        match key {
            Key::TitleIcu => Some(&self.title),
            Key::AuthorIcu => Some(&self.author),
            _ => None,
        }
    }
}

impl Library {
    /// Like [`Library::sorted`], using precomputed ranks for the ICU keys.
    pub fn sorted_ranked(&self, key: Key, ranks: &Ranks, coll: &CollatorBorrowed<'_>) -> Vec<u32> {
        match ranks.of(key) {
            Some(rk) if rk.len() == self.len() => {
                let mut p: Vec<u32> = (0..self.len() as u32).collect();
                p.par_sort_unstable_by_key(|&r| ((rk[r as usize] as u64) << 32) | r as u64);
                p
            }
            _ => self.sorted(key, coll),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ranks_reproduce_icu_order() {
        let words = ["西游记", "Moby Dick", "紅樓夢", "moby dick", "", "西游记", "Éclair", "eclair", "阿Q正传", "Moby Dick", "张三", "Zhang"];
        let mut col = StrCol::with_capacity(words.len(), 64);
        for w in words {
            col.push(w);
        }
        let coll = collator("zh");
        let rank = dense_ranks(&col, &coll);
        let mut icu: Vec<u32> = (0..words.len() as u32).collect();
        by_str(&col, &mut icu, |a, b| coll.compare(a, b));
        let mut ranked: Vec<u32> = (0..words.len() as u32).collect();
        ranked.sort_by_key(|&r| (rank[r as usize], r));
        assert_eq!(ranked, icu);
        // equal strings share a rank, different ones don't
        for i in 0..words.len() {
            for j in 0..words.len() {
                assert_eq!(rank[i] == rank[j], coll.compare(words[i], words[j]) == Ordering::Equal, "{} {}", words[i], words[j]);
            }
        }
    }
}
