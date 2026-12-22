//! Build an in-memory [`Library`] index from plain records, for library
//! kinds other than Calibre (Bookshelf's own `library.db`, M2). Rows get the
//! same per-row extras as a folder library ([`FolderData`]), so `comments`,
//! `format_files`, `raw_dates` and `cover_path` work without touching SQLite.

use std::collections::HashMap;
use std::path::PathBuf;
use std::time::Instant;

use crate::folder::{author_sort, FolderData};
use crate::{Dict, Library, Links, LoadTimings, StrCol, NONE};

#[derive(Clone, Debug, Default)]
pub struct BookRec {
    pub id: i64,
    pub uuid: String,
    pub title: String,
    pub sort: String,
    pub author_sort: String,
    /// Book directory relative to the library root.
    pub path: String,
    /// (name, sort name)
    pub authors: Vec<(String, String)>,
    pub tags: Vec<String>,
    /// The index holds one series per book: the first one.
    pub series: Option<(String, f64)>,
    pub publisher: Option<String>,
    pub languages: Vec<String>,
    /// 0..10
    pub rating: u8,
    pub identifiers: Vec<(String, String)>,
    /// (FORMAT, absolute path, size)
    pub files: Vec<(String, PathBuf, u64)>,
    pub comments: Option<String>,
    /// Calibre-style "YYYY-MM-DD HH:MM:SS+00:00" strings ("" if unknown).
    pub timestamp: String,
    pub pubdate: String,
    pub last_modified: String,
    pub cover: Option<PathBuf>,
    /// Format the metadata/cover came from.
    pub primary: String,
}

