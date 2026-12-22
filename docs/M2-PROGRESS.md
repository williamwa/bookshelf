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

## Slice 3 — Calibre 迁移（F-202，2026-12-22）

分支 `m2/migrate`。把一个 Calibre 书库完整迁移进 Bookshelf 书库。Calibre 书库只读取，从不写入。迁移可以反复运行：没变的书跳过，变了的书更新，Calibre 里删掉的书只在报告里列出，不会删除。

### 待 William 确认

1. **冲突策略**：一本书在 Calibre 里改过，同时在 Bookshelf 里也改过（`book.modified_at > migrated_at`），或者已经移进废纸篓。这种情况下**保留 Bookshelf 的版本**，报告里记一条“冲突”。另一种做法是让 Calibre 覆盖，或者逐本询问。
2. **组合列**（composite，`{title} / {authors}` 这种模板列）**不迁移**，报告里列为跳过。它们是由其他字段计算出来的，智能书架或显示模板以后可以重新实现。
3. **保存的搜索和虚拟书库**会变成智能书架（`shelf.kind='smart'`），`shelf.query` 里**原样保存 Calibre 的查询语法**，另外在 `calibre_shelf` 里留一份来源记录。F-207（智能书架）需要能解析或转换 Calibre 语法。这一点要和那边的负责人对齐。
4. **schema v2**（3 张新表）是一个独立的追加块，coordinator 合并时可以重新编号。
5. 一本书在 Calibre 里删掉了某个格式时，Bookshelf 这边**保留**那个文件（只增不删）。
6. Calibre 书签只有 CFI，没有页内顺序，所以迁移过来时 `pos = 0`。

### 设计（`crates/bs-library/src/migrate.rs`）

- **读取来源**：
  - 用 `bs_calibre::attach` 只读打开。WAL 模式或被 Calibre 占用时，读取快照，快照放在目标书库的 `.bookshelf/migrate/` 下。
  - 一次性批量读取以下内容：书、作者（含 sort 和 link）、系列、标签、语言、出版社、评分、标识符、简介、出版日期、`timestamp`/`last_modified`、全部格式、封面、自定义列（普通列和规范化列，以及系列列的 extra）、`annotations`、`last_read_positions`、prefs 里的 `saved_searches` 和 `virtual_libraries`。
- **身份**：
  - 新书沿用 Calibre 的 `uuid`。如果 uuid 已被占用，或者目录重名，就换一个新 id。
  - `calibre_source(book_id, library_uuid, calibre_id, calibre_uuid, last_modified, migrated_at)` 是增量运行的依据，键是（Calibre 书库 uuid，书 uuid）。
- **作业**：
  - 复用导入的 `job`/`job_item` 机制，kind 为 `migrate`。规划阶段把每本书分类为 new / update / unchanged / conflict。unchanged 和 conflict 直接标成 skipped。
  - 新书走和导入相同的暂存协议：`staging/<uuid>`，fsync，`.import` 标记，rename，然后一个事务提交。
  - 更新：先原子替换内容变了的文件，再在一个事务里写元数据。
  - 被杀掉以后，`recover()` 清理半成品。再次对同一个来源运行时，会接着未完成的作业继续。
- **字段**：
  - 标准元数据全部迁移，包括作者 sort/link、`title_sort`、系列序号、出版日期（Calibre 的“未定义”年份 101 会变成空）。
  - 自定义列写进 `custom_field`/`custom_value`，类型对应如下：text / comments / series / enumeration / int / float / rating / bool / datetime。多值列和系列序号也保留。
  - 字段 key 就是 Calibre 的 label，重名时加 `_2`。
- **阅读数据**：
  - Calibre 阅读器的高亮、书签和最后阅读位置先进入 `calibre_annotation`。EPUB CFI 会换算成 foliate 的 `epubcfi(/6/N!…)` 格式。
  - App 在作业结束后把它们写进 `userdata.db`，键为（`bs-<书库 uuid>`，书 uuid）。已有的数据优先：同 id 的标注保留不动，只有还没有阅读进度时才写入。
  - App 原来为这个 Calibre 书库保存的阅读数据也会复制到新的键（`userdata::copy_book`）。
  - 非 EPUB 格式的 Calibre 标注无法映射，计入“跳过”。
