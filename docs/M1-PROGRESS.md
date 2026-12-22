# M1 进度

## Slice 1 — Calibre 只读挂载 + 首屏快路径 + 变更检测（2026-12-21）

参考机：M2 Pro / 32GB（同 M0）。

### 只读挂载（`crates/bs-calibre/src/attach.rs`）

- **rollback-journal 模式**（Calibre 默认 `DELETE`）：直接 `mode=ro` 打开，不写任何文件。
- **WAL 模式**：读者也会写 `-shm`，所以不直接打开，而是复制一份快照到 sidecar 再读（`Snapshot`）。
- **有写事务进行中**（存在 hot journal）：重试 5 次，仍未结束就退回快照，读到的是上次提交的数据。
- **Sidecar 目录**：`<data_dir>/attached/<library uuid>/`，存快照和缩略图。
  - `data_dir` 默认是系统应用数据目录，可用 `BS_DATA_DIR` 覆盖。
  - 如果 `data_dir` 位于书库内部，直接拒绝。
- **验收测试**（`crates/bs-calibre/tests/readonly.rs`）：每个测试都对书库目录下所有文件做 sha256，在以下场景前后比对，确认没有任何文件被创建、修改或删除：
  - 直接挂载；
  - WAL 书库且写者一直开着；
  - 写事务未提交；
  - Calibre 写入后重新挂载。

  `BS_TEST_LIB=<绝对路径> cargo test -p bs-calibre --release -- --include-ignored` 可以对任意书库跑同一套检查。lib-2k 合成库（9,525 个文件，7.5GB）结果不变。

### 首屏快路径

- 挂载后用一条 SQL 取"最近添加"排序的前 240 行（`first_page`）。
  - 排序与全量索引的 `added` 排序逐行一致（`calibre-bench` 输出 `fast_first_page_matches_full_sort`）。
  - 50k：15ms，全量索引首屏为 206ms；100k：26ms，全量为 300ms。
- 全量索引在首屏送出后才开始构建（最多等 1s）。原因：索引构建会占满所有核，与 WebView 启动争 CPU，同时进行时首屏要慢约 30ms。

| 50k 热启动（spawn→首屏封面解码） | n | p50 | p95 |
|---|---|---|---|
| M0（先建全量索引；两次 n=5 运行合并） | 10 | 406 | 414 / 440（两次运行各自的 p95） |
| M1 slice 1 | 12 | 383 | **397** ✅ |
| M1，索引人为延后 600ms（模拟慢机器/更大书库） | 12 | 385 | 397，首屏全部走快路径 |

加入封面版本号（见下）后又复测一次（n=12），当时机器负载很高（Spotlight 占约 2.5 核，load average 7–8）：

- p50 397，p95 417。
- 封面供给时间（DOM 出现 tile → 封面解码完成）11.5 → 13ms，变化在噪声范围内。
- 本改动完全不涉及的 WebView 启动段从 242 → 253ms。

可见回退来自环境，不是代码。但这也说明 ≤400ms 对机器负载很敏感。bench 现在会在 `bench/tmp` 里放 `.metadata_never_index`。

这台机器上首屏的下限是 WebView 启动（约 350ms），不是索引。快路径的作用是让首屏**不再随书库规模和机器速度变慢**。≤400ms 只是勉强达标，M1/16GB 和 Windows 参考机仍需实测。

### 变更检测

- 后台线程每 1.5s 对 `metadata.db`、`-wal`、`-journal` 做一次 stat，比对 (len, mtime)。
- 发现变化后：重新挂载 → 重建索引 → 发出 `library-changed` 事件 → 前端原地重取已加载的页。
- 视图缓存按索引代数（generation）失效，并发请求不会把新旧索引混在一起。
- `bench/run.py --only app-reload` 端到端验证：在书库副本上模拟 Calibre 插入一本书（rollback 和切换到 WAL 两种情况）。新书出现在封面墙第一位，写入到 UI 约 2s，主要是轮询间隔。

### 封面失效

- `cover://` 的响应按 immutable 缓存。现在封面 URL 带 `?v=<last_modified>`。
  - Calibre 的 `set_cover` 会走 `_set_field` → `_mark_as_dirty` → `_update_last_modified`（已对本机 calibre.app 的字节码核实）。
- 磁盘缩略图的键改为 uuid + 封面文件 mtime/size，所以封面文件被替换后一定会重新生成。

### 已知限制 / 后续

