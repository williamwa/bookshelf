use super::*;

fn p(s: &str) -> Vec<String> {
    vec![s.to_string()]
}

struct Fx {
    _d: tempfile::TempDir,
    src: PathBuf,
    ix: PathBuf,
}

fn fx() -> Fx {
    let d = tempfile::tempdir().unwrap();
    let src = d.path().join("src");
    std::fs::create_dir_all(&src).unwrap();
    let ix = d.path().join("cache/fts");
    Fx { _d: d, src, ix }
}

fn upd(ix: &ContentIndex, docs: &[DocSrc]) -> UpdateStats {
    let c = AtomicBool::new(false);
    let mut seen = 0;
    let st = ix.update(docs, UpdateOpts { threads: 2, cancel: &c, pdf: None, progress: &mut |pr| seen = pr.done }).unwrap();
    assert_eq!(seen, st.added + st.empty + st.failed);
    st
}

fn doc(key: &str, book: u64, fmt: &str, path: &Path) -> DocSrc {
    DocSrc { key: key.into(), book, format: fmt.into(), path: path.to_path_buf() }
}

fn library(f: &Fx) -> Vec<DocSrc> {
    let a = f.src.join("a.epub");
    write_epub(
        &a,
        "三体",
        &[
            p("前言。"),
            p("汪淼觉得，大史是一个粗中有细的人。宇宙闪烁的那一刻，他看见了倒计时。"),
            vec!["第三章".into(), "叶文洁在红岸基地按下了发射键。".into()],
        ],
    )
    .unwrap();
    let b = f.src.join("b.epub");
    write_epub(&b, "Foundation", &[p("Hari Seldon predicted the fall of the Galactic Empire."), p("The Encyclopedia Galactica was compiled on Terminus.")]).unwrap();
    let c = f.src.join("c.txt");
    std::fs::write(&c, "紅樓夢第一回：甄士隱夢幻識通靈，賈雨村風塵懷閨秀。\nThe stone was left at the foot of Greensickness Peak.").unwrap();
    let h = f.src.join("d.html");
    std::fs::write(&h, "<html><body><h1>Notes</h1><p>Psychohistory &amp; the Empire</p><script>var galactic=1</script></body></html>").unwrap();
    let bad = f.src.join("e.epub");
    std::fs::write(&bad, b"not a zip").unwrap();
    vec![doc("u-a", 1, "EPUB", &a), doc("u-b", 2, "EPUB", &b), doc("u-c", 3, "TXT", &c), doc("id:4", 4, "HTML", &h), doc("u-e", 5, "EPUB", &bad)]
}

fn keys(fd: &Found) -> Vec<&str> {
    fd.books.iter().map(|b| b.key.as_str()).collect()
}

#[test]
fn chunking() {
    let s = "a".repeat(10) + "\n" + &"b".repeat(10);
    assert_eq!(chunks(&s, 15), vec!["aaaaaaaaaa", "bbbbbbbbbb"]);
    let zh = "汉".repeat(100); // 300 bytes, no separators
    let c = chunks(&zh, 64);
    assert!(c.iter().all(|x| x.len() <= 64 && !x.is_empty()));
    assert_eq!(c.concat(), zh);
    assert!(chunks("   ", 10).is_empty());
}

#[test]
fn picks_best_format() {
    let f = |v: &[&str]| v.iter().map(|x| (x.to_string(), PathBuf::from(format!("/b.{x}")))).collect::<Vec<_>>();
    assert_eq!(pick(&f(&["PDF", "EPUB"]), true).unwrap().0, "EPUB");
    assert_eq!(pick(&f(&["PDF", "TXT"]), true).unwrap().0, "TXT");
    assert_eq!(pick(&f(&["PDF"]), true).unwrap().0, "PDF");
    assert!(pick(&f(&["PDF"]), false).is_none());
    assert!(pick(&f(&["AZW3", "MOBI"]), true).is_none());
}

