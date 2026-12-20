# M0 技术验证结论

分支 `William/m0-spikes`，2026-12-21。原始数据见 `bench/results/m0-reference/`，可用 `python3 -I bench/run.py --profile full` 复现。

## 1. 结论

**建议继续走 Tauri 2 + React + Rust core，现在不启用 R3 应急方案。**

- 参考机 macOS 上，能测的目标全部达标，而且余量大：
  - 冷启动约 0.5s；
  - 即时搜索 p95 7ms；
  - 正文检索 63ms；
  - 高亮 16/16 本精确恢复。
- **60fps 封面墙在任何平台都还没测到。** 测试期间本机一直锁屏、显示器休眠，WebKit 不出帧。Windows 和 Linux 实机也还没测。
- R3 的触发条件是"Windows 不达标"。这一项要等实机数据，现在不能下结论。

## 2. 测试环境与方法

**参考机**
- Apple M2 Pro（10 核）/ 32 GB / macOS 15.7.4。
- 比 DESIGN 设定的 M1/16GB 更快，数字偏乐观。
- 工具链：rustc 1.100.1（`rust-toolchain.toml` 锁定）、Tauri 2.13.1、React 19.3、WKWebView。

**合成书库**（`tools/synth-library`）
- 按真实 Calibre 9.21 schema 生成 metadata.db 和目录树，已用 Calibre 自带的 `CheckLibrary` 校验。
- 规模 5 万本（metadata.db 74MB），另有 10 万本版本。
- 元数据的 94% 来自 Open Library 官方 dump，6% 是合成的中文条目。OL dump 授权为 CC0；只取了 editions dump 的前缀，按 key 排序，OL1xxx 段偏多。
- 92% 的书带生成的封面，20 个自定义列。
- 真实文件用 APFS clone 复用，所以 `du` 显示的数字虚高。

**corpus-core**
- 22 个公有领域文件，覆盖 EPUB2/3、MOBI6/KF8、PDF（扫描英文、扫描中文 OCR）、CBZ、繁体中文、竖排 EPUB。
- 来源：PG rsync 镜像、Standard Ebooks git、Internet Archive。
- 仓库只提交 `tools/corpus/manifest.toml`（含 sha256）和抓取脚本，数据放在被 gitignore 的 `data/` 下。

**冷缓存**
- 没有 sudo，无法 `purge`。改为每次运行前重新挂载只读磁盘映像。
- 宿主机可能仍缓存映像的块，所以这是近似冷启动。

## 3. 结果

| 目标（DESIGN §5.2） | 实测 | 结果 |
|---|---|---|
| 冷启动到首屏封面 ≤1.0s | 进程启动到首屏 24 张封面解码完成，5 万本 metadata.db 冷读：367–383ms。保守估算（10 万本冷索引 p95 400ms + 应用开销 104ms）为 504ms | ✅ |
| 热启动 ≤0.4s | 352–359ms（n=5） | ✅ |
| 即时搜索 ≤30ms（含 IPC 和渲染） | 按键到 DOM 提交 p50 3ms / p95 7ms / max 9ms（30 次按键，含中文）。未含绘制，绘制再加 ≤1 帧，约 ≤24ms | ✅（绘制待测） |
| 排序/筛选 ≤50ms | 5 万本 ICU 书名排序 14.5–41.7ms，结果呈双峰；10 万本 27.6ms | ✅（余量小） |
| 正文检索：5000 本 top50 含摘要 ≤200ms | Tantivy+jieba，594MB 文本，最差 p95 63ms，其中摘要生成占 25–48ms | ✅ |
| 封面墙 60fps，掉帧 <1% | 锁屏下无法测。只测了代理指标：每帧同步主线程工作 p95 在 1500px/s 时 1–2ms、6000px/s 时 2–13ms，超过 16.7ms 的帧占 0–4.4%（受后台节流干扰）。不含光栅化和合成 | ⚪ 未验证 |
| 封面占位 ≤100ms | 缩略图冷生成：首屏 24 张约 34ms。滚动中 p50 4–6ms，p95 23–260ms（后台节流） | ⚪ 待可见态复测 |
| EPUB 打开 ≤500ms | 16 本，每本在独立新进程中打开（同一进程里长时间连续跑会因后台节流变慢到 3–4s，不计入），耗时 24–257ms（读取 → 解析 → 首页排版） | ✅ |
| PDF 首页 ≤300ms | PDFium 渲染 1600×2200 首页 102–210ms，跳页 77–341ms，封面 36–116ms。注意阅读视图用的是 pdf.js，这里只是代测 | ✅（代测） |
| **高亮重开后精确恢复** | 16/16 本在新进程中精确恢复：exact、prefix、suffix 全部吻合，位置可解析。覆盖 EPUB2/3、MOBI、KF8、竖排、繁中，选区都跨元素 | ✅ |

