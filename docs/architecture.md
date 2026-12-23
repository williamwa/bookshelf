# 架构概览

> 状态：复核稿（2026-12-21）。按 William 的工作原则，先讲**系统全景**（有哪些部件、信息从哪里来、现实中要配合什么），再讲软件分层、模块、数据模型。
> 内容来源：§3、§4 自 `archive/DESIGN-v0.1.md` §2–§3 迁移，标注“复核修改”的地方是本次改动；§1、§2、§5 是新增。
> 每个技术选择的理由、备选和证据都在 [adr/](adr/README.md)，这里只写“是什么”。

---

## 1. 系统全景（部件与边界）

```mermaid
flowchart LR
  subgraph USER["用户的电脑"]
    APP["Shelfmere 桌面端<br/>Tauri 壳 + WebView UI + Rust 核心"]
    CLI["shelfmere CLI"]
    OWN[("Shelfmere 书库<br/>library.db + books/")]
    SIDE[("sidecar 库<br/>挂载 Calibre 时的进度/高亮/缩略图")]
    CAL[("Calibre 书库<br/>metadata.db + 书文件夹<br/>（只读）")]
    CALAPP["Calibre 本体（若已安装）<br/>ebook-convert / calibredb"]
    KC["系统钥匙串"]
  end
  subgraph DEV["阅读设备"]
    KOBO["Kobo（USB 大容量存储）"]
    KINDLE["Kindle（USB / MTP）"]
  end
  subgraph NET["网络服务（全部可选）"]
    META["元数据源<br/>Open Library / Google Books"]
    S2K["Send to Kindle（经用户自己的 SMTP）"]
    MYA["myatoms API"]
    UPD["更新服务器（签名包）"]
    TEL["崩溃/统计（opt-in）"]
    LLM["AI 提供方（v1 之后，opt-in）"]
    SYNC["同步服务（v1 之后）"]
  end
  APP --> OWN
  APP --> SIDE
  APP -. 只读 .-> CAL
  APP -. 独立进程 .-> CALAPP
  CLI --> OWN
  APP --> KOBO
  APP --> KINDLE
  APP --> META
  APP --> S2K
  APP --> MYA
  APP --> UPD
  APP -.-> TEL
  APP -.-> LLM
  APP -.-> SYNC
  APP --> KC
```

**v1 的部件只有左边一栏加上元数据源、Send to Kindle、myatoms、更新服务器。** 同步服务、AI 提供方、移动端都在 v1 之后，图中用虚线表示。v1 **没有我们自己运营的后端**（更新包可放 GitHub Releases），这让运维负担接近零，也让隐私承诺容易兑现。

## 2. 信息来源与可信度

系统里每类数据从哪来、谁是权威、出错时以谁为准：

| 数据 | 来源 | 权威方 | 写入方 | 说明 |
|---|---|---|---|---|
| Calibre 书目元数据 | Calibre `metadata.db` | **Calibre** | 只有 Calibre | 我们只读；Calibre 运行中可能在写，短事务读 + 重试 |
| 自有书库元数据 | 用户编辑、内嵌元数据、联网补全 | Shelfmere `library.db` | Shelfmere | 旁车 `metadata.opf` 是备份，可重建数据库 |
| 书文件 | 用户导入 | 书库目录中的原件 | 只在导入时写一次 | 原件不可变（ADR-0011） |
| 派生文件（KEPUB、嵌入元数据的副本、缩略图、索引） | 由原件生成 | 无（可随时重建） | Shelfmere | 可删除 |
| 阅读进度、高亮 | 阅读器；设备（Kobo 数据库、Kindle `My Clippings.txt`）；Calibre `annotations` 表 | Shelfmere | Shelfmere | 每条记录来源（app/kobo/kindle/calibre） |
| 联网元数据 | Open Library（CC0 数据）、Google Books API（有配额与条款） | 仅作建议 | 用户确认后写入 | 字段锁防覆盖 |
| 设备上的书目 | 设备文件系统 / 设备数据库 | 设备 | Shelfmere 发送时 | Kobo 数据库 schema 随固件变，只读为主 |
| myatoms 中的原子 | Shelfmere 推送 | v1：Shelfmere 单向 | Shelfmere | 幂等 upsert，见 ADR-0018 |

## 3. 软件架构

### 3.1 总体分层

