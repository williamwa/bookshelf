//! F-209: encodings (synthetic samples encoded here), chapter precision,
//! EPUB output, and a 50 MB file.

use std::io::Read;
use std::time::Instant;

use bs_text::{chapters, decode, Book};
use encoding_rs::{BIG5, EUC_KR, GB18030, GBK, SHIFT_JIS};

const ZH: &str = "第一章 初入江湖\n\u{3000}\u{3000}那一年春天，少年背着行囊离开了山村。山路崎岖，他走了三天三夜才看到城门。城里的人来来往往，叫卖声此起彼伏，他第一次见到这么多人。\n\u{3000}\u{3000}客栈的掌柜是个胖子，笑起来眼睛眯成一条缝。“客官，住店还是吃饭？”少年摸了摸口袋里仅剩的几文钱，犹豫了一下。\n第二章 夜雨\n\u{3000}\u{3000}夜里下起了雨，雨点打在瓦片上噼啪作响。他睡不着，披衣起身，推开窗户，看见对面屋顶上站着一个黑衣人。\n";
const ZH_HANT: &str = "第一章 初入江湖\n\u{3000}\u{3000}那一年春天，少年背著行囊離開了山村。山路崎嶇，他走了三天三夜才看到城門。城裡的人來來往往，叫賣聲此起彼伏，他第一次見到這麼多人。\n\u{3000}\u{3000}客棧的掌櫃是個胖子，笑起來眼睛瞇成一條縫。「客官，住店還是吃飯？」少年摸了摸口袋裡僅剩的幾文錢，猶豫了一下。\n第二章 夜雨\n\u{3000}\u{3000}夜裡下起了雨，雨點打在瓦片上劈啪作響。他睡不著，披衣起身，推開窗戶，看見對面屋頂上站著一個黑衣人。\n";
const JA: &str = "第一章 旅立ち\n　その年の春、少年は荷物を背負って村を出た。山道は険しく、三日三晩歩いてようやく町の門が見えた。町の人々は行き交い、呼び声があちこちから聞こえてくる。\n　宿屋の主人は太った男で、笑うと目が細くなった。「お客さん、泊まりですか、食事ですか」\n";
const KO: &str = "제1장 출발\n그해 봄, 소년은 짐을 짊어지고 산골 마을을 떠났다. 산길은 험했고, 사흘 밤낮을 걸어서야 성문이 보였다. 성 안의 사람들은 오가며 물건을 팔고 있었고, 그는 처음으로 이렇게 많은 사람을 보았다.\n여관 주인은 뚱뚱한 남자였는데, 웃으면 눈이 가늘어졌다.\n";

fn enc(e: &'static encoding_rs::Encoding, s: &str) -> Vec<u8> {
    let (b, _, bad) = e.encode(s);
    assert!(!bad, "unmappable for {}", e.name());
    b.into_owned()
}

fn utf16(s: &str, le: bool, bom: bool) -> Vec<u8> {
    let mut v = Vec::new();
    if bom {
        v.extend(if le { [0xFF, 0xFE] } else { [0xFE, 0xFF] });
    }
    for u in s.encode_utf16() {
        v.extend(if le { u.to_le_bytes() } else { u.to_be_bytes() });
    }
    v
}

#[test]
fn encodings() {
    let ext = ZH.to_string() + "𠀀 €\n";
    let cases: Vec<(&str, Vec<u8>, &str, &str)> = vec![
        ("utf-8", ZH.as_bytes().to_vec(), ZH, "UTF-8"),
        ("utf-8 bom", [&[0xEF, 0xBB, 0xBF][..], ZH.as_bytes()].concat(), ZH, "UTF-8"),
        ("utf-16le bom", utf16(ZH, true, true), ZH, "UTF-16LE"),
        ("utf-16be bom", utf16(ZH, false, true), ZH, "UTF-16BE"),
        ("utf-16le", utf16(ZH, true, false), ZH, "UTF-16LE"),
        ("utf-16be", utf16(ZH, false, false), ZH, "UTF-16BE"),
        ("gbk", enc(GBK, ZH), ZH, "GB18030"),
        ("gb18030", enc(GB18030, &ext), &ext, "GB18030"),
        ("big5", enc(BIG5, ZH_HANT), ZH_HANT, "Big5"),
        ("shift_jis", enc(SHIFT_JIS, JA), JA, "Shift_JIS"),
        ("euc-kr", enc(EUC_KR, KO), KO, "EUC-KR"),
        ("crlf", ZH.replace('\n', "\r\n").into_bytes(), ZH, "UTF-8"),
    ];
    for (name, bytes, want, encoding) in &cases {
        let d = decode::decode(bytes);
        assert_eq!(d.encoding, *encoding, "{name}");
        assert_eq!(d.text, *want, "{name}");
        assert!(!d.lossy, "{name}");
    }
    assert_eq!(decode::guess_lang(JA, "UTF-8"), "ja");
    assert_eq!(decode::guess_lang(KO, "UTF-8"), "ko");
    assert_eq!(decode::guess_lang(ZH, "GB18030"), "zh");
    assert_eq!(decode::guess_lang(ZH_HANT, "Big5"), "zh-Hant");
    assert_eq!(decode::guess_lang("It was a dark and stormy night.", "UTF-8"), "en");
}