**补充数据**
- 内存：Rust 核心常驻 107–118MB（5 万本）、189MB（10 万本）。WebView 进程未计入。
- 体积：strip 后二进制 13.5MB（含前端），libpdfium 7.2MB，安装包预计远低于 40MB。
- 元数据搜索引擎对比（5 万本，最差查询 p95）：

| 引擎 | p95 | 构建耗时 | 索引大小 |
|---|---|---|---|
| 内存扫描 | 2.4ms | — | — |
| FTS5 trigram | 11.7ms | 0.8s | 28MB |
| FTS5 unicode61 | 7.8ms | 0.24s | 15MB |
| Tantivy+jieba | 4.4ms | 0.65s | 4.7MB |

**做过的修复**

| 问题 | 修复 | 效果 |
|---|---|---|
| 冷启动 SQLite 随机读，5 万本 500–640ms，10 万本约 1.0s（不达标边缘） | 先顺序预读 db 文件（4 路并行） | 5 万本 252–263ms，10 万本 374–400ms |
| 索引在 Tauri `setup` 里才开始加载，与 WebView 启动串行 | 移到 `main` 开头，与 WebView 启动并行 | 首屏缩短约 85ms |
| 首屏检测用 setTimeout 轮询，受后台节流影响 | 改用事件驱动（MutationObserver） | 数字稳定 |

## 4. 发现的风险

1. **跨平台 WebView 完全没测（R3）。** 只写了 CI（`.github/workflows/ci.yml`）：
   - 三平台构建、测试、bench smoke；
   - Linux 在 Xvfb 下运行，Windows 用 WebView2。
   - 因为还没有远端仓库，CI **一次都没跑过**。
   - CI 虚拟机没有 GPU，跑出的 fps 不能作为验收数据。
2. **后台和不可见窗口被重度节流。** WebKit 会暂停 rAF，定时器、甚至整个 WebContent 进程都会逐渐降速：一个 3–4s 的操作在 30s 后可能变成慢 10–17 倍。
   - 对 M1 的影响：后台任务（导入、索引、缩略图）必须放在 Rust 侧，不能依赖 WebView 定时器。
3. **CJK 搜索的三个问题：**
   - FTS5 trigram 对 1–2 字的中文查询只能退回 LIKE 全扫描：1000 本时 p95 137ms，按线性推算 5000 本约 700ms。它的索引还有文本的 3.2 倍大。
     → 正文检索选 Tantivy+jieba；即时元数据搜索保留内存子串扫描。
   - 简繁不互通："孙悟空"搜不到"孫悟空"，两种引擎都是 0 命中。
     → M1 在索引和查询两端都做简繁折叠（可用 OpenCC 数据，Apache-2.0）。
   - 中文扫描 PDF 的 OCR 文本里汉字之间夹着空格，索引前要先规范化。
4. **语义差异。** Tantivy 和 unicode61 按词前缀匹配，内存扫描和 trigram 按子串匹配。例如 "sher" 分别命中 111 条和 1074 条。产品上要先定义清楚"即时搜索"的匹配语义。
5. **其他：**
   - ICU 排序波动大，M1 应在加载时预计算排序键。
   - PDFium 的 dlopen 要 190ms，必须延迟加载，不能放在启动路径上。
   - 新编译的二进制首次运行要 759ms，看起来是 macOS 的一次性校验，签名和公证后需要复测。