```mermaid
flowchart TB
  subgraph UI["表现层"]
    D["桌面端 Tauri 2 + React<br/>书库 / 元数据 / 设备 / 设置"]
    R["阅读器视图<br/>foliate-js（EPUB/MOBI/AZW3/FB2/CBZ）<br/>pdf.js（PDF）"]
    M["移动端<br/>Tauri mobile 或 原生壳"]
    CLI["shelfmere-cli<br/>（无头，用于测试与高级用户）"]
  end

  subgraph APP["应用层（宿主适配）"]
    CMD["命令/查询 API（Tauri commands / UniFFI）"]
    PROTO["自定义协议<br/>cover:// book:// pdfpage://"]
    EVT["事件总线（变更通知、任务进度）"]
  end

  subgraph CORE["Rust 核心（UI 无关 crates）"]
    LIB["书库与元数据<br/>bs-library"]
    STO["文件存储<br/>bs-storage"]
    SRCH["搜索<br/>bs-search"]
    FMT["格式解析<br/>bs-formats"]
    CONV["转换编排<br/>bs-convert"]
    ANN["高亮笔记<br/>bs-annotations"]
    RS["阅读支持<br/>bs-reader（定位/进度/排版设置）"]
    DEV["设备<br/>bs-devices"]
    SYNC["同步<br/>bs-sync"]
    CAL["Calibre 兼容<br/>bs-calibre"]
    META["元数据抓取<br/>bs-metadata-sources"]
    PLG["插件宿主<br/>bs-plugins（WASM）"]
    AI["AI<br/>bs-ai"]
    INT["外部集成<br/>bs-integrations（myatoms 等）"]
    JOB["任务调度<br/>bs-jobs"]
  end

  subgraph INFRA["基础设施"]
    DB[("SQLite library.db<br/>WAL + FTS5")]
    TV[("Tantivy 正文索引")]
    FS[("书库文件夹<br/>+ 缩略图缓存")]
    CALDB[("Calibre metadata.db<br/>只读")]
    EXT["外部工具<br/>ebook-convert / calibredb / pandoc"]
    NET["网络：元数据源 / 同步服务 / myatoms / LLM / SMTP"]
    KC["系统钥匙串"]
  end

  D --> CMD
  R --> PROTO
  M --> CMD
  CLI --> CORE
  CMD --> CORE
  PROTO --> STO
  PROTO --> FMT
  CORE --> EVT
  LIB --> DB
  SRCH --> DB
  SRCH --> TV
  STO --> FS
  CAL --> CALDB
  CONV --> EXT
  META --> NET
  SYNC --> NET
  INT --> NET
  AI --> NET
  INT --> KC
  SYNC --> KC
```

**架构铁律**

1. **UI 只是视图。** 所有读写都经过核心 API，UI 不直接碰文件或数据库。核心可以被 CLI 和测试完整驱动。
2. **大数据不走 JSON IPC。** 封面、书内资源和 PDF 页图通过自定义协议（`cover://`、`book://`）以流的形式提供，带 HTTP 缓存头；列表数据按窗口分页，或以紧凑二进制传输。
3. **原始书文件不可变。** 导入后的原件永不改写；嵌入元数据、KEPUB 和转换产物都是派生文件，可以重新生成。
4. **一切慢操作都是可取消、可恢复的后台任务**（bs-jobs），带优先级（交互 > 可见区域 > 后台）。
5. **核心与平台解耦**：设备访问（MTP/WPD）、钥匙串、文件监听等通过 trait 抽象，各平台单独实现。
6. **（复核新增，来自 M0）后台工作只在 Rust 侧。** WebKit 会对后台/不可见窗口重度节流（rAF 暂停、定时器降速 10–17 倍，M0 报告 §4.2），导入、索引、缩略图、同步不得依赖 WebView 定时器。
7. **（复核新增，来自 M0）启动路径只做首屏需要的事。** 首屏用一条 SQL 取前 N 行与封面路径直接渲染，全量内存索引在后台加载（或存盘快照后 mmap）；PDFium（dlopen 190ms）、Tantivy、元数据源、更新检查全部延迟加载。
8. **（复核新增）书内容不能执行脚本、不能联网。** 主要防线是应用的严格 CSP（`script-src 'self'`，不放行 `blob:`）——foliate-js 的书内容与应用同源，且 WebKit 上 iframe `sandbox` 因必须带 `allow-scripts` 而失效；`book://` 只返回书内资源（ADR-0020）。

### 3.2 模块职责与边界