#[test]
fn index_and_query_chinese_and_english() {
    let f = fx();
    let docs = library(&f);
    let ix = ContentIndex::open(&f.ix).unwrap();
    let st = upd(&ix, &docs);
    assert_eq!((st.added, st.failed, st.removed), (4, 1, 0), "{st:?}");
    let s = ix.stats();
    assert_eq!((s.books, s.ok, s.failed), (5, 4, 1));
    assert!(s.chunks >= 4 && s.bytes > 0);
    assert!(ix.entry("u-e").unwrap().err.is_some());

    // Chinese: section index of the hit, highlighted snippet
    let r = ix.search("倒计时", 0, 10, 3).unwrap();
    assert_eq!(keys(&r), vec!["u-a"]);
    assert_eq!(r.books[0].hits[0].sec, 1);
    let sn = &r.books[0].hits[0].snippet;
    assert!(sn.iter().any(|s| s.hl && "倒计时".contains(&s.t)), "{sn:?}");
    assert!(sn.iter().map(|s| s.t.as_str()).collect::<String>().contains("倒计时"));
    let r = ix.search("叶文洁 红岸", 0, 10, 3).unwrap();
    assert_eq!((keys(&r), r.books[0].hits[0].sec), (vec!["u-a"], 2));
    // traditional text found with simplified query and vice versa
    assert_eq!(keys(&ix.search("红楼梦", 0, 10, 3).unwrap()), vec!["u-c"]);
    assert_eq!(keys(&ix.search("賈雨村", 0, 10, 3).unwrap()), vec!["u-c"]);
    // English: case-folded, AND semantics, HTML entities decoded, scripts skipped
    assert_eq!(keys(&ix.search("galactic", 0, 10, 3).unwrap()), vec!["u-b"]);
    assert_eq!(keys(&ix.search("SELDON empire", 0, 10, 3).unwrap()), vec!["u-b"]);
    let mut both = keys(&ix.search("empire", 0, 10, 3).unwrap()).into_iter().map(String::from).collect::<Vec<_>>();
    both.sort();
    assert_eq!(both, vec!["id:4", "u-b"]);
    assert_eq!(ix.search("empire", 0, 10, 3).unwrap().total_books, 2);
    assert!(ix.search("seldon terminus nowhere", 0, 10, 3).unwrap().books.is_empty());
    assert!(ix.search("  ，。 ", 0, 10, 3).unwrap().books.is_empty());

    // reopen: same content, nothing to do
    drop(ix);
    let ix = ContentIndex::open(&f.ix).unwrap();
    assert_eq!(keys(&ix.search("倒计时", 0, 10, 3).unwrap()), vec!["u-a"]);
    let st = upd(&ix, &docs);
    assert_eq!((st.added, st.removed, st.unchanged), (0, 0, 5));
}

#[test]
fn incremental_reindex() {
    let f = fx();
    let mut docs = library(&f);
    let ix = ContentIndex::open(&f.ix).unwrap();
    upd(&ix, &docs);
    let chunks0 = ix.stats().chunks;

    // change one book, remove one, add one
    std::thread::sleep(std::time::Duration::from_millis(20));
    write_epub(&docs[1].path, "Foundation", &[p("Hari Seldon founded the Second Foundation on Star's End.")]).unwrap();
    docs.retain(|d| d.key != "u-c");
    let n = f.src.join("n.epub");
    write_epub(&n, "新书", &[p("引力波天线指向银河系中心。")]).unwrap();
    docs.push(doc("u-n", 6, "EPUB", &n));

    let (todo, gone) = ix.plan(&docs);
    let mut tk: Vec<&str> = todo.iter().map(|(d, _)| d.key.as_str()).collect();
    tk.sort();
    assert_eq!(tk, vec!["u-b", "u-n"]);
    assert_eq!(gone, vec!["u-c".to_string()]);

    let st = upd(&ix, &docs);
    assert_eq!((st.added, st.removed, st.unchanged), (2, 1, 3), "{st:?}");
    assert!(ix.search("terminus", 0, 10, 3).unwrap().books.is_empty(), "old text of the changed book is gone");
    assert_eq!(keys(&ix.search("second foundation", 0, 10, 3).unwrap()), vec!["u-b"]);
    assert!(ix.search("红楼梦", 0, 10, 3).unwrap().books.is_empty(), "removed book is gone");
    assert_eq!(keys(&ix.search("引力波", 0, 10, 3).unwrap()), vec!["u-n"]);
    assert_eq!(ix.stats().books, 5);
    assert!(ix.stats().chunks <= chunks0 + 1);
}

