# M2 进度

> 本文写于改名之前：文中的 Bookshelf 就是现在的 Shelfmere（书屿），2026-12-23 改名。

## 集成总结（2026-12-22，分支 `m2/integrate`，PR #7）

七个切片全部合进 `m2/integrate`：自有书库、元数据编辑（F-203）、Calibre 迁移（F-202）、智能书架与全文搜索（F-207/F-208）、待整理/清理/合并/联网补全（F-213/F-205/F-206/F-204）、TXT/搜索转换/体检（F-209/F-212）、活动中心/更新/崩溃（F-210/F-211）。

合并时的取舍：
- 封面有两种 edit_log 操作：编辑器的 `cover`（blob）和合并/联网补全的 `cover_file`（文件）。两者都能撤销/重做；以后统一成一种。
- `merge.rs` 的 `set_cover` 改名为 `set_cover_file`，避免和编辑器的同名函数冲突。
- 撤销组 id 永不复用（edit-ui 的修复）保留。
- 菜单和设置里统一用"废纸篓"。

验证：
- `cargo test --release --workspace` 全部通过。
- 完整隐形 smoke bench（`20261222-223232`）全部通过：
  - 热启动 351 ms，搜索 p95 29 ms，EPUB 打开 295 ms，PDF 首页 146 ms；
  - CSP 15/15 + 21/21；
  - 书库导入 / 校验 / 迁移 共 39 项检查无失败。
- i18n：1552 键，17 种语言 100%（15 种为机器初稿，待母语审校），i18n-test 0 错误。
- 视觉检查：`bench/shots.py --m2`（隐形截图，12 个场景 × 中/英）。修了以下问题：
  - 长标签胶囊互相重叠；
  - 按钮文字被拆行（全局 `.btn` 改为 `white-space: nowrap`，检查器按钮行允许换行）；
  - 批量编辑评分重复显示两行星。

M2 后续（不阻塞合并）：
- ~~TXT 章节规则按书记录版本~~（已做，M3 `m3/lib-cleanup`，见下）；
- ~~统一两种封面操作~~（已做，M3 `m3/lib-cleanup`，见下）；
- ~~原生菜单加撤销/重做~~（已做，M3 PR #10）；
- ~~编辑表单里预览封面~~（已做，M3 `m3/lib-cleanup`，见下）；
- ~~打不开的书库在 App 里提供"从 metadata.opf 恢复"~~ 已完成（m3/restore-dedupe）：library.db 丢失、为空或读不出时打开报 `E:DB_UNREADABLE`，App 提示重建；重建作为后台任务（活动中心 `restore`，按书文件夹显示进度），旧库移到 `.bookshelf/backup/library-<ts>.db`，结束后列出恢复数和跳过的文件夹及原因（`no_book_file` / `half_imported`）；设置 › 维护里的"重建…"也走同一流程；
- 2 万本迁移耗时波动（340–478 s）；
- ~~非 EPUB 的 Calibre 批注~~ 已完成（m3/calibre-annots），见下；
- ~~迁移时与已有书去重~~ 已完成（m3/restore-dedupe）：新书按 uuid → ISBN → 书名 + 作者（`cleanup::DupIndex`，只用确定规则，不用模糊匹配）与书库里已有的书比对，默认跳过并在报告里列出对应的书，字段核对不把它们算作缺失；预览里可勾选"仍然导入重复的书"（CLI `--import-duplicates`）；
- ~~迁移时找出 Calibre 书库内部的重复~~ 已完成（m3/calibre-self-dups）：同一个 Calibre 书库里 ISBN 相同、或书名 + 作者相同的记录（`cleanup::DupIndex::groups`，规则同上，按 ISBN / 书名键哈希分桶并查集，线性，2 万本几十毫秒）照常全部导入、不合并不跳过（有人有意保留不同版本），在预览和报告里按组列出（书名、Calibre id、格式、原因），文本报告有一行计数；`tools/synth-library` 默认把最后 count/1000 本做成前面某本的重复（`--self-dups`，独立随机种子，其余书不变）；
- 豆瓣来源；
- ~~Rust 端任务错误信息仍是中文~~（已做，M3 PR #11 / #13 错误码本地化）。

M3 `m3/lib-cleanup` 完成的三项：
- **封面只剩一种操作 `cover`。** 编辑器、合并、联网补全、"从文件设封面"都走 `merge::cover_change`：状态 `{"blob": sha256|null, "row": {w,h,source}|null}`，图片按内容存在 `.bookshelf/covers/<sha>.jpg`，撤销/重做只有一条路径（`merge::replay_cover`，文件在提交后由 `merge::finish` 写）。旧的 `cover_file` 行（`{"file": 快照, "row": bool, …}`）不迁移，由 `merge::cover_state` 读成同一形式，照常撤销/重做。顺带修了一个 bug：打开书库时的封面 GC 只认 `cover` 行，会删掉 `cover_file` 行引用的快照，之后撤销合并/联网封面就失败；现在两种行都保留，快照真丢了也只保留当前封面而不让撤销中途报错。封面没变时不再记一行。
- **TXT 分章规则版本。** `bs_text::chapters::RULES_VERSION`（现为 1；改动可能移动章节边界时必须加 1）和 `OLDEST_RULES`；`chapters::split_with` / `Book::open_with` 按指定版本分章，版本不认识就用当前规则。阅读器第一次把某本 TXT 转成 EPUB 时，在 `userdata.db` 的 `txt_split(lib, book, version, rule, at)` 记下版本和规则（`auto`，给以后的用户自选规则留位置），以后一直按这个版本切分，CFI 不会因为规则更新而失效。书的详情里 TXT 格式行在版本落后时显示"用旧版分章规则切分 · 重新分章"；重新分章（`txt_resplit`）改记为当前版本并清掉转换缓存。全文索引仍用当前规则。
- **编辑表单预览封面。** 之前选了新封面只显示文件名；现在 `shelf_cover_preview` 按书库会存的样子（同样的格式检查）缩小后返回 data URL，表单里直接替换封面缩略图，"撤回"恢复原封面。不支持的图片选的时候就报错。