| 模块 | 职责 | 不负责（边界） | 主要依赖 |
|---|---|---|---|
| **书库与元数据** `bs-library` | 书、作者、丛书、标签、标识符、自定义字段、书架（手动/智能）的增删改查；去重；变更事件；查询语言解析 | 不管文件字节，不管网络抓取 | SQLite |
| **文件存储** `bs-storage` | 书库目录布局；导入（复制/reflink）；内容哈希；派生文件缓存；缩略图生成与缓存；文件监听与一致性校验；回收站 | 不理解书的格式内容 | fs、image |
| **搜索** `bs-search` | 元数据即时搜索（内存索引 + FTS5）；正文全文索引（Tantivy，含 CJK 分词）；可选语义检索 | 不决定排名以外的业务逻辑 | SQLite FTS5、Tantivy |
| **格式解析** `bs-formats` | 读取 EPUB/PDF/MOBI/AZW3/FB2/CBZ/TXT 的元数据、封面、目录、纯文本（供索引）；EPUB 写元数据/封面；安全解压（防 zip 炸弹和路径穿越） | 不做排版渲染 | zip、quick-xml、PDFium |
| **转换编排** `bs-convert` | 统一的“转换任务”接口；路由到自研转换器或外部工具（`ebook-convert`、pandoc、kepubify 算法的自研实现）；转换预设；结果校验 | 不内置 Calibre 代码 | 外部进程 |
| **阅读支持** `bs-reader` | 通过 `book://` 从压缩包流式提供书内资源；阅读位置（CFI/页码）与进度；排版偏好；阅读统计 | 不做分页排版（webview 中的 foliate-js 负责） | bs-formats |
| **高亮笔记** `bs-annotations` | 高亮、批注、书签的模型与稳健锚点（CFI + 文本引用选择器）；导入设备高亮；导出（Markdown/JSON/myatoms） | 不做卡片调度（FSRS 见 [open-questions.md](open-questions.md) Q10） | SQLite |
| **设备推送** `bs-devices` | 设备检测（USB 大容量存储 / MTP / WPD）；设备配置（目录、格式偏好）；发送、删除、读取设备书目；Kobo 数据库读取（进度、高亮）；“发送到 Kindle”邮件；LAN 上的 OPDS 服务和 KOReader 进度同步（kosync）兼容 | 不支持写入设备固件或越狱功能 | libmtp（LGPL，动态链接）、Windows WPD、SMTP |
| **Calibre 兼容** `bs-calibre` | 只读挂载 `metadata.db`；Schema 版本探测；导入/增量迁移；Calibre 查询语法子集；通过 `calibredb` CLI 有限回写 | 不直接写 Calibre 数据库 | SQLite（只读） |
| **元数据抓取** `bs-metadata-sources` | 多源查询（Open Library、Google Books、豆瓣*、ISBN 类服务）；结果合并与置信度；封面下载；限流与缓存 | 不抓取违反服务条款的站点（*豆瓣需评估） | HTTP |
| **同步** `bs-sync` | 操作日志、HLC 时钟、冲突合并、推拉协议客户端；文件 blob 上传/按需下载；端到端加密（后期） | 不做服务器端业务逻辑（服务器单独设计） | HTTP、bs-library |
| **插件/扩展** `bs-plugins` | WASM 组件宿主（wasmtime + WIT 接口），按能力授权；扩展点：元数据源、导入器、导出器、转换步骤、设备配置 | 不允许任意原生代码、不开放文件系统全权限 | wasmtime |
| **AI** `bs-ai` | Provider 抽象（BYOK / 经 myatoms 代理）；元数据清洗、自动标签、问书（RAG + 引用）、高亮摘要、卡片生成；用户同意与数据最小化 | 默认关闭；默认不上传整本书 | HTTP、bs-search |
| **myatoms 对接** `bs-integrations` | 令牌管理（钥匙串）；高亮→atom 的映射；出站队列（outbox）、幂等重试；状态展示 | 不在本地复制 myatoms 的业务 | myatoms REST API |
| **任务调度** `bs-jobs` | 优先级队列、并发控制、取消、断点续跑（持久化到 DB）、进度事件 | — | tokio |

### 3.3 关键数据流

**打开 Calibre 书库（只读挂载）**