/// `recs` in any order; rows are sorted by id (the index requires it).
pub fn build(root: PathBuf, db: PathBuf, mut recs: Vec<BookRec>) -> Library {
    let t0 = Instant::now();
    recs.sort_by_key(|r| r.id);
    recs.dedup_by_key(|r| r.id);
    let n = recs.len();
    let mut ids = Vec::with_capacity(n);
    let (mut title, mut sort, mut asort, mut path, mut uuid) =
        (StrCol::default(), StrCol::default(), StrCol::default(), StrCol::default(), StrCol::default());
    let (mut timestamp, mut pubdate, mut last_modified, mut series_index, mut has_cover) =
        (Vec::with_capacity(n), Vec::with_capacity(n), Vec::with_capacity(n), Vec::with_capacity(n), Vec::with_capacity(n));
    let (mut series, mut publisher, mut rating) = (vec![NONE; n], vec![NONE; n], vec![0u8; n]);
    let mut dicts: [(Dict, HashMap<String, u32>); 5] = Default::default(); // authors, tags, series, publishers, languages
    let mut pairs: [Vec<(u32, u32)>; 3] = Default::default(); // authors, tags, languages
    let mut intern = |k: usize, s: &str, sort_name: Option<&str>| -> u32 {
        let (d, m) = &mut dicts[k];
        if let Some(&i) = m.get(s) {
            return i;
        }
        let i = d.name.len() as u32;
        d.ids.push(i as i64);
        d.name.push(s);
        d.sort.push(&match sort_name {
            Some(x) if !x.is_empty() => x.to_string(),
            _ if k == 0 => author_sort(s),
            _ => s.to_string(),
        });
        m.insert(s.to_string(), i);
        i
    };
    let mut format_names: Vec<String> = Vec::new();
    let mut formats = vec![0u16; n];
    let mut identifiers = Vec::new();
    let mut fd = FolderData {
        files: Vec::with_capacity(n),
        comments: Vec::with_capacity(n),
        dates: Vec::with_capacity(n),
        covers: Vec::with_capacity(n),
        primary: Vec::with_capacity(n),
    };
    let ts = |s: &str| if s.is_empty() { i64::MIN } else { crate::parse_ts(s) };
    for (r, b) in recs.into_iter().enumerate() {
        ids.push(b.id);
        title.push(&b.title);
        sort.push(&b.sort);
        asort.push(&b.author_sort);
        path.push(&b.path);
        uuid.push(&b.uuid);
        timestamp.push(ts(&b.timestamp));
        pubdate.push(ts(&b.pubdate));
        last_modified.push(ts(&b.last_modified));
        rating[r] = b.rating.min(10);
        for (a, s) in &b.authors {
            let i = intern(0, a, Some(s));
            pairs[0].push((r as u32, i));
        }
        for tg in &b.tags {
            let i = intern(1, tg, None);
            pairs[1].push((r as u32, i));
        }
        match &b.series {
            Some((s, idx)) => {
                series[r] = intern(2, s, None);
                series_index.push(*idx);
            }
            None => series_index.push(1.0),
        }
        if let Some(p) = &b.publisher {
            publisher[r] = intern(3, p, None);
        }
        for l in &b.languages {
            let i = intern(4, l, None);
            pairs[2].push((r as u32, i));
        }
        for (fmt, _, _) in &b.files {
            let fi = match format_names.iter().position(|x| x == fmt) {
                Some(i) => i,
                None => {
                    format_names.push(fmt.clone());
                    format_names.len() - 1
                }
            };
            if fi < 16 {
                formats[r] |= 1 << fi;
            }
        }
        for (k, v) in b.identifiers {
            identifiers.push((r as u32, k, v));
        }
        has_cover.push(b.cover.is_some());
        fd.covers.push(b.cover);
        fd.files.push(b.files);
        fd.comments.push(b.comments);
        fd.dates.push((b.timestamp, b.pubdate, b.last_modified));
        fd.primary.push(b.primary);
    }
    let [(da, _), (dt, _), (ds, _), (dp, _), (dl, _)] = dicts;
    let [pa, pt, pl] = pairs;
    let assemble_ms = t0.elapsed().as_secs_f64() * 1000.0;
    let mut lib = Library {
        root,
        db,
        ids,
        title,
        sort,
        author_sort: asort,
        path,
        uuid,
        timestamp,
        pubdate,
        last_modified,
        series_index,
        has_cover,
        series,
        publisher,
        rating,
        authors: Links::build(n, &pa),
        tags: Links::build(n, &pt),
        languages: Links::build(n, &pl),
        formats,
        format_names,
        identifiers,
        dict_authors: da,
        dict_tags: dt,
        dict_series: ds,
        dict_publishers: dp,
        dict_languages: dl,
        custom: Vec::new(),
        haystack: StrCol::default(),
        pinyin: Default::default(),
        timings: LoadTimings::default(),
        folder: Some(fd),
    };
    let t_h = Instant::now();
    lib.build_haystack();
    let ms = |t: Instant| t.elapsed().as_secs_f64() * 1000.0;
    lib.timings = LoadTimings { assemble_ms, haystack_ms: ms(t_h), total_ms: ms(t0), ..Default::default() };
    lib
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn builds_sorted_rows() {
        let rec = |id: i64, t: &str, a: &str| BookRec {
            id,
            uuid: format!("u{id}"),
            title: t.into(),
            sort: t.into(),
            authors: vec![(a.into(), String::new())],
            series: Some(("S".into(), id as f64)),
            files: vec![("EPUB".into(), PathBuf::from(format!("/x/{id}.epub")), 10)],
            timestamp: "2024-01-02 03:04:05+00:00".into(),
            ..Default::default()
        };
        let lib = build(PathBuf::from("/x"), PathBuf::new(), vec![rec(5, "Five", "Ann Lee"), rec(2, "Two", "刘慈欣")]);
        assert_eq!(lib.ids, vec![2, 5]);
        assert_eq!(lib.title.get(0), "Two");
        assert_eq!(lib.dict_authors.sort.get(lib.authors.of(1)[0] as usize), "Lee, Ann");
        assert_eq!(lib.series_index, vec![2.0, 5.0]);
        assert_eq!(lib.format_files(1).unwrap()[0].0, "EPUB");
        assert!(lib.haystack.get(0).contains("two"));
    }
}
