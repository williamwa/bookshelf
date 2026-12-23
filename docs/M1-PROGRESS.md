# M1 进度

> 本文写于改名之前：文中的 Bookshelf 就是现在的 Shelfmere（书屿），2026-12-23 改名。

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

- ~~侧栏"在读/想读/读完"筛选还没有接到 `lib_window`~~ → Slice 3 已接入。
- 批量设置状态是逐本调用（检查器多选上限 200 本）。
- 删除是硬删除；以后做同步时需要墓碑记录。
- 旧 localStorage 数据迁移只在该书没有任何新数据时进行；迁移中途失败不会重试（会提示）。

## Slice 3 — 搜索：简繁折叠、匹配语义、拼音、字段语法（2026-12-22）

对应 F-104（含 P1 的简繁、拼音）、F-105，以及 M0 遗留的简繁折叠与匹配语义（ADR-0006、open-questions N1/N2）。

### 简繁折叠（`crates/bs-calibre/src/fold.rs`）

- 索引和查询走同一个 `fold`：小写；拉丁/希腊/西里尔字母去重音（é→e，ß→ss，ø→o，æ→ae）；全角 ASCII 转半角；**繁体字→简体字（字级）**。假名浊点、谚文保持原样。
- 数据：OpenCC 的 `TSCharacters` + `STCharacters` 两张字表，Apache-2.0，**许可已核实**，LICENSE 与来源 commit、sha256 一起放在 `crates/bs-calibre/data/opencc/`。加载时建表：U+3400–9FFF 用稠密数组，其余用小 HashMap，共 0.11MB，首次使用时才建。
- 规则：TS 第一个候选优先，ST 补 TS 漏掉的繁体字，再做传递闭包（折叠是幂等的，测试覆盖全表）。另加一条 **著→着**（`data/fold-extra.txt`）：OpenCC 认为“著”是规范字不转，但书名里的“活著”要能被“活着”搜到。代价是搜“着”也会命中“著作”。
- Tantivy 正文索引（`bs-search`）：在 jieba 分词**之前**先做等长的繁→简转换（`t2s_same_len`，字节偏移不变，高亮位置仍然正确），所以繁体正文按简体词典分词，和简体文本切出相同的词。
- 测试：50 对简繁（含 頭髮/头发、乾燥/干燥、嚮導/向导、臺灣歷史/台湾历史、活著/活着）在元数据搜索里**双向 100% 召回**；`author:`/`tag:` 字段内同样成立；繁体正文与简体正文的分词结果逐词相同（3 组）。
- 50k 合成库上的变化：`红楼梦` 0 → 2 条（库里有繁体“紅樓夢”）、`鲁迅` 0 → 1、`中国` 23 → 37、`张` 88 → 99。

### 匹配语义（ADR-0006 已定：词首优先 + 子串兜底）

- 召回 = 子串匹配；排序分三层：**词首**（字段开头、标点/空格后、拉丁↔CJK 切换处；连续汉字串只有串首算）→ **子串** → **拼音**。多个词取最差层。每层内部保持当前排序。完整规则写在 ADR-0006 和 `search.rs` 模块文档里。
- 例：`sher` → “Sherlock Holmes”、“The Adventures of Sherlock”、作者 “Anna Sherwood” 在前，“Usher House”、“Kosher Cooking” 在后；`红楼` → “红楼梦”是词首，`楼梦` → “红楼梦”是子串。
- 日文/韩文不分词，按字子串匹配；浊点有区分（がっこう ≠ かっこう）。

### 拼音（P1）

- `pinyin` crate 0.11（MIT），数据 mozillazg/pinyin-data 0.15（MIT，随 crate 打包）。
- 加载时为含汉字的书名（每本书）、作者和丛书（每个字典项）预计算拼音键。键的格式是“音节空格分隔，多音字最多两个读音，汉字串之间用 | 分隔”，例如 `hong/gong lou meng`。
- 匹配：从任一音节开始，依次吃掉每个音节的非空前缀，所以全拼（`hongloumeng`）、首字母（`hlm`）、混合（`hlmeng`、`hongloum`）都能命中“红楼梦”，`liu` 命中作者“刘慈欣”，`st`/`santi` 命中“三体”。
- 只在查询词是 ≥2 个 ASCII 小写字母时尝试，作用于标题、作者、丛书（也支持 `author:luxun`）。拼音结果总排在文字结果之后（搜 `st` 时 “Stardust” 在 “三体” 前面）。
- 内存：50k 库拼音键共 **0.51MB**（3,859 个中文书名加作者、丛书）；`index_heap_mb` 48.43 → 48.94。

