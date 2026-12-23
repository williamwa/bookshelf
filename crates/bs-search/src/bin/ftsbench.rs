//! F-208 content index benchmark on synthetic EPUBs. Prints one JSON object.
//!
//!   ftsbench [--n 1000] [--kb 150] [--zh 0.5] [--threads 4] [--dir /tmp/x] [--keep]
//!
//! Generates `n` EPUBs (~`kb` KiB of text each, `zh` share Chinese, 12 spine
//! sections) in a temp dir, builds the index from scratch, runs a query set
//! (p50/p95), then an incremental update (10 changed, 5 added, 5 removed)
//! and a no-op update. The dir is deleted at the end (also on error) unless --keep.

use anyhow::Result;
use bs_search::content::{write_epub, ContentIndex, DocSrc, UpdateOpts};
use rand::{Rng, SeedableRng};
use serde_json::json;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::time::Instant;

const EN: &str = "the of and to a in that is was he for it with as his on be at by had not are but from or have an they which one you were her all she there would their we him been has when who will more no if out so said what up its about into than them can only other new some could time these two may then do first any my now such like our over man me even most made after also did many before must through back years where much your way well down should because each just those people how too little state good very make world still own see men work long get here between both life being under never day same another know while last might us great old year off come since against go came right used take three himself few house use during without again place around however home small found mrs thought went say part once general high upon school every don does got united left number course war until always away something fact though water less public put think almost hand enough far took head yet government system better set told nothing night end why called didn find going look asked later knew point next program city business give group toward young days let room president side social given present several order national possible rather second face per among form important often things looked early white case john become large big need four within felt along children saw best church ever least power development light thing seemed family interest want members mind country area others done turned although open god service problem certain kind different thus began door help means sense whole matter perhaps itself york times law human line above name example action company hands local show whether five history gave today either act feet across taken past quite anything seen having death week experience body word half really field am car words already themselves information tell together college shall money period held keep sure probably free seems political real behind cannot miss question air office brought whose special heard major problems ago became federal moment study available known result street economic boy position reason change south board individual job areas society west close turn love community true court force full";
const ZH: &str = "我们 他们 这个 一个 没有 什么 自己 知道 时候 现在 已经 因为 所以 但是 如果 可以 这样 那么 还是 不是 就是 出来 起来 看见 觉得 说话 事情 问题 地方 东西 先生 老师 学生 朋友 父亲 母亲 孩子 女人 男人 世界 中国 国家 社会 历史 文化 时间 今天 明天 晚上 早上 春天 秋天 山上 河边 城市 乡村 房子 窗户 门口 道路 天空 太阳 月亮 星星 大海 风雨 雪花 花园 树林 书房 图书馆 学校 医院 工厂 公司 政府 军队 战争 和平 爱情 生活 工作 学习 读书 写字 思想 精神 心里 眼睛 声音 颜色 白色 黑色 红色 美丽 安静 热闹 寂寞 快乐 痛苦 希望 失望 记得 忘记 相信 怀疑 开始 结束 回来 离开 走进 坐下 站起来 笑了 哭了 点头 摇头 一边 一直 忽然 终于 慢慢 常常 也许 似乎 仿佛 宇宙 科学 实验 计算机 程序 数据 物理 数学 文明 星系 飞船 信号 天线 基地 倒计时 三体 文明 红岸 宇宙 黑暗 森林 法则 猜疑链 技术 爆炸 尘埃 质子 维度 智子 舰队 末日 战役 面壁者 破壁人 执剑人 引力波 广播 纪元 冬眠 苏醒 城市 地下 太空 电梯 光速 曲率 驱动 黑域 安全 声明 二向箔 降维 打击 归零者 小宇宙 回归 运动";

const QUERIES: &[&str] = &[
    "luminous cartography", "quicksilver", "被遗忘的图书馆", "检索锚点",
    "government", "power development", "history war", "the", "children church",
    "图书馆", "倒计时", "宇宙 文明", "引力波 广播", "面壁者", "黑暗森林", "zzzqqxx", "我们",
];

