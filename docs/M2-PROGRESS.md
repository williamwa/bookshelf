# M2 进度

## Slice 1 — 自有书库（2026-12-22）

范围：F-201（Bookshelf 自己的书库：新建、导入、废纸篓、撤销/重做），以及给 F-202/203/207/212 预留的 schema。参考机：M2 Pro / 32GB（同 M0）。本轮测量时机器被其他任务占满（load average 13–85，10 核），所有时间都偏慢、波动大。

### 待 William 确认的两项

- **D4 书库布局 —— 按文档推荐方案（a/c）实现，等待 D4 正式答复（implemented the recommendation pending D4）。**
  - 目录：`books/<短id> <书名开头>/`。短 id 取自 UUIDv7 随机部分的 8 位 base32。
  - 文件：`<书名> - <作者>.<扩展名>`；多位作者写成 `… - 第一作者 et al`。
  - 修改元数据**不会**重命名任何文件或目录。重命名只通过显式命令“整理文件名”（`tidy`）完成，并且可以撤销。
  - 路径各段都做规范化：
    - Unicode 统一为 NFC；
    - 替换非法字符和控制字符；
    - 处理 Windows 保留名（CON、PRN、AUX、NUL、COM1…、LPT1… 等）；
    - 去掉末尾的点和空格；
    - 每段不超过 80 个 UTF-16 单元，书库内相对路径总长不超过 200，同时有字节上限。
  - 每本书附一个 `metadata.opf`（Calibre 兼容的 OPF 2），日后可以凭它重建数据库。
  - D4 如果改选别的方案，只需改 `sanitize.rs` 里的 `book_dir` 和 `book_file_stem`；“整理文件名”会把已有的书批量迁到新命名。
- **N3：`synchronous=FULL`（保留）。** 测下来 FULL 比 NORMAL 慢约 15–25%（见下表），但仍然很快，所以不改。`bslib --normal` 和 `Options { durability: Normal }` 保留了 NORMAL 开关，方便以后复测。

### 书库布局与 schema（`crates/bs-library`）

```text
<root>/
  library.db                 SQLite（WAL，synchronous=FULL）
  books/<短id> <书名开头>/    <书名> - <作者>.epub …、cover.jpg、metadata.opf
  trash/<目录>/              被删除的书（数据库里是墓碑）
  cache/thumbs/              缩略图（可随时删除）
  .bookshelf/lock            单写者锁（打开期间一直持有）
  .bookshelf/staging/        进行中的导入（打开时清空）
```

- **Schema**（`schema.rs`，用 `PRAGMA user_version` 做迁移，每次迁移在一个事务里完成）：
  - 实体表：book、author、series、tag、identifier、file、cover、custom_field/custom_value（F-207 预留）、shelf/shelf_book（F-202/203 预留）、job/job_item、edit_log。
  - 可同步的实体都有 INTEGER rowid（用于 join）、`uuid`（UUIDv7）、`updated_at`（unix ms，日后可换成 ADR-0013 的 HLC，不需要改 schema）、`origin_device` 和 `deleted` 墓碑。
  - 关联表不带墓碑。关联有变化时更新所属书的 `updated_at`。
- **单写者**：`.bookshelf/lock` 用 `File::try_lock` 加锁。同一个书库再次打开会立即报错，不会等待。`peek_uuid` 以只读方式打开，用来给书库注册表生成 id，不需要拿锁。
- **崩溃安全（R-1）**：
  1. 每本书先在 `staging/` 里写完整：每个文件按“写 `.part` → fsync → rename”落盘，再写封面和 OPF，并放一个记有 uuid 的 `.import` 标记。
  2. 整个目录 rename 进 `books/`。
  3. 最后在同一个事务里提交书的行和 job_item。
  4. 打开书库时做恢复：删除数据库不认识的带标记目录，清空 staging，补完未完成的废纸篓移动，并恢复整理文件名中断时留下的改名。
  - 半导入的书永远不会出现在书库里。续传时，对应条目会重新做一遍。

### 导入