#[test]
fn cancel_keeps_committed_work_and_resumes() {
    let f = fx();
    let mut docs = Vec::new();
    for i in 0..40u64 {
        let pth = f.src.join(format!("{i}.epub"));
        write_epub(&pth, "x", &[p(&format!("book{i} 共同的词 common words"))]).unwrap();
        docs.push(doc(&format!("k{i}"), i, "EPUB", &pth));
    }
    let ix = ContentIndex::open(&f.ix).unwrap();
    let c = AtomicBool::new(false);
    let st = ix
        .update(&docs, UpdateOpts { threads: 1, cancel: &c, pdf: None, progress: &mut |pr| if pr.done >= 5 { c.store(true, Ordering::Relaxed) } })
        .unwrap();
    assert!(st.cancelled, "{st:?}");
    let done = ix.stats().books;
    assert!((5..40).contains(&done), "{done}");
    assert_eq!(ix.search("common", 0, 100, 1).unwrap().total_books, done);
    // the manifest survived: a reopen continues where it stopped
    drop(ix);
    let ix = ContentIndex::open(&f.ix).unwrap();
    let (todo, _) = ix.plan(&docs);
    assert_eq!(todo.len(), 40 - done);
    let st = upd(&ix, &docs);
    assert_eq!(st.added, 40 - done);
    assert_eq!(ix.search("common", 0, 100, 1).unwrap().total_books, 40);
    // many hits per book are grouped; book count is exact past the top-k window
    assert_eq!(ix.search("共同", 0, 3, 1).unwrap().books.len(), 3);
}

#[test]
fn version_mismatch_rebuilds_and_delete() {
    let f = fx();
    let docs = library(&f);
    let ix = ContentIndex::open(&f.ix).unwrap();
    upd(&ix, &docs);
    drop(ix);
    let m = f.ix.join(MANIFEST);
    let s = std::fs::read_to_string(&m).unwrap().replace(&format!("\"version\":{VERSION}"), "\"version\":0");
    std::fs::write(&m, s).unwrap();
    let ix = ContentIndex::open(&f.ix).unwrap();
    assert_eq!(ix.stats().books, 0);
    assert!(ix.search("倒计时", 0, 10, 3).unwrap().books.is_empty());
    drop(ix);
    ContentIndex::delete(&f.ix).unwrap();
    assert!(!f.ix.exists());
}

#[test]
fn pdf_hook_pages() {
    let f = fx();
    let pdf = f.src.join("x.pdf");
    std::fs::write(&pdf, b"%PDF-fake").unwrap();
    let hook: Box<PdfHook> = Box::new(|_p: &Path| Ok(vec!["第一页".into(), "".into(), "被 遗 忘 的 图 书 馆".into()]));
    let ix = ContentIndex::open(&f.ix).unwrap();
    let c = AtomicBool::new(false);
    ix.update(&[doc("p", 1, "PDF", &pdf)], UpdateOpts { threads: 1, cancel: &c, pdf: Some(&*hook), progress: &mut |_| {} }).unwrap();
    let r = ix.search("图书馆", 0, 10, 3).unwrap();
    assert_eq!((keys(&r), r.books[0].hits[0].sec), (vec!["p"], 2));
}

/// F-209: a GBK TXT is readable and hits carry the chapter = EPUB spine item.
#[test]
fn txt_gbk_chapters() {
    let f = fx();
    let t = "书名：测试\n\n第一章 初入江湖\n少年背着行囊离开了山村。\n第二章 夜雨\n夜里下起了雨，对面屋顶上站着一个黑衣人。\n";
    let (gbk, _, _) = encoding_rs::GBK.encode(t);
    let p = f.src.join("g.txt");
    std::fs::write(&p, &gbk).unwrap();
    let docs = vec![doc("u-g", 1, "TXT", &p)];
    let ix = ContentIndex::open(&f.ix).unwrap();
    let st = upd(&ix, &docs);
    assert_eq!((st.added, st.failed), (1, 0), "{st:?}");
    let r = ix.search("黑衣人", 0, 10, 3).unwrap();
    assert_eq!(keys(&r), vec!["u-g"]);
    // sections: front matter, 第一章, 第二章
    assert_eq!(r.books[0].hits[0].sec, 2);
    assert_eq!(bs_text::Book::open(&p).unwrap().sections.len(), 3);
}