fn arg(args: &[String], k: &str) -> Option<String> {
    args.iter().position(|a| a == k).and_then(|i| args.get(i + 1)).cloned()
}

fn zipf<'a>(rng: &mut impl Rng, words: &[&'a str]) -> &'a str {
    // ~1/rank
    let n = words.len() as f64;
    let u: f64 = rng.gen();
    let r = (n.powf(u) - 1.0).floor() as usize;
    words[r.min(words.len() - 1)]
}

fn book(rng: &mut impl Rng, zh: bool, kb: usize, needle: Option<&str>) -> Vec<Vec<String>> {
    let en: Vec<&str> = EN.split(' ').collect();
    let zw: Vec<&str> = ZH.split(' ').collect();
    let per = kb * 1024 / 12;
    let needle_sec = rng.gen_range(0..12);
    (0..12)
        .map(|s| {
            let mut paras = Vec::new();
            let mut size = 0;
            while size < per {
                let mut p = String::new();
                let words = rng.gen_range(30..120);
                for i in 0..words {
                    if zh {
                        p.push_str(zipf(rng, &zw));
                        if i % 9 == 8 {
                            p.push('，');
                        }
                    } else {
                        if i > 0 {
                            p.push(' ');
                        }
                        p.push_str(zipf(rng, &en));
                    }
                }
                p.push(if zh { '。' } else { '.' });
                size += p.len();
                paras.push(p);
            }
            if s == needle_sec {
                if let Some(n) = needle {
                    paras.insert(paras.len() / 2, n.to_string());
                }
            }
            paras
        })
        .collect()
}

fn pct(mut v: Vec<f64>, q: f64) -> f64 {
    v.sort_by(|a, b| a.partial_cmp(b).unwrap());
    v[((v.len() as f64 - 1.0) * q).round() as usize]
}

fn gen(dir: &Path, i: usize, kb: usize, zh_ratio: f64, salt: u64) -> Result<DocSrc> {
    let mut rng = rand_chacha::ChaCha8Rng::seed_from_u64(i as u64 * 7919 + salt);
    let zh = rng.gen_bool(zh_ratio);
    let needle = match i {
        7 => Some("The luminous cartography of forgotten libraries was folded into the atlas."),
        123 => Some("检索锚点：被遗忘的图书馆里发光的地图。"),
        432 => Some("A second luminous cartography appeared, drawn in quicksilver ink."),
        _ => None,
    };
    let p = dir.join(format!("b{i:05}.epub"));
    write_epub(&p, &format!("Book {i}"), &book(&mut rng, zh, kb, needle))?;
    Ok(DocSrc { key: format!("u{i}"), book: i as u64, format: "EPUB".into(), path: p })
}

