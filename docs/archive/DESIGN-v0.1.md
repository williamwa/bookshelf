> **归档说明（2026-12-21）**：本文是 2026-12-20 的草案 v0.1，已冻结，不再更新。内容已拆分并复核到新的文档结构中，入口见 [docs/README.md](../README.md)。

> 本文写于改名之前：文中的 Bookshelf 就是现在的 Shelfmere（书屿），2026-12-23 改名。
>
> 章节去向：§1 → [vision.md](../vision.md)；§2–§3 → [architecture.md](../architecture.md)；§4 → [adr/](../adr/README.md)；§5 → [requirements.md](../requirements.md#3-非功能需求) 与 [testing.md](../testing.md)；§6.1–6.2 → [real-world-setup.md](../real-world-setup.md)；§6.3–6.4 → [ADR-0015](../adr/0015-license-gpl3-cla.md)；§6.5 → [vision.md](../vision.md#6-早期用户获取)；§7 → [roadmap.md](../roadmap.md)；§8.1 → [risks.md](../risks.md)；§8.2 → [open-questions.md](../open-questions.md) 与各 ADR；§9 与附录 A → [testing.md](../testing.md)。
> `docs/M0-REPORT.md` 中提到的 “DESIGN §x” 均指本文的章节号。

# Bookshelf 总体设计与系统设计（草案 v0.1）

> 状态：草案，供 William 评审与决策。日期：2026-12-20。
> 范围：总体设计与系统设计，**不含产品代码**。文中“推荐”均为建议，最终以第 8 节开放问题的决策为准。
> 决策记录：2026-12-20，William 确认 Q1–Q7 全部采用推荐选项，Q16 名称定为 Bookshelf。
> 产品正式名称：**Bookshelf**（已确认）。

---

## 0. 一页摘要

- **一句话定位**：本地优先的新一代电子书管理器——**打开已有 Calibre 书库只要 1 秒**，界面现代，阅读、高亮和笔记是一等公民，可选云同步与移动端，高亮可流入 myatoms。
- **切入点**：不在 Calibre 的强项（转换引擎、几百种设备驱动、插件生态）上硬拼。先在它的弱项上做到 10 倍体验：大书库性能、界面、阅读器、高亮笔记、同步与移动端。转换和冷门设备**先借用 Calibre 本身**（独立进程调用 `ebook-convert` / `calibredb`），再按使用频率逐步自研。
- **零成本迁移**：只读挂载 Calibre 的 `metadata.db` + 书文件夹，**绝不写入**；需要时一键迁移为 Bookshelf 书库，或经 `calibredb` CLI 做有限回写。
- **技术选型**（UI 框架、Calibre 兼容深度、书库布局、同步后端已于 2026-12-20 确定，见 Q3–Q7）：Rust 核心（UI 无关的 crate，附带 CLI）+ SQLite（WAL，元数据用 FTS5，正文全文用 Tantivy）+ Tauri 2 + React 桌面端；EPUB/MOBI/AZW3/FB2/CBZ 阅读用 foliate-js（MIT），PDF 的封面、文本抽取和索引在核心里用 PDFium，阅读视图先用 pdf.js；同步用自研的操作日志（HLC + 字段级 LWW）+ 内容寻址的文件 blob；移动端先试 Tauri mobile 复用阅读器，并预留“原生壳 + UniFFI 调 Rust 核心”的退路。
- **路线图**：M0 技术验证 → M1 桌面 Alpha（更快的 Calibre 书库浏览器 + 阅读器）→ M2 Beta（日常可替代 Calibre：迁移、元数据抓取、转换、Kobo/Kindle、myatoms）→ M3 1.0（同步、跨平台、关键格式自研转换）→ M4 移动端 + FSRS → M5 插件与 AI。

---

## 1. 产品定位

### 1.1 市场背景

- Calibre 约有 290 万活跃安装，几乎垄断“严肃电子书收藏者”。它仍在高频迭代（2026-12-04 发布 9.20，加入了阅读器翻页动画，Qt 6.12）。它的护城河有四条：
  1. 格式转换引擎（几十种输入/输出格式，参数多年打磨）；
  2. 设备驱动（Kindle/Kobo/PocketBook 等，含大量边缘情况）；
  3. 元数据抓取（多个来源加合并逻辑）；
  4. 插件生态（DeDRM 之类最出名的插件我们不碰）。
- Calibre 的弱点：Python + Qt 界面陈旧、信息密度高、学习成本高；大书库启动、排序和搜索慢；内置阅读器、高亮和笔记弱，也难以导出成知识；没有云同步，也没有好的移动端；书库不能放网盘。
- 近邻竞品：**Readest**（AGPL-3.0，Next.js + Tauri v2 + foliate-js，跨桌面/移动/Web，支持 OPDS 和 Calibre 集成）。它的技术栈与我们的推荐高度重合，但定位是“阅读器”，不是“书库管理 + 设备 + 转换”。我们的差异化在**大书库管理、Calibre 兼容、设备工作流、知识链路（myatoms）**上。其他对比对象还有 Apple Books、Kindle App、KOReader、Moon+ Reader、Readwise Reader（知识侧）。

### 1.2 目标用户（按优先级）

| 优先级 | 用户画像 | 核心痛点 | 我们给的价值 |
|---|---|---|---|
| P0 | **Calibre 重度用户**：书库 2k–100k 本，有电子墨水阅读器 | Calibre 慢、丑、难用，但离不开它的书库 | 零迁移打开书库，速度快一个数量级，现代 UI，设备推送 |
| P1 | **深度阅读者 / 知识工作者**：大量高亮和笔记 | 高亮散落在 Kindle、Kobo、各种 App 里，无法沉淀 | 统一的高亮库，可导入设备高亮，同步到 myatoms，复习卡片 |
| P2 | **多设备读者**：桌面加手机/平板 | 进度和笔记不同步 | 本地优先 + 可选同步 + 移动端阅读 |

明确不以“只想在手机上看书的轻度读者”为首要目标，这块 Apple Books 和 Kindle 已经做得够好。

### 1.3 核心场景（用户故事）

1. **秒开旧书库**：首次启动选择“打开 Calibre 书库”，1 秒内看到封面墙，可以搜索、筛选和排序，Calibre 书库保持原样。
2. **找书**：输入 `tolkien 魔戒 series:` 这类查询，结果随输入即时刷新；也能搜到书中正文的某句话。
3. **整理**：批量编辑元数据，联网补全（ISBN、封面、简介、丛书），合并重复书目，使用智能书架（保存的查询）。
4. **阅读与高亮**：直接打开 EPUB/PDF/MOBI/AZW3/FB2/CBZ 阅读，划线、批注、书签，排版可定制。
5. **送书到阅读器**：插上 Kobo，拖进去即可（自动转 KEPUB，同步阅读状态）；Kindle 走 USB/MTP 或“发送到 Kindle”邮件。
6. **收回设备高亮**：从 Kobo 的 `KoboReader.sqlite`、Kindle 的 `My Clippings.txt` 导入高亮，与书库中的书匹配。
7. **知识沉淀**：高亮自动推送到 myatoms（带书名、位置和回链），后续生成 FSRS 复习卡片。
8. **多设备**：开启同步后，另一台电脑和手机上能看到同样的书架、进度和笔记。
9. **问书（可选 AI）**：针对一本书或一组高亮提问，回答附原文引用。

### 1.4 明确不做的事（Non-goals）

- **不做 DRM 移除，也不提供相关插件接口或指引。** 遇到带 DRM 的文件，只提示“受保护，无法打开”。
- 不做书店，不卖书，不提供盗版资源的发现或下载。
- **不兼容 Calibre 插件**（Python/GPL，运行时耦合过深），也不复制 Calibre 的任何代码。
- 不追求 Calibre 转换参数的完全对等；转换只覆盖高频路径，长尾交给外部 `ebook-convert`。
- 1.0 前不做电子书编辑器（类似 Calibre “Edit book”/Sigil）、新闻抓取（recipes）、多用户内容服务器、有声书、社交功能。
- 不把活动中的 SQLite 数据库放进网盘同步，这会损坏数据；同步走自己的协议（见 4.6）。
- 不为任何单一云平台锁定，同步服务可自托管。

---

## 2. 系统架构

### 2.1 总体分层

```mermaid
flowchart TB
  subgraph UI["表现层"]
    D["桌面端 Tauri 2 + React<br/>书库 / 元数据 / 设备 / 设置"]
    R["阅读器视图<br/>foliate-js（EPUB/MOBI/AZW3/FB2/CBZ）<br/>pdf.js（PDF）"]
    M["移动端<br/>Tauri mobile 或 原生壳"]
    CLI["bookshelf-cli<br/>（无头，用于测试与高级用户）"]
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

### 2.2 模块职责与边界

| 模块 | 职责 | 不负责（边界） | 主要依赖 |
|---|---|---|---|
| **书库与元数据** `bs-library` | 书、作者、丛书、标签、标识符、自定义字段、书架（手动/智能）的增删改查；去重；变更事件；查询语言解析 | 不管文件字节，不管网络抓取 | SQLite |
| **文件存储** `bs-storage` | 书库目录布局；导入（复制/reflink）；内容哈希；派生文件缓存；缩略图生成与缓存；文件监听与一致性校验；回收站 | 不理解书的格式内容 | fs、image |
| **搜索** `bs-search` | 元数据即时搜索（内存索引 + FTS5）；正文全文索引（Tantivy，含 CJK 分词）；可选语义检索 | 不决定排名以外的业务逻辑 | SQLite FTS5、Tantivy |
| **格式解析** `bs-formats` | 读取 EPUB/PDF/MOBI/AZW3/FB2/CBZ/TXT 的元数据、封面、目录、纯文本（供索引）；EPUB 写元数据/封面；安全解压（防 zip 炸弹和路径穿越） | 不做排版渲染 | zip、quick-xml、PDFium |
| **转换编排** `bs-convert` | 统一的“转换任务”接口；路由到自研转换器或外部工具（`ebook-convert`、pandoc、kepubify 算法的自研实现）；转换预设；结果校验 | 不内置 Calibre 代码 | 外部进程 |
| **阅读支持** `bs-reader` | 通过 `book://` 从压缩包流式提供书内资源；阅读位置（CFI/页码）与进度；排版偏好；阅读统计 | 不做分页排版（webview 中的 foliate-js 负责） | bs-formats |
| **高亮笔记** `bs-annotations` | 高亮、批注、书签的模型与稳健锚点（CFI + 文本引用选择器）；导入设备高亮；导出（Markdown/JSON/myatoms） | 不做卡片调度（FSRS 见 Q10） | SQLite |
| **设备推送** `bs-devices` | 设备检测（USB 大容量存储 / MTP / WPD）；设备配置（目录、格式偏好）；发送、删除、读取设备书目；Kobo 数据库读取（进度、高亮）；“发送到 Kindle”邮件；LAN 上的 OPDS 服务和 KOReader 进度同步（kosync）兼容 | 不支持写入设备固件或越狱功能 | libmtp（LGPL，动态链接）、Windows WPD、SMTP |
| **Calibre 兼容** `bs-calibre` | 只读挂载 `metadata.db`；Schema 版本探测；导入/增量迁移；Calibre 查询语法子集；通过 `calibredb` CLI 有限回写 | 不直接写 Calibre 数据库 | SQLite（只读） |
| **元数据抓取** `bs-metadata-sources` | 多源查询（Open Library、Google Books、豆瓣*、ISBN 类服务）；结果合并与置信度；封面下载；限流与缓存 | 不抓取违反服务条款的站点（*豆瓣需评估） | HTTP |
| **同步** `bs-sync` | 操作日志、HLC 时钟、冲突合并、推拉协议客户端；文件 blob 上传/按需下载；端到端加密（后期） | 不做服务器端业务逻辑（服务器单独设计） | HTTP、bs-library |
| **插件/扩展** `bs-plugins` | WASM 组件宿主（wasmtime + WIT 接口），按能力授权；扩展点：元数据源、导入器、导出器、转换步骤、设备配置 | 不允许任意原生代码、不开放文件系统全权限 | wasmtime |
| **AI** `bs-ai` | Provider 抽象（BYOK / 经 myatoms 代理）；元数据清洗、自动标签、问书（RAG + 引用）、高亮摘要、卡片生成；用户同意与数据最小化 | 默认关闭；默认不上传整本书 | HTTP、bs-search |
| **myatoms 对接** `bs-integrations` | 令牌管理（钥匙串）；高亮→atom 的映射；出站队列（outbox）、幂等重试；状态展示 | 不在本地复制 myatoms 的业务 | myatoms REST API |
| **任务调度** `bs-jobs` | 优先级队列、并发控制、取消、断点续跑（持久化到 DB）、进度事件 | — | tokio |

### 2.3 关键数据流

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

## 3. 数据模型

### 3.1 设计原则

- **主键用 UUIDv7**（有时间序、可离线生成、利于同步），在 SQLite 内另设 `INTEGER` rowid 加速 join。
- **每个可同步实体**都带 `updated_at`（HLC）、`deleted`（墓碑）和 `origin_device`。
- **多值字段规范化**（作者、标签、标识符），同时保存 Calibre 风格的排序键（`title_sort`、`author_sort`）。
- **自定义字段**用“定义表 + 类型化值表”实现，不走 EAV 大杂烩，也不像 Calibre 那样为每列建一张表。
- **锚点要稳健**：高亮同时保存 EPUB CFI、文本引用选择器（W3C Web Annotation 的 TextQuoteSelector：exact/prefix/suffix）和进度百分比。即使书文件更换版本或转换过，也能重新定位。

### 3.2 实体关系（草案）

```mermaid
erDiagram
  LIBRARY ||--o{ BOOK : contains
  BOOK ||--o{ BOOK_AUTHOR : has
  AUTHOR ||--o{ BOOK_AUTHOR : writes
  BOOK ||--o{ BOOK_TAG : has
  TAG ||--o{ BOOK_TAG : labels
  BOOK }o--o| SERIES : "in (with index)"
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

### 3.3 主要表（字段为草案）

| 表 | 关键字段 | 说明 |
|---|---|---|
| `book` | id, uuid, title, title_sort, subtitle, description(HTML 净化), pubdate, language[], rating, page_count, word_count, added_at, modified_at, read_status, hlc, deleted | `read_status`：未读/在读/读完/放弃 |
| `author` / `book_author` | name, sort_name, link; position | 有序多作者，含角色（作者/译者/编者） |
| `series` / `book.series_id, series_index` | name, sort_name | `series_index` 用 REAL，支持 1.5 |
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
| `op_log` | seq, hlc, device_id, entity, entity_id, field, value, synced | 同步用（见 4.6） |
| FTS5 虚拟表 `book_fts` | title, authors, series, tags, publisher, description, identifiers | 两套分词：`unicode61`（拉丁语系）+ `trigram`（CJK 子串） |

**书库文件布局（已决定：人类可读目录，见 Q5）**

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

### 3.4 与 Calibre metadata.db 的兼容与迁移策略

Calibre 书库的结构是：根目录下的 `metadata.db` 加上每本书的文件夹（`books.path` 为相对路径，文件夹内含 `cover.jpg`、各格式文件和 `metadata.opf` 备份）。主要表有 `books`、`authors`/`books_authors_link`、`tags`/`books_tags_link`、`series`/`books_series_link`、`publishers`、`ratings`、`languages`、`identifiers`、`comments`、`data`（格式列表）、`custom_columns` + `custom_column_N` + `books_custom_column_N_link`、`annotations`（Calibre 5 起）、`last_read_positions`、`preferences`（含保存的搜索和字段显示配置，JSON）、`library_id`（书库 UUID）。

**三种模式（已决定，见 Q4：1.0 只做 A + B，C 走 CLI 且后置）：**

| 模式 | 行为 | 风险 | 阶段 |
|---|---|---|---|
| **A. 只读挂载** | 以 `file:metadata.db?mode=ro` 打开，读入书目到内存索引和本地 sidecar 库（`~/.bookshelf/attached/<calibre_library_uuid>.db`，存我们自己的缩略图、阅读进度、高亮、索引）。通过文件 mtime / `PRAGMA data_version` 检测 Calibre 侧变化，增量刷新。**绝不在 Calibre 目录写任何文件**（包括 -wal/-journal、缩略图和锁文件）。 | Calibre 运行时正在写，我们可能读到中间状态：用短事务读取，失败就重试；Schema 随版本变化：探测加兼容层，并用多版本 fixture 测试 | M1 |
| **B. 导入 / 迁移** | 把元数据（含自定义列、标识符、保存的搜索、`annotations` 高亮、`last_read_positions`）转换为 Bookshelf 模型；文件优先用 **reflink**（APFS `clonefile` / Btrfs/XFS reflink，写时复制、零额外空间），不支持时复制；保留 `external_link` 映射，支持**重复执行的增量迁移**（按 `last_modified` 和 uuid）。 | 自定义列类型映射不完整：迁移报告逐项列出无法映射的字段。**不用硬链接**，Calibre 有时会就地改写文件 | M2 |
| **C. 有限回写** | 不直接写 `metadata.db`（其触发器依赖 Calibre 注册的 SQL 函数，比如 `title_sort()`，直接写库容易损坏）。改为调用用户已安装的 `calibredb`（独立进程）执行 `set_metadata` / `add` 等命令，覆盖评分、标签、已读状态、新增书等少量字段。 | `calibredb` 不能在 Calibre GUI 运行时操作本地书库（需要经 Content Server），要做检测并给出提示 | M5（视需求而定） |

**为什么不做真正的双向同步**：两套系统对同一数据的语义（作者排序、标签层级、自定义列）不完全一致，双向写入会导致无法收敛的“拉锯”，一旦出错就是用户最珍视的书库受损。只读加可重复迁移，已经覆盖“试用期并行使用、确认后切换”的真实路径。

**查询语法兼容**：Bookshelf 的查询语言采用 **Calibre 搜索语法的常用子集**（`author:`、`tag:`、`series:`、`#custom:`、`=` 精确匹配、`~` 正则、`and/or/not`、`rating:>3`、`date:>2020`），让保存的搜索可以直接迁移，老用户也不用重新学。语法自行实现（解析器是独立代码，不涉及代码复制）。

---

## 4. 关键技术选型与取舍

### 4.1 核心语言：**Rust（推荐）**

| 选项 | 优点 | 缺点 | 结论 |
|---|---|---|---|
| **Rust** | 性能和内存安全（要解析大量不可信文件）；Tauri 原生；通过 UniFFI 给 Swift/Kotlin 出绑定，移动端可复用；生态里有 rusqlite、Tantivy、wasmtime、pdfium-render、image | 学习曲线和编译时间；部分格式库（MOBI/FB2）需自写 | **推荐** |
| Go | 开发快，kepubify 是 Go 写的 | 移动端嵌入和 GUI 绑定弱，与 Tauri 不同栈 | 否 |
| C++ | 生态大（PoDoFo、MuPDF） | 安全性和开发效率差 | 否 |
| TypeScript（Node/Electron 主进程） | 与 myatoms 同栈 | 大书库性能和内存差，移动端无法复用 | 否 |
| Swift | Apple 平台一流 | 跨平台差（Windows 是 Calibre 用户主力平台） | 否 |

### 4.2 UI 框架：**Tauri 2 + React（已决定，见 Q3）**

| 选项 | 性能/体积 | 跨平台 | 开发效率 | 阅读器适配 | 风险 | 评价 |
|---|---|---|---|---|---|---|
| **Tauri 2**（系统 WebView + Rust） | 安装包约 10–30MB，内存远低于 Electron | macOS/Windows/Linux 加 iOS/Android（2.0 起，移动端功能和插件仍落后于桌面） | 高（Web 技术） | **极佳**：EPUB 本质是 HTML/CSS，WebView 就是最好的排版引擎 | Linux 的 WebKitGTK 性能和兼容性偏弱；三家 WebView 行为有差异 | **推荐** |
| Electron | 体积约 100MB+，内存高 | 桌面三平台一致（自带 Chromium） | 高 | 极佳 | 第一印象（“又一个 Electron”）与“性能超越 Calibre”的定位冲突；没有移动端 | 备选（如果 WebView 差异成为大问题） |
| 原生 SwiftUI（+ WinUI/GTK） | 最佳 | 每个平台重写 | 低（多套 UI） | EPUB 仍要嵌 WKWebView | 单人团队无法维护三套 UI | 否（移动端壳另议，见 4.7） |
| Flutter | 好（Skia/Impeller） | 全平台 | 中高 | **差**：EPUB 仍需 WebView 插件，混合渲染与文本选择、高亮很痛苦 | Dart 与 Rust 桥（flutter_rust_bridge）多一层 | 否 |
| Qt（C++/QML） / Slint | 好 | 全平台 | 中 | Qt WebEngine 体积大；Slint 没有成熟的富文本/HTML 能力 | Qt 商业许可/LGPL 合规；与 Calibre 观感同源，难以拉开差距 | 否 |
| Dioxus / egui（纯 Rust GUI） | 好 | 有 | 中低（生态尚浅） | 差 | 组件生态、无障碍和输入法（CJK IME）不成熟 | 否 |

**React 还是 Svelte**：Svelte 5 更轻，运行时开销更小，但性能瓶颈不在框架本身，而在“是否虚拟化和是否把数据放在 Rust 侧”。选 React 的理由：① 与 myatoms（Next.js）共享经验，甚至可共享组件和设计令牌；② 虚拟列表、拖放、表格等成熟库多（TanStack Virtual/Table、dnd-kit）；③ 招人和 AI 辅助编码的资料最多。**决定（Q3，2026-12-20）：React 19 + Vite（不用 Next.js），状态管理用 Zustand 或 TanStack Query 对接 Tauri 命令。** Svelte 不再作为备选；M0 只验证 Tauri WebView 的性能，不再重新比较框架。

**让 WebView 方案达到原生级性能的手段**：书目数据留在 Rust 内存里，UI 只拉可视窗口；封面走 `cover://` 自定义协议，返回预生成的 WebP/AVIF 缩略图并允许浏览器缓存；列表用固定行高和网格虚拟化；动画只用 transform/opacity；长任务全部放在 Rust 后台线程。

### 4.3 存储与索引：**SQLite（WAL）+ FTS5 + Tantivy（推荐）**

- **元数据主存储：SQLite**（rusqlite，WAL 模式，`synchronous=NORMAL`，同一时间单写多读）。SQLite 可靠、单文件，也便于“文件即书库”的心智模型；Calibre 也用它，迁移起来自然。
- **元数据即时搜索：内存索引优先，FTS5 兜底。** 5 万本的元数据只有几十 MB，启动时载入 Rust 内存，形成列式排序键和倒排索引，过滤和排序在内存中完成（亚毫秒到 10ms 级）。FTS5 负责简介、评论等长文本，以及内存冷启动前的查询。CJK 在 FTS5 中用 `trigram` 分词器做子串匹配。
- **正文全文：Tantivy**（MIT，Rust 版 Lucene）。几千本书的正文是 GB 级文本，FTS5 在相关性排序、增量合并和体积上都不如 Tantivy。中文分词用 `tantivy-jieba` 或 Lindera（日文/韩文也适用）。索引是**派生数据**，可删除重建，按需开启（“为这些书建立正文索引”）。
- **语义检索（可选，后期）**：`sqlite-vec` 或 Tantivy + 向量外置。嵌入模型可以在本地运行（ONNX/candle 小模型），也可以调用 API。只为高亮和用户选定的书建立嵌入。
- 不选 DuckDB（分析型，不适合 OLTP 和小事务）、RocksDB/LMDB（自建查询层成本高）、Postgres（不符合本地优先）。

### 4.4 EPUB / PDF 渲染方案

| 格式 | 推荐方案 | 理由 | 备选 |
|---|---|---|---|
| EPUB 2/3、MOBI/KF8(AZW3)、FB2、CBZ | **foliate-js**（MIT，纯 JS，支持分页/滚动、CFI、TTS 钩子、搜索），跑在 WebView 中；书内资源由 Rust 通过 `book://` 从 zip 中流式提供 | 一套引擎覆盖多数格式，**阅读器在桌面和移动端完全复用**；许可宽松；Readest 已验证它在 Tauri 中可用于生产。注意它没有正式 release，建议作为 git submodule 并锁定 commit，必要时维护我们自己的 fork | epub.js（BSD，维护较慢）；Readium（BSD-3，Swift/Kotlin 原生工具包，适合“原生移动壳”路线） |
| PDF：封面、文本、索引、元数据 | **PDFium**（Chromium 的 PDF 引擎，BSD 风格许可）+ `pdfium-render` crate（MIT/Apache-2.0）在 Rust 核心中使用 | 导入和索引必须在无 UI 时运行；PDFium 快且稳。PDFium 二进制需随包分发（各平台约 5–10MB；需确认预编译来源的许可证文本） | MuPDF：质量极高，但是 **AGPL**，除非整体 AGPL 或购买商业许可，否则不用 |
| PDF：阅读视图 | **M1 用 pdf.js**（Apache-2.0）在 WebView 中渲染，文本层、选择和高亮现成可用；**M3 视性能评估**是否改为 PDFium 渲染瓦片，经 `pdfpage://` 提供，配合自建文本层 | 先上线、再优化。大型扫描 PDF 上 pdf.js 偏慢，到时用 PDFium 瓦片替换 | 全程 PDFium（自建选择和高亮层，工作量大） |
| TXT/Markdown/HTML | 导入时轻量转换成 EPUB（自研），再走 foliate-js | 统一高亮锚点模型 | — |

**安全**：书中的 JavaScript 默认禁用（沙箱 iframe + 严格 CSP），不允许书内容访问网络；解压时限制总大小和条目数，并防路径穿越；PDFium 和自研解析器接入 fuzzing（cargo-fuzz）。

### 4.5 格式转换策略：**先借用、后自研、按频率排序**

**阶段 1（M2）——编排外部工具：**
- 检测用户已安装的 Calibre，以独立进程调用 `ebook-convert`（覆盖所有长尾格式）。**不随包捆绑 Calibre**（见 6.3 与 Q12），未安装时引导用户安装。
- `pandoc`（GPL-2.0+，同样作为独立进程调用）：DOCX/Markdown/HTML ↔ EPUB。
- 统一的 `ConversionPlan`：输入格式、目标格式、预设（按设备）、引擎选择、超时、产物校验（EPUBCheck 可选）。

> ⚠️ 合规说明：以独立进程调用 GPL 程序（命令行交互、不链接、不共享地址空间）一般不构成衍生作品。但“捆绑分发”和“深度集成”的边界需在**发布前请律师确认**。我们不复制、也不“参照改写” Calibre 源码，自研转换器只依据公开格式规范和我们自己的测试语料。

**阶段 2（M3 起）——自研高频路径（Rust）：**

| 优先级 | 转换 | 理由 | 难度 |
|---|---|---|---|
| 1 | EPUB 写入元数据和封面（导出/发送时） | 每次发送都会用到 | 低 |
| 2 | EPUB → KEPUB | Kobo 用户核心需求，算法简单（插入 `koboSpan` 等），可参考 kepubify（MIT）的思路 | 低 |
| 3 | TXT / Markdown / HTML → EPUB | 常见的自制内容 | 低 |
| 4 | FB2 → EPUB | 俄语和中文网文圈常用，XML 结构清晰 | 中 |
| 5 | CBZ/CBR ↔ EPUB（漫画） | 结构简单（CBR 需 unrar，许可需注意） | 中 |
| 6 | MOBI/AZW3（无 DRM）→ EPUB | 老书库常见；foliate-js 已能直接阅读，所以转换不急 | 中高 |
| 7 | DOCX → EPUB | 可长期交给 pandoc | 中 |
| — | EPUB → AZW3/MOBI | **低优先级**：“发送到 Kindle”已接受 EPUB 并由 Amazon 转换；USB 推送给 Kindle 时再借用 `ebook-convert` | 高 |
| — | PDF → EPUB | **不做**（任何工具效果都差），可以由 AI 辅助重排作为远期实验 | 极高 |

### 4.6 同步方案：**自研操作日志同步（已决定，见 Q7）**

**目标**：多台桌面加移动端同步元数据、书架、阅读进度和高亮笔记；书文件可选同步；离线可用；可自托管；以后可加端到端加密。

**设计要点：**
- **本地数据库是真相来源**，同步只是复制。所有可同步的写入在同一事务里追加到 `op_log`：`(hlc, device_id, entity, id, field, value)`。
- **时钟**：混合逻辑时钟（HLC），避免设备时钟漂移导致新数据被旧数据覆盖。
- **合并语义**（按实体类型）：
  - 元数据标量字段：**字段级 LWW**（两台设备分别改标题和标签，不会相互覆盖）；
  - 多值集合（标签、书架成员）：添加/删除带墓碑的集合语义（类 OR-Set）；
  - 高亮笔记：按高亮 UUID 独立，笔记正文用 LWW，冲突时保留副本（“冲突副本”而不是静默丢失）；
  - 阅读进度：每设备一行，不合并，UI 提示“在 iPad 上读到 63%，是否跳转”。
- **服务器**：一个很薄的 Rust 服务（axum + Postgres/SQLite），只存按 `server_seq` 排序的 op 流和每设备的游标；客户端用 `push(ops)` / `pull(since)`。服务器不理解业务字段，这也为将来的端到端加密留了空间。可提供 Docker 镜像自托管；官方托管版是潜在的收费点。
- **文件**：按 sha256 做内容寻址的 blob，上传到对象存储（S3/R2/MinIO），全局去重、断点续传。移动端按需下载。默认**只同步元数据、进度和笔记，书文件需用户显式开启**（见 Q8）。
- **备选及不选的原因**：
  - cr-sqlite（CRDT 化 SQLite）：思路很契合，但维护活跃度不确定，且 CRDT 会侵入 Schema；
  - Automerge / Yjs：面向文档协作，对“书库表”来说过重；
  - Turso/libSQL embedded replicas、PowerSync、ElectricSQL：成熟度和定价在变，会引入供应商依赖，可作为将来的替换实现；
  - 把 DB 放 iCloud/Dropbox：**会损坏数据，明令禁止**；
  - CloudKit：只限 Apple。
  之后可以增加“用户自带存储”后端（WebDAV/S3，只同步 op 分段文件和 blob），满足不想用托管服务的用户。

### 4.7 移动端策略：**先做“伴侣阅读器”，Tauri mobile 优先，原生壳为退路**

- **定位**：移动端在 1.x 阶段**不是完整的书库管理器**，而是：已同步书架的浏览与搜索、阅读、高亮和笔记、进度同步、FSRS 复习。书库整理和设备推送留在桌面。
- **方案 A（推荐先试）**：Tauri 2 mobile，**复用桌面的 React 阅读器 + foliate-js**，Rust 核心直接编进 App。优点是一套代码；风险是 Tauri 移动端的功能和插件仍落后于桌面（官方表态“可用于生产，但不是一等公民”），iOS 上的文件导入、后台同步等需自写插件。
- **方案 B（退路）**：SwiftUI / Jetpack Compose 原生壳，通过 **UniFFI** 调同一个 Rust 核心；阅读器仍可嵌 WebView 跑 foliate-js，或换成 Readium 工具包（BSD-3）。
- **决策门**：在 M4 开始时做 2–3 周的 spike，按“首屏时间、翻页流畅度、文本选择/高亮手感、包体积、App Store 审核”打分再定。**为保证可切换，从 M0 起核心 API 就按“UniFFI 可导出”的形状设计**（同步/异步边界清晰，数据结构平铺）。
- 平板（iPad）优先于手机，那是深度阅读和批注的主场景。

### 4.8 其他选型速览

| 领域 | 推荐 | 备注 |
|---|---|---|
| 异步运行时 | tokio | — |
| 图像/缩略图 | `image` + `fast_image_resize`，输出 WebP（必要时 AVIF） | 缩略图预生成三档（列表/网格/详情） |
| 元数据源 | Open Library（开放）、Google Books API（有配额和条款）、豆瓣（无官方开放 API，**需评估合规**）、ISBN 服务（商业付费，后期） | 不抓取 Amazon/Goodreads 页面（条款风险，且页面易变） |
| 插件 | WASM 组件模型（wasmtime + WIT），按能力授权 | 1.0 之后再开放，避免过早固化 API |
| AI | Provider 抽象，默认对接 Claude API（如 `claude-sonnet-5-5`、`claude-haiku-5-5`），也可经 myatoms 代理 | BYOK 密钥存钥匙串 |
| FSRS | `fsrs-rs`（open-spaced-repetition 官方 Rust 实现，许可需核实） | 放在哪一侧见 Q10 |
| 崩溃/遥测 | Sentry（崩溃，需用户同意）+ PostHog（匿名使用统计，需用户同意） | 默认关闭或首次启动时询问 |
| 自动更新 | Tauri updater（签名更新包） | 更新私钥离线保管 |
| MTP | macOS/Linux 用 libmtp（LGPL-2.1，动态链接），Windows 用 WPD API | macOS 没有系统级 MTP 支持 |

---

## 5. 性能目标与实现手段

### 5.1 基准环境

- **参考机**：Apple M1 / 16GB / SSD；Windows：4 核 i5 第 10 代 / 16GB / NVMe。另在 Linux（WebKitGTK）上测量但不设硬门槛。
- **基准书库**：用 Open Library 数据转储生成的合成 Calibre 书库，5 万本为标准档，10 万本为压力档（生成方法见第 9 节）。另用 3–5 个真实用户书库（脱敏、经用户同意）做回归。
- **对照**：同机测 Calibre 对应场景，结果写进对比报告（也是营销素材）。

### 5.2 量化目标（5 万本书库）

| 指标 | 目标（P95） | 测量口径 |
|---|---|---|
| 冷启动到可交互（首屏封面可见） | **≤ 1.0 s**（热启动 ≤ 0.4 s） | 进程启动 → 首屏所有封面绘制完成 |
| 首次挂载 Calibre 书库（5 万本） | 元数据可浏览 **≤ 3 s**；缩略图后台生成，不阻塞 UI | — |
| 元数据即时搜索（边输入边出结果） | **≤ 30 ms**（单次按键 → 结果渲染） | 含 IPC 与渲染 |
| 任意列排序 / 复合筛选 | **≤ 50 ms** | — |
| 正文全文搜索（已索引 5,000 本） | **≤ 200 ms** 返回前 50 条带摘录 | — |
| 封面墙滚动 | **60 fps 稳定（ProMotion 设备 120 fps）**，快速滚动时占位块 ≤ 100 ms 内被真实封面替换 | 丢帧率 < 1% |
| 批量导入 | 1,000 本 EPUB **≤ 60 s**（含元数据解析与缩略图），期间 UI 无卡顿 | — |
| 打开 EPUB 到首页 | **≤ 500 ms**（1MB 级 EPUB）；翻页 **≤ 16 ms** 帧时间 | — |
| PDF 首页 | **≤ 300 ms**；300 页 PDF 跳页 ≤ 150 ms | — |
| 内存 | 空闲时 **≤ 300 MB**（含 WebView） | — |
| 安装包 | **≤ 40 MB**（含 PDFium） | — |
| 同步 | 1,000 条变更的推拉 ≤ 2 s（良好网络） | — |

### 5.3 实现手段

1. **内存化的书目索引**：启动时用一条顺序扫描 SQL 把 5 万行读进 Rust 结构体数组（几十 MB），预计算排序键（含 ICU 排序 / 拼音排序），过滤用位图（roaring）。UI 只请求可视窗口 `(sort, filter, offset, limit)`。
2. **启动路径极简**：先显示窗口外壳和上次的视图快照，并行加载索引；不在启动时扫描文件系统（改用文件监听 + 后台低优先级对账）；推迟非必要初始化（插件、同步、AI）。
3. **缩略图管线**：导入时生成三档 WebP 缩略图，以 sha256 命名，长期缓存；用 `cover://` 协议返回，附 `Cache-Control: immutable`；可见区优先，预取滚动方向上的两屏；先显示 blurhash 和主色调占位。
4. **UI 虚拟化**：网格和列表都只渲染可视区及缓冲区，DOM 节点数恒定（< 300）；固定尺寸布局，避免重排；用 `content-visibility` 和 `will-change` 做合成层优化。
5. **IPC 精简**：批量命令、二进制通道（Tauri Channel / 原始字节）；不在 IPC 里传图片或大文本。
6. **后台任务**：bs-jobs 使用有界线程池，交互任务优先；IO 密集与 CPU 密集分池。
7. **SQLite 调优**：WAL、`mmap_size`、预编译语句缓存、覆盖索引、批量事务导入。
8. **阅读器**：按章节流式加载（不整本解压）；字体子集缓存；预渲染下一章节。
9. **性能预算进 CI**：基准测试（criterion + 启动/滚动的端到端脚本）在每次合并时运行，回退超过 10% 的改动不允许合并。

---

## 6. 系统设计之外的现实配合

### 6.1 测试设备（建议采购清单）

| 设备 | 用途 | 优先级 |
|---|---|---|
| Kobo Clara BW / Libra Colour（任选一台） | KEPUB、`KoboReader.sqlite` 进度和高亮读取、USB 大容量存储 | **P0**（Calibre 重度用户中 Kobo 占比高） |
| Kindle Paperwhite（2024 款，MTP） | 验证 MTP 路径；2024 款已取消网页端 USB 侧载，也需验证“发送到 Kindle” | **P0** |
| 旧款 Kindle（USB 大容量存储，二手即可） | 老设备路径、`My Clippings.txt` | P1 |
| 文石 Boox（Android 电子墨水） | OPDS、KOReader、局域网推送 | P2 |
| PocketBook | 欧洲用户多，USB 大容量存储 | P2 |
| iPad + iPhone、一台中端 Android 手机 | 移动端 | M4 前 |
| Windows 实体机（非虚拟机，测 WebView2 和 WPD/MTP）、Linux 机器或 VM | 跨平台 | M2 前 |

### 6.2 账号与基础设施

- **Apple Developer Program**（99 美元/年）：macOS 代码签名与公证（notarization）、iOS TestFlight 和上架。
- **Windows 代码签名**：推荐 **Azure Artifact Signing（原 Trusted Signing）**，按月计费，价格低，能较快积累 SmartScreen 信誉；备选 OV/EV 证书（硬件令牌，较贵）。需确认个人或公司主体的资格要求。
- **Google Play 开发者账号**（一次性 25 美元），M4 时需要。
- **Amazon 账号**：测试“发送到 Kindle”（需在 Amazon 中把发件邮箱加入“已认可的发件人”）。**发送方案**：用用户自己的 SMTP 或 Gmail/Outlook OAuth 发信，**不经我们的服务器中转用户的书文件**，以规避版权和隐私风险及邮件信誉问题。
- **域名、官网、落地页 + waitlist**；产品邮箱。
- **Tauri 更新签名密钥**（离线保管、备份）；GitHub 组织/仓库；CI（GitHub Actions，含 macOS/Windows/Linux 矩阵和签名流程）。
- **同步服务**（M3）：一台小型云主机或 Fly/Railway + 对象存储（Cloudflare R2）；隐私政策和用户协议（GDPR/个人信息保护法要求的数据导出与删除）。
- **myatoms**：为 Bookshelf 准备 OAuth 或个人令牌流程，以及 API 的幂等写入能力（见 Q9）。

### 6.3 许可与合规

- **Calibre（GPLv3）**：不复制、不改写其代码，也不把它的源码当作实现参考；只以独立进程调用 `ebook-convert` / `calibredb`；**默认不捆绑 Calibre**（检测用户已安装的版本）。**发布前请律师就“调用 GPL CLI”和“如果将来捆绑分发”两点给出书面意见。**
- **产品命名与商标**：名称里不使用 “Calibre”；对 “Kindle”、“Kobo” 只做描述性使用（“支持 Kindle”）。
- **DRM**：不在范围内；不提供绕过机制，也不在文档、社区或插件市场中提供指引（DMCA 1201 等法规风险）。插件市场条款需明文禁止。
- **第三方许可清单**（发布时自动生成 SBOM 与 NOTICE）：foliate-js（MIT）、pdf.js（Apache-2.0）、PDFium（BSD 风格）、pdfium-render（MIT/Apache-2.0）、Tantivy（MIT）、SQLite（公有领域）、libmtp（LGPL-2.1，**必须动态链接**并允许替换）、unrar（非自由许可，**谨慎**，优先 libarchive 或只支持 CBZ）、pandoc（GPL，仅作外部进程调用）。
- **元数据源条款**：Google Books API 的配额和缓存限制；豆瓣没有开放 API，抓取存在合规风险（可以改为“用户自己配置的插件”）；Open Library 需遵守礼貌限流并注明来源。
- **App Store**：GPL 类许可与 App Store 条款存在已知冲突（VLC 下架的先例）。客户端已定为 GPL-3.0（Q1），因此**从第一个外部贡献开始就必须签 CLA**，确保作者持有全部版权、能够自行上架；CLA 文本需在开源前准备好（建议参考 Apache ICLA 或使用 CLA Assistant）。
- **隐私**：本地优先，默认不上传任何内容；AI 与同步需明确授权；遥测需选择加入（opt-in）。

### 6.4 开源还是闭源（已决定：GPL-3.0 + CLA，见 Q1、Q2）

| 选项 | 利 | 弊 |
|---|---|---|
| **客户端开源（GPL-3.0）+ CLA，托管同步/AI 收费** | Calibre 用户群高度认同自由软件，信任门槛最低；社区可以贡献设备驱动和格式支持（长尾正是社区擅长的）；CLA 保留双许可和上架 App Store 的能力；闭源竞品无法直接拿走 | 需要维护社区和处理 PR；商业化只能依赖服务 |
| 宽松开源（MIT/Apache） | 最大化采用 | 可被闭源分叉“白嫖” |
| Open core（核心开源，高级功能闭源） | 灵活 | 边界划分容易引发社区争议 |
| 闭源（类 Obsidian 模式） | 迭代自由，商业化简单 | 在 Calibre 用户群中信任成本高，难以获得社区贡献 |

**决定（2026-12-20）**：采用第一行，客户端以 GPL-3.0 开源，外部贡献需签 CLA；商业模式为桌面免费，同步、AI 和移动端高级功能订阅，自托管同步免费（Q2）。其余三行保留作为决策背景。

注意：即使选择 GPL-3.0，**也坚持不复制 Calibre 代码**。一旦引入第三方 GPL 代码，就失去双许可和 App Store 的灵活性，我们也失去“清洁实现”的叙事。

### 6.5 早期用户获取

1. **建立期待（M0–M1）**：落地页 + waitlist，文案是“1 秒打开你的 Calibre 书库”；在 X / Mastodon / 即刻 / 少数派公开开发日志，放出与 Calibre 的速度对比视频。
2. **Alpha 招募（M1）**：从 waitlist 中挑 20–50 位**书库 ≥ 5,000 本**的用户，加上 myatoms 现有用户；建 Discord 或 Telegram 群；在应用内提供“一键提交匿名性能报告”。
3. **社区渠道（M2 Beta）**：MobileRead 论坛、r/Calibre、r/ebooks、r/kobo、r/kindle、r/selfhosted（同步服务自托管）、Hacker News（Show HN，以开源和性能为卖点）、V2EX、少数派、豆瓣读书相关小组、Product Hunt。
4. **内容营销**：“我的 Kindle/Kobo 高亮如何流进知识库”教程；“从 Calibre 迁移”指南；性能基准文章。
5. **与 myatoms 交叉导流**：Bookshelf 是 myatoms 高亮的主要入口之一，myatoms 用户也是 Bookshelf 的种子用户。
6. **衡量指标**：周活跃、导入书库规模分布、7 日/30 日留存、“不再打开 Calibre”自报比例、崩溃率。

---

## 7. 分阶段路线图（里程碑级）

> 时间顺序如下，不承诺具体周数。每个阶段的退出条件以验收标准为准。

### M0 — 技术验证（Spikes）

**内容**：最小原型验证最高风险的假设：
① Rust 只读打开 5 万本合成的 Calibre 书库，载入内存索引；
② Tauri + React 的虚拟化封面墙配合 `cover://` 协议；
③ foliate-js 在 Tauri 中显示 EPUB，并实现高亮（CFI + 文本引用）的往返；
④ PDFium 提取封面和文本；
⑤ FTS5 trigram 与 Tantivy + jieba 的中英文搜索；
⑥ Windows WebView2 与 Linux WebKitGTK 上的滚动表现。
同时搭好 CI 骨架、基准框架，以及合成书库生成器和 corpus-core 语料（第 9 节）。

**验收**：
- 在 M1 参考机上：冷启动 ≤ 1.0s，即时搜索 ≤ 30ms，封面墙 60fps（Windows 达标，Linux 记录数据）；
- 高亮在关闭并重开后准确恢复；
- 产出一份 1–2 页的“技术验证结论”（Q3 已定 React，M0 只需确认 Tauri WebView 方案达标；若 Windows 不达标，按 R3 启用应急方案）。

### M1 — 桌面 Alpha：“更快的 Calibre 书库浏览器 + 阅读器”（首发 macOS，见 Q6）

**内容**：只读挂载 Calibre 书库；创建 Bookshelf 自有书库并导入文件；元数据查看与编辑（自有书库）；查询语言（Calibre 子集）与智能书架；封面墙和列表视图；EPUB/MOBI/AZW3/FB2/CBZ（foliate-js）和 PDF（pdf.js）阅读；高亮、笔记、书签；高亮导出为 Markdown/JSON；本地崩溃日志。

**验收**：
- 5.2 中启动、搜索、滚动、打开书四项达标；
- **挂载前后 Calibre 书库目录逐文件 sha256 完全一致**（自动化测试）；
- 20 位以上 Alpha 用户用真实书库日常使用 2 周，零数据丢失报告；
- macOS 版签名并公证。

### M2 — 桌面 Beta：“日常可替代 Calibre”（加入 Windows）

**内容**：
- Calibre → Bookshelf 迁移（含自定义列、保存的搜索、Calibre 高亮和阅读位置），可重复增量执行，附迁移报告；
- 元数据抓取（Open Library / Google Books，中文源视 Q13 而定），合并重复书目；
- 转换编排（外部 `ebook-convert` / pandoc）；
- 设备：Kobo（USB、自研 KEPUB 转换、读取进度和高亮），Kindle（USB 大容量存储 + MTP、“发送到 Kindle”邮件、导入 `My Clippings.txt`）；
- LAN OPDS 服务；
- **myatoms 单向推送**；
- 自动更新；
- 可选的崩溃和遥测上报（opt-in）。

**验收**：
- 迁移 3 个以上真实大书库（≥ 2 万本），字段覆盖率 ≥ 99%（不可映射项全部出现在报告里）；
- 设备矩阵（Kobo、Kindle 2024 MTP、旧款 Kindle 大容量存储）在 macOS 和 Windows 上通过端到端测试脚本；
- 100 名以上 Beta 用户，≥ 50% 自报“本周未打开 Calibre”；
- 崩溃率 < 0.5% 会话；
- myatoms 推送幂等（重复推送无重复 atom）。

### M3 — 1.0：同步与跨平台完善

**内容**：
- 同步服务（托管版 + Docker 自托管）；多桌面同步元数据、书架、进度和笔记；可选的书文件同步；
- Linux 正式支持；
- 自研转换：EPUB 元数据嵌入、TXT/MD/HTML/FB2 → EPUB；
- 正文全文搜索（Tantivy，按需索引）；
- 评估 PDF 阅读改用 PDFium 瓦片渲染；
- 落实 Q1/Q2 的决定：公开 GPL-3.0 仓库与 CLA 流程，上线托管同步订阅（自托管免费）。

**验收**：
- 同步正确性：基于属性的测试（随机并发离线编辑、乱序到达）在 1 万轮中保证最终一致且无丢失；
- 3 台设备实测离线一周后合并正确；
- 5.2 中所有指标在 macOS 和 Windows 上达标；
- 发布前完成律师合规意见；
- 公开发布 1.0。

### M4 — 移动端伴侣 + 复习

**内容**：
- 方案 A/B 决策 spike（见 4.7）；
- iPad/iPhone 优先，Android 随后：同步书架浏览、阅读、高亮笔记、进度；
- FSRS 复习卡片（由高亮生成，位置见 Q10）；
- 与 myatoms 双向（视 Q9 而定）。

**验收**：
- 移动端打开已同步的书 ≤ 1 s，翻页流畅（≥ 55fps）；
- 高亮在桌面、移动和 myatoms 三端一致；
- 通过 App Store 和 Google Play 审核；
- TestFlight 用户 ≥ 100。

### M5 — 生态与智能

**内容**：
- WASM 插件系统（元数据源、导入/导出器、设备配置、转换步骤）和插件目录；
- AI 功能（问书附引用、自动标签和清洗、高亮摘要、卡片生成）；
- MOBI/AZW3 → EPUB 自研转换；
- 经 `calibredb` 的有限回写；
- KOReader kosync 兼容。

**验收**：
- 至少 5 个第三方插件；插件崩溃不影响主程序（沙箱隔离测试）；
- AI 功能需用户显式同意，有审计日志（显示发送了什么）；
- 自研转换在测试语料（第 9 节的 corpus-core）上通过 EPUBCheck 的比例 ≥ 95%。

---

## 8. 风险与开放问题

### 8.1 风险清单

| # | 风险 | 可能性 | 影响 | 缓解 |
|---|---|---|---|---|
| R1 | **范围失控**：Calibre 是 18 年的功能积累，用户会要求逐项对等 | 高 | 高 | 坚持 1.4 的“不做”清单；长尾功能交给外部 `ebook-convert` 和插件；路线图按用户频率排序 |
| R2 | **数据损坏或丢失**，毁掉信任 | 中 | 极高 | 只读挂载 Calibre；原件不可变；WAL + 定期自动备份 library.db；迁移前快照；“书库完整性检查”工具；同步的属性测试 |
| R3 | **WebView 跨平台差异**（尤其 Linux WebKitGTK 的性能和兼容性） | 中 | 中 | M0 实测；Linux 降级策略（减少动画）；最坏情况下 Linux 改用 Electron 构建（UI 代码可复用） |
| R4 | **Tauri 移动端成熟度不足** | 中 | 中 | 核心按 UniFFI 形状设计，保留原生壳退路；M4 决策门 |
| R5 | **设备驱动碎片化**（MTP 不稳定、固件更新改变行为、Amazon 收紧侧载） | 高 | 中 | 聚焦 Kobo + Kindle 主流型号；USB/MTP/邮件/OPDS 多路径；用户反馈的设备日志；社区插件补充长尾 |
| R6 | **格式转换质量**不如 Calibre，导致差评 | 中 | 中 | 默认使用 `ebook-convert`；自研只覆盖规则简单的路径，并设语料回归门槛 |
| R7 | **GPL 合规争议**（调用或捆绑 Calibre CLI） | 低 | 高 | 不捆绑、不复制；发布前请律师确认；保持清洁实现记录 |
| R8 | **元数据源条款或接口变动**（Google 配额、豆瓣封禁） | 中 | 中 | 多源冗余；缓存；把高风险源下放为用户插件 |
| R9 | **同类竞品**（Readest 等同栈项目快速补齐书库功能；Calibre 自身改进 UI） | 中 | 中 | 差异化放在大书库性能、Calibre 零迁移、设备工作流、myatoms 知识链路；尽快发布 Alpha 积累口碑 |
| R10 | **单人或小团队带宽**（同时还有 myatoms） | 高 | 高 | 严格分阶段；核心 + CLI 的可测试架构便于 AI 辅助开发；开源后吸纳社区贡献 |
| R11 | **foliate-js 无正式发布、依赖单一维护者** | 中 | 中 | 作为 submodule 锁定 commit，维护自有 fork；阅读器接口抽象化，必要时可替换为 Readium 或自研 |
| R12 | **CJK 体验**（分词、竖排、拼音排序、字体）被低估 | 中 | 中 | M0 就纳入中文测试；排序使用 ICU collation；阅读器测试竖排 EPUB |
| R13 | **大文件和恶意文件安全**（zip 炸弹、恶意 PDF、书内脚本） | 中 | 高 | 解析器 fuzzing；WebView 沙箱和 CSP；资源限额 |
| R14 | **AI 成本和隐私争议** | 中 | 中 | 默认关闭；BYOK；只发送检索出的片段；本地嵌入 |

### 8.2 需要 William 决定的开放问题

> 每项都给出推荐选项（★）。**Q1–Q7 已于 2026-12-20 决定，全部采用推荐选项（★）**；Q16（名称）已关闭。Q8–Q15、Q17 在对应阶段开始前决定。

| # | 问题 | 选项 | 推荐 / 决定 |
|---|---|---|---|
| **Q1** | 开源还是闭源？用什么许可？ ✅ | a) GPL-3.0 + CLA；b) MIT/Apache；c) Open core；d) 闭源 | **已决定 2026-12-20：采用推荐** ★ **a**：Calibre 用户群对自由软件的信任是最大的获客杠杆，CLA 保留双许可和 App Store 上架能力 |
| **Q2** | 商业模式 ✅ | a) 桌面免费，同步/AI/移动高级功能订阅；b) 一次性买断；c) 捐赠 | **已决定 2026-12-20：采用推荐** ★ **a**：与本地优先叙事一致，服务成本由订阅覆盖；自托管同步免费 |
| **Q3** | 前端框架 React 还是 Svelte ✅ | a) React；b) Svelte 5 | **已决定 2026-12-20：采用推荐** ★ **a**：与 myatoms 共享经验和组件，生态最大；性能靠架构保证 |
| **Q4** | Calibre 兼容深度 ✅ | a) 只读挂载 + 可重复迁移（1.0），有限回写后置；b) 1.0 就做双向；c) 只做一次性导入 | **已决定 2026-12-20：采用推荐** ★ **a** |
| **Q5** | 书库文件布局 ✅ | a) 人类可读目录（作者/标题），DB 记哈希；b) 内容寻址（哈希目录） | **已决定 2026-12-20：采用推荐** ★ **a**：用户可以在 Finder 中直接管理，也便于逃离（无锁定）；内容寻址只用于同步 blob 和缓存 |
| **Q6** | 首发平台顺序 ✅ | a) macOS → Windows（M2）→ Linux（M3）；b) 三平台同时 | **已决定 2026-12-20：采用推荐** ★ **a**：William 的开发机是 macOS；但 Windows 是 Calibre 用户大头，**不能晚于 Beta** |
| **Q7** | 同步后端 ✅ | a) 自研薄服务（托管 + 自托管 Docker），后加 WebDAV/S3；b) 只用用户自带网盘；c) 第三方同步引擎（Turso/PowerSync 等） | **已决定 2026-12-20：采用推荐** ★ **a** |
| **Q8** | 书文件是否默认云同步 | a) 默认只同步元数据、进度和笔记，文件需显式开启；b) 默认同步全部 | ★ **a**：成本、隐私、版权风险都更低 |
| **Q9** | myatoms 对接深度 | a) M2 先单向推送（Bookshelf → myatoms，幂等 upsert，用 external_id），M4 再评估双向；b) 一开始就双向 | ★ **a**。**前提**：myatoms 的 Personal REST API 需要支持按 external_id 幂等 upsert、删除同步，以及来源元数据（书名、作者、ISBN、位置、回链 `bookshelf://open?book=…&loc=…`），请确认现状或排入 myatoms 的计划 |
| **Q10** | FSRS 复习放在哪一侧 | a) myatoms 负责卡片和调度，Bookshelf 提供“从高亮生成卡片”和移动端复习入口；b) Bookshelf 本地自带完整的复习系统 | ★ **a**：避免两套卡片库；未连接 myatoms 的用户只提供导出。若坚持本地优先、离线复习，可改选 b，用 fsrs-rs 实现 |
| **Q11** | AI 策略 | a) 默认关闭，可选 BYOK 或 myatoms 账号代理，本地嵌入；b) 内置托管 AI 作为卖点；c) 不做 AI | ★ **a**，M5 落地；M2 可以先做低风险的“元数据清洗”试点 |
| **Q12** | 是否捆绑 Calibre / pandoc | a) 不捆绑，检测用户安装并引导；b) 捆绑 | ★ **a**（合规最简单，安装包也小） |
| **Q13** | 首发语言与市场 | a) 中英双语首发，包含中文元数据源和 CJK 体验；b) 先英文 | ★ **a**：中文圈对 Calibre 痛点感受强，是 William 的主场；英文圈是规模所在，两者兼顾成本不高 |
| **Q14** | 插件系统的时机与技术 | a) 1.0 之后，WASM 组件模型；b) 1.0 前，JS 插件；c) 不做 | ★ **a** |
| **Q15** | 移动端技术路线 | a) 先 Tauri mobile，M4 设决策门，原生壳（UniFFI）为退路；b) 直接原生壳 + Readium | ★ **a** |
| **Q16** | ~~正式产品名~~ | **已决定：Bookshelf**（2026-12-20） | 后续行动：M1 前完成商标检索、域名和 App Store 重名检查；名称通用，搜索可见度弱，建议用“Bookshelf – ebook library”之类的副标题和独立域名弥补 |
| **Q17** | 团队与投入 | a) William 主导 + AI 辅助，开源后吸纳贡献者；b) 招聘 1 名 Rust/桌面工程师 | ★ 先 **a** 做到 M1，用 Alpha 反馈决定是否 **b** |