M3 `m3/calibre-annots`：非 EPUB 的 Calibre 批注。
- **位置只信 EPUB/KEPUB。** Calibre 阅读器显示 PDF、MOBI/AZW3、FB2、CBZ 等格式时，看的是它自己转换出的副本（PDF 用 pdftohtml，其余走转换流水线），`annotations.annot_data` 里的 `spine_index` 和 `start_cfi`/`end_cfi` 指向那份副本：spine、元素结构、页码都和 foliate / pdf.js 打开的原文件不同。所以这些位置一律不换算，不按文字或比例去猜。
- **高亮 → 无位置的笔记。** 非 EPUB 的高亮（以及 CFI 读不出来的 EPUB 高亮）照常导入：文字、批注、颜色、章节名（`toc_family_titles` 最后一级）、时间都保留，`cfi = ""`，id 为 `calibre-<Calibre uuid>`（没有 uuid 时用内容哈希），`extra = {source: "calibre", format, calibre_uuid}`，不带 `extra.index`，阅读器不会去画它。存法和 Kobo 没能定位的高亮相同：出现在笔记页和导出里，只是不能跳转。`pos` 只按 Calibre 副本的 spine 顺序排序，不代表位置。既没有文字也没有批注的高亮跳过（`E:CAL_HL_EMPTY`）。
- **书签和阅读位置跳过。** 它们只有位置，位置对不上就没有内容可导入：非 EPUB 的书签记 `E:CAL_BOOKMARK_UNMAPPED`，阅读位置记 `E:CAL_POSITION_UNMAPPED`（PDF 的 `pos_frac` 是副本的比例，也不拿来用）。原来英文的跳过原因也改成了错误码（`E:CAL_BOOKMARK_UNREADABLE`、`E:CAL_POSITION_UNREADABLE`、`E:CAL_ANN_TYPE`），界面按当前语言显示。
- **报告。** `AnnCounts` 新增 `imported`（高亮 + 书签）、`located`（有 CFI）、`unlocated`（无 CFI）；文字报告多一行 `annotations imported: N (L located, U without a position …)`，迁移面板的概览和完整报告在有无位置标注时也显示这一行。
- **阅读器修补。** 以前在阅读器里改一条无位置高亮（Kobo）的颜色或批注时，`cfi` 会被写成 id，变成一个假位置；现在 `cfi` 原样保留，点无位置的高亮也不再尝试跳转。
- 测试：`crates/bs-library/tests/migrate.rs::non_epub_annotations_unlocated`（EPUB 高亮 + PDF 高亮带批注 + 空 PDF 高亮 + 已删除的 PDF 高亮 + PDF 书签 + AZW3 高亮 + AZW3 书签 + EPUB 书签 + AZW3 阅读位置 → 导入 4、有位置 2、无位置 2、跳过 4，逐项核对内容和原因码，重跑不重复）；`migrate::tests::cfis` 覆盖映射规则；app 端 `migrate::tests::unlocated_calibre_highlights_become_notes` 把映射结果写进 userdata，核对笔记列表和重复合并。`tools/synth-library` 给约 3% 有非 EPUB 文件的书生成该格式的高亮、书签和阅读位置（独立随机数，原有数据不变），`full_rerun_update_conflict_readonly` 检查生成的 PDF 高亮以无位置方式导入。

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
  - M3 `m3/import-perf`：和迁移一样，每个工作线程一次处理 16 本（`NEW_BATCH`）。第 1、2 步里的 fsync 在 macOS 上用普通 `fsync`（`fsx::deferred`），16 本都 rename 进 `books/` 之后做一次 `fsx::barrier`（对 `books/` 做 `F_FULLFSYNC`，并发线程共享），然后每本各自做第 3 步的事务。所以每本书提交前，它的全部文件、封面、OPF、标记和 rename 都已落到稳定存储；第 4 步的恢复不变。Linux 上 `fsync` 本来就会刷盘，只是对 `books/` 的目录 fsync 从每本一次变成每 16 本一次（仍在提交之前）。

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
- **M3 `m3/import-perf` 重新测量**（2026-12-23，同一台机器，空闲：测量前确认没有 cargo/rustc/bookshelf-app 在跑；磁盘 97% 满、剩约 14GB）。来源：`synth-library --count 3000 --link-mode copy --files <迁移测试的 6 个小 EPUB + 1 个 PDF>`，再用脚本把每个 EPUB 重写成内容唯一的小 EPUB（不同书名，带该文件夹 cover.jpg 作为封面），PDF 末尾追加一行使其唯一。共 2854 本、2982 个文件、165MB，2297 本有封面。`bslib import`，同卷（克隆），每次新建书库：