- 旧缩略图不会被清理（只有换封面时才产生），以后由 GC 处理。
- 变更检测用轮询，没有用 FS 事件。三次 stat 开销可以忽略，但延迟约 1.5s。
- 快照模式下，每次变化都要整库复制一次。大型 WAL 书库（数百 MB）的开销还没有测。

## Slice 2 — 阅读数据：进度、状态、高亮、批注、书签（2026-12-22）

### 存储（`app/src-tauri/src/userdata.rs`）

- 一个 SQLite 文件 `<data_dir>/userdata.db`（WAL），**不写进任何书库**；首次使用时才打开，不占启动路径。
- 书的键是 `(书库注册 id, 书 uuid)`：Calibre 用 `books.uuid`，文件夹书库用相对路径派生的稳定 id。数字 id 只作提示（`bid`），因为不同书库的 id 会重复——旧版把高亮按数字 id 存在 localStorage，切换书库会串到别的书上，这一版修掉了（首次打开时自动迁移旧数据）。
- 保存标题/作者快照：书不在当前书库（或书库已移除）时，笔记页仍能显示。
- 表：`books`（进度 CFI、fraction、状态 想读/在读/读完、打开/更新时间）、`anns`（`hl` 高亮含批注、`bookmark` 书签；CFI、颜色、原文、章节、排序位置、引擎附加数据）。
- 命令（`reading.rs`）：`reading_get`、`reading_progress`、`reading_status`、`ann_put`、`ann_del`、`reading_list`、`notes_list`（当前书库 / 全部书库）、`save_text`（导出，拒绝写入书库目录）。

### 界面

- 阅读器：打开时恢复位置和高亮/批注；高亮、换色、批注、删除逐条写入；位置防抖 1s 保存，退出时补存；书签真实可用（⌘D 切换，笔记面板中列出）；可按 CFI 打开（从笔记跳转）。
- 笔记页：真实数据，当前书库/全部书库切换，编辑批注、删除（可撤销）；其他书库的笔记标明书库名。
- 导出：Markdown / HTML / CSV（Anki、Readwise）经系统保存对话框写文件。PDF 导出仍为"开发中"。
- 首页"继续阅读"和"最近笔记"、书籍页、检查器、封面角标、列表进度列：真实数据；阅读状态按钮可用。去掉了假的设备标记和剩余时间估算。

### 验证

- 单元测试 3 个（键隔离、进度/状态规则、文件持久化）。
- `bench/run.py --only app-userdata`：真实 app 中写入 → 重启 → 读回，并在第二个书库（相同数字 id）中确认看不到第一个书库的数据。✅
- `bench/run.py --only app-reader-ui`：真实阅读器（foliate-js）打开语料 EPUB，翻到 30%、高亮、批注、书签、退出 → 新进程重开：位置、高亮（已绘制）、批注、书签全部恢复；按高亮 CFI 打开落在该位置。✅
- 两项合并为 bench 验收项"阅读数据跨进程保存、书库间隔离"，已加入 CI 的 app smoke。

### 已知限制 / 后续

- 侧栏"在读/想读/读完"筛选还没有接到 `lib_window`（需要后端按状态过滤）。
- 批量设置状态是逐本调用（检查器多选上限 200 本）。
- 删除是硬删除；以后做同步时需要墓碑记录。
- 旧 localStorage 数据迁移只在该书没有任何新数据时进行；迁移中途失败不会重试（会提示）。

## Slice 4 — 安全与加固（2026-12-22）

对应 roadmap"必须同时完成的 M0 遗留项"：CSP（F-112，ADR-0020）、OCR 空格规范化、排序键预计算、PDFium 延迟加载、后台任务。参考机同上（M2 Pro / 32GB，macOS 15.7.4）；测量期间机器负载很高（load average 5–24）。

### CSP 与书内容隔离

WebKit 上 iframe `sandbox` 不起作用，foliate 的章节是同源 `blob:` iframe，会继承创建者的 CSP，所以主防线是应用 CSP：

- **`tauri.conf.json`**：`csp` 由 `null` 改为白名单。
  - `script-src 'self'`：不允许内联、`eval`、`blob:` 脚本，也不允许远程脚本。
  - 图片、字体、媒体只允许 `'self' blob: data:` 和本地协议（`cover:` / `bookfile:` / `book:`，以及 Windows 下对应的 `http://*.localhost`）。
  - `connect-src` 只放行 IPC 和本地协议，`frame-src` 只放行 `blob:`，`worker-src` 只放行 `'self'`（pdf.js worker）。
  - `object-src 'none'`、`base-uri 'none'`、`form-action 'none'`。
  - `style-src` 保留 `'unsafe-inline'`，因为 foliate 会注入样式。为此设置了 `dangerousDisableAssetCspModification: ["style-src"]`：否则 Tauri 会往 style-src 里追加 hash，导致 `'unsafe-inline'` 失效。