- **来源**：文件、文件夹（递归，跳过隐藏文件）、ZIP。
  - ZIP 里的电子书会被解出来，压缩包本身不入库。
  - 全是图片的 ZIP 按 CBZ 处理。
  - ZIP 有限制（S-2）：条目数 ≤10k，单个条目 ≤2GB，总计 ≤8GB，压缩比 ≤200，嵌套深度 ≤32。
- **复制**：
  - macOS 用 `clonefile`，Linux 用 `FICLONE`。克隆失败（跨卷等）时退回普通复制，复制同样走 `.part` + fsync。
  - 源文件只读打开，从不修改。
  - 每个文件都有 sha256：普通复制时边拷边算；克隆时复用规划阶段的哈希（以大小 + mtime 为键，源文件变了就重算）。
- **去重**：
  - 按 sha256 匹配书库里的已有书和废纸篓里的书，预览里会写明“与废纸篓中的《…》相同”。
  - 同一次选择里出现的重复文件也会识别出来。
- **元数据提取**（`extract.rs`）：
  - EPUB（OPF；多重角色 creator 只取作者，作者名做规范化；封面）。
  - PDF：信息字典和封面。在 app 里通过 hook 调用 bs-pdf（PDFium），像 id 一样的标题会被丢弃。
  - MOBI/AZW3：EXTH 和封面。
  - FB2：title-info 和封面。
  - TXT：从文件名提取。
  - CBZ：用第一张图当封面。
- **预览**（`preview`）：只读，不写任何东西。逐项列出新书、重复和无法导入的项，以及跳过的文件，并给出需要的空间和可用空间，标明能否克隆。用户可以逐项取消勾选（`create_import_job_skip`）。
- **作业**：
  - 计划持久化在 `job`/`job_item` 表里，导入并行进行（app 里用 clamp(ncpu, 2, 8) 个线程）。
  - 进度以 `import-progress` 事件发出，每 100ms 一次。大批导入时每 2 秒重建一次索引，让封面墙边导入边出现。
  - 支持取消。中断的作业下次打开时会出现在“继续导入”横幅里。

### 废纸篓、编辑、撤销/重做

- `trash`/`restore`：把目录移到 `trash/` 并写墓碑。移动中途崩溃时，下次打开会补完。`empty_trash` 永久删除，不可撤销，UI 会二次确认。
- `update_book(id, fields)`：支持的字段有 title、authors、series、tags、languages、identifiers、publisher、pubdate、description、rating。
  - 每次修改写一组 `edit_log`（修改前和修改后的值），然后重写该书的 `metadata.opf`。
  - 不会重命名任何东西（D4）。
- `undo`/`redo` 适用于编辑、移入废纸篓、恢复和整理文件名。撤销历史存在数据库里，重启后仍可撤销（e2e 已验证）。
- `tidy(ids?)`：按当前书名和作者重命名目录和文件。先在数据库里记下计划，再执行改名，所以中断后能恢复。

### App 集成

- 注册表新增 kind `bookshelf`，书库 id 为 `bs-<书库 uuid>`。`detect()` 能认出 Bookshelf 书库；`open_library` 复用 folder 分支，Bookshelf 书库没有 Calibre 挂载。
- 索引：`bs_calibre::builder` 用 `BookRec` 构建同一个 struct-of-arrays 的 `Library`，所以封面墙、搜索、书页、阅读器都直接可用。封面是书目录里的 `cover.jpg`。
- 阅读数据（userdata）以（书库 id, 书 uuid）为键，与 Calibre 书库的处理方式相同。
- 新命令都在 `app/src-tauri/src/bookshelf.rs`：`shelf_create`、`shelf_status`、`shelf_import_preview`/`start`/`resume`/`cancel`、`shelf_jobs`、`shelf_job_items`、`shelf_book`、`shelf_update`、`shelf_trash`/`restore`/`trash_list`/`trash_empty`、`shelf_undo`/`redo`/`history`、`shelf_tidy`。
- UI：
  - 导入面板接上了真实的预览、导入和进度，有“后台继续”和“取消导入”。
  - 拖放时传入完整路径。空书库页面的“选择文件夹”会打开系统选择器。
  - 书库切换菜单、设置页和首次启动向导里都有“新建 Bookshelf 书库”。
  - 当前书库是 Calibre 或普通文件夹时，导入会被拒绝，并给出“新建 Bookshelf 书库 / 切换到已有的”两个选项，之后用同一批文件重新打开导入。
  - 设置页加了“整理文件名”和“废纸篓”（全部恢复 / 清空）。