| 2854 本，`run_s` | 8 线程（app 用的数） | 4 线程（CLI 默认） |
|---|---|---|
| 修改前（origin/main） | 38.4s（38.0 / 41.5 / 38.4；74 本/秒） | 44.0s（44.9 / 43.8 / 44.0；65 本/秒） |
| 只做批量屏障 | 4.2s（4.20 / 4.24 / 4.16） | 4.0s（4.12 / 3.94 / 3.98） |
| 最终（批量屏障 + 取 id 不扫 `books/`） | 3.5s（3.51 / 3.51 / 3.77；约 810 本/秒） | 3.2s（3.05 / 3.29 / 3.16；约 900 本/秒） |

  - 规划阶段（扫描 + 哈希）不变，340–530ms。`BS_NO_DEFER_SYNC=1` 时 36.0s，与修改前相同。峰值 RSS 不变（约 26MB）。
  - 分阶段耗时（`BS_MIGRATE_PROFILE=1`，导入结束时在 stderr 打印 `import-profile`；8 线程时间加总，线程·秒）。只做批量屏障时：取 id 9.7，等数据库锁 7.3，复制 1.4，封面写入 1.6，OPF 1.4，标记 1.2，数据库事务 1.4，屏障 1.0（177 次真正刷盘）。取 id 用的 `fresh_id` 每本都要列一遍 `books/`（O(n)，书越多越慢），而且是在持有数据库锁时列的，所以等锁时间也被拖长。
  - 第二处改动：导入时的新 id 只查数据库（`fresh_id_db`），不再扫 `books/`，做法与迁移的 `identity_for` 相同；只有目标目录正好已存在时，才退回会扫描的 `fresh_id`。之后取 id 0.8，等锁 2.6。
  - 8 线程比 4 线程略慢：剩下的主要是 APFS 元数据操作（create/rename）的争用。
  - 书的 id 顺序变了：一批里的书按扫描顺序依次提交，以前是线程交错提交。`tests/library.rs::batch_edit_cover_restore_undo` 原来靠 id 顺序选到有作者的书，现在改成明确只选有作者的书（选到的还是原来那 4 本）。
  - 崩溃测试：`BS_CRASH_LOOPS=40` 通过（导入快了很多，320 本时 40 次里只有约 6 次杀在中途）。另外临时改成 3000 本、5–505ms 内随机杀，跑 40 轮：28 次杀在中途，其中约 16 次杀在写书阶段（书数按 16 的倍数增长），每次检查都一致，最终 3000 本，staging 为空。这个临时改动没有提交。
- **M3 `m3/import-followups`**（2026-12-23）：
  - 崩溃测试改成按实测时长选杀的时机：`tests/crash.rs::kill_during_import` 先完整导入一次（再重导一次，全是重复）测出总时长和每本用时，之后每次在“启动/规划 + 剩余书数（最多一半）× 每本用时”内均匀随机杀；书库满了就做完收尾检查，换一个新书库继续（epoch）。`tests/migrate.rs::kill_during_migration` 同样先测一次完整迁移，偶数次照旧在第 n 本完成后杀，奇数次按时长随机杀（窗口最多四分之一），满了也换新目标。两个测试都断言至少一半的杀发生在运行中、至少三分之一留下部分填充的书库。本机：导入 24 次里 20–24 次杀在中途（修改前 6/24），迁移 10/10；`BS_CRASH_LOOPS=40` 时 40/40 和 40/40。用时（release，各 3 次）：导入测试 4.9–5.2s → 4.2–4.8s，迁移测试 2.3–2.7s → 3.5–4.4s（多了一次校准迁移和一次换书库的收尾检查）。
  - 线程数：3000 本（6 个约 260KB、带封面的 EPUB 经 `gen-corpus` 生成；迁移用 `synth-library --count 3000 --link-mode clone`），每次新建书库，轮流跑 2/4/6/8 线程各 3 次，测前确认没有 cargo/rustc/bookshelf 进程：

| 墙钟时间 | 2 线程 | 4 线程 | 6 线程 | 8 线程 |
|---|---|---|---|---|
| `bslib import` | 3.82 / 4.83 / 3.91 | **3.30 / 3.70 / 3.51** | 4.08 / 3.94 / 3.78 | 4.20 / 4.16 / 4.23 |
| `bslib migrate` | 4.62 / 5.77 / 4.31 | **3.71 / 3.56 / 3.61** | 3.72 / 3.78 / 5.71 | 5.79 / 3.91 / 4.00 |

  - 每一轮都是 4 线程最快（中位数导入 3.5s 对 8 线程 4.2s，迁移 3.6s 对 4.0s），所以 app 的 `bookshelf::threads()`（导入和迁移共用）从 `clamp(2, 8)` 改成 `clamp(2, 4)`；CLI 默认本来就是 4。只在这台 macOS/APFS 机器上测过，Linux/Windows 没测。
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

## Slice 5 — 待整理、清理规则、去重合并、联网补全（2026-12-22）

范围：F-213（规则清理，默认开，非 AI）、F-205（待整理）、F-206（去重合并）、F-204（联网补全 + 字段锁）。分支 `m2/inbox`。

### 待 William 决定

- **Google Books API Key**：不带 Key 的请求共用一个匿名额度。实测直接返回 429（`RESOURCE_EXHAUSTED`，额度为 0），所以不填 Key 时 Google Books 基本不可用。
  - 现在的做法：只有 Open Library 稳定可用（无需 Key）；设置页可以填用户自己的 Key；
  - 自动补全在没有 Key 时不调用 Google。
  - 要不要随 app 发一个我们自己的 Key？发了就有配额管理和泄露的问题。
- **自动补全默认关**（只在用户点“联网补全元数据…”时联网）。如果要默认开，需要在首次运行时说明。

### schema（`crates/bs-library/src/schema.rs`，新增迁移块 v2，只增不改；协调者可重新编号）

- `field_lock(book_id, field, locked_at)`：每本书每个字段的锁。
- `suggestion`：
  - 列：book_id（失败的导入为 NULL）、kind（metadata/duplicate/broken/weak）、rule、field、old、new、other_book、confidence、note、state（open/accepted/rejected）、fingerprint、时间戳。
  - `id` 用 AUTOINCREMENT，删除后不会复用。复用会让界面上旧的建议 id 指到别的建议上（测试里真遇到过）。
  - 唯一索引 `(book_id, fingerprint)`：被拒绝的建议不会再出现。

### 清理规则（F-213，`cleanup.rs`）

