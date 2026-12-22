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

## Slice 2 — 元数据编辑（F-203，2026-12-22）

分支 `m2/edit-ui`。Slice 1 最后一条限制（检查器编辑未接通）已解决。

### 做了什么

- **单本编辑**（检查器，只对 Bookshelf 书库开放）：
  - 进入方式：F2、⌘E、双击书名、右键“编辑”。
  - 可编辑字段：书名、排序书名、作者（`&` 或换行分隔）、作者排序、系列 + 序号、标签、出版社、出版日期、语言、评分、标识符、简介、封面（从文件替换）。
  - 校验在本地完成：书名不能为空；序号必须是数字；日期接受 `2024`、`2024-3`、`2024年3月5日` 等写法，统一成 YYYY-MM-DD；评分 0–5 星；标识符的 scheme 不能重复，ISBN 要通过校验位检查。
  - 只把改动的字段发给 Rust。排序字段只有在用户改过时才发送，否则由 Rust 推导。
  - 简介：如果 HTML 只含 p/div/br，就按纯文本编辑，否则直接编辑 HTML。
  - 快捷键：Enter 保存（简介框里是 ⌘Enter），⌘S 保存，Esc 取消。输入法组字时不触发。
  - 字段和封面一起保存，算一个撤销步骤。保存后弹出带“撤销”按钮的提示。
- **快速操作**：
  - 检查器里点星星直接打分。在书库里按 1–5 / 0 给选中的书打分。
- **批量编辑**（多选时出现在检查器里）：
  - 标签：点 × 移除，“+” 追加；也可以直接设置。
  - 作者、出版社、语言、评分、系列：留空表示不改。
  - 系列序号按选择顺序自动递增，起始值可设（默认 1）。
  - 由 Rust 的 `Library::batch_edit` 在一个事务里完成：要么全部生效，要么全部不生效。整批是一个撤销步骤。
- **撤销 / 重做**：
  - 入口：⌘Z、⇧⌘Z，命令面板里的“撤销 / 重做 <描述>”，以及操作提示上的“撤销”按钮。
  - 数据来自 `edit_log`。
  - 提示上的“撤销”只在该组仍是最新一步时生效，否则提示用 ⌘Z 逐步撤销。
  - 修复：撤销之后再做新操作时，组号会被复用，旧提示上的“撤销”可能撤掉另一项修改。现在组号只增不减，并加了回归测试。
- **废纸篓**：
  - 移入：右键“删除”或 Delete / Backspace。会移到废纸篓，可以撤销。
  - 侧栏新增“废纸篓”视图（只对 Bookshelf 书库显示）：列出书名、作者、格式、大小、删除时间；可恢复所选、全部恢复或单本恢复。
  - “清空废纸篓”会先弹出原生确认框。
- **只读书库**：Calibre 和文件夹书库没有编辑按钮，检查器底部会说明原因（例如 Calibre 书库要等迁移后才能编辑）。
- **Rust / Tauri**：
  - bs-library 新增 `batch_edit`、`update_book_cover` / `set_cover`（封面按内容寻址存储，可撤销）、`trash_entries`，以及在清空废纸篓和恢复时运行的 `gc_cover_blobs`。
  - Tauri 新增 `shelf_edit`（字段 + 可选封面文件，≤40MB）和 `shelf_batch` 两个命令；`shelf_trash_list` 返回更丰富的条目。
- **一处既有 bug 已修**：tauri-plugin-dialog 会把 `window.confirm` 换成异步版本，导致设置页的“清空废纸篓”不经确认直接删除。现在改用 `askConfirm`（plugin-dialog 的 `ask`），并在 capability 里加了 `dialog:allow-message`。
- **i18n**：新增的英文文案放在 `app/src/i18n/incoming/edit-ui.en.json`。

### 测试与测量

- `cargo test -p bs-library`：16 个单元测试、1 个崩溃测试、6 个集成测试，全部通过。新增 `batch_edit_cover_restore_undo`，覆盖批量原子性、整批撤销、封面撤销、恢复和 GC，并断言组号不复用。
- app crate `cargo test`：8 个通过。`node app/scripts/edit-test.mjs`（编辑模型）：8 个通过。`node app/scripts/i18n-test.mjs`：0 个错误。`vite build` 正常。
- `bench/run.py --profile smoke --only app-library,app-startup`（不显示窗口，全部通过）：
  - libProbe 新增的检查：
    - 批量修改 3 本（出版社、追加标签、系列 1..3）生效，用时 11ms。
    - 整批是一个撤销组，撤销后全部还原。
    - `shelf_edit` 同时改书名和换封面，用时 13ms，撤销时两者一起还原。
    - 含不存在 id 的批量操作被整体拒绝。
  - 1000 本导入用时 14.6s（68.6 本/秒）。热启动 p95 为 379ms。

### 已知限制 / 未做

- 界面没有在窗口里目测过（开发期不允许打开窗口）。逻辑由 libProbe 和单元测试覆盖，布局和样式需要人工看一眼。
- 原生菜单栏里没有“撤销 / 重做”条目，目前只有快捷键、命令面板和提示按钮。没加是为了不改动 `main.rs` 的菜单。
- 选了新封面后只显示文件名，没有预览。
- 作者排序只能按书设置，不能单独编辑每位作者的排序名。
- 改书名时，自定义的排序书名会被重新推导，除非同时改了它。
- 如果在封面文件写入之后、事务提交之前崩溃，会留下一个孤立的封面文件，下次 GC 时清理。
- 删掉旧的占位文案后，i18n 检查报告 160 条“未使用的 key”警告，需要在下次整理语言文件时清掉。