```mermaid
sequenceDiagram
  participant U as 用户
  participant UI as 桌面 UI
  participant CAL as bs-calibre
  participant LIB as bs-library / bs-search
  participant STO as bs-storage
  U->>UI: 选择 Calibre 书库目录
  UI->>CAL: attach(path)
  CAL->>CAL: 以 mode=ro 打开 metadata.db，探测 schema
  CAL->>LIB: 批量读取书目到内存索引（50k 行目标 < 1s）
  LIB-->>UI: 首屏数据（按当前排序取前 N 行）
  UI->>STO: 请求可见区域封面 cover://
  STO->>STO: 若无缩略图则读取 cover.jpg 并生成（后台、可见优先）
  CAL->>CAL: 监听 metadata.db 变化（mtime / data_version）→ 增量刷新
```

**高亮 → myatoms**

```mermaid
sequenceDiagram
  participant R as 阅读器 foliate-js
  participant ANN as bs-annotations
  participant OUT as outbox
  participant MA as myatoms API
  R->>ANN: 创建高亮（CFI + 引文 + 前后文）
  ANN->>OUT: 写 outbox（与高亮在同一事务）
  OUT->>MA: PUT/POST atom（external_id = 高亮 UUID，幂等）
  MA-->>OUT: remote_id
  OUT->>ANN: 记录同步状态与内容哈希
```

---


## 4. 数据模型

### 4.1 设计原则

- **主键用 UUIDv7**（有时间序、可离线生成、利于同步），在 SQLite 内另设 `INTEGER` rowid 加速 join。
- **每个可同步实体**都带 `updated_at`（HLC）、`deleted`（墓碑）和 `origin_device`。
- **多值字段规范化**（作者、标签、标识符），同时保存 Calibre 风格的排序键（`title_sort`、`author_sort`）。
- **自定义字段**用“定义表 + 类型化值表”实现，不走 EAV 大杂烩，也不像 Calibre 那样为每列建一张表。
- **锚点要稳健**：高亮同时保存 EPUB CFI、文本引用选择器（W3C Web Annotation 的 TextQuoteSelector：exact/prefix/suffix）和进度百分比。即使书文件更换版本或转换过，也能重新定位。

### 4.2 实体关系（草案）

```mermaid
erDiagram
  LIBRARY ||--o{ BOOK : contains
  BOOK ||--o{ BOOK_AUTHOR : has
  AUTHOR ||--o{ BOOK_AUTHOR : writes
  BOOK ||--o{ BOOK_TAG : has
  TAG ||--o{ BOOK_TAG : labels
  BOOK }o--o{ SERIES : "in (with index, 多丛书)"
  BOOK }o--o| PUBLISHER : "published by"
  BOOK ||--o{ IDENTIFIER : "isbn/asin/doi..."
  BOOK ||--o{ FILE : "formats"
  BOOK ||--o| COVER : has
  BOOK ||--o{ CUSTOM_VALUE : has
  CUSTOM_FIELD ||--o{ CUSTOM_VALUE : defines
  SHELF ||--o{ SHELF_BOOK : "manual shelf"
  BOOK ||--o{ SHELF_BOOK : in
  BOOK ||--o{ READING_STATE : "per device"
  BOOK ||--o{ ANNOTATION : has
  FILE ||--o{ ANNOTATION : "anchored to"
  ANNOTATION ||--o{ EXPORT_STATE : "myatoms etc."
  BOOK ||--o{ DEVICE_BOOK : "on device"
  DEVICE ||--o{ DEVICE_BOOK : holds
  BOOK ||--o| EXTERNAL_LINK : "calibre id/uuid"
  OP_LOG }o--|| DEVICE : "authored by"
```

### 4.3 主要表（字段为草案）