### 字段语法（F-105，Calibre 常用子集）

- `title:` `author:` `tag:` `series:` `publisher:` `isbn:` `format:` `rating:`（复数形式也认，大小写不限）。
- `"带空格的短语"`；`-词`、`-tag:xx` 表示排除；`author:=鲁迅`、`tag:="science fiction"` 表示整个字段值精确相等。
- `rating:4`、`rating:>=4`、`rating:<3`、`rating:true/false`：按星数，和 Calibre 一致（库里存的是 0–10）。
- `isbn:` 忽略连字符；纯数字（≥5 位）的普通查询词也会查 ISBN。
- 不认识的前缀按普通文本处理（`re:zero`）；只输入了 `author:` 而没有值时忽略，避免边打字边闪空结果。
- 暂不支持：`or`、括号、自定义列 `#x:`、日期。

### 界面（`LibraryView.jsx`、`query.js`）

- 侧栏 **在读/想读/读完** 现在真的筛选：`lib_window` 新增可选参数 `filter`，后端从 `userdata.db` 读该状态的书集，和搜索结果求交；状态集的哈希放进视图缓存键里，阅读数据变化后前端会重取。
- 查询里有字段语法、短语、排除或多个词时，每个条件显示成一个胶囊（“作者：dickens”、“排除 标签：“science fiction””），点 × 只删除这一条。
- “+ 筛选”弹出字段菜单，把 `author:` 等前缀插进搜索框并聚焦。作者/丛书/标签浏览页点进去改为 `author:="…"` 精确查询，不再是全文子串。
- 封面和列表的高亮用第一个文本条件的值，不再把整串 `author:xx` 当作高亮词。
- 浏览器 mock 也支持字段语法和状态筛选（不折叠、没有拼音）。

### 性能（N-3：按键到绘制 ≤30ms，50k 合成库）

机器是共享的，测量时 load average 在 10–40 之间，单次运行的 p95 波动很大。所以改动前后的 release 二进制**交替**各跑 7 次（`bench/run.py --profile full --only app-search`，每次 30 次按键），合并统计：

| | n | p50 | p95 | 去掉首键后 p95 | Rust p50 | Rust p95 |
|---|---|---|---|---|---|---|
| 改动前 | 210 | 13 | 36 | 28 | 0.95 | 4.6 |
| 改动后 | 210 | 15 | 34 | 27 | 1.94 | 10.0 |

- 两边的 p95 都被每轮第一次按键（`s`，冷启动下 150–250ms，改动前后一样）和机器噪声主导；去掉首键后 p95 是 28 → 27ms，在噪声范围内。N-3 在这台负载机上**两边都是勉强达标**，需要在空闲参考机上复测。
- Rust 侧每次按键多了约 1ms：英文查询多了一遍拼音扫描（约 0.9ms），单字母查询要给几万条命中计算词首层（`s` 46,782 条：2.5 → 6.7ms）。
- `calibre-bench`（50k，20 次迭代，两次运行）：原有 20 个查询 search_all p50 0.21–0.26 → 1.05–1.09ms，p95 1.1–2.3 → 3.8–3.9ms；新增的繁体、拼音、字段语法 14 个查询 p50 1.1–1.3ms，p95 3.2–4.5ms，最慢的是 `isbn:978`（2.4 万条命中，5–14ms）。
- 构建索引耗时（`haystack_ms`，已包含拼音键）15–20 → 20–22ms；RSS 114–118MB，不变。

### 验证

- `cargo test -p bs-calibre`：22 个单元测试（其中折叠 4 个、搜索 12 个）加只读挂载集成测试，全部通过。
- `cargo test -p bs-search`：繁体与简体分词一致。
- `cd app && npx vite build` 通过；新的界面文字的英文放在 `app/src/i18n/incoming/search.en.json`。

