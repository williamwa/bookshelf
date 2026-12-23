# M0 技术验证结论

> 本文写于改名之前：文中的 Bookshelf 就是现在的 Shelfmere（书屿），2026-12-23 改名。

分支 `William/m0-spikes`，2026-12-21。原始数据见 `bench/results/m0-reference/`（`20261221-084856` 为屏幕点亮、窗口可见时的完整一轮，作为本报告主数据；`20261220-*` 两轮是锁屏下的结果），可用 `python3 -I bench/run.py --profile full` 复现（2026-12-23 起该命令默认只用 lib-2k，5 万/10 万本书库已删除，见 [testing.md §2](testing.md#2-参考机与基准书库)）。

## 1. 结论

**建议继续走 Tauri 2 + React + Rust core，现在不启用 R3 应急方案。**

- 参考机 macOS 上（窗口可见、含绘制），10 项目标 9 项达标：
  - 封面墙 59.9fps，掉帧 0.2%，没有超过 50ms 的帧；
  - 冷启动约 0.54s（估算）；
  - 正文检索 49–63ms；
  - 高亮 16/16 本精确恢复。
- **两项贴着线，需要在 M1 处理：**
  - 即时搜索 p95 28–30ms，刚好达标。这是改过一次之后的结果，改之前是 38–50ms，不达标（见"做过的修复"）。
  - 热启动 p95 414–440ms，**超出 0.4s 目标 0–40ms，不达标**。原因是首屏要等整个 5 万本索引加载完。修法见第 4 节。
- Windows 和 Linux 实机还没测。R3 的触发条件是"Windows 不达标"，这一项要等实机数据，现在不能下结论。
- GitHub Actions 的 Windows/Linux runner 已经跑通，数据见 §3 末尾的 "CI runner 数据"：
  - 功能都正常：16/16 本高亮恢复，WebView2 和 WebKitGTK 都能打开全部格式。
  - 性能数字来自没有 GPU 的虚拟机，不能用于验收。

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

**可见态复测**（2026-12-21 上午，William 解锁之后）
- 窗口在内建 XDR 屏上（devicePixelRatio 2）。WKWebView 默认把 rAF 限在 60Hz，所以 fps 以 60 为上限，正好对应目标。
- 搜索和启动的计时都到"下一帧绘制完成"为止（rAF 之后再等一个任务）。
- 前一天锁屏下的数据不含绘制，所以偏低，已被本节数据取代。

**冷缓存**
- 没有 sudo，无法 `purge`。改为每次运行前重新挂载只读磁盘映像。
- 宿主机可能仍缓存映像的块，所以这是近似冷启动。

## 3. 结果

| 目标（DESIGN §5.2） | 实测 | 结果 |
|---|---|---|
| 冷启动到首屏封面 ≤1.0s | 保守估算 540ms：10 万本冷索引 p95 392ms + 可见态应用开销 148ms。5 万本冷索引 p95 261ms | ✅ |
| 热启动 ≤0.4s | 进程启动到首屏 24 张封面绘制完成：p50 411ms、p95 440ms（n=5，范围 397–440）。三轮 p95 分别是 414、433、440ms。其中索引就绪就占 265–283ms | ❌ 超出 0–40ms |
| 即时搜索 ≤30ms（含 IPC 和渲染） | 按键到结果绘制：p50 12–17ms，p95 28–30ms，max 32–35ms（30 次按键，含中文，打字间隔 120ms）。Rust 过滤 0.1–4ms，React 提交 ≤17ms | ✅（零余量） |
| 排序/筛选 ≤50ms | 5 万本 ICU 书名排序 12.6–41.7ms，结果呈双峰；10 万本 27.6ms | ✅（余量小） |
| 正文检索：5000 本 top50 含摘要 ≤200ms | Tantivy+jieba，594MB 文本，最差 p95 49–63ms，其中摘要生成占 25–48ms | ✅ |
| 封面墙 60fps，掉帧 <1% | 5 万本，1500px/s 和 6000px/s 各滚 8s：59.9–60fps，掉帧 0–0.63%（主数据那轮是 0.21%），帧时间 p99 19ms、max 33ms，没有超过 50ms 的帧 | ✅ |
| 封面占位 ≤100ms | 滚动中 placeholder 到 onload：p50 8–10ms，p95 14–20ms，100% 在 100ms 以内（每轮 342–1347 张） | ✅ |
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

### CI runner 数据（⚠️ GitHub Actions 虚拟机，不是参考硬件，不能用来验收）

来源是 PR #1 的 CI（`.github/workflows/ci.yml`）。Windows 取自 run 50715344718（commit `1291d00`），Linux 和 macOS 取自 run 50712743870（`b25a4df`）。原始 JSON 在各 run 的 `bench-<os>` artifact 里。

**测试条件与本机测试的区别**
- 书库是 smoke 规模：**2000 本**（不是 5 万本），正文 200 本。
- 虚拟机**没有 GPU**，WebView 走软件渲染：
  - Linux 是 Xvfb 1920×1080，WebKitGTK；
  - Windows 是 WebView2（Edge 131）；
  - macOS 是 VirtualMac 里的 WKWebView。
- 只有 2 个 vCPU，和其他任务共享宿主机，数字波动大。
- 启动时间包含首次拉起 WebView 的开销。

| | Windows | Linux | macOS（对照） |
|---|---|---|---|
| Runner | windows-2022，AMD EPYC 7763，2 vCPU，8GB，Server 2022 | ubuntu-24.04，Xeon Platinum 8573C，2 vCPU，8GB（另一轮是 EPYC 7763） | macos-15，M2 Pro（Virtual），5 vCPU，14GB |
| cargo release 构建（无缓存） | 10m25s | 6m25s | 只有有缓存的数据 |
| Tauri 构建（无缓存） | 8m54s | 6m22s | 只有有缓存的数据 |
| 单元测试 | ✅ 4s | ✅ 2s | ✅ 1s |
| 书库加载 / 首屏数据 | 90–96ms，RSS 17–21MB | 99–104ms，RSS 29MB | 80–106ms，RSS 29–32MB |
| 排序（ICU，最差键） | 2.9ms | 2.6ms | 3.0ms |
| 元数据搜索（Rust 侧 p95） | 0.09ms | 0.03ms | 0.02ms |
| 正文检索 Tantivy，200 本，最差 p95 | 95ms（建索引 1.9s，28MB） | 72ms（1.5s） | 57ms（0.3s） |
| PDFium 首页，最差文件（alice，1543×2200） | **376ms ❌** | **418ms ❌** | 214ms |
| PDFium 跳页 | 5–352ms | 3–388ms | 2–380ms |
| 应用启动：进程拉起 → 首屏封面（n=3） | 1017 / 1824 / 2185ms，其中索引就绪 137–155ms | 1146–1285ms，索引就绪 154–238ms | 1287–1327ms |
| 即时搜索：按键 → 绘制 | p50 18.5ms，p95 179ms，max 253ms | p50 11ms，p95 187ms，max 229ms | p50 11ms，p95 25ms |
| 封面墙 1500px/s | 48.9fps，掉帧 30%，帧 p95 31ms，无 >50ms 帧，封面 p95 95ms | 20fps，掉帧 88%，帧 p95 114ms，54 个长帧 | 60fps，掉帧 0% |
| 封面墙 6000px/s | 43.2fps，掉帧 48%，封面 p95 358ms | 7.8fps，掉帧 95%，帧 p95 212ms | 60fps，掉帧 0% |
| EPUB 打开（16 本，新进程，最差） | 510ms | 441ms（同进程那一轮最差 619ms） | 410ms |
| 高亮重开后恢复 | ✅ 16/16 | ✅ 16/16 | ✅ 16/16 |

**结论**
- **功能层面，三个平台都能跑通：**
  - Windows（WebView2）和 Linux（WebKitGTK）上都能构建、测试、启动应用；
  - foliate 能打开全部 16 本书，16/16 高亮精确恢复，CJK 和竖排都在内。
  - 这是这次 CI 唯一能下定论的数据。
- **性能数字不能用来判断 R3：**
  - 软件渲染、2 个 vCPU，上面的 fps、启动时间和搜索 p95 都远低于真机能达到的水平；
  - 同一时间段的 macOS 虚拟机能跑满 60fps，可作对照。
  - 值得注意的是，在同样没有 GPU 的条件下，WebView2 软件渲染还能跑到 43–49fps，而且没有长帧；WebKitGTK 只有 8–20fps，有大量 >50ms 的帧。**Linux 是更大的风险点**，但同样要实机确认。
- **Rust 核心与平台无关，都有余量：**
  - 排序、元数据搜索、正文检索在三个平台上的差距都在 2 倍以内。
  - 但 2000 本的书库很小，5 万本的数据还得看实机。
- **PDFium 首页在 x86 runner 上超过 300ms**（376–418ms，最慢的是 alice 扫描版）。这是慢 CPU 的结果，参考机上是 102–210ms。阅读视图用的是 pdf.js，这个数字本来就只是代测；不过在低端 Windows/Linux 机器上，扫描版 PDF 首页可能超标，后续实现 PDF 阅读视图时需要关注。
- **CI 修复：**
  - 让 Windows 能编译：`calibre-bench` 的峰值内存在 Windows 上改用 `K32GetProcessMemoryInfo`；
  - 修了 Windows 上 bench 的编码问题：子进程输出、文件读写和 stdout 都强制 UTF-8，原来默认 cp1252，遇到中文就崩溃；
  - macOS runner 改用 `macos-15`；
  - rust-cache 在 job 失败时也保存缓存。
| 可见态即时搜索 p95 38–50ms，max 84ms（不达标）。分段计时显示 React 提交 ≤17ms，慢在提交之后：WebKit 在同一帧里加载、解码约 30 张新缩略图。去掉封面做对照，p95 降到 26–27ms | 搜索结果先画书名和占位，封面晚一帧再挂上（`Wall.jsx` 的 `coverQuery`），用的是 DESIGN 里单列的"占位 ≤100ms"预算 | p95 28–30ms，max 30–35ms。首页从 240 行缩到 96 行没有改善，已撤回 |

## 4. 发现的风险

1. **跨平台 WebView 性能还没有实机数据（R3）。** CI（`.github/workflows/ci.yml`，仓库 williamwa/bookshelf，PR #1）现在三个平台都是绿的：
   - 内容：三平台构建、测试、bench smoke（core 严格模式，app 仅供参考）；
   - Linux 在 Xvfb 下运行，Windows 用 WebView2。
   - 功能层面已在 WebView2 和 WebKitGTK 上验证通过。
   - CI 虚拟机没有 GPU，跑出的 fps 不能作为验收数据：Windows 43–49fps，Linux 8–20fps（见 §3 CI runner 数据）。
   - WebKitGTK 软件渲染下的长帧明显多于 WebView2，Linux 风险更大。
2. **后台和不可见窗口被重度节流。** WebKit 会暂停 rAF，定时器、甚至整个 WebContent 进程都会逐渐降速：一个 3–4s 的操作在 30s 后可能变成慢 10–17 倍。
   - 对 M1 的影响：后台任务（导入、索引、缩略图）必须放在 Rust 侧，不能依赖 WebView 定时器。
3. **CJK 搜索的三个问题：**
   - FTS5 trigram 对 1–2 字的中文查询只能退回 LIKE 全扫描：1000 本时 p95 137ms，按线性推算 5000 本约 700ms。它的索引还有文本的 3.2 倍大。
     → 正文检索选 Tantivy+jieba；即时元数据搜索保留内存子串扫描。
   - 简繁不互通："孙悟空"搜不到"孫悟空"，两种引擎都是 0 命中。
     → M1 在索引和查询两端都做简繁折叠（可用 OpenCC 数据，Apache-2.0）。
   - 中文扫描 PDF 的 OCR 文本里汉字之间夹着空格，索引前要先规范化。
4. **语义差异。** Tantivy 和 unicode61 按词前缀匹配，内存扫描和 trigram 按子串匹配。例如 "sher" 分别命中 111 条和 1074 条。产品上要先定义清楚"即时搜索"的匹配语义。
5. **两项贴线指标（M1 必须处理）：**
   - **热启动 0.41–0.44s**：首屏要等整个索引加载完（15 路并行 SQLite 读，app 里 194–240ms，单独跑 176ms，和 WebView 启动抢 CPU），然后还要 IPC、渲染、取封面。
     → M1 加首屏快路径：用一条 SQL 取第一屏 `ORDER BY timestamp DESC LIMIT 100`，书 id 到封面路径也直接查表，全量索引在后台继续加载；或者把索引快照存盘、启动时 mmap。预计能回到 0.3s 以内。
     → M1 参考机（M1/16GB）比本机慢，必须在那台机器上复测。
   - **即时搜索零余量**：60Hz 下多数按键要 1–2 帧。M1 的预算按"React 提交 ≤10ms、新封面不进首帧"来定，在 M1 机器上复测。
6. **其他：**
   - ICU 排序波动大，M1 应在加载时预计算排序键。
   - PDFium 的 dlopen 要 190ms，必须延迟加载，不能放在启动路径上。
   - 新编译的二进制首次运行要 759ms，看起来是 macOS 的一次性校验，签名和公证后需要复测。
7. **安全（R13）。** spike 里 `csp: null`，书内脚本在 foliate 的 iframe 中能执行。M1 必须设置 CSP 并给 iframe 加 sandbox。

## 5. 未验证项

- **Windows / Linux 上的 60fps 封面墙**（macOS 已达标）。需要 Windows 实机，DESIGN 要求 Windows 达标、Linux 记录数据。
- ProMotion 120Hz：WKWebView 默认限 60Hz，没测 120Hz。
- DESIGN 规定的 M1/16GB 参考机：本机更快，两项贴线指标在那台机器上可能不达标。
- WebView2 和 WebKitGTK 在真实 GPU 上的性能。功能已在 CI 中验证通过；性能只有软件渲染下的数据。
- 5 万本书库在 Windows/Linux 上的表现。CI 只跑了 2000 本的 smoke 书库。
- 阅读视图里 pdf.js 的首页和跳页时间。
- 空闲内存 ≤300MB（WebView 进程没有计入）。
- 真实 Calibre 书库：William 的书库没有动过。
- 真正的冷缓存。
- 正文语料是用 11 本真实书的段落合成的。

## 6. 需要 William 决定

**还没决定**
- **Windows/Linux 实机**：首批数据已经用 GitHub Actions runner 拿到，但 R3 验收仍然需要实机。需要决定用谁的机器、什么型号（成本/平台）。还需要一台 M1/16GB 复测热启动和即时搜索。

**已决定（2026-12-21）**
- **GitHub**：放在 William 的个人账号下，私有仓库 `williamwa/bookshelf`，CI 已运行。（2026-12-23 更新：仓库已改名为 `williamwa/shelfmere` 并公开。）
- **PDFium 二进制**：开发期继续用锁定版本的 bblanchon/pdfium-binaries 预编译包（chromium/8179，校验 sha256）。**从 Chromium 源码自行构建 PDFium 是发布前任务**，要在第一个公开发布之前完成，解决供应链问题。
- **Windows/Linux 首批数据**：用 GitHub Actions runner（见 §3）。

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
- 开发期使用的预编译包；发布前改为从源码自行构建（见 §6）。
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