### 测试与测量

- `cargo test -p bs-library`：
  - 16 个单元测试：规范化（保留名、长度、NFC、末尾点）、OPF 往返、提取等。
  - `tests/library.rs` 有 5 个测试：
    - 合成 EPUB/PDF/FB2/TXT/ZIP/CBZ 的导入、去重和索引；
    - 废纸篓/恢复/撤销/重做/整理文件名；
    - 恢复流程（删除未提交的目录、补完移动）；
    - ZIP 限制；
    - 真实语料（21 本，0.33s）。
- **崩溃测试 `tests/crash.rs`（R-1）**：
  - 生成 320 本约 256KB 的 EPUB，循环运行 `bslib import`（每 3 轮改用 `resume`），在 30–430ms 内随机 SIGKILL。
  - 每次杀掉后都检查：`check` 通过；每个文件的 sha256 与数据库一致；没有重复的 sha；书数单调不减。
  - 最后续传并重新导入，必须正好 320 本，staging 为空。
  - 结果：
    - debug 24 轮，22 次杀在导入中途；
    - release 40 轮，24 次杀在中途；
    - 全部一致，没有丢书、坏文件或重复。
  - 断言要求至少 20 次杀在中途。
- **吞吐（bslib，release；1000 本生成的 EPUB，共 637MB；机器高负载）**：

| 配置 | 用时 | 本/秒 |
|---|---|---|
| FULL，1 线程 | 46.8s | 21 |
| FULL，4 线程 | 14.6–24.3s | 41–68 |
| NORMAL，4 线程 | 18.0s | 56 |
| FULL，8 线程 | 13.5s | 74 |
| NORMAL，8 线程 | 11.6s | 86 |
| FULL，4 线程，强制普通复制（`BS_NO_CLONE=1`） | 15.6s | 64 |

  - 规划阶段（扫描 + 哈希 + 提取）约 300–385ms。1000 本的索引构建约 11ms。
  - 克隆和普通复制差别不大：在这个规模上，瓶颈是 fsync 和封面处理，不是数据拷贝。
- **App 端到端**（`python3 -I bench/run.py --only app-library`，真实 app 进程，两个阶段）：
  - 第一阶段，按顺序检查：
    1. 在普通文件夹书库里导入被拒绝（`NOT_BOOKSHELF:folder`）。
    2. 新建并切换到 Bookshelf 书库。
    3. 预览语料：21 本新书，跳过 1 个没有电子书的 ZIP，用时 79ms。
    4. 取消勾选 1 本后导入，20 本用时 0.36s。
    5. 封面墙显示 20 本，`book_detail` 正常，cover:// 返回封面，每个文件都有 sha256。
    6. 改书名后能搜到新书名；撤销、重做都生效。
    7. 移入废纸篓后封面墙少一本；恢复后补回。
    8. 重新预览同一来源，已导入的全部标为重复。
    9. 导入 **1000 本生成的 EPUB：12.2s，81.7 本/秒**（规划 467ms），封面墙随后显示 1020 本。
  - 第二阶段（新进程，直接打开新书库）：1020 本都在，没有残留的待续传作业，撤销历史还在，阅读进度还在。
  - 两个阶段都通过。

### 已知限制 / 未做

- 只有 SVG 封面的 EPUB（例如 Standard Ebooks）目前不会生成封面。
- 一组文件里只要有一个是重复的，整组都按重复处理。还没有“把新格式合并进已有的书”。
- 索引里每本书只保留一个系列。
- PDF 封面在第一次显示时由封面协议按需渲染，写进书目录。
- 还不能从 `metadata.opf` 重建数据库（OPF 已经写好）。
- 导入面板上原来的演示选项（联网补全元数据、导入后删除源文件、加入书架）已移除。TXT 分章预览仍然是演示。
- 书的检查器（Inspector）里的编辑界面还没接到 `shelf_update`。命令和撤销/重做已经可用，目前只有设置页的“整理文件名”和“废纸篓”在用。