### 已知限制 / 后续

- **地区词不做**：软件/軟體、鼠标/滑鼠这类词组级差异需要 OpenCC 词组表，v1 不做。
- 一简对多繁按字折叠，会多出少量误命中：搜“干”会命中“乾隆”，搜“着”会命中“著作”，搜“后”会命中“皇后/之後”。召回优先。
- 多音字只取前两个读音，没有按词消歧，所以召回偏宽（“红”同时是 hong/gong）。标签和出版社没有拼音。
- 单字母查询在 5 万本的库上 Rust 侧要 5–7ms，打第一个字母时最慢；如需优化，可以对 1 个字符的查询跳过分层，直接按子串返回。
- 状态筛选每次取窗口都会查一次 `userdata.db`（有阅读数据的书通常只有几百本，开销远小于 1ms），没有做事件驱动的失效。
- “待整理”和智能书架、书单仍是示例数据；智能书架的规则以后可以直接用这套查询语法。

## Slice 5 — 阅读器（2026-12-22）

### 适配层（ADR-0007）

- `app/src/screens/reader/foliateEngine.js` 是唯一调用 foliate-js 的地方：打开、目录、翻页/跳转（CFI、比例）、高亮增删改与恢复、书内搜索、脚注、排版、时间统计都走它的接口。M0 的 `app/src/reader.js`（hl-write / hl-verify）也改成只用这个接口，其他文件不再 import foliate-js。
- 升级回归集：bench 步骤 `app-reader-adapter`（`app/src/readerProbe.js`），在真实 app（WebKit）里逐本执行：打开、目录跳转、CFI 往返、加高亮、搜索并跳到结果、脚注（有注释的书必须找到）；固定版式书检查翻页、按比例跳转、"不支持高亮"能力位；再开一个新进程验证高亮恢复且已绘制、搜索结果稳定。升级 foliate-js 后跑这一步即可。
- PDF：foliate 自带的 pdf.js v5（modern 构建）用到 `Map.prototype.getOrInsertComputed` 等新 API，macOS 15 的 WebKit 没有，直接打开会失败。加了 `app/public/reader-shim/`（polyfill + 先加载 polyfill 再加载 pdf.worker 的 worker 入口），不改 foliate-js 子模块。同一 worker 端口在多个文档间复用；上一个 PDF 的 destroy 未完成时下一次打开会等它（超过 1s 就换新 worker）。

### 功能

- 格式：EPUB、MOBI、AZW3（KF8，无 DRM）、FB2、CBZ、PDF 都通过 foliate-js 打开。PDF/CBZ 为固定版式：页码显示"第 n / N 页"，排版面板只给主题和缩放（整页 / 适合宽度）。
- 排版：字号、行距、边距、字体、分页/滚动，4 个主题（浅 #FFFFFF/#1F1F1F、纸 #F4ECD8/#3B3224、深 #1E1E1E/#D6D2CA、纯黑 #000000/#BDB8AF）。设置存到 `<data_dir>/reader-prefs.json`（全局 + 按书覆盖，键是 书库 id/uuid），不用 localStorage（多个 app 进程共用 WebView 存储）。面板里"应用到：所有书 / 仅本书"切换；旧的 localStorage 设置首次自动导入为全局。
- 目录面板：点击跳转，当前章节高亮并标"当前"，打开时自动滚到当前章节。
- 书内搜索：左侧面板"搜索"页，结果按章节分组、关键词高亮，↵/⇧↵ 前后跳转，跳到的结果在正文里闪烁标出；最多 1000 条，带进度条。PDF/CBZ 暂不支持（见限制）。
- 脚注：点注释标记弹出脚注内容（EPUB noteref、FB2 note 链接），可"跳到注释"。外部链接不在 app 内打开，提示网址并可"在浏览器中打开"。
- 书签、高亮、批注、位置沿用 slice 2（readingGet / annPut / progress），未改行为。
- 笔记导出（F-110）：导出对话框新增 JSON 格式（书 → 高亮：原文、批注、章节、CFI、颜色、时间、来源），Markdown 照旧。笔记面板加来源筛选（全部 / 阅读器 / Kindle）。
- macOS 窗口按钮（红绿灯）：阅读时随工具栏一起 2.5s 后隐藏，鼠标移动或按键时恢复；任何面板或弹层打开时不隐藏；离开阅读器一定恢复；原生全屏时不管。`tauri.conf.json` 设 `trafficLightPosition {x:12, y:21}`，按钮垂直居中在 46px 的顶栏里，顶栏左侧留出 ≥78px，正文从 46px 以下开始。