- **开发模式**：Tauri 不给 devUrl 加 CSP。`app/vite-csp.js` 只在 `vite serve` 时生效，把同一份策略写成 `<meta>`，再加上 React refresh 前导脚本的 hash 和 HMR websocket。
- **第二层（`foliateEngine.js`）**：
  - 每个 (X)HTML 章节注入 `script-src 'none'` 的 meta CSP，加载时拒绝脚本资源。
  - SVG 文档不认 meta CSP，所以直接删掉其中的 `<script>`、`on*` 属性和 `javascript:` 链接。
  - 书内外链点击一律吞掉，不再调用 `window.open`。
- **Rust 侧（`app/src-tauri/src/hardening.rs`）**：
  - `nav-guard` 插件：任何 frame 都不能导航离开应用 origin，用来兜住 meta refresh、`target=_top` 等 CSP 没有指令管的情况。
  - `bookfile://`、`cover://` 只供当前书库内的文件。Calibre 书库做 canonicalize 后检查前缀，指向书库外的符号链接会被拒绝；文件夹书库做词法检查。
  - M0 的 `book://` 语料协议只在 `BS_BENCH` 下开放，其他情况返回 403。
- **pdf.js 兼容**：vendored pdf.js 5.5 直接调用 `Map.prototype.getOrInsertComputed`，macOS 15 的 WebKit 没有这个方法，所以**所有 PDF 都打不开**。这个问题在加 CSP 之前就存在。`app/public/compat/` 在页面和 worker 里各补了一个 polyfill。

### 验证

- **恶意样本**：`bench/fixtures/malicious-epub/gen.py` 生成 15 本恶意 EPUB，覆盖以下向量：
  - 内联、外部和 SVG 脚本；
  - `on*` 事件；
  - `javascript:` 链接；
  - iframe（远程、srcdoc、data:）；
  - 远程资源（追踪像素、CSS、字体、音视频）；
  - 表单；
  - meta refresh；
  - `<base href>`；
  - 调用 `__TAURI__` / `__TAURI_INTERNALS__` / `ipc://`；
  - 在书里自带 CSP 试图覆盖。

  每个 payload 都通过 IPC、`window.__pwned` 和本地 beacon 三条路径报告自己是否执行。
- **e2e**：`bench/run.py --only app-csp` 用 csp-probe 模式在真实阅读器里逐本打开样本，触发所有事件，点击所有链接，提交所有表单，然后检查三条报告路径。

| 运行 | 结果 |
|---|---|
| malicious（完整防护） | 15/15，beacon 0 次，PWNED 0 次 |
| malicious_app_csp_only（关掉第二层） | 15/15，0，0 |
| corpus（语料书在 CSP 下能否正常显示） | 21/21（EPUB、MOBI、CBZ、4 本 PDF 均出内容） |
| 对照：完全没有 CSP | 41 次 PWNED、81 次 beacon，证明样本确实有效 |
| 对照：只有第二层 | 加 SVG 处理之前漏了 2 个 SVG 文档 payload；加了之后 15/15 |

- 主文档自检：内联脚本、`blob:` 脚本、`eval`、远程 fetch 全部被拦。
- nav-guard 在关掉 CSP 的对照运行中拦下了 5 次导航（远程 iframe、data: iframe、meta refresh、object、embed）。
- 单元测试 3 个：导航判定；Calibre 包含检查（`../` 逃逸、绝对路径、指向外部的符号链接、经符号链接到达的书库根）；文件夹包含检查。
- **启动开销**：lib-50k，有 CSP 和 `csp: null` 两个构建交替各跑 n=8。最快一次分别为 378 / 382 / 392ms，p50 438 / 420 / 417ms，差异在噪声内。

### OCR 规范化（`crates/bs-search/src/text.rs`）

- 汉字之间只隔水平空白（最多一个换行）时，去掉空白；空行和换页保留，韩文不处理。索引端和查询端都做。
- 测试 `tests/ocr.rs` 用 PDFium 抽取真实扫描件 `nlc-jingdian-shiwen-v9-text.pdf`：39,703 字中"本 人"出现 12 次，搜"本人"从 0 命中变为命中。另有抽取片段 fixture（公有领域，来源见 fixture README）和合成句子两个测试。