## Slice 4 — 智能书架与全文搜索（2026-12-22）

分支 `m2/shelves-fts`。F-207（书单 + 智能书架，P0）和 F-208（正文全文搜索，P1）。

### 完成了什么

- **查询语言**（`bs-calibre::query`）：在原有即时搜索语法上加了布尔运算和新字段，主搜索框和智能书架共用同一套。
  - 运算：`A B` / `A AND B` / `A OR B` / `NOT A` / `-A`，括号分组。运算符必须大写，所以 `war and peace` 仍然是三个词。
  - 原有字段照旧：`title:` `author:` `tag:` `series:` `publisher:` `isbn:` `format:` `rating:`、短语、`field:=精确`。
  - 新字段：
    - `rating:3..5`。
    - `lang:zh`（ISO 代码、英文名、中文名都行）。
    - 日期：`added:` / `pubdate:` / `modified:`，支持 `2024`、`2024-03`、`>=1990`、`1900..1950`、`<30d`（`d w m y`）、`today`。
    - `status:reading|want|done|unread|none`，读的是 app 的阅读数据。
    - `cover:false`，以及 `author|tag|series|publisher|format|isbn|lang|pubdate:true|false`（有没有值）。
  - 没有运算符、也没有新字段的查询，走原来的 `search_tiers` 路径，结果和速度都不变。
  - 解析出错时给中文错误（例如“缺少右括号”），前端会翻译。
- **书架存储**：
  - Bookshelf 书库：写在书库数据库里。`bs-library` 迁移 v2 单独成块，加 `position`、`builtin` 列和索引。
  - Calibre / 文件夹书库：写在 app 的 userdata 里（`shelves`、`shelf_books`、`shelves_seeded` 三张表）。书用 uuid（或 `id:<n>`）标识，Calibre 重新编号也不会丢。
  - 内置智能书架，每个书库建一次，可以改名、删除：
    - 最近添加：`added:<30d`
    - 在读：`status:reading`
    - 未读：`status:unread`
    - 无封面：`cover:false`
    - 缺少元数据：没有作者，或者作者是“未知”，或者没有标签也没有出版社
- **lib_window**：
  - 新增过滤 `shelf:<id>`。智能书架按查询过滤。
  - 书单可以按“书单顺序”排（排序 `list`），也可以按其他排序。和搜索框里的查询叠加使用。
  - 缓存键包含查询文本。用到 `status:` 时还包含阅读数据指纹，用到相对日期时加一个分钟桶。
- **侧栏**：
  - “书单”和“智能书架”两组，显示数量，标题旁的 + 用来新建。
  - 右键菜单：打开、重命名/编辑、上移/下移、删除。
  - 编辑对话框边输入边显示“匹配 N 本书”（`shelves_preview`，防抖 200ms）。查询有错时直接显示错误，并且不能保存。
- **加入书单**：
  - 从封面墙或列表拖书到侧栏的书单上，用的是指针事件。HTML5 拖放会被 Tauri 的文件拖放接管，所以没用它。
  - 右键“加入书单…”、⌘L、命令面板都会弹出书单菜单，菜单里有“新建书单…”。
  - 在书单里：右键可以“从书单移除”。按“书单顺序”排、且没有搜索时，可以拖动调整顺序。
  - 命令“保存当前搜索为智能书架”已经接通。