---

## 9. 测试数据策略

**原则**：所有测试数据只来自公有领域或开放许可的合法来源，**不使用任何盗版来源**（影子图书馆、网盘资源、带 DRM 去除痕迹的文件一律不碰），也不把用户的真实书文件放进仓库或 CI。每个文件都记录来源和许可。

### 9.1 真实文件来源

| 来源 | 获取方式 | 用途 | 许可/注意 |
|---|---|---|---|
| **Project Gutenberg** | 使用官方镜像（`rsync` 镜像站，见 gutenberg.org 的 “Mirroring How-To”）和官方离线目录（`rdf-files.tar.bz2` / `pg_catalog.csv`）选书和下载。**不爬网站页面**，按官方要求限速 | EPUB2/EPUB3（带图和不带图）、纯文本、HTML；多语种（含中文古籍） | 美国公有领域；分发时遵守 PG 商标条款（去掉 PG 标头或保留许可文本） |
| **Standard Ebooks** | 从其 GitHub 组织 `standardebooks/*` 克隆源码仓库，用官方工具链（`se build`）自行构建 EPUB3/KEPUB/AZW3 | 高质量 EPUB3 基准；同一本书的 EPUB/KEPUB/AZW3 多格式对照（验证转换与 KEPUB） | 作品为公有领域，SE 自身的产出为 CC0 |
| **Internet Archive 公版书** | 只选标为公有领域（如 1929 年前出版的美国作品）或开放许可的条目，通过官方 API / `ia` CLI 下载 | **扫描版 PDF**（大文件、OCR 文本层）、DjVu（如需支持）、旧排版 EPUB | 逐条核对许可字段；不下载“借阅”（Controlled Digital Lending）类条目 |
| 自制样本 | 我们自己用 Sigil/Pandoc/脚本生成，或由公版书改造 | 难例和异常样本（见 9.3） | 自有，随仓库发布 |