### 排序键预计算（`crates/bs-calibre/src/sort.rs`）

- `Ranks::compute`：每个字符串键做一次 ICU 排序，得到密集名次。之后按 `(名次, 行号)` 做整数排序，结果与逐次比较的 ICU 排序逐行一致（单元测试含重复、大小写、重音和中英混排；`readonly.rs` 和 `calibre-bench` 也做了比对）。
- app 在索引发布后由后台线程计算名次。排序请求如果先到，会等名次算完。

| lib-50k（3 次） | 按需 ICU | 名次排序 |
|---|---|---|
| 标题 | 14–15ms | 0.4–0.5ms |
| 作者 | 11–19ms | 0.3–0.6ms |
| 预计算（加载时一次） | — | 31ms（100k：58–72ms） |

### PDFium 不进启动路径

- 代码路径：Calibre 书库永远不调 PDFium。文件夹书库只在两种情况下调用：扫描时遇到缓存里没有的 PDF；为没有封面的 PDF 生成缩略图。`otool -L` 显示二进制不链接 libpdfium（运行时 dlopen）。
- `bs_pdf::global()` 绑定时打日志（`[pdf] PDFium bind ok in Nms`）；`bs_pdf::loaded()` 经 `bench_config` 进入启动报告。bench 新验收项"启动路径上无 PDFium 加载"：lib-50k 10 次启动（正常 5 次、索引延后 5 次）首屏时都未加载 ✅。
- 单元测试 `warm_open_skips_pdf_hook`：文件夹书库热打开时 PDF 钩子调用 0 次，只有新增文件才会调用。

### 后台任务

- **审计**：真正的工作都在 Rust 线程上：
  - 索引加载、快路径、文件夹扫描（rayon）；
  - 变更检测（轮询线程）；
  - 缩略图（6 线程 rayon 池）；
  - `bookfile://` 读文件；
  - 排序名次。

  JS 定时器只用于 UI：切换书库后的状态轮询、toast、导入页和设备页的演示动画。正文索引（bs-search）还没接进 app。
- **新发现**：WebKit 之外，**macOS App Nap 会节流整个进程**。窗口隐藏 60s 后，Rust 线程上的工作（打开 50k 索引 + 计算名次）变慢 4.4–5.2 倍。
- **修法**：`hardening::busy()` 在以下工作期间持有一个计数的 `NSProcessInfo` activity（`UserInitiatedAllowingIdleSystemSleep`），空闲时进程仍可被 App Nap：
  - 书库打开和扫描；
  - 变更后重载；
  - 排序名次计算；
  - 缩略图生成。
- **`bench/run.py --only app-bg`**：只启动一次 app，真实 UI 空闲，Rust 线程计时（7 次中位数）：

| 状态 | 中位数 |
|---|---|
| 可见 | 238ms |
| 隐藏 60s，无保护 | 1233ms |
| 隐藏中开始任务，有保护 | 238ms |

  减速 0%，目标是 <20% ✅。

### 已知限制 / 后续

- **Windows / Linux 未验证。**
  - CSP 里写了 Windows 的 `http://*.localhost` origin，但没有实测。
  - App Nap 保护只在 macOS 上有效。Windows 11 的 EcoQoS（效率模式）是否会节流后台进程还没查。
- 开发模式的 CSP 只检查了生成的 HTML，没有在 dev WebView 里实际跑过。
- pdf.js 没有传 `wasmUrl`，没有放开 `'wasm-unsafe-eval'`。少数 JPX/JBIG2 图像可能解不出来，这一点与之前相同。
- `getOrInsertComputed` polyfill 是临时补丁，等 pdf.js 或 WebKit 修好后应去掉。
- **行为变化：**
  - Calibre 书库里指向书库外的符号链接（书目录或封面）现在会被拒绝；
  - 书内外链现在不打开。是否提供"在浏览器中打开"属于产品决定。
- 机器高负载、窗口被遮挡时，语料里的 PDF 偶尔 15s 内画不出 canvas。6 次运行中出现过 2 次，有 CSP 和无 CSP 都出现过。
- 收尾批量运行（load ~17）中：
  - 热启动 p95 为 676ms，同批"索引延后"组 p50 406ms；
  - 封面墙一次运行里出现一帧 26s 的停顿（帧 p50/p95 仍为 17ms）。

  两者都属环境干扰（窗口被遮挡或负载），上面的 A/B 显示 CSP 本身没有开销。热启动仍需在安静的机器上复测。
- 正文索引接进 app 时也必须持有 `busy()`。