每条规则只产出建议：书、字段、旧值、新值、规则、可信度。不会自动改。按顺序串联，后一条的旧值是前一条的新值：

1. 文件名识别：书名是文件名时，从文件名解析“作者 - 书名 (丛书 3)”和“《书名》作者”。
2. 空白与标点。
3. 作者姓名顺序：
   - “Last, First”改为“First Last”，作者排序名保留“Last, First”；
   - 去掉“著 / 编著”等中文署名后缀；
   - 拆开合写的多位作者。
   - 导入时已经做过一次 “Last, First” 规范化，所以这条主要处理中文后缀。
4. 大小写：全大写或全小写改为标题式；中日韩文本不动。
5. 缺少语言时从正文识别，只读一段样本。
6. 信息不足：书名像文件名，或者没有作者。

另有两类检查：

- **疑似重复**：ISBN 相同、书名和作者归一化后相同、书名模糊匹配（strsim）。
- **文件问题**：文件丢失、大小不符、zip/EPUB container 损坏、PDF/MOBI 文件头不对；失败的导入也列在这里。

锁定的字段不出建议。

### 待整理（F-205）

- 侧栏“待整理”显示真实数量（`inbox-changed` 事件）。
- 分组：元数据建议（按规则）、可能重复、文件问题、信息不足。
- 操作：
  - 逐条接受或忽略，也可以按规则“全部接受 / 全部忽略”；
  - 重复 → 合并…；信息不足 → 联网补全…
- 接受走正常的可撤销编辑路径（edit_log）：
  - 一次接受是一个撤销组，toast 上有“撤销”；
  - 接受前会检查：值已变的、字段被锁的，都跳过并删掉这条建议。
- 忽略会被记住。
- 新导入的书在导入结束后自动跑规则。设置为每个书库的 `meta`，默认开；在“设置 › 元数据”里可以关。

### 合并（F-206，`merge.rs`）

- 选一本保留；每个字段选用哪本的值，或者合并列表。标签和标识符默认取并集。
- 格式取并集：保留的书里没有的文件（按 sha256 判断）复制进去，同格式的不同版本作为额外文件保留。
- 其余的书移进废纸篓。
- 整个合并是一个撤销组：撤销后复制进来的文件被删除，其余的书恢复，重复建议重新出现。
- 封面替换也可撤销：新旧封面都存快照到 `.bookshelf/covers/`。
- 入口：
  - 待整理里的“合并…”；
  - 多选后右键“合并 {n} 本…”。

### 联网补全（F-204）

- 实现在新 crate `crates/bs-online`：
  - 来源：Open Library（无需 Key）和 Google Books（可选用户 Key）；
  - 先按 ISBN 查，没有结果再按书名 + 第一作者查；
  - 按书名相似度和作者是否匹配打分并排序。
- 网络请求全部在 Rust 里发出（ureq + rustls），WebView 的 CSP 不放开：
  - UA 是 `Bookshelf/<版本>`；
  - 每个主机至少间隔 1.1s；
  - 连接超时 8s，总超时 20s，响应最大 10MB；
  - 只允许 https，最多 3 次重定向；
  - 200 响应缓存 7 天，放在 app 数据目录的 `online-cache/`；缓存键去掉了 `key=`。
- 隐私：
  - 只发送 ISBN、书名、作者，只在用户触发时发送；
  - 用户开启“导入后自动按 ISBN 补全”（默认关）时，只发送新书的 ISBN，结果放进待整理，只补空字段。
- 封面：
  - 只从白名单主机下载（covers.openlibrary.org、books.google.com、*.googleusercontent.com）；
  - 校验图片文件头，过小的占位图视为没有封面；
  - 预览以 data URL 交给前端。
- 对话框（书的右键菜单“联网补全元数据…”）：
  - 可编辑搜索条件；左边是候选列表，右边逐字段对比（当前 vs 候选）；
  - 勾选要用的字段，默认只勾空字段；可以选用封面；
  - 每个字段旁有锁，点一下就锁定或解锁。
  - 应用是一个撤销组，锁定的字段会被跳过。
- **锁的语义**：联网补全和清理规则都不会改锁定字段。手动编辑和合并是用户明确的操作，不受锁限制。

### App 集成

- `app/src-tauri/src/inbox.rs` 新增命令：
  - `shelf_inbox_list / count / scan / accept / accept_rule / reject`；
  - `shelf_locks_get / set`；
  - `shelf_merge`；
  - `shelf_set_cover`；
  - `shelf_online_lookup / cover / apply`；
  - `shelf_inbox_settings_get / set`。
- 联网设置（Google Key、自动补全开关）存在 app 数据目录的 `metadata-online.json`。
- 导入线程结束时调用 `inbox::after_import`：
  - 跑规则；
  - 自动补全另开线程，最多 200 本；遇到全部来源 429 就停。
- 改动的共享文件都是小的、增量的：
  - `bookshelf.rs`：几个函数改为 `pub(crate)`，加一行 hook；
  - `main.rs`：注册命令；
  - `App.jsx`：侧栏数量、两个 overlay；
  - `LibraryView.jsx`：inbox 路由；
  - `parts.jsx`：右键菜单两项；
  - `Settings.jsx`：app 里“元数据”页换成真实设置，浏览器预览仍是演示；
  - `api.js`。
- `edit.rs`（F-203 的地盘）：
  - `replay` 加了 `add_file` / `cover` 两种操作的回放；
  - 几个内部函数改为 `pub(crate)`；
  - 没动编辑界面。
- 英文文案在 `app/src/i18n/incoming/inbox.en.json`，没改各语言 JSON。

### 测试