### 9.2 合成书库（性能与规模测试）

- **元数据来源**：Open Library 官方数据转储（editions / works / authors 的月度 dump，开放数据），从中抽样 5 万（标准档）和 10 万（压力档）条记录。抽样时保留真实分布：多作者、长简介、丛书和序号、多语种（含中日韩）、多标识符（ISBN/OCLC）、缺失字段。
- **生成器**（`tools/synth-library`，Rust，可复现，固定随机种子）：
  - 直接写出 **Calibre 格式的 `metadata.db`** 加书目文件夹结构（`作者/标题 (id)/`、`cover.jpg`、`metadata.opf`），表结构对齐目标 Calibre 版本。生成器本身是一个“我们自己写的 Calibre 书库写入器”，只依据对公开书库格式的观察来实现，不复制 Calibre 代码。**生成后用真实 Calibre 打开校验**（`calibredb list` / `check_library`），确认 Calibre 认可这个书库；
  - 额外生成 20 个各类型自定义列、保存的搜索、Calibre `annotations` 记录，覆盖迁移路径；
  - **文件复用**：几百本真实书（来自 9.1）按格式轮流分配给 5 万到 10 万条书目。默认用硬链接或 reflink 指向同一份文件，避免 TB 级体积；需要真实 IO 时再展开为独立副本；
  - 封面：Open Library Covers 只用于小规模样本（遵守其限流政策，禁止批量抓取）。大规模封面由程序生成（纯色加书名渲染，尺寸和长宽比随机），以测试缩略图管线；
  - 多个 Calibre 版本的 schema 变体（6.x–9.x）各生成一份小书库作为 fixture。