fn titles(text: &str) -> Vec<String> {
    chapters::split(text).into_iter().map(|s| s.title).collect()
}

fn para(i: usize) -> String {
    format!("\u{3000}\u{3000}这是第{i}段正文。他第一次来到这里的时候，天色已晚，街上没有什么行人。第三章写到这里就该结束了，编辑这样说过。\n")
}

#[test]
fn chinese_chapters() {
    let mut t = String::from("《测试之书》\n作者：某人\n\n目录\n第一章 初入江湖\n第二章 夜雨\n第三章 重逢\n第四章 离别\n\n");
    let heads = ["楔子", "第一章 初入江湖", "第二章 夜雨", "第三章　重逢", "第四章 离别", "第二卷 风云", "第五章：决战", "第六章风起", "番外一 小时候", "后记"];
    for h in heads {
        t.push_str(h);
        t.push('\n');
        for i in 0..5 {
            t.push_str(&para(i));
        }
        t.push('\n');
    }
    // prose lines that look like headings must not split
    t.push_str("第一章写得太长了，编辑说要删掉一半。\n第三个人走了进来。\n");
    let secs = chapters::split(&t);
    let got: Vec<&str> = secs.iter().map(|s| s.title.as_str()).collect();
    assert_eq!(got, vec!["《测试之书》", "楔子", "第一章 初入江湖", "第二章 夜雨", "第三章 重逢", "第四章 离别", "第二卷 风云", "第五章：决战", "第六章风起", "番外一 小时候", "后记"]);
    assert_eq!(secs.iter().map(|s| s.level).collect::<Vec<_>>(), vec![1, 1, 1, 1, 1, 1, 0, 1, 1, 1, 1]);
    // contiguous cover of the text
    assert_eq!(secs[0].start, 0);
    assert_eq!(secs.last().unwrap().end, t.len());
    assert!(secs.windows(2).all(|w| w[0].end == w[1].start));
    let (title, author) = bs_text::header_meta(&t);
    assert_eq!((title.as_deref(), author.as_deref()), (None, Some("某人")));
}

#[test]
fn english_chapters() {
    let body = "It was a bright cold day in April, and the clocks were striking thirteen. Chapter one of his life, he thought, had ended badly.\nHe walked on.\n\n";
    let mut t = String::from("THE TEST BOOK\nby Somebody\n\n");
    for h in ["PROLOGUE", "CHAPTER I.", "CHAPTER II.", "Chapter 3: The Road", "PART TWO", "Chapter Four", "Epilogue"] {
        t.push_str(h);
        t.push_str("\n\n");
        t.push_str(body);
    }
    t.push_str("Part of the problem was the weather.\nChapterhouse was a strange place.\n");
    assert_eq!(titles(&t), vec!["THE TEST BOOK", "PROLOGUE", "CHAPTER I.", "CHAPTER II.", "Chapter 3: The Road", "PART TWO", "Chapter Four", "Epilogue"]);
}

#[test]
fn numbered_sequence_and_fallback() {
    let mut t = String::new();
    for (i, h) in ["一、出发", "二、路上", "三、到达", "四、归来"].iter().enumerate() {
        t.push_str(h);
        t.push('\n');
        t.push_str(&para(i));
        // a numbered list inside the text does not count up from 1 again in order
        t.push_str("1. 苹果\n");
    }
    assert_eq!(titles(&t), vec!["一、出发", "二、路上", "三、到达", "四、归来"]);

    // no headings: fixed-size parts on line boundaries
    let plain: String = (0..6000).map(para).collect();
    let secs = chapters::split(&plain);
    assert!(secs.len() >= 4, "{}", secs.len());
    assert_eq!(secs[0].title, "第 1 部分");
    assert!(secs.iter().all(|s| s.end - s.start <= chapters::MAX_SECTION && plain[..s.end].ends_with('\n')));
    // a huge chapter is split into continuation parts
    let big = format!("第一章 长\n{plain}第二章 短\n{}", para(1));
    let secs = chapters::split(&big);
    assert_eq!(secs[0].title, "第一章 长");
    assert_eq!(secs[1].title, "第一章 长 (2)");
    assert!(!secs[1].heading);
    assert_eq!(secs.last().unwrap().title, "第二章 短");
}