- `cargo test -p bs-library`：31 个单元测试 + 集成测试全部通过。新增的覆盖：
  - 每条规则的中英文用例；
  - 重复检测；
  - 扫描 → 接受 → 撤销 / 重做；
  - 锁定的字段不出建议、不被接受、不被联网覆盖；
  - 合并 → 撤销 → 重做（文件、废纸篓、封面、`check()` 一致）；
  - 封面替换撤销；
  - 损坏文件和失败导入；
  - 自动规则开关。
- `cargo test -p bs-online`：7 个测试，全部离线：
  - 用录制的 Open Library 响应（已裁剪）和真实的 Google 429 响应；
  - Google 正常结果用手写的合成 fixture，因为没有 Key 拿不到真实响应；
  - Mock 的 Http 记录请求 URL，断言只发送 ISBN、书名和作者；
  - 还覆盖封面白名单和缓存。
- 手动联网检查（`cargo run -p bs-online --example lookup -- 9780441172719`，不在测试里）：
  - Open Library 按 ISBN 和按“三体 / 刘慈欣”都能查到，封面下载成功，约 7s；
  - Google 无 Key 返回 429。
- `pnpm tauri build --no-bundle` 通过，`node scripts/i18n.mjs --check` 通过。
- bench（`--profile smoke --only app-library,app-startup`，一次，不可见窗口）：
  - app-startup：冷启动 597ms ✅；
  - 热启动 p95 597ms ❌（p50 489，n=3）。当时机器 load average 约 24，JS 侧到封面解码只用 33–56ms，主要耗时在进程和 WebView 启动。本 slice 没有改动首屏路径，侧栏数量是在首屏之后异步取的。需要在安静的机器上复测。
  - app-library：因为没有语料被跳过。

### 已知限制 / 未做

- 界面（待整理、合并对话框、联网对话框）只做了构建检查。按要求没有打开 app 窗口，没有实际点过。
- 自动补全的结果是“建议”，不会直接写入；封面不自动下载。
- Open Library 的作品搜索结果里，语言只有一种时才采用；出版日期用 first_publish_year。
- 合并时同一格式的多个版本都保留为额外文件；阅读器默认打开哪个版本，沿用 `import::PRIMARY` 的规则。
- 没有豆瓣等中文来源（需要 Key 或抓取，暂不做）。设置页原来的演示来源列表在 app 里已经不显示。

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
  - M3 `m3/migrate-perf`：每个工作线程一次处理 16 本新书（`NEW_BATCH`）。每本照旧暂存、带标记 rename 进 `books/`，但文件、封面、OPF、标记和目录的 fsync 在 macOS 上用普通 `fsync`（`fsx::deferred`）。这 16 本之后做一次 `fsx::barrier`（对 `books/` 做 `F_FULLFSYNC`，并发的线程共享同一次刷盘），然后每本仍各自一个事务提交。提交前所有文件已落到稳定存储，崩溃后带标记但没提交的目录照旧在打开时清掉。Linux 上 `fsync` 本来就会刷盘，所以行为不变。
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
  - 非 EPUB 格式的 Calibre 标注无法映射位置：高亮作为无位置笔记导入，书签和阅读位置计入“跳过”（M3 `m3/calibre-annots`）。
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
- **M3 `m3/migrate-perf` 重新测量**（同一台机器，2026-12-23；20k 书库用 `synth-library --count 20000 --link-mode copy --files <迁移测试用的 6 个小 EPUB + 1 个 PDF>` 生成，765MB；磁盘 97% 满、剩约 14GB；每次测量前确认没有 cargo/rustc/bookshelf-app 在跑）：

| 20,000 本，`run_s` | 中位数 | 范围 | 次数 |
|---|---|---|---|
| 修改前（origin/main），空闲 | 260.5s（77 本/秒） | 258.0–272.3s | 4 |
| 只把逐文件 `F_FULLFSYNC` 换成 fsync + 每本一次屏障 | 61.2s | 59.6–61.5s | 5 |
| 最终（每 16 本一次屏障） | 25.7s（778 本/秒） | 25.5–25.9s | 3 |
| 修改前，同时跑 `synth-library` 循环（CPU + 小文件写入） | 274.6s | 270.5–278.6s | 2 |
| 最终，同时跑 `synth-library` 循环 | 33.5s | 32.7–34.2s | 2 |
| 修改前，同时有一个进程循环写 32KB + `F_FULLFSYNC` | 296.5s | — | 1 |
| 最终，同时有一个进程循环写 32KB + `F_FULLFSYNC` | 50.9s | — | 1 |

  - 5,000 本：6.1–6.3s（原 63–67s）。报告和验证：20k 1.4–1.7s（修改前同机 2.8–4.0s，只是少了磁盘争用）。再跑一次：5k 0.08s，20k 0.5s。峰值 RSS 不变（20k 约 155MB）。
  - 分阶段耗时（`BS_MIGRATE_PROFILE=1`，8 个线程的时间加总，单位线程·秒；修改前 → 最终）：复制文件 187 → 20，封面读取 11 → 7，封面写入 316 → 22，OPF 写入 328 → 21，标记写入 333 → 20，staging 目录 fsync 149 → 3，rename 进 `books/` + 目录 fsync 247 → 13，取 uuid 的查询 41 → 20，等数据库锁 34 → 17，数据库事务 89 → 15，屏障 0 → 7（1244 次真正刷盘，约 5.5ms 一次）。读取 Calibre 来源 0.1s，规划 0.3s。修改前光是 `F_FULLFSYNC` 就有 78,175 次文件 + 40,002 次目录，共 788 线程·秒。
  - 原因：Rust 的 `File::sync_all` 在 macOS 上是 `F_FULLFSYNC`。每本书 6 次左右（每个格式文件、封面、OPF、标记、两个目录），每次都要提交整个 APFS 事务并清空磁盘缓存，而且全卷串行。刷盘期间别的线程的 create/rename 也被卡住，所以写一个 1KB 的 OPF 平均要 16ms。用 profile 构建去掉屏障做对照，是 20s；所以剩下的大部分时间是 APFS 元数据操作本身（`sys` 时间约 90s）。
  - 曾试过把一批 16 本合成一个事务（每本一个 SAVEPOINT）：30.1–30.8s，反而更慢，因为大事务持锁期间别的线程取 uuid 的查询要等。没有采用。
  - 测量开关：`BS_MIGRATE_PROFILE=1` 在 stderr 打印分阶段耗时；`BS_NO_DEFER_SYNC=1` 恢复逐文件 `F_FULLFSYNC`（20k 测得 256.9s，与修改前相同）。
