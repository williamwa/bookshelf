# 开放问题

> 状态：复核稿（2026-12-21）。替代 [DESIGN v0.1 §8.2](archive/DESIGN-v0.1.md#82-需要-william-决定的开放问题)。
> 本文是未决问题的清单（含技术细节）。文中的 D 编号见 [§3](#3-d-编号对照)。已决定的问题记录在 [adr/](adr/README.md)。

## 1. 旧稿 Q1–Q17 的去向

| 旧编号 | 问题 | 现状 | 去向 |
|---|---|---|---|
| Q1 | 许可证 | 已定（GPL-3.0 + CLA）；补充细节待确认 | [ADR-0015](adr/0015-license-gpl3-cla.md)、D13 |
| Q2 | （编号保留） | — | 不在公开文档中 |
| Q3 | React vs Svelte | 已定 React；热路径例外已同意（D6 a，2026-12-21） | [ADR-0004](adr/0004-frontend-react.md)、D6 |
| Q4 | Calibre 兼容深度 | 已定；首次默认只读挂载（D3 a，2026-12-21） | [ADR-0009](adr/0009-calibre-compat.md)、D3 |
| Q5 | 书库布局 | 已定“人类可读”；细节待复核 | [ADR-0010](adr/0010-library-layout.md)、D4 |
| Q6 | 平台顺序 | 已定；Windows 验证提前 | [ADR-0019](adr/0019-platform-order.md) |
| Q7 | 同步后端 | 已定；建议推迟选型 | [ADR-0013](adr/0013-sync.md)、D8 |
| Q8 | 书文件是否默认云同步 | 未定（v1 后） | 同步里程碑；推荐不变：默认只同步元数据、进度、笔记 |
| Q9 | myatoms 对接深度 | 未定 | [ADR-0018](adr/0018-myatoms.md)、D12 |
| Q10 | FSRS 复习放在哪一侧 | 未定（v1 后） | v1 后；推荐不变：myatoms 负责 |
| Q11 | AI 策略 | 已定：v1 无 AI，以后默认关闭（D5 a，2026-12-21） | [ADR-0017](adr/0017-ai-defaults.md)、D5 |
| Q12 | 是否捆绑 Calibre / pandoc | 暂定不捆绑（理由更正） | [ADR-0012](adr/0012-conversion.md) |
| Q13 | 首发语言与市场 | FEATURES §10 #9 已定中英双语界面；“中文元数据源”部分未定 | [ADR-0022](adr/0022-metadata-sources.md) |
| Q14 | 插件系统时机与技术 | 未定（v1 后） | 推荐不变：1.0 之后，WASM 组件模型 |
| Q15 | 移动端技术路线 | 未定 | [ADR-0014](adr/0014-mobile.md) |
| Q16 | 产品名 | 已定 Shelfmere · 书屿（原名 Bookshelf，2026-12-23 改名） | 域名 shelfmere.com 已购买并启用；后续行动（商标、App Store 重名检查）见 [real-world-setup §2](real-world-setup.md#2-账号与基础设施) |
| Q17 | 团队与投入 | 未定 | M1 后用 Alpha 反馈决定；推荐不变 |

## 2. 本次复核新发现的问题

| # | 问题 | 何时必须定 | 去向 |
|---|---|---|---|
| N1 | ~~即时搜索的匹配语义~~ ✅ M1 采用推荐项“词首优先 + 子串兜底”（2026-12-22，书面规则见 ADR-0006） | — | [ADR-0006](adr/0006-fulltext-tantivy.md) |
| N2 | ~~简繁折叠的数据源~~ ✅ OpenCC 字表（Apache-2.0，已 vendor LICENSE）；地区词（“软件/軟體”）v1 不做（2026-12-22） | — | ADR-0006 |
| N3 | SQLite `synchronous=NORMAL` 还是 `FULL`（断电可能丢最后一个事务 vs 写入更慢） | M1 | [requirements R-1](requirements.md#32-可靠性) |
| N4 | PDF 阅读视图用 pdf.js 是否达标（N-8 未测），不达标是否改为 PDFium 瓦片渲染 | M1 | [ADR-0008](adr/0008-pdf-pdfium-pdfjs.md) |
| N5 | ~~PDFium 二进制来源~~ ✅ 已定（2026-12-21）：开发用 bblanchon，公开发布前 CI 自建 | — | ADR-0008、D7 |
| N6 | Calibre 自定义列在迁移后的形态（只读字段 vs 可编辑） | M2 | [requirements C8](requirements.md#4-文档之间的矛盾复核时发现) |
| N7 | Google Books 共享 key 是否需要后端代理（会引入自有服务） | M2 | ADR-0022 |
| N8 | ~~公开仓库的时间（M2 还是 1.0）~~ ✅ 已定：仓库公开（William，2026-12-23） | — | ADR-0015、D10、D13 |
| N9 | GPL-3.0-only 还是 or-later；CLA 形式 | 接受第一个外部贡献前 | ADR-0015、D13 |
| N10 | 首页在 v1 的内容（去掉“今日回顾”后是否还默认显示） | M3 | [ADR-0023](adr/0023-product-ui-batch-review.md) |
| N11 | 多个 Calibre 书库：一次合并 vs 分次迁移到同一书库 | M2 | ADR-0023、D15 |
| N12 | Linux 标题栏：自绘还是原生 | M3 | ADR-0023 |
| N13 | Calibre GUI 运行时 `calibredb` 能否操作本地书库（旧稿断言，官方文档未写明） | 仅在做回写时需要（已推迟） | [ADR-0009](adr/0009-calibre-compat.md) |
| N14 | 遥测：默认关闭还是首次启动征询 | M2 | FEATURES §9 二者都写了；推荐首次启动征询、默认不勾选 |

## 3. D 编号对照

其他文档用 D1–D17 指 William 在 2026-12-21 起逐项确认的问题。

| 编号 | 问题 | 现状 | 详情 |
|---|---|---|---|
| D1 | v1 的范围 | 已定（b：收紧） | [ADR-0001](adr/0001-product-positioning.md) |
| D2 | M1 前的用户访谈 | 已定（a：要做） | ADR-0001、[vision §5.2](vision.md#52-尚未验证的核心假设) |
| D3 | 首次打开 Calibre 书库的默认动作 | 已定（a：只读挂载） | [ADR-0009](adr/0009-calibre-compat.md) |
| D4 | 书库文件夹命名 | 未定（已按推荐方案实现） | [ADR-0010](adr/0010-library-layout.md) |
| D5 | AI 的默认值与 v1 范围 | 已定（a：v1 不含 AI） | [ADR-0017](adr/0017-ai-defaults.md) |
| D6 | React 热点组件的例外 | 已定（a：允许） | [ADR-0004](adr/0004-frontend-react.md) |
| D7 | PDFium 二进制来源 | 已定（a：公开发布前自建） | [ADR-0008](adr/0008-pdf-pdfium-pdfjs.md) |
| D8 | 同步方案是否推迟选型 | 未定 | [ADR-0013](adr/0013-sync.md) |
| D9 | 测试机器 | 部分已定（先用 CI runner；实体机未定） | [ADR-0019](adr/0019-platform-order.md)、[real-world-setup §1](real-world-setup.md#1-测试设备) |
| D10 | 仓库位置 | 已定（个人账号，2026-12-23 起公开） | [real-world-setup §2](real-world-setup.md#2-账号与基础设施) |
| D11 | Windows 签名主体 | 未定 | [real-world-setup §2.1](real-world-setup.md#21-windows-代码签名更正) |
| D12 | myatoms API 现状 | 未定 | [ADR-0018](adr/0018-myatoms.md) |
| D13 | 许可证细节（or-later、CLA 形式） | 未定 | [ADR-0015](adr/0015-license-gpl3-cla.md) |
| D14 | （编号保留） | — | 不在公开文档中 |
| D15 | 多个 Calibre 书库怎么迁移 | 未定 | [ADR-0023](adr/0023-product-ui-batch-review.md) |
| D16 | 自动更新的密钥与发布地址 | 未定 | [updates §1](updates.md#1-自动更新d16) |
| D17 | 崩溃报告的后端 | 未定（现在只存本机） | [updates §2](updates.md#2-崩溃报告d17) |