- **产物管理**：合成书库不入 Git，CI 按种子现场生成或从缓存（对象存储）拉取；入 Git 的只有生成器、种子和清单。

### 9.3 格式覆盖矩阵（难例必须覆盖）

| 类别 | 样本 | 主要验证点 |
|---|---|---|
| EPUB2 | PG 旧版 EPUB、NCX 目录 | 元数据解析、目录、CFI 定位 |
| EPUB3 | Standard Ebooks、nav 文档、媒体覆盖层（如有）、MathML、SVG | 渲染、语义导航、高亮锚点 |
| 固定版式 EPUB | 绘本、漫画类公版 | 分页与缩放 |
| **中文竖排** | 自制：`writing-mode: vertical-rl` 加 `page-progression-direction="rtl"`；公版古籍（PG/IA 中文书改造） | 竖排分页、标点挤压、从右往左翻页、竖排中的高亮 |
| RTL | 阿拉伯语/希伯来语公版 | 方向与选择 |
| CJK 排序与搜索 | 合成书库中的中日韩标题和作者 | 拼音/ICU 排序、trigram 与 jieba 搜索 |
| MOBI / AZW3（KF8） | 由 Standard Ebooks 官方工具链生成的 AZW3；用自有 EPUB 经 `ebook-convert` 生成的 MOBI（仅限测试，不分发 Calibre） | 解析、阅读、转 EPUB |
| PDF | 文字版（自制和 LaTeX 生成）、IA 扫描版（大文件、OCR 层）、带大纲、加密但无 DRM 的密码 PDF | 封面和文本抽取、渲染性能、文本层高亮 |
| CBZ / CBR | 公版漫画扫描（IA），自制打包 | 图片序列、超大图片 |
| FB2 / TXT / Markdown / HTML | PG 文本、自制 FB2 | 导入转换 |
| 异常与恶意样本 | 损坏 zip、zip 炸弹、路径穿越条目、超大单图、错误编码、空文件、内含脚本的 EPUB、畸形 PDF | 不崩溃、资源限额、沙箱（也作为 fuzz 种子） |
| DRM 识别 | **只用自制的“带加密声明”的伪样本**（`META-INF/encryption.xml` 等标记），不使用任何真实 DRM 文件 | 正确识别并提示“受保护”，不尝试解密 |
| 设备目录 | 模拟 Kobo（`.kobo/KoboReader.sqlite`，由我们自建 schema 的空库加测试数据）和 Kindle（`documents/`、`My Clippings.txt`）的目录树 | 无实机 CI 中的设备流程 |