### 验证

- `cargo test -p bookshelf-app`：4 个通过（含 reader-prefs 全局/按书覆盖）。
- `bench/run.py --only app-reader-adapter`：13 本书全部通过 ✅——EPUB ×4（含竖排西游记）、MOBI、AZW3、FB2（生成的 fixture）、CBZ ×2（含生成的 fixture）、PDF ×4。打开耗时（同一进程，文件→首屏）：EPUB 15–90ms，MOBI 86ms，AZW3 62ms，FB2 21ms，CBZ 18–21ms；目录跳转 15–262ms；全书搜索 28–398ms（pg24264 为 1762ms）。脚注：弗兰肯斯坦尾注和 FB2 注释都能弹出。
- **N-8 / N4：PDF 首页（pdf.js，新进程首开，文件→首页画布绘出）**，每本 PDF 2–4 个新进程取中位数：
  - 最近一次：synth 128ms、alice 140ms、nlc 古籍 134ms、little-nemo 漫画 157ms → 最大 157ms ✅（≤300ms）。同进程再次打开 15–59ms。
  - 机器负载高时（load avg 12–26）跑的一轮：最大 306ms（little-nemo），刚好超线；另一轮 269ms。结论：pdf.js 在本机满足 N-8，余量不大，冷启动主要花在加载 pdf.js 模块和解析上（首页绘制本身 30–120ms）。
- `app-reader-ui`（扩展后）✅：排版全局 + 仅本书写入并重启恢复、计算后的字号/主题生效、高亮/批注/书签/位置恢复、导出 JSON 和 Markdown 都包含高亮和批注、搜索结果和跳转、红绿灯（命令调用无错、居中在顶栏 center_y=23=顶栏中线、空闲时隐藏、鼠标移动恢复、面板打开时不隐藏、离开阅读器后恢复）。
- `app-hl` 16/16 ✅，`app-userdata` ✅（slice 2 行为未受影响）。
- Fixture：`bench/reader_fixtures.py` 在 bench 临时目录生成 `fixture-lighthouse.fb2`（3 章 + 脚注）和 `fixture-tiny.cbz`（3 页 PNG + ComicInfo），内容为自写，CC0；不写进 `data/`。

### 已知限制 / 后续

- PDF / CBZ 不能高亮、不能书内搜索（foliate-js 固定版式没有 overlay，PDF 分节没有文本文档），也没有滚动模式。界面上会说明。
- pdf.js 用 requestAnimationFrame 绘制页面：窗口被遮挡或在后台时首页会一直等到窗口可见才画出。bench 的长时间进程里 PDF 首页常卡满 15s 等待上限（真实使用窗口可见，不受影响）。**如果 bench 改成窗口放在屏幕外的后台模式，PDF 首页计时可能测不出来，需要复核。**
- pdf.js 需要 polyfill shim 才能在 macOS 15 WebKit 上运行；以后升级 pdf.js 时要重跑 `app-reader-adapter`。
- 红绿灯位置是全局窗口设置（书库、引导页的标题栏也跟着移到 y≈23，44px 标题栏里基本居中）。
- AI 解释、词典侧栏仍是演示数据。
- `node scripts/i18n.mjs --check` 会直接改写 en.json / zh-TW.json（删未用键）；本 slice 已还原，新键的英文在 `app/src/i18n/incoming/reader.en.json`。

## Slice 6 — 多语言（2026-12-22）

### 基础设施