| 表 | 关键字段 | 说明 |
|---|---|---|
| `book` | id, uuid, title, title_sort, subtitle, description(HTML 净化), pubdate, language[], rating, page_count, word_count, added_at, modified_at, read_status, hlc, deleted | `read_status`：未读/在读/读完/放弃 |
| `author` / `book_author` | name, sort_name, link; position | 有序多作者，含角色（作者/译者/编者） |
| `series` / `book_series` | name, sort_name; book_id, series_id, series_index, position | **复核修改**：FEATURES §10 #8 已决定一本书可属于多个丛书，原稿的 `book.series_id` 单值与之矛盾，改为关联表。`series_index` 用 REAL，支持 1.5 |
| `tag` / `book_tag` | name（支持层级 `a.b.c`） | 层级标签与 Calibre 的 `.` 分隔兼容 |
| `identifier` | book_id, scheme, value | isbn、asin、goodreads、douban、calibre_uuid… |
| `file` | id, book_id, format, rel_path, size, sha256, mtime, role(original/derived), derived_from, drm_flag | 原件不可变，派生件可重建 |
| `cover` | book_id, source_path, sha256, w, h, dominant_color, blurhash | 用 blurhash 做加载占位，滚动时不出现白块 |
| `custom_field` / `custom_value` | key, label, type(text/int/float/bool/date/enum/multi/rating/series), config; book_id, field_id, value_* | 映射 Calibre custom_columns |
| `shelf` / `shelf_book` | name, kind(manual/smart), query, sort | 智能书架 = 保存的查询 |
| `reading_state` | book_id, device_id, file_id, locator(CFI/page), progress, last_read_at, hlc | 每设备一行；UI 显示“最远/最近”并提示跳转 |
| `annotation` | uuid, book_id, file_id, kind(highlight/note/bookmark), cfi, text_quote{exact,prefix,suffix}, progress, chapter, color, note(Markdown), tags[], created_at, updated_at, hlc, deleted, source(app/kobo/kindle/calibre) | 核心资产，导入来源可追溯 |
| `export_state` | annotation_id, target(myatoms/…), remote_id, content_hash, status, last_error | 幂等推送 |
| `device` / `device_book` | 设备型号、序列号、配置；设备上的路径、格式、发送时间、设备侧书 ID | 支持“设备上有/无”筛选 |
| `external_link` | book_id, system(calibre), library_uuid, external_id, external_uuid, last_seen_modified | Calibre 映射，支持增量迁移 |
| `job` | kind, payload, priority, state, progress, error, created_at | 任务持久化，便于断点续跑 |
| `op_log` | seq, hlc, device_id, entity, entity_id, field, value, synced | 同步用（见 [ADR-0013](adr/0013-sync.md)） |
| FTS5 虚拟表 `book_fts` | title, authors, series, tags, publisher, description, identifiers | 两套分词：`unicode61`（拉丁语系）+ `trigram`（CJK 子串） |

**书库文件布局（暂定：人类可读目录，复核意见见 [ADR-0010](adr/0010-library-layout.md)）**

```
<Library>/
  library.db            # SQLite（WAL）
  library.db-wal
  index/                # Tantivy 正文索引（可删除重建）
  cache/thumbs/         # 多尺寸缩略图（可删除重建），按 sha256 分片存放
  books/
    <作者排序名>/<标题> [<短id>]/
      <标题> - <作者>.epub    # 原件，不可变
      cover.jpg
      derived/<sha>.kepub.epub
  trash/
  .bookshelf/lock       # 单写者锁，防止两进程同时打开
```

### 4.4 与 Calibre metadata.db 的兼容与迁移策略

Calibre 书库的结构是：根目录下的 `metadata.db` 加上每本书的文件夹（`books.path` 为相对路径，文件夹内含 `cover.jpg`、各格式文件和 `metadata.opf` 备份）。主要表有 `books`、`authors`/`books_authors_link`、`tags`/`books_tags_link`、`series`/`books_series_link`、`publishers`、`ratings`、`languages`、`identifiers`、`comments`、`data`（格式列表）、`custom_columns` + `custom_column_N` + `books_custom_column_N_link`、`annotations`（Calibre 5 起）、`last_read_positions`、`preferences`（含保存的搜索和字段显示配置，JSON）、`library_id`（书库 UUID）。

**三种模式（见 [ADR-0009](adr/0009-calibre-compat.md)：v1 只做 A + B，C 后置且需重新评估）：**

| 模式 | 行为 | 风险 | 阶段 |
|---|---|---|---|
| **A. 只读挂载** | 以 `file:metadata.db?mode=ro` 打开，读入书目到内存索引和本地 sidecar 库（`~/.bookshelf/attached/<calibre_library_uuid>.db`，存我们自己的缩略图、阅读进度、高亮、索引）。通过文件 mtime / `PRAGMA data_version` 检测 Calibre 侧变化，增量刷新。**绝不在 Calibre 目录写任何文件**（包括 -wal/-journal、缩略图和锁文件）。 | Calibre 运行时正在写，我们可能读到中间状态：用短事务读取，失败就重试；Schema 随版本变化：探测加兼容层，并用多版本 fixture 测试 | M1 |
| **B. 导入 / 迁移** | 把元数据（含自定义列、标识符、保存的搜索、`annotations` 高亮、`last_read_positions`）转换为 Shelfmere 模型；文件优先用 **reflink**（APFS `clonefile` / Btrfs/XFS reflink，写时复制、零额外空间），不支持时复制；保留 `external_link` 映射，支持**重复执行的增量迁移**（按 `last_modified` 和 uuid）。 | 自定义列类型映射不完整：迁移报告逐项列出无法映射的字段。**不用硬链接**，Calibre 有时会就地改写文件 | M2 |
| **C. 有限回写** | 不直接写 `metadata.db`（其触发器依赖 Calibre 注册的 SQL 函数，比如 `title_sort()`，直接写库容易损坏）。改为调用用户已安装的 `calibredb`（独立进程）执行 `set_metadata` / `add` 等命令，覆盖评分、标签、已读状态、新增书等少量字段。 | `calibredb` 不能在 Calibre GUI 运行时操作本地书库（需要经 Content Server），要做检测并给出提示 | M5（视需求而定） |