- **App 端到端**（`python3 -I bench/run.py --profile smoke --only app-library`，真实 app 进程、不可见窗口）：
  - 新增了 `migrate` 阶段，它不需要语料。
  - 用 500 本合成 Calibre 书库（无书文件）测试。
  - 依次检查：Calibre 书库作为当前书库时拒绝写入 → 新建 Bookshelf 书库 → 预览（500 本新书，21 个自定义列，5 个保存的搜索，3 个虚拟书库）→ 迁移 5.8s（86 本/秒，覆盖率 100%，8 个书架）→ 封面墙显示 500 本 → 再跑 60ms，全部 unchanged。
  - 7 项检查全部通过。
  - 本机没有 `data/corpus`，所以导入阶段被跳过。

### 已知限制 / 未做

- ~~20k 本时速度低于线性（每本的平均耗时比 5k 高），两次测量差异也大（340s 对 478s）。怀疑原因是 `books/` 目录很大时 fsync 变慢，以及 WAL 增长。还没有定位。~~ M3 `m3/migrate-perf`：时间几乎都花在 `F_FULLFSYNC` 上（见上面的重新测量），不是 `books/` 目录大小或 WAL 增长。空闲时修改前的版本 4 次在 258–272s，波动约 5%。340–478s 那两次是在别的 worktree 并行构建和跑测试时测的；`F_FULLFSYNC` 会清空整盘缓存、提交整个 APFS 事务，所以别的进程写得越多、刷盘越多，它就越慢。本次复现了一部分：CPU 加小文件写入负载慢约 5%，再加一个循环 `F_FULLFSYNC` 的进程慢约 13%。更重的并行测试（多个 import/migrate 测试同时刷盘）加上磁盘接近满，可以解释剩下的差距，但没有直接复现。导入（`import.rs`）用的是同样的逐文件 `F_FULLFSYNC`：M3 `m3/import-perf` 已照搬（见 Slice 1 的“重新测量”）。
- ~~Calibre 的 `annotations` 里非 EPUB 格式（PDF 等）的标注不迁移，只计数。~~ M3 `m3/calibre-annots`：高亮以无位置笔记导入，书签和阅读位置仍跳过（见文首）。
- 合并进一个已有书库时，不会和已有的书做内容去重：同一本书如果已经导入过，迁移后会出现两份。
- 报告界面最多显示 50 条跳过或警告、30 条不一致。完整内容在 `.bookshelf/reports/`。

## Slice 7 — 活动中心、更新与崩溃报告脚手架、修补（2026-12-22）

分支 `m2/activity-polish`（基于 `m2/integrate`）。

### 待 William 确认