- 语言注册表 `app/src/i18n/locales.js`：代码、本地名、Intl 标签、`<html lang>`、方向（ltr/rtl）、回退语言、字体栈。复数规则直接用 `Intl.PluralRules`，不手写。
- 语言文件按需加载（`import.meta.glob`，每种语言一个 chunk），启动只加载当前语言和它的回退语言。
- 回退链：当前语言 → en → 源字符串（简体中文）。繁体（zh-TW / zh-HK）直接回退到源字符串，文件里只存 OpenCC 改动过的键。
- 复数：`tn('{n} 本书', n)`；语言文件里写成 `{one, few, many, other…}` 对象，类别必须和 `Intl.PluralRules` 对该语言给出的完全一致（ar 六类，ru/uk/pl 四类，fr/es/it/pt-BR 三类，ja/ko/zh/vi/id 只有 other）。转换了 35 个计数字符串。
- 数字和日期统一走 `fmtNum` / `fmtDate`（Intl，跟随界面语言；ar 用 `ar-u-nu-latn` 拉丁数字）。阅读器、首页、笔记月份、书籍页、导入向导、状态栏、导出对话框、检查器已改。
- RTL：`<html dir>` 随语言切换；`base.css`、`palette.css` 和各页面 CSS 改成逻辑属性（`margin-inline-start`、`inset-inline-end`、`text-align:start` 等）。另外加了 `[dir=rtl]` 规则：开关滑块、方向图标镜像（返回/前进/侧栏/目录等）、macOS 红绿灯占位留在左侧、封面墙整体镜像、书名等用户数据用 `unicode-bidi:plaintext`（拉丁书名在 RTL 界面里从末尾截断，而不是开头）。
- CJK 字体：`<html lang>` 设为 ja / ko / zh-Hant / zh-HK，并按语言设置 `--ui` / `--serif` 字体栈。日语优先 Hiragino Sans / Yu Gothic，不会用中文字形显示汉字。
- 首次启动按 `navigator.languages` 选语言（zh-HK/zh-MO → 港繁，zh-TW/Hant → 台繁，pt → pt-BR，其余按基础语言匹配），匹配不到时用简体。之后以用户的选择为准。
- 设置 → 语言：未审校的语言在下拉框中标"草稿"，并在下方提示"翻译草稿（机器翻译 / 由简体自动转换），欢迎帮助改进"。

### 语言

| 语言 | 覆盖 | 状态 |
|---|---|---|
| 简体中文 | 源 | — |
| English | 1057/1057 | 人工（项目内维护） |
| 繁體中文（台灣）、繁體中文（香港） | 1057/1057 | OpenCC 自动转换（twp / hk 词汇），未审校 |
| 日本語、한국어、Deutsch、Français、Español、Português (Brasil)、Italiano、Nederlands、Polski、Русский、Українська、Türkçe、Tiếng Việt、Bahasa Indonesia、العربية | 各 1057/1057 | 机器翻译草稿（`_meta.status = draft-machine`, `reviewed:false`） |

**诚实说明**：15 种语言全部是机器草稿，没有经过母语者审校。用语一致性、语气、长度都只做了自动检查（占位符、复数类别、非空）。正式发布前每种语言都需要母语者过一遍。几个已知的取舍：ar 翻译把字符串里的箭头也镜像了（如"→ رجوع"）；ru/pl/uk/tr 里不走 `tn()` 的 `{n}` 字符串改写成了"标签：{n}"，以避开语法上的数格变化；搜索语法关键字（`tag:`、`rating:` 等）没有翻译。

### 工具

- `node scripts/i18n.mjs`：从源码提取键（`t('…')` / `tn('…')`），把 `src/i18n/incoming/*.en.json` 合并进 en.json，重新生成 zh-TW / zh-HK，清理不再使用的键，为每种语言写出 `src/i18n/missing/<lang>.json` 待翻译清单（全部翻完时删除），生成 `status.js`（供语言选择器显示"草稿"），并打印各语言覆盖率。
- `node scripts/i18n.mjs --check`：只读；en 缺键，或者 `tn` 键在 en 中不是复数对象时，返回非 0。
- `node scripts/i18n.mjs --apply <lang> <file>`：把翻译好的清单合并进语言文件。
- `node scripts/i18n-test.mjs`：检查每个语言文件：JSON 合法、已在注册表中、`_meta` 格式正确；占位符与源字符串完全一致；复数对象的类别与 `Intl.PluralRules` 一致（zero/one/two 可以不含 `{n}`）；没有空字符串。已加入 CI（Build Tauri app 之后）。