### 9.4 语料管理

- `corpus/manifest.toml` 记录每个文件的：来源 URL、获取方式、许可、sha256、格式标签、覆盖的难例类别。
- **corpus-core**（约 200–500 本，总量控制在几 GB 内）存放在对象存储中，CI 按 sha256 拉取；Git 里只存清单和小型自制样本（< 50MB）。
- 新增样本必须附来源和许可，否则 CI 拒绝；每季度复核一次来源许可。
- 用户提交的问题文件：只在用户明确授权后进入私有复现库，不进入公开语料，修复后删除。

---

## 附录 A：测试策略要点

- **语料与合成书库**：见第 9 节。
- **Calibre fixture**：用多个 Calibre 版本（6.x / 7.x / 8.x / 9.x）生成同一合成书库，在 CI 中验证挂载和迁移。
- **设备仿真**：在普通文件夹中模拟 Kobo（带 `.kobo/KoboReader.sqlite`）和 Kindle（`documents/`、`My Clippings.txt`）的目录结构，用于无设备 CI；实机端到端测试在发布前手动执行，并配有清单。
- **同步**：基于属性的测试（proptest），随机生成并发离线编辑序列，验证收敛和无丢失。
- **性能**：5.2 的指标全部自动化，结果进 CI 趋势图。
- **安全**：对各解析器做 cargo-fuzz，持续运行。