#[test]
fn epub_round_trip() {
    let mut t = String::new();
    for h in ["第一卷 起", "第一章 甲 & 乙 <丙>", "第二章 二", "第二卷 承", "第三章 三"] {
        t.push_str(h);
        t.push('\n');
        t.push_str(&para(1));
    }
    let gbk = enc(GBK, &t);
    let book = Book::from_bytes(&gbk);
    assert_eq!(book.encoding, "GB18030");
    let a = book.to_epub("书", &["作者".to_string()], "u1").unwrap();
    let b = Book::from_bytes(&gbk).to_epub("书", &["作者".to_string()], "u1").unwrap();
    assert_eq!(a, b, "conversion must be deterministic");
    let mut z = zip::ZipArchive::new(std::io::Cursor::new(a)).unwrap();
    assert_eq!(z.by_index(0).unwrap().name().unwrap(), "mimetype");
    let read = |z: &mut zip::ZipArchive<_>, n: &str| {
        let mut s = String::new();
        z.by_name(n).unwrap().read_to_string(&mut s).unwrap();
        s
    };
    let opf = read(&mut z, "OEBPS/content.opf");
    assert_eq!(opf.matches("<itemref").count(), book.sections.len());
    let nav = read(&mut z, "OEBPS/nav.xhtml");
    assert!(nav.contains("第一章 甲 &amp; 乙 &lt;丙&gt;"));
    // volumes nest their chapters
    assert!(nav.contains("<li><a href=\"s0001.xhtml\">第一卷 起</a><ol>\n<li><a href=\"s0002.xhtml\">"));
    let s2 = read(&mut z, "OEBPS/s0002.xhtml");
    assert!(s2.contains("<h2>第一章 甲 &amp; 乙 &lt;丙&gt;</h2>") && s2.contains("<p>这是第1段正文。"));
    // full-text sections line up with the spine
    let ft = book.section_texts();
    assert_eq!(ft.len(), book.sections.len());
    assert!(ft[1].starts_with("第一章 甲 & 乙 <丙>\n"));
}

/// A 50 MB GB18030 novel: decode + chapters + EPUB. Release builds only
/// (`cargo test --release -p bs-text`); a debug build is ~50× slower.
#[test]
#[cfg_attr(debug_assertions, ignore)]
fn fifty_megabytes() {
    let mut t = String::with_capacity(76 << 20);
    let mut ch = 0;
    // ~1.5 UTF-8 bytes per GB18030 byte for this text
    while t.len() < 75 << 20 {
        ch += 1;
        t.push_str(&format!("第{ch}章 标题{ch}\n"));
        for i in 0..40 {
            t.push_str(&para(i));
        }
    }
    let bytes = enc(GB18030, &t);
    let t0 = Instant::now();
    let book = Book::from_bytes(&bytes);
    let t_dec = t0.elapsed();
    let epub = book.to_epub("big", &[], "big").unwrap();
    let t_all = t0.elapsed();
    eprintln!("50MB: {} bytes GB18030 → {} chapters, decode+split {:?}, +epub {:?} ({} MB)", bytes.len(), book.sections.len(), t_dec, t_all, epub.len() >> 20);
    assert_eq!(book.encoding, "GB18030");
    assert!(bytes.len() >= 50 << 20);
    assert_eq!(book.sections.len(), ch);
    assert_eq!(book.text.len(), t.len());
    assert!(t_all.as_secs_f64() < 5.0, "{t_all:?}");
}

/// Books record the chapter rule version they were split with; unknown versions fall back to the current rules.
#[test]
fn rule_version() {
    use bs_text::chapters::{effective_rules, split, split_with, OLDEST_RULES, RULES_VERSION};
    let t = "第一章 起\n正文一。\n第二章 承\n正文二。\n";
    assert_eq!(Book::from_bytes(t.as_bytes()).rules, RULES_VERSION);
    assert_eq!(Book::from_bytes_with(t.as_bytes(), 0).rules, RULES_VERSION, "never-recorded / unknown → current");
    assert_eq!(Book::from_bytes_with(t.as_bytes(), RULES_VERSION + 7).rules, RULES_VERSION, "from a newer app → current");
    const _: () = assert!(OLDEST_RULES >= 1 && OLDEST_RULES <= RULES_VERSION);
    for v in OLDEST_RULES..=RULES_VERSION {
        assert_eq!(effective_rules(v), v);
        assert_eq!(Book::from_bytes_with(t.as_bytes(), v).rules, v);
    }
    assert_eq!(split_with(t, RULES_VERSION), split(t));
    assert_eq!(split(t).len(), 2);
}