- **全文索引**（`bs-search::content`，tantivy + jieba）：
  - 格式：EPUB 按 spine 分节；TXT（UTF-8/UTF-16）；HTML；FB2；PDF 通过 bs-pdf（PDFium）按页取文字。
  - 正文切成最多约 4KB 的块入索引，命中结果知道自己在哪一节/哪一页。
  - 只在用户点“建立全文索引”时才建。建立过程：
    - 在后台线程跑，持有 `hardening::busy()`。
    - 用 2–3 个提取线程，界面不卡。
    - 每 250ms 发一次 `fts-progress` 事件，可以取消；取消时已经完成的部分会提交。
  - 增量更新：manifest 记录每本书的 格式|路径|大小|修改时间，只处理新增、改动和删除的书。
  - 存放位置：Bookshelf 书库在 `<书库>/cache/fts`，其他书库在 `<数据目录>/fts/<书库 id>`。可以一键删除。
- **“全文搜索”页面**：
  - 入口：侧栏，或者搜索没有结果时点“在全文中搜索”。
  - 页面上：
    - 索引状态：已索引多少本、大小、无法读取的书数。
    - 建立/更新/停止/删除按钮和进度条。
    - 结果按书列出，每本书最多 3 个片段，命中词高亮，分页加载。
  - 点片段打开阅读器：
    - EPUB/PDF：跳到对应的节或页，在这一节里搜索命中文字并选中。这次跳转不会被记成阅读进度。
    - 其他格式：只打开书。

### 测试

- `cargo test -p bs-calibre -p bs-library -p bs-search`：全部通过。
  - 查询解析和求值（含合成书库上的智能书架）：9 个。
  - 书架（书单增删排序、智能书架、内置书架、迁移）：4 个。
  - 全文：7 个，包括中英文索引和查询、jieba 分词、片段高亮、增量重建、取消、删除。
- `app/src-tauri` 的 `cargo test`：9 个通过（新增一个 userdata 书架表的测试）。`cargo clippy` 在 app 源码上没有警告。
- 前端：`pnpm build` 通过；`node scripts/i18n.mjs --check` 和 `node scripts/i18n-test.mjs` 都是 0 错误。新增界面文字的英文在 `app/src/i18n/incoming/shelves.en.json`。

### 实测（合成数据，本机）

`cargo run --release -p bs-search --bin ftsbench -- --n 1000 --kb 150 --zh 0.5 --threads 4`

测试数据：1000 本生成的 EPUB，每本约 150KB 正文，一半中文，每本 12 节；EPUB 总共 58.4MB。

| 项目 | 结果 |
|---|---|
| 从零建立索引 | **9.0s**，48000 块，正文 156.5MB |
| 索引大小 | **141.8MB**（约为 EPUB 总大小的 2.4 倍，正文的 0.9 倍） |
| 增量更新（改 10 本、加 5 本、删 5 本） | 4.0s，大部分时间花在提交和合并段 |
| 没有变化时的更新 | 2.9ms |
| 查询 p50 / p95 / 最大，17 个查询各跑多次 | **32ms / 93ms / 143ms** |
| 很常见的词（“我们”命中 531 本、2.5 万块；“the”） | p95 137ms / 84ms |
| 罕见词 / 短语 | < 2ms |

埋进去的英文、中文短语都在预期的书里找到了。

App 冒烟基准（`python3 -I bench/run.py --profile smoke --only app-search,app-library,app-startup`，不显示窗口，2000 本生成书库）：

- 冷启动/热启动到首屏封面：357ms，通过（目标 ≤1.0s / ≤0.4s）。
- 即时搜索，从按键到绘制完成 p95：28ms，通过（目标 ≤30ms）。
- 启动路径上没有加载 PDFium：通过。
- `app-library` 这一步因为本机没有 `data/corpus` 被跳过。

### 已知限制 / 未做

- GBK 等非 UTF 编码的 TXT 不支持（没有做编码探测），会记为“无法读取”。
- TXT/HTML/FB2 的命中只能打开书，不能定位到命中位置。
- EPUB 跳转时，阅读器在那一节里搜索的是片段里第一个高亮词。如果分词结果和原文的写法不一样，会只停在这一节的开头。
- 侧栏里的书架顺序只能用右键“上移/下移”调整，不能拖动。
- 书单只能放当前书库里的书。Calibre 书库里的书被删除后，它在书单里的记录会留着，但不会显示。
- 用到相对日期的智能书架，缓存按分钟刷新；侧栏里的数量在书库或书架变化时才重新计算。