6. **安全（R13）。** spike 里 `csp: null`，书内脚本在 foliate 的 iframe 中能执行。M1 必须设置 CSP 并给 iframe 加 sandbox。

## 5. 未验证项

- **60fps 封面墙**（macOS、Windows、Linux 都未测）。需要在解锁的 Mac 上运行 `bench/run.py --only app-scroll`，并找 Windows 实机。DESIGN 要求 Windows 达标、Linux 记录数据。
- 搜索延迟里的绘制部分、可见状态下的封面占位延迟。
- WebView2 和 WebKitGTK 上的功能与性能（CI 未运行）。
- 阅读视图里 pdf.js 的首页和跳页时间。
- 空闲内存 ≤300MB（WebView 进程没有计入）。
- 真实 Calibre 书库：William 的书库没有动过。
- 真正的冷缓存。
- 正文语料是用 11 本真实书的段落合成的。

## 6. 需要 William 决定

- **Windows/Linux 实机**：用谁的机器、什么型号（成本/平台），以及什么时候解锁 Mac 补测 fps。
- **PDFium 二进制来源**：现在用的是 bblanchon/pdfium-binaries 的预编译包（第三方构建，已锁定 tag 和 sha256）。要接受这个来源，还是自己从 Chromium 源码构建？这是供应链问题。
- **GitHub 账号/组织**：决定之后 CI 才能跑。

## 附录：依赖许可（均与 GPL-3.0 兼容）

**Rust**（530 个 crate，以 `cargo metadata` 为准）

| 依赖 | 许可 |
|---|---|
| tauri / wry | MIT/Apache-2.0 |
| tao | Apache-2.0 |
| rusqlite / libsqlite3-sys | MIT |
| SQLite 本体 | 公有领域 |
| tantivy、tantivy-jieba、jieba-rs（含词典） | MIT |
| pdfium-render | MIT/Apache-2.0 |
| icu_collator 等 ICU4X | Unicode-3.0 |
| image、rayon、serde、flate2 | MIT/Apache-2.0 |
| zip | MIT |
| memchr | Unlicense/MIT |
| ab_glyph、owned_ttf_parser、zopfli、datasketches | Apache-2.0（与 GPL-3 兼容，与 GPL-2 不兼容） |
| cssparser、selectors、dtoa-short、option-ext（tauri 间接依赖） | MPL-2.0 |
| zstd、brotli 等 | BSD-3-Clause |
| libloading | ISC |
| adler32、zlib-rs、foldhash | Zlib |

**PDFium**（chromium/8179，bblanchon 打包）
- 本体 BSD-3-Clause。
- 捆绑的 FreeType 用 FTL/GPL-2 双许可，选 FTL。
- 其余组件：ICU（Unicode）、HarfBuzz（MIT）、libjpeg-turbo（IJG/BSD）、OpenJPEG（BSD-2）、libpng、zlib、lcms（MIT）、AGG 2.3、abseil（Apache-2.0）、fast_float、highway、simdutf、dragonbox、llvm-libc。
- 发布时必须附上 `licenses/` 目录。

**前端**

| 依赖 | 许可 |
|---|---|
| React、react-dom、scheduler、@tanstack/react-virtual | MIT |
| @tauri-apps/api | Apache-2.0/MIT |
| Vite（构建期） | MIT |
| foliate-js（submodule，锁定 78914ae） | MIT |
| foliate-js 内置 zip.js | BSD-3-Clause |
| foliate-js 内置 fflate | MIT |
| foliate-js 内置 pdf.js | Apache-2.0 |

**数据**

| 数据 | 许可 |
|---|---|
| Open Library dump | CC0 |
| Standard Ebooks | CC0 |
| Project Gutenberg 文本 | 美国公有领域 |
| Internet Archive 条目 | 已逐一核对为 1930 年前或公有领域 |
| `schema/calibre-9.21.sql` | 从 Calibre（GPL-3）导出的 schema，与本项目 GPL-3 一致 |