fn main() -> Result<()> {
    let args: Vec<String> = std::env::args().collect();
    let n: usize = arg(&args, "--n").map(|x| x.parse().unwrap()).unwrap_or(1000);
    let kb: usize = arg(&args, "--kb").map(|x| x.parse().unwrap()).unwrap_or(150);
    let zh: f64 = arg(&args, "--zh").map(|x| x.parse().unwrap()).unwrap_or(0.5);
    let threads: usize = arg(&args, "--threads").map(|x| x.parse().unwrap()).unwrap_or_else(|| {
        std::thread::available_parallelism().map(|n| n.get()).unwrap_or(4).saturating_sub(2).clamp(1, 4)
    });
    let tmp = tempfile_dir(arg(&args, "--dir"));
    // declared before the index, so dropped after it is closed (Windows)
    let _cleanup = (!args.iter().any(|a| a == "--keep")).then(|| Cleanup(tmp.clone()));
    let src = tmp.join("src");
    let ixd = tmp.join("fts");
    std::fs::create_dir_all(&src)?;

    let t = Instant::now();
    let mut docs: Vec<DocSrc> = (0..n).map(|i| gen(&src, i, kb, zh, 0)).collect::<Result<_>>()?;
    let gen_ms = t.elapsed().as_secs_f64() * 1000.0;
    let epub_bytes: u64 = docs.iter().map(|d| std::fs::metadata(&d.path).map(|m| m.len()).unwrap_or(0)).sum();

    let ix = ContentIndex::open(&ixd)?;
    let cancel = AtomicBool::new(false);
    let mut last_report = Instant::now();
    let build = ix.update(
        &docs,
        UpdateOpts {
            threads,
            cancel: &cancel,
            pdf: None,
            progress: &mut |p| {
                if last_report.elapsed().as_secs() >= 10 {
                    eprintln!("  {}/{} {:.0}s", p.done, p.total, p.elapsed_ms / 1000.0);
                    last_report = Instant::now();
                }
            },
        },
    )?;
    let stats = ix.stats();

    // queries (first page as the UI asks for it: 50 books, 2 snippets each):
    // first run + 20 iterations each
    let mut all = Vec::new();
    let mut per = serde_json::Map::new();
    for q in QUERIES {
        let t = Instant::now();
        let r = ix.search(q, 0, 50, 2)?;
        let first = t.elapsed().as_secs_f64() * 1000.0;
        let mut v = Vec::new();
        for _ in 0..20 {
            let t = Instant::now();
            std::hint::black_box(ix.search(q, 0, 50, 2)?);
            v.push(t.elapsed().as_secs_f64() * 1000.0);
        }
        all.extend(v.iter().copied());
        per.insert(q.to_string(), json!({"books": r.total_books, "chunks": r.total_chunks, "first_ms": first, "p50_ms": pct(v.clone(), 0.5), "p95_ms": pct(v, 0.95)}));
    }
    let needle_ok = ix.search("luminous cartography", 0, 10, 3)?.books.iter().map(|b| b.key.clone()).collect::<Vec<_>>();
    let needle_zh = ix.search("被遗忘的图书馆", 0, 10, 3)?.books.iter().map(|b| b.key.clone()).collect::<Vec<_>>();

    // incremental: 10 changed, 5 removed, 5 added
    std::thread::sleep(std::time::Duration::from_millis(20));
    for i in 0..10.min(n) {
        docs[i] = gen(&src, i, kb, zh, 1)?;
    }
    docs.truncate(n.saturating_sub(5));
    for i in n..n + 5 {
        docs.push(gen(&src, i, kb, zh, 0)?);
    }
    let inc = ix.update(&docs, UpdateOpts { threads, cancel: &cancel, pdf: None, progress: &mut |_| {} })?;
    let noop = ix.update(&docs, UpdateOpts { threads, cancel: &cancel, pdf: None, progress: &mut |_| {} })?;

    println!(
        "{}",
        serde_json::to_string_pretty(&json!({
            "books": n, "kb_per_book": kb, "zh_ratio": zh, "threads": threads,
            "gen_ms": gen_ms, "epub_bytes": epub_bytes,
            "build": build, "index": stats,
            "query_p50_ms": pct(all.clone(), 0.5), "query_p95_ms": pct(all.clone(), 0.95), "query_max_ms": pct(all, 1.0),
            "queries": per,
            "needle_en": needle_ok, "needle_zh": needle_zh,
            "incremental": inc, "noop": noop,
        }))?
    );
    Ok(())
}

struct Cleanup(PathBuf);

impl Drop for Cleanup {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn tempfile_dir(d: Option<String>) -> PathBuf {
    let p = match d {
        Some(d) => PathBuf::from(d),
        None => std::env::temp_dir().join(format!("bs-ftsbench-{}", std::process::id())),
    };
    let _ = std::fs::remove_dir_all(&p);
    std::fs::create_dir_all(&p).unwrap();
    p
}
