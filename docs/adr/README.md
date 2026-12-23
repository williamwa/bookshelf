# 决策记录（ADR）

> 下列记录大多写于改名之前：文中的 Bookshelf 就是现在的 Shelfmere（书屿），2026-12-23 改名。

> 每个重要的技术或产品决定一份记录。2026-12-20 的一批决定（DESIGN Q1–Q7、FEATURES §10、UI §8）是“全部采用推荐”一次性确认的，当时没有逐项比较备选。本目录逐项补上背景、真正考虑过的选项、证据和撤销成本，并诚实标注证据是否足够。

## 状态定义

| 状态 | 含义 |
|---|---|
| **已定** | 有实测或可引用的证据支撑，或 William 在看过选项和证据后明确选定（记录里写明日期和 D 编号，见 [open-questions §3](../open-questions.md#3-d-编号对照)）；推翻需要新证据或 William 改主意。 |
| **暂定** | 当前方向，但证据不足；记录里写明“什么证据能确认它”和“最晚何时确认”。 |
| **未定** | 还没有选；记录里给出选项和建议。 |
| **待 William 复核** | William 已经选过，但复核发现理由偏弱或与其他文档矛盾。**本次不改他的决定**，只列出问题，请他重新确认（汇总在 [open-questions.md](../open-questions.md)）。 |

“撤销成本”指在**当前阶段**推翻这个决定要付出的代价（低 / 中 / 高），并说明会随时间怎样变化。

## 索引

| # | 决策 | 状态 | 一句话 |
|---|---|---|---|
| [0001](0001-product-positioning.md) | 产品定位与 v1 范围 | 已定（D1 b、D2 a，2026-12-21） | Calibre 重度用户优先、桌面优先；v1 范围收紧 |
| [0002](0002-core-rust.md) | 核心语言 Rust | 已定 | M0 证明性能足够；UI 无关 crate + CLI |
| [0003](0003-desktop-shell-tauri.md) | 桌面壳 Tauri 2 + 系统 WebView | 暂定 | macOS 实测达标；Windows/Linux 未测 |
| [0004](0004-frontend-react.md) | 前端框架 React | 已定（D6 a：允许一个热点组件用原生 DOM） | 没比较过；M0 显示 React 提交占了搜索预算的一半以上 |
| [0005](0005-metadata-store-sqlite.md) | 元数据存储 SQLite + 内存索引 | 已定 | M0 实测 |
| [0006](0006-fulltext-tantivy.md) | 正文检索 Tantivy + jieba；简繁折叠 | 已定（检索引擎）/ 未定（匹配语义） | FTS5 trigram 对短中文查询太慢 |
| [0007](0007-reader-foliate-js.md) | 阅读引擎 foliate-js | 暂定 | 能用，但作者明说 API 不稳定、无发布 |
| [0008](0008-pdf-pdfium-pdfjs.md) | PDF：PDFium（核心）+ pdf.js（阅读） | 暂定（二进制来源已定：开发用 bblanchon，公开发布前自建） | 阅读视图未实测 |
| [0009](0009-calibre-compat.md) | Calibre 兼容：只读挂载 + 可重复迁移 | 已定（含首次默认只读挂载，D3 a） | 替代 FEATURES“默认复制迁移” |
| [0010](0010-library-layout.md) | 书库目录布局 | 待 William 复核 | 人类可读目录的改名、路径长度、Unicode 问题 |
| [0011](0011-import-copy-immutable.md) | 收书默认复制进书库；原件不可变 | 暂定 / 已定 | 复制默认合理；“原地模式”推迟 |
| [0012](0012-conversion.md) | 格式转换：借用 ebook-convert，不捆绑 | 暂定 | GPL-3 下捆绑在法律上反而可行，但不建议 |
| [0013](0013-sync.md) | 同步方案 | 待 William 复核（建议改为“未定，v1 后再选”） | v1 不需要同步，过早定死 |
| [0014](0014-mobile.md) | 移动端路线 | 未定（推迟到决策门） | Tauri mobile 官方承认不是一等公民 |
| [0015](0015-license-gpl3-cla.md) | 许可证 GPL-3.0 + CLA | 待 William 复核 | 方向合理；有几处后果没写清 |
| 0016 | （编号保留） | — | 不在公开文档中 |
| [0017](0017-ai-defaults.md) | AI 默认值 | 已定（D5 a：v1 无 AI，以后默认关） | 替代 FEATURES“默认开启” |
| [0018](0018-myatoms.md) | myatoms 集成深度 | 未定 | 依赖 myatoms API 现状 |
| [0019](0019-platform-order.md) | 平台顺序与跨平台验证 | 已定（顺序）/ 建议修改（验证时机；临时用 CI runner） | Windows 占 Calibre 用户 75% |
| [0020](0020-content-security.md) | 书内容安全：CSP 与沙箱 | 已定 | M0 中 `csp: null`，必须修 |
| [0021](0021-cbr-rar.md) | CBR / RAR 支持 | 未定 | unRAR 许可非自由 |
| [0022](0022-metadata-sources.md) | 元数据来源 | 暂定 | 豆瓣无开放 API |
| [0023](0023-product-ui-batch-review.md) | FEATURES §10 与 UI §8 批量决定复核 | 逐项 | 多数可保留；3 项建议复核 |

## 模板

```markdown
# ADR-NNNN 标题
- 状态：已定 / 暂定 / 未定 / 待 William 复核
- 日期：首次决定日期；本次复核日期
- 相关：其他 ADR、需求 ID、风险 ID

## 背景
## 考虑过的选项
## 证据（实测数据、带链接的来源；未核实的写“未核实”）
## 决定 / 当前方向
## 后果（好的、坏的）
## 撤销成本
## 怎样确认 / 何时重新审视
```