**为什么不做真正的双向同步**：两套系统对同一数据的语义（作者排序、标签层级、自定义列）不完全一致，双向写入会导致无法收敛的“拉锯”，一旦出错就是用户最珍视的书库受损。只读加可重复迁移，已经覆盖“试用期并行使用、确认后切换”的真实路径。

**查询语法兼容**：Shelfmere 的查询语言采用 **Calibre 搜索语法的常用子集**（`author:`、`tag:`、`series:`、`#custom:`、`=` 精确匹配、`~` 正则、`and/or/not`、`rating:>3`、`date:>2020`），让保存的搜索可以直接迁移，老用户也不用重新学。语法自行实现（解析器是独立代码，不涉及代码复制）。

---


## 5. 现实环境

设备、账号、证书、基础设施等“系统之外必须配合的事情”见 [real-world-setup.md](real-world-setup.md)。其中两项直接影响架构与路线：
- **Windows 代码签名**：Azure Artifact Signing 的公共信任证书目前只对**美国/加拿大的个人**或合格组织开放（[微软快速入门](https://learn.microsoft.com/azure/artifact-signing/quickstart)）。如果 William 以中国大陆个人身份发布，这条路走不通，需要公司主体或改用 OV/EV 证书。
- **macOS 公证**：需要 Apple Developer Program；M0 发现新编译二进制首次运行 759ms，签名公证后需复测。

## 改名后保留的旧标识

产品 2026-12-23 由 Bookshelf 改名为 Shelfmere（书屿）。用户看得到的名字全部换掉；下列标识一改就会让已有的书库、设置或笔记“消失”，所以**有意保留旧值**。以后要改，必须带迁移和测试。

| 标识 | 值 | 为什么保留 |
|---|---|---|
| 应用标识（bundle identifier） | `dev.bookshelf.m0` | Linux/Windows 的 WebView 存储目录、单实例锁、macOS 的应用身份都由它决定。正式签名发版前可以再定一次最终标识 |
| 应用数据目录 | `…/Bookshelf`（如 `~/Library/Application Support/Bookshelf`） | 书库列表、阅读进度、笔记、设置、索引都在里面 |
| 钥匙串服务名 | `Bookshelf` | Send to Kindle 的 SMTP 密码 |
| 书库元数据目录与书库类型 | `.bookshelf/`、`kind: "bookshelf"`、错误码 `NOT_BOOKSHELF` | 已有书库靠它识别 |
| 书内与导出的标记 | OPF `bookshelf:added/modified/file`、`opf:scheme="bookshelf"`、`urn:bookshelf:`、笔记 JSON `bookshelf.notes/1` | 从 OPF 恢复书库、设备上的书配对、第三方脚本读取导出文件 |
| 环境变量、localStorage 键、crate 前缀 | `BS_*`、`bs-*` | 不含产品全名，用户看不到 |

已换新名并兼容旧数据的：

| 标识 | 新值 | 兼容方式 |
|---|---|---|
| 深链接 | `shelfmere://` | `bookshelf://` 仍注册、仍能打开（`deeplink.rs`） |
| Kobo 上的文件夹 | `Shelfmere` | 设备上已有 `Bookshelf` 文件夹就继续用它，避免同一本书出现两份、丢掉设备上的进度（`bs_device::send_dir`） |
| 可执行文件名 | `shelfmere`（原 `bookshelf-app`） | macOS 未打包运行时，WebView 存储（语言、主题、布局）按可执行文件名存放；首次启动复制一次，旧目录不动（`rename.rs`） |