### 加一种语言

1. 在 `locales.js` 的 `LOCALES` 中加一行（代码、本地名、Intl 标签、方向、回退语言，需要时加字体栈）。
2. 新建 `src/i18n/<code>.json`，内容为 `{"_meta": {"status": "draft-machine", "reviewed": false}}`。
3. 运行 `node scripts/i18n.mjs`，得到 `src/i18n/missing/<code>.json`。清单的 `_note` 列出了这种语言需要的复数类别。
4. 翻译清单，运行 `node scripts/i18n.mjs --apply <code> 清单.json`。
5. 运行 `node scripts/i18n-test.mjs` 和 `node scripts/i18n.mjs`（确认 100%），然后在真实 app 中看一遍。母语者审校后，把 `_meta.reviewed` 改为 `true`。

### 验证

- `i18n-test.mjs`：19 个语言文件，1057 个键，0 错误 0 警告。`i18n.mjs --check` 通过。`vite build` 通过。
- 真实 app 截图（`bench/shots.py --i18n`，阿拉伯语，Public Domain Classics 书库）：侧栏、标题栏、书籍页、详情表、状态栏、首页、笔记页的镜像都正确。截图发现的问题：封面墙在 RTL 下被推出可视区、拉丁书名从开头截断、列表焦点条方向反了、设置页和命令面板截图为空白。前三个已用 CSS 修复。最后一个是截图环境的问题（后台窗口里 CSS 动画停在第 0 帧，内容透明度为 0），已在截图模式中关闭动画。**这些修复还没有重新截图确认；ja / de 截图也还没拍**（为了不在 William 屏幕上反复弹窗，统一留到最后一次后台截图）。

### 已知限制 / 后续

- `reader.css` 和旧的 `app.css` 还没有改成逻辑属性；阅读器在 RTL 下没有检查过（截图时阅读器场景超时，原因未查）。
- 分组视图的书堆用内联 `left` 偏移（`LibraryView.jsx` 由别的 slice 在改，这次没动）。
- 列表视图的列最小宽度合计约 880px，窄窗口打开检查器时最后几列会被裁掉。这个问题与语言无关，在 RTL 下更明显。
- `LibraryView` 的排序仍是 `localeCompare(…, 'zh')`，没有随界面语言变化。
- 演示用的中文内容（如笔记页空状态的示例引文、侧栏里的示例书单名）是数据，不是界面文字，所以没有翻译。
- **待 William 决定**：要不要上社区翻译平台。Weblate / Crowdin 对开源项目免费，当时仓库还是私有的（2026-12-23 起公开）。这是后续事项，现在没有定。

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
  - Calibre 书库里指向书库外的符号链接（书目录或封面）现在会被拒绝（William 2026-12-22 确认：保持拒绝）；
  - 书内外链不在 WebView 里打开；点链接弹出提示，带"在浏览器中打开"按钮（William 2026-12-22 决定），
    由 Rust `open_external` 交给系统浏览器，只允许 http/https/mailto。
- 机器高负载、窗口被遮挡时，语料里的 PDF 偶尔 15s 内画不出 canvas（很可能是 WebKit 遮挡检测暂停了计时器；合并后 bench 窗口已关闭遮挡检测，之后的批量运行未再出现）。6 次运行中出现过 2 次，有 CSP 和无 CSP 都出现过。
- 收尾批量运行（load ~17）中：
  - 热启动 p95 为 676ms，同批"索引延后"组 p50 406ms；
  - 封面墙一次运行里出现一帧 26s 的停顿（帧 p50/p95 仍为 17ms）。

  两者都属环境干扰（窗口被遮挡或负载），上面的 A/B 显示 CSP 本身没有开销。热启动仍需在安静的机器上复测。
- 正文索引接进 app 时也必须持有 `busy()`。
