//! Word lists for fully synthetic records (CJK supplement and offline fallback).
use crate::Rec;
use rand::prelude::*;
use rand_chacha::ChaCha8Rng;

const SURNAMES: &[&str] = &[
    "王", "李", "张", "刘", "陈", "杨", "黄", "赵", "吴", "周", "徐", "孙", "马", "朱", "胡", "郭", "何", "高", "林", "罗",
    "郑", "梁", "谢", "宋", "唐", "许", "韩", "冯", "邓", "曹", "彭", "曾", "萧", "田", "董", "袁", "潘", "于", "蒋", "蔡",
    "欧阳", "司马", "上官",
];
const GIVEN: &[&str] = &[
    "伟", "芳", "娜", "敏", "静", "丽", "强", "磊", "军", "洋", "勇", "艳", "杰", "娟", "涛", "明", "超", "秀英", "霞", "平",
    "刚", "桂英", "慈欣", "小波", "华", "建国", "志远", "海燕", "晓东", "雪", "宇", "子墨", "若曦", "云", "清", "思远", "嘉怡",
];
const TITLE_A: &[&str] = &[
    "三体", "长安", "江湖", "星海", "红楼", "山河", "白夜", "流浪", "时间", "光年", "群山", "孤岛", "雪国", "人间", "沙丘", "银河",
    "故园", "春秋", "边城", "围城", "海上", "北方", "南国", "城南", "风雨", "黄金", "青铜", "钢铁", "量子", "算法", "宇宙", "文明",
];
const TITLE_B: &[&str] = &[
    "往事", "简史", "之歌", "旧事", "笔记", "传奇", "密码", "之门", "漫游", "纪事", "十二时辰", "之谜", "evolution", "的尽头",
    "物语", "随笔", "研究", "导论", "原理", "批判", "地图", "考古", "备忘录", "三部曲", "游记", "家书", "手记", "史话",
];
const PUBLISHERS_ZH: &[&str] = &[
    "人民文学出版社", "上海译文出版社", "重庆出版社", "中华书局", "商务印书馆", "三联书店", "译林出版社", "中信出版社",
    "北京大学出版社", "作家出版社", "浙江文艺出版社", "广西师范大学出版社",
];
pub const GENRES: &[&str] = &[
    "Fiction", "Science Fiction", "Fantasy", "History", "Biography", "Philosophy", "Poetry", "Mystery", "Romance",
    "Science", "Mathematics", "Economics", "Travel", "Children", "Classics", "小说", "科幻", "历史", "哲学", "诗歌",
    "武侠", "推理", "传记", "经济", "随笔",
];
const LATIN_FIRST: &[&str] = &[
    "James", "Mary", "John", "Patricia", "Robert", "Jennifer", "Michael", "Linda", "William", "Elizabeth", "David",
    "Barbara", "Richard", "Susan", "Joseph", "Jessica", "Thomas", "Sarah", "Charles", "Karen", "Ursula", "Isaac",
];
const LATIN_LAST: &[&str] = &[
    "Smith", "Johnson", "Williams", "Brown", "Jones", "Garcia", "Miller", "Davis", "Rodriguez", "Martinez", "Le Guin",
    "Asimov", "Hernandez", "Lopez", "Gonzalez", "Wilson", "Anderson", "Thomas", "Taylor", "Moore", "Jackson", "Martin",
];
const LATIN_WORDS: &[&str] = &[
    "Shadow", "River", "Night", "Garden", "Empire", "Silence", "Memory", "Light", "Stone", "Winter", "Ocean", "City",
    "Machine", "Dream", "Atlas", "Signal", "Harvest", "Glass", "Iron", "Library", "Lantern", "Map", "Orchard", "Tide",
];

fn pick<'a>(rng: &mut ChaCha8Rng, xs: &'a [&'a str]) -> &'a str {
    xs[rng.gen_range(0..xs.len())]
}

pub fn cjk_record(rng: &mut ChaCha8Rng) -> Rec {
    let n_auth = if rng.gen_bool(0.1) { 2 } else { 1 };
    let authors = (0..n_auth).map(|_| format!("{}{}", pick(rng, SURNAMES), pick(rng, GIVEN))).collect();
    let mut title = format!("{}{}", pick(rng, TITLE_A), pick(rng, TITLE_B));
    if title.contains("evolution") {
        title = title.replace("evolution", "进化论");
    }
    if rng.gen_bool(0.2) {
        title = format!("{title}（{}）", ["上", "中", "下", "修订版", "典藏版", "第二版"][rng.gen_range(0..6)]);
    }
    Rec {
        title,
        authors,
        publishers: vec![pick(rng, PUBLISHERS_ZH).to_string()],
        pubdate: rng.gen_range(1950..2026).to_string(),
        isbns: vec![format!("9787{:09}", rng.gen_range(0..999_999_999u64))],
        languages: vec!["chi".into()],
        subjects: vec![pick(rng, &GENRES[15..]).to_string()],
        ..Default::default()
    }
}

pub fn latin_record(rng: &mut ChaCha8Rng) -> Rec {
    Rec {
        title: format!("The {} of {}", pick(rng, LATIN_WORDS), pick(rng, LATIN_WORDS)),
        authors: vec![format!("{} {}", pick(rng, LATIN_FIRST), pick(rng, LATIN_LAST))],
        publishers: vec!["Synthetic House".into()],
        pubdate: rng.gen_range(1900..2026).to_string(),
        languages: vec!["eng".into()],
        subjects: vec![pick(rng, &GENRES[..15]).to_string()],
        ..Default::default()
    }
}

pub fn series_name(rng: &mut ChaCha8Rng, title: &str) -> String {
    if title.chars().any(|c| c as u32 >= 0x2E80) {
        format!("{}{}", pick(rng, TITLE_A), ["系列", "三部曲", "丛书", "文库"][rng.gen_range(0..4)])
    } else {
        format!("{} {}", pick(rng, LATIN_WORDS), ["Saga", "Chronicles", "Cycle", "Trilogy", "Series"][rng.gen_range(0..5)])
    }
}

pub fn blurb(rng: &mut ChaCha8Rng, title: &str) -> String {
    if title.chars().any(|c| c as u32 >= 0x2E80) {
        let n = rng.gen_range(2..6);
        (0..n)
            .map(|_| format!("{}的{}，{}与{}。", pick(rng, TITLE_A), pick(rng, TITLE_B), pick(rng, TITLE_A), pick(rng, GENRES)))
            .collect()
    } else {
        let n = rng.gen_range(8..40);
        let mut s: Vec<&str> = (0..n).map(|_| pick(rng, LATIN_WORDS)).collect();
        s.insert(0, "A story of");
        s.join(" ").to_lowercase() + "."
    }
}