- **D16 自动更新**：需要生成 minisign 密钥对、把私钥放进 CI secret、提供更新清单地址（推荐 GitHub Releases 的 `latest.json`）。步骤和 JSON 格式见 [updates §1](updates.md#1-自动更新d16)。没配置之前，更新功能完全不启用。
- **D17 崩溃报告后端**：现在只存本机、不上传。可选的后端（GlitchTip、自托管 Sentry）见 [updates §2](updates.md#2-崩溃报告d17)。

### 完成了什么

- **F-210 活动中心**
  - Rust 任务登记表 `app/src-tauri/src/jobs.rs`，用适配层接入现有任务，没有重写各模块。接入的任务有：导入、Calibre 迁移、全文索引、待整理检查、联网查询元数据、导入后联网补全。
  - 每个任务记录状态、进度、开始和结束时间、错误列表和摘要，持久化到 `<数据目录>/activity.json`，最多保留 200 条。重启时，正在运行的任务会标记为“已中断”。
  - 支持的操作：
    - 取消：导入、迁移、全文索引、联网补全；
    - 重试：导入和迁移的失败项（新增 `bs_library::Shelf::retry_failed`），也能继续已中断的任务；全文索引和待整理检查重新运行；
    - 查看错误：导入和迁移从数据库读出逐项错误；
    - 打开迁移报告：`MigratePanel` 新增 `report` 参数。
  - 界面：工具栏的“活动”按钮显示进行中的任务数，点开是任务面板，可以清除已结束的记录。首页也有入口。
  - 完成提示：耗时 ≥5 秒的任务结束时，如果所在页面自己没有提示，会弹应用内 toast。系统通知默认关闭，在 设置 › 通用 打开；只在窗口不在前台时发送，bench 运行时不发。
  - 没有“封面生成”任务：封面是 `cover://` 按需生成的，没有后台批量任务，所以不进活动中心。
- **F-211 更新与崩溃报告（脚手架）**
  - 自动更新：接入了 `tauri-plugin-updater`。公钥和地址来自 `tauri.conf.json` 的 `plugins.updater`，或构建时的环境变量 `BS_UPDATER_PUBKEY` / `BS_UPDATER_ENDPOINT`（支持 `{{channel}}`）。两者都没有时，插件不注册。
  - 设置 › 高级 › 更新：当前版本、检查更新、下载并重启、通道（稳定版/测试版）、自动检查开关（没配置时不可用）。
  - 崩溃报告默认关闭。打开后：
    - Rust panic hook 和前端 `error` / `unhandledrejection` 写入 `<数据目录>/crash-reports/`，最多保留 50 份，每个会话最多记录 20 个 JS 错误；
    - 默认保存去敏版本：home 目录替换为 `~`，书名号和引号里的内容、绝对路径、电子书文件名都替换掉；原文另存为 `.private.json`，只有用户对单份报告勾选“包含书名与路径”时才显示；
    - 设置页可以查看、复制、删除单份或全部报告，也可以打开报告文件夹；
    - 不上传任何内容。
  - App 偏好存在 `app/src-tauri/src/prefs.rs`（`<数据目录>/app-prefs.json`），包括界面语言、系统通知、崩溃报告、更新通道和自动检查。
- **修补**
  - 首页全部换成真实数据：
    - 读书统计来自 userdata 新增的 `read_log`（按分钟记录）和 `finished` 表，包括最近 7 天每日阅读分钟、连续阅读天数、今年读完和累计读完；
    - 书单和智能书架来自真实列表；
    - 待整理显示真实数量；
    - 新增活动入口。
  - 排序跟随界面语言：
    - Rust 端新增 `bs_calibre::sort::sort_locale`，中文用拼音，zh-TW 和 zh-HK 用笔画；切换语言后，后台用新的 collator 重建排名，不重新加载书库；
    - JS 端新增 `collate()`（`Intl.Collator(uiLocale())`），用于书库分组和 mock。
  - 列表视图在窄宽度下用容器查询依次隐藏低优先级的列：标签 → 丛书 → 评分 → 添加日期 → 进度。格式列一直保留，不再被截断。
  - RTL：`reader.css` 中的面板、弹层和工具栏改用逻辑属性，阿拉伯语下目录面板在右侧。翻页边缘、进度条和双页排版跟随书的方向，保持物理方向。`app.css` 同样改了。
  - 笔记页的章节标签：
    - 合并 TOC 标签里的换行和多余空格；
    - 旧数据中以中文存下的兜底标签“第 N 节”，改为按界面语言显示；
    - 章节为空时不显示空的分组标题；
    - 排序的平局判断只取标签里的第一个数字（以前会把所有数字拼起来，例如 “第 3 章 · 1984” 被当成 31984）。
  - 文件夹书库中 MOBI/AZW3 的书名改从 MOBI 头和 EXTH 读取（以前用的是文件名）。
  - 仓库根目录加了 GPL-3.0 `LICENSE`；各处 license 字段本来就是 `GPL-3.0-or-later`。
- 英文文案放在 `app/src/i18n/incoming/activity.en.json`（77 条）。`node scripts/i18n.mjs --check` 显示英文覆盖率 100%。

### 测试与测量

- `cargo test`（app）：13 个测试通过，新增的有：`jobs::notification_text`、`crash::scrubs_paths_titles_and_files`、`userdata::reading_stats`（时区和连续天数）。
- `bs-calibre`：`sort` 4 个测试通过（新增 `ui_language_picks_collation`），`folder` 6 个通过（新增 `mobi_title_from_header`）。
- `bs-library`：新增 `retry_failed_items` 测试，通过。
- `pnpm tauri build --no-bundle` 和 `vite build` 都通过。
- `bench/run.py --profile smoke --only app-startup,app-library,app-search`（窗口不可见）：
  - 首屏封面 p95 383ms（PASS）；
  - 即时搜索 p95 28ms（PASS）；
  - 启动时不加载 PDFium（PASS）；
  - app-library 的迁移阶段 7/7 通过（500 本，5.96s，覆盖率 100%，再跑 62ms 全部未变），迁移现在经过任务登记表；
  - 本机没有语料，app-library 的导入阶段跳过。
- `bench/shots.py --i18n --langs ar`（用合成书库 `bench/tmp/ci-lib`）：
  - 10 个场景截图正常。阿拉伯语下工具栏的活动按钮、首页统计卡片、列表窄宽度列隐藏、设置页都按 RTL 排列；
  - reader 场景超时，因为合成书库里没有真实的 EPUB 文件，与本次改动无关。

### 已知限制 / 未做

- 阿拉伯语等语言里，新文案在翻译完成之前会显示中文原文（incoming 英文合并进 en.json 后显示英文）。
- 系统通知、更新下载安装、崩溃报告的 panic 路径都没有在真实窗口里手动验证过（按规定不打开窗口）；只有单元测试和编译检查。
- 联网查询元数据（单本）记入活动中心，但不提供重试，因为它要从对话框发起。
- 任务的错误文本来自各模块，目前是中文，界面上经过 `tErr` 显示。
- `read_log` 只记录以后的阅读，首页统计从这个版本开始累积，不会回填。

## Slice 6 — TXT、Calibre 搜索转换、体检（2026-12-22）

分支 `m2/txt-doctor`。包含三部分：Calibre 保存的搜索和虚拟书库转换成我们的查询语法（F-202 补完）、任意编码的 TXT 加智能分章（F-209）、书库体检和从 metadata.opf 重建数据库（F-212）。

### 待 William 决定

- **体检默认勾选**：除了“移除记录”（书的文件夹或文件真的找不到了）和“从 metadata.opf 重建数据库”以外，所有可修复的问题默认勾选。“移除记录”要不要提供、要不要默认勾选，请确认。现在它不删除任何文件：剩下的文件夹也移到 `.bookshelf/orphans/`。
- **Calibre 查询里不支持的部分直接丢掉**（`comments:`、`ondevice:`、`size:`、未知自定义列、复杂正则等），相当于“不限制”，所以书架可能比 Calibre 多出一些书；书架编辑器里会列出被忽略和近似转换的部分，并可查看 Calibre 原始查询。另一种做法是整个书架标为“无法转换”、不显示任何书。
- **TXT 的阅读位置依赖分章算法**：阅读器里的 TXT 是内存里生成的 EPUB，CFI 指向生成的章节。以后改分章规则，旧书签和标注的位置会错。是否在书里记一个算法版本号、改规则时只对新导入的书生效，需要决定。

### Calibre 保存的搜索 → 查询（`crates/bs-calibre/src/calibre_query.rs`）

- `and`/`or`/`not`（任意大小写）、`tags:`/`authors:`/`formats:`/`languages:`、`identifiers:isbn:…`、`title:"=精确"`、`date:>10daysago` 等转换成我们的写法；`search:名字` 和 `vl:名字` 就地展开（防循环）。
- 简单正则（纯文本、`^x$`、`a|b`）转换成子串、精确或 OR；其余记为不支持。
- 迁移时（`migrate.rs`）保存的搜索和虚拟书库用转换后的查询建智能书架，原始查询和转换说明存在书架上；书架编辑器显示来源、被忽略和近似转换的部分，并可“恢复转换结果”。
- 顺带：Bookshelf 书库支持 `#自定义字段:值` 搜索；修了 `NOT` 关键字在简单路径下的问题。

### TXT（`crates/bs-text`，F-209）

- 编码检测：BOM → 无 BOM 的 UTF-16（按 0 字节分布判断）→ UTF-8 → `chardetng`（GB18030/GBK、Big5、Shift_JIS、EUC-KR 等）。超过 512MB 的文件不转换。
- 分章：中文 `第X章/回/节/卷…`（阿拉伯、全角、中文数字，可带“正文”前缀）、序章/楔子/后记/番外等；英文 `Chapter 12`、`CHAPTER IV`、`Part II`、`Prologue` 等；都没有时用从 1 开始递增的编号行；仍没有就按约 128KB 定长切分。连续 3 个以上标题之间没有正文视为目录，不切。超过 256KB 的章再按行切开。
- 用到的地方：导入时的元数据（任意编码下读开头的 `书名：`/`作者：` 行，按文字判断语言；文件名有意义时仍以文件名为准）、全文索引（每章一节，和阅读器的 spine 一一对应）、阅读器（`bookfile://` 把 TXT 当作内存里生成的 EPUB 返回，最近 3 本缓存）。
- 测量（release，本机）：50MB GB18030 文本解码加分章约 249ms，再生成 EPUB 共约 355ms，得到 11,682 章。

### 体检和重建（`crates/bs-library/src/doctor.rs`、`restore.rs`，F-212）

- `examine` 只读，检查：数据库能否打开、schema 版本、缺表、无效关联记录、书的文件夹或文件缺失、文件大小不符（深度体检再比对 SHA-256）、书库不认识的文件夹和文件、未完成的临时文件和导入标记、封面损坏、废纸篓与记录不一致、已永久删除的书仍有文件夹、中断操作留下的 staging/tmp。
- 修复：重新关联（按 OPF 里的 uuid 找回文件夹）、以磁盘文件为准、收回书库（不认识但带 OPF 和书文件的文件夹）、移除封面、删除无效记录等。**不删除用户文件**：不认识的文件和文件夹移到 `.bookshelf/orphans/<时间>/`；每次修复逐条记录在 `.bookshelf/reports/doctor-<时间>.jsonl`；修复后重写受影响书的 OPF。
- 重建（`restore`）：从 `books/*/metadata.opf` 和 `trash/*` 重建 `library.db`，书 id 用文件夹名里的短 id，文件大小不符时重新计算哈希，补上 OPF 没列出的书文件。旧数据库能读时，书架、自定义字段、字段锁、Calibre 来源和标注按 uuid 复制过去。旧数据库移到 `.bookshelf/backup/`。书库 uuid 也写在 `.bookshelf/library-id`，数据库丢了也能保持不变。
- `recover()` 加固：残留 `.import` 标记的文件夹如果是库里在用的书（uuid 或路径匹配），打开书库时不再删除它。之前标记内容异常时会删掉一本正常的书。
- CLI：`bslib doctor <书库> [--deep] [--fix all|id…]`、`bslib restore <书库>`。
- App：设置 › 书库 › 维护：“立即体检”/“深度体检”、问题列表（可勾选）、“修复所选”、“重建数据库…”（会先关闭书库，重建后重新打开）。

### 测试

- `cargo test -p bs-library` 全部通过，新增 `tests/doctor.rs` 4 个：
  - 健康书库无问题；
  - 制造 14 种损坏，体检都能发现并修复，修复后再体检无问题，孤儿文件保留，日志完整；
  - schema 版本过新、数据库被写成垃圾 → 报告正确，重建成功，书库 uuid 不变；
  - 重建往返：数据库完好时元数据和书架完全一致；删掉数据库后元数据一致（书架无法恢复）；书库打开时拒绝重建。
- `bs-text` 5 个集成测试（各种编码、中英文分章、编号和定长切分、EPUB 往返），`bs-calibre` 转换测试（对照表、保存的搜索展开与循环、未知自定义列、在真实书库上的语义），`bs-search` 新增 GBK TXT 分章索引测试。
- `node scripts/i18n.mjs --check`、`node scripts/i18n-test.mjs`：0 错误。英文文案在 `app/src/i18n/incoming/txt-doctor.en.json`。

### 已知限制 / 未做

- 旧数据库读不了时，重建只能恢复每本书的元数据，书架和自定义字段会丢失。
- 书库打不开时 App 里没有重建入口（命令接受路径参数，但还没有界面），只能用 `bslib restore`。
- 无 BOM 的 UTF-16 靠启发式判断，极短或几乎没有 ASCII 的文件可能判断错。
- 已有书库在下次打开时才写入 `.bookshelf/library-id`；在那之前数据库丢失，重建出的书库会得到新的 uuid。
- 体检的大书库耗时还没有测量。