- **报告**：
  - `MigrateReport` 以 JSON 输出，`summary()` 输出中文文字版。两者同时写到 `.bookshelf/reports/migrate-<job>.{json,txt}`。
  - 内容包括：新增 / 更新 / 未变 / 冲突 / 失败 / 已删除（逐本列出）、文件、封面、自定义列逐列状态、书架、标注计数、跳过项和警告。
  - 字段覆盖率验证器（`verify_migration`）重新读取来源，逐本、逐字段比对目标库，包括每个自定义列和每个格式文件的大小，给出总体覆盖率和每个字段的覆盖率，以及不一致的样本。

### CLI 与 App

- `bslib migrate <calibre_dir> <target_dir> [--report out.json] [--threads N] [--dry-run] [--verbose] [--quiet]`：
  - 目标目录还不是书库时，先新建一个。
  - 有未完成的作业就续传。
  - stderr 输出中文摘要，stdout 输出一行 JSON。
- App 命令：`shelf_migrate_preview`、`shelf_migrate_start`、`shelf_migrate_report`（见 `app/src-tauri/src/migrate.rs`）。
  - 进度复用 `import-progress` 事件，结束时发 `migrate-done`，附带报告。
  - 暂停用 `shelf_import_cancel(job)`。
- UI（`MigratePanel.jsx`）：选择 Calibre 书库 → 预览 → 进度 → 报告（概览加完整文字报告）。入口有三处：
  - 导入面板里的“从 Calibre 迁移…”；
  - 当前是 Calibre 书库时，只读提示页上的“迁移到 Bookshelf 书库…”（会先新建或选择一个 Bookshelf 书库）；
  - 书库切换菜单。
- 英文文案在 `app/src/i18n/incoming/migrate.en.json`。

### 测试与测量

- `cargo test -p bs-library --test migrate`，3 个测试全部通过（debug 约 100s）：
  - `full_rerun_update_conflict_readonly`（300 本）：
    - 首次迁移覆盖率 100%：20 个自定义字段，组合列被跳过，8 个智能书架，标注和 uuid 都保留；
    - 再跑一次全部是 unchanged；
    - 在 Calibre 里改 2 本（元数据加评分；替换 EPUB）后都正确更新；
    - 两边都改过的 1 本记为冲突，并保留了 Bookshelf 的修改；
    - Calibre 删除的 1 本只在报告中列出；
    - 来源目录树（每个文件和目录的大小、mtime、sha256）前后完全一致。
  - `coverage_5k`：5000 本，覆盖率 **100%**（102,638/102,638 个字段值）。
  - `kill_during_migration`（400 本）：迁移中途 SIGKILL 10 次后续跑，结果覆盖率 100%，再跑全部 unchanged，staging 为空，来源未变。
- 另有单元测试：时间戳解析、CFI 换算、`userdata::copy_book`。
- **Release 用时**（M2 Pro，`bslib migrate --threads 8`，FULL 同步；合成书库，文件为复制的小 EPUB/PDF）：

| 书库 | 首次迁移 | 报告和验证 | 再跑一次（全部未变） |
|---|---|---|---|
| 5,000 本（184MB） | 63–67s（约 75–80 本/秒） | 0.4s | 0.4s |
| 20,000 本（729MB） | 340–478s（约 42–59 本/秒） | 8.6–12.7s | 4.3s |

  - 瓶颈是 fsync 和 IO，和导入的基线（41–86 本/秒）一致。峰值 RSS：5k 时 54MB，20k 时 154MB。
- **App 端到端**（`python3 -I bench/run.py --profile smoke --only app-library`，真实 app 进程、不可见窗口）：
  - 新增了 `migrate` 阶段，它不需要语料。
  - 用 500 本合成 Calibre 书库（无书文件）测试。
  - 依次检查：Calibre 书库作为当前书库时拒绝写入 → 新建 Bookshelf 书库 → 预览（500 本新书，21 个自定义列，5 个保存的搜索，3 个虚拟书库）→ 迁移 5.8s（86 本/秒，覆盖率 100%，8 个书架）→ 封面墙显示 500 本 → 再跑 60ms，全部 unchanged。
  - 7 项检查全部通过。
  - 本机没有 `data/corpus`，所以导入阶段被跳过。

### 已知限制 / 未做

- 20k 本时速度低于线性（每本的平均耗时比 5k 高），两次测量差异也大（340s 对 478s）。怀疑原因是 `books/` 目录很大时 fsync 变慢，以及 WAL 增长。还没有定位。
- Calibre 的 `annotations` 里非 EPUB 格式（PDF 等）的标注不迁移，只计数。
- 合并进一个已有书库时，不会和已有的书做内容去重：同一本书如果已经导入过，迁移后会出现两份。
- 报告界面最多显示 50 条跳过或警告、30 条不一致。完整内容在 `.bookshelf/reports/`。