## 附录 B：参考资料

- Calibre 更新日志（9.20，2026-12-04）：https://calibre-ebook.com/whats-new
- Tauri 2.0 发布与移动端说明：https://v2.tauri.app/blog/tauri-2-0-0-release-candidate/ ；第三方 2026 年概况：https://www.mayhemcode.com/2026/07/build-mobile-and-desktop-apps-from-one.html
- foliate-js（MIT）：https://github.com/johnfactotum/foliate-js
- Readest（AGPL-3.0，Tauri + foliate-js）：https://flathub.org/apps/com.bilingify.readest
- pdfium-render（MIT/Apache-2.0）：https://github.com/ajrcarey/pdfium-render
- Readium 移动工具包（BSD-3）：https://github.com/readium/swift-toolkit
- Kindle MTP 变化：https://blog.the-ebook-reader.com/2023/09/01/kindle-scribe-now-supports-mtp-instead-of-usb-mass-storage-after-update/ ；2024 款 Kindle 取消 USB 侧载：https://www.androidauthority.com/2024-kindle-sideloading-3494778/
- 发送到 Kindle 支持 EPUB：https://www.gsmarena.com/you_can_now_upload_epub_books_to_your_kindle_over_email-news-54180.php ；格式淘汰动态：https://blog.the-ebook-reader.com/2026/04/13/send-to-kindle-wont-work-on-unsupported-kindles-amazon-phasing-out-older-formats/
- cr-sqlite：https://github.com/vlcn-io/cr-sqlite

> 以上库的许可证和成熟度为 2026-12 时的检索结论，**采用前需在各仓库的 LICENSE 文件与最新发布中复核**（尤其是 PDFium 预编译包、fsrs-rs、libmtp、unrar）。
