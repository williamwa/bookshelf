# 测试与基准策略

> 状态：复核稿（2026-12-21）。§3–§6 移自 [DESIGN v0.1 §9 与附录 A](archive/DESIGN-v0.1.md#9-测试数据策略)，内容未删减，只更新了与 M0 结果冲突的地方。
> 基准代码在 `bench/`，合成书库生成器在 `tools/synth-library/`，M0 的方法与数据见 [M0-REPORT.md §2](M0-REPORT.md)。本文只链接它们，不重复其中的数字。

## 1. 测试层次

| 层次 | 内容 | 何时运行 | 作为门槛？ |
|---|---|---|---|
| 单元 / 属性测试 | Rust 核心各 crate；查询解析；排序键；简繁折叠；匹配语义 | 每次提交（CI） | 是 |
| 兼容测试 | 多个 Calibre 版本 schema 的 fixture 挂载与迁移；挂载前后 sha256 一致 | 每次提交（CI） | 是 |
| 安全测试 | 恶意样本集（ADR-0020）；cargo-fuzz | 每次提交跑样本集；fuzz 持续运行 | 样本集是 |
| 无头基准 | 核心层的加载、搜索、排序（criterion） | 每次合并（CI，三平台） | **只看趋势**：回退 > 10% 需说明 |
| 端到端性能 | 启动、即时搜索、封面墙、打开书（`bench/` 中的 WebView 测量） | 每个里程碑 + 发布前，**在参考机实体机上** | 是（N-x 的 P0 行） |
| 设备端到端 | Kobo、Kindle 实机清单 | 发布前手动 | 是（M3 起） |
| 用户书库回归 | 3–5 个真实书库（脱敏、经同意） | 每个里程碑 | 是（M2 起） |

**为什么 CI 基准不作门槛**：CI 虚拟机没有 GPU，且共享 CPU，fps 和端到端延迟没有意义（M0 报告 §4.1）。门槛只在实体参考机上判定。

## 2. 参考机与基准书库

| 平台 | 参考机 | 状态 |
|---|---|---|
| macOS | Apple M1 / 16GB / SSD | **尚未有**；M0 用的是 M2 Pro / 32GB（更快），需复测（需求 C9） |
| Windows | 4 核 i5 第 10 代或同级 / 16GB / NVMe，实体机（非 VM） | **尚未有**；临时用 GitHub Actions runner 出第一批数据（不作门槛，D9） |
| Linux | 任一实体机或 VM，WebKitGTK | 只记录，不设门槛 |

- **基准书库**：合成 Calibre 书库 `data/synth/lib-2k`（2000 本，生成方法见 §4）。书库相关的测试和基准默认都只用它（2026-12-23 起）。5 万本标准档和 10 万本压力档为节省磁盘已删除，**不再重新生成**；它们的实测结果保留在 [M1-PROGRESS.md](M1-PROGRESS.md) 和 [M0-REPORT.md](M0-REPORT.md)。
- **局限**：N-x 指标按 5 万本（N-13 按 10 万本）定义，在 lib-2k 上通过**不等于**达标，只能用来发现回退。
- **对照**：同机测 Calibre 对应场景，结果写入对比报告。

**测量口径**：统一用 P95；每项至少 30 次；记录机器型号、系统版本、电源模式、是否刚构建（M0 发现新构建二进制首次运行有 759ms 的一次性开销）。

## 3. 测试数据原则

所有测试数据只来自公有领域或开放许可的合法来源，**不使用任何盗版来源**（影子图书馆、网盘资源、带 DRM 去除痕迹的文件一律不碰），也不把用户的真实书文件放进仓库或 CI。每个文件都记录来源和许可。

### 3.1 真实文件来源

| 来源 | 获取方式 | 用途 | 许可/注意 |
|---|---|---|---|
| **Project Gutenberg** | 使用官方镜像（`rsync` 镜像站，见 gutenberg.org 的 “Mirroring How-To”）和官方离线目录（`rdf-files.tar.bz2` / `pg_catalog.csv`）选书和下载。**不爬网站页面**，按官方要求限速 | EPUB2/EPUB3（带图和不带图）、纯文本、HTML；多语种（含中文古籍） | 美国公有领域；分发时遵守 PG 商标条款（去掉 PG 标头或保留许可文本） |
| **Standard Ebooks** | 从其 GitHub 组织 `standardebooks/*` 克隆源码仓库，用官方工具链（`se build`）自行构建 EPUB3/KEPUB/AZW3 | 高质量 EPUB3 基准；同一本书的 EPUB/KEPUB/AZW3 多格式对照（验证转换与 KEPUB） | 作品为公有领域，SE 自身的产出为 CC0 |
| **Internet Archive 公版书** | 只选标为公有领域（如 1929 年前出版的美国作品）或开放许可的条目，通过官方 API / `ia` CLI 下载 | **扫描版 PDF**（大文件、OCR 文本层）、DjVu（如需支持）、旧排版 EPUB | 逐条核对许可字段；不下载“借阅”（Controlled Digital Lending）类条目 |
| 自制样本 | 我们自己用 Sigil/Pandoc/脚本生成，或由公版书改造 | 难例和异常样本（见 §5） | 自有，随仓库发布 |

## 4. 合成书库（性能与规模测试）

- **元数据来源**：Open Library 官方数据转储（editions / works / authors 的月度 dump，CC0），从中抽样（样本 10 万条，生成 lib-2k 时取用其中一部分）。抽样时保留真实分布：多作者、长简介、丛书和序号、多语种（含中日韩）、多标识符（ISBN/OCLC）、缺失字段。
- **生成器**（`tools/synth-library`，Rust，可复现，固定随机种子）：
  - 直接写出 **Calibre 格式的 `metadata.db`** 加书目文件夹结构（`作者/标题 (id)/`、`cover.jpg`、`metadata.opf`），表结构对齐目标 Calibre 版本（M0 用 9.21 的 schema）。生成后用真实 Calibre 打开校验，确认 Calibre 认可这个书库；
  - 额外生成 20 个各类型自定义列、保存的搜索、Calibre `annotations` 记录，覆盖迁移路径；
  - **文件复用**：几百本真实书（来自 §3.1）按格式轮流分配给各条书目。默认用硬链接或 reflink 指向同一份文件，避免体积膨胀；需要真实 IO 时再展开为独立副本；
  - 封面：Open Library Covers 只用于小规模样本（遵守其限流政策，禁止批量抓取）。大规模封面由程序生成（纯色加书名渲染，尺寸和长宽比随机），以测试缩略图管线；
  - 多个 Calibre 版本的 schema 变体（6.x–9.x）各生成一份小书库作为 fixture。
- **生成 lib-2k**（只在缺失时需要）：`cargo run --release -p synth-library -- --out data/synth/lib-2k --count 2000 --ol-sample data/ol/sample-100k.jsonl --files data/corpus`。APFS 上文件是克隆，`du` 显示约 7.5GB，实际占用小得多。
- **临时数据**：测试用 `tempfile`，结束即删。`bench/run.py` 每步结束后删除自己在 `bench/tmp` 的工作目录（`--keep-tmp` 保留），只留日志、报告和小书库 `ci-lib`；`bench/cold.sh`、`search-bench`、`ftsbench` 也会删除自己的磁盘映像和索引（后两个可加 `--keep`）。新增的测试和基准也必须这样做。
- **产物管理**：合成书库不入 Git，CI 按种子现场生成或从缓存拉取；入 Git 的只有生成器、种子和清单。
- **局限**（M0 报告 §5）：合成书库不能代表真实书库的“脏数据”（插件写入的列、损坏记录、超长路径）；正文语料是用 11 本真实书的段落合成的。因此 M0 收尾与 M1 要加入真实书库（风险 R19）。
- **许可说明**：`schema/calibre-9.21.sql` 是从 Calibre（GPL-3）导出的 schema，只用于测试工具，不随应用分发（ADR-0015）。

## 5. 格式覆盖矩阵（难例必须覆盖）

| 类别 | 样本 | 主要验证点 |
|---|---|---|
| EPUB2 | PG 旧版 EPUB、NCX 目录 | 元数据解析、目录、CFI 定位 |
| EPUB3 | Standard Ebooks、nav 文档、媒体覆盖层（如有）、MathML、SVG | 渲染、语义导航、高亮锚点 |
| 固定版式 EPUB | 绘本、漫画类公版 | 分页与缩放 |
| **中文竖排** | 自制：`writing-mode: vertical-rl` 加 `page-progression-direction="rtl"`；公版古籍（PG/IA 中文书改造） | 竖排分页、标点挤压、从右往左翻页、竖排中的高亮 |
| RTL | 阿拉伯语/希伯来语公版 | 方向与选择 |
| CJK 排序与搜索 | 合成书库中的中日韩标题和作者；**简繁对照集**；**匹配语义测试集**（词首 vs 子串） | ICU/拼音排序、简繁折叠、jieba 分词（FTS5 trigram 已在 M0 否决） |
| MOBI / AZW3（KF8） | 由 Standard Ebooks 官方工具链生成的 AZW3；用自有 EPUB 经 `ebook-convert` 生成的 MOBI（仅限测试，不分发 Calibre） | 解析、阅读、转 EPUB |
| PDF | 文字版（自制和 LaTeX 生成）、IA 扫描版（大文件、OCR 层，**含中文 OCR 汉字间空格**）、带大纲、加密但无 DRM 的密码 PDF | 封面和文本抽取、渲染性能、文本层高亮、OCR 规范化 |
| CBZ / CBR | 公版漫画扫描（IA），自制打包；**扩展名为 .cbr 的 ZIP** | 图片序列、超大图片；CBR 见 ADR-0021 |
| FB2 / TXT / Markdown / HTML | PG 文本、自制 FB2；GBK/Big5 编码中文 TXT | 导入转换、编码识别 |
| 异常与恶意样本 | 损坏 zip、zip 炸弹、路径穿越条目、超大单图、错误编码、空文件、**内含脚本 / 外链 / 表单 / meta refresh 的 EPUB**、畸形 PDF | 不崩溃、资源限额、CSP 与沙箱（ADR-0020；也作为 fuzz 种子） |
| DRM 识别 | **只用自制的“带加密声明”的伪样本**（`META-INF/encryption.xml` 等标记），不使用任何真实 DRM 文件 | 正确识别并提示“受保护”，不尝试解密 |
| 设备目录 | 模拟 Kobo（`.kobo/KoboReader.sqlite`，由我们自建 schema 的空库加测试数据）和 Kindle（`documents/`、`My Clippings.txt`）的目录树 | 无实机 CI 中的设备流程 |

## 6. 语料管理

- `corpus/manifest.toml` 记录每个文件的：来源 URL、获取方式、许可、sha256、格式标签、覆盖的难例类别。
- **corpus-core**（约 200–500 本，总量控制在几 GB 内）存放在对象存储中，CI 按 sha256 拉取；Git 里只存清单和小型自制样本（< 50MB）。
- 新增样本必须附来源和许可，否则 CI 拒绝；每季度复核一次来源许可。
- 用户提交的问题文件：只在用户明确授权后进入私有复现库，不进入公开语料，修复后删除。

## 7. 其他测试要点（原附录 A）

- **Calibre fixture**：用多个 Calibre 版本（6.x / 7.x / 8.x / 9.x）生成同一合成书库，在 CI 中验证挂载和迁移。
- **设备仿真**：在普通文件夹中模拟 Kobo 和 Kindle 的目录结构，用于无设备 CI；实机端到端测试在发布前手动执行，并配有清单。
- **同步**（v1 之后）：基于属性的测试（proptest），随机生成并发离线编辑序列，验证收敛和无丢失。
- **性能**：N-x 指标全部自动化，结果进趋势图。
- **安全**：对各解析器做 cargo-fuzz，持续运行。
- **断电**：导入与编辑中强杀进程，验证库不损坏（需求 R-1）。
