# 愿景与范围

> 状态：复核稿（2026-12-21），取代 `archive/DESIGN-v0.1.md` §1 与 `FEATURES.md` §0 中的定位部分。
> 本文回答三个问题：为谁做、不做什么、怎样算成功。具体功能见 [requirements.md](requirements.md)，路线见 [roadmap.md](roadmap.md)。

---

## 1. 一句话

**Shelfmere 是一个本地优先的个人电子书库：打开已有的 Calibre 书库就能用，找书快，阅读和笔记好用，读过的东西留得下来。**

它不打算在第一版就“取代 Calibre 的全部”。第一版的承诺更窄：**Calibre 重度用户日常的“找书—读书—做笔记”不再需要打开 Calibre**；转换、冷门设备、编辑器等长尾仍可交给 Calibre 本身。

## 2. 为谁做（按优先级）

| 优先级 | 用户 | 他们现在的痛点 | 第一版给他们什么 | 证据强度 |
|---|---|---|---|---|
| **P0** | **Calibre 重度用户**：书库 2k–100k 本，用 Calibre 多年，常有 Kobo/Kindle | 界面陈旧、大书库慢、阅读器和笔记弱；但书库离不开 Calibre | 零改动打开现有书库；1 秒级启动、即时搜索；好用的阅读器和高亮 | **弱**：来自经验判断，未做用户访谈（见 §5） |
| P1 | 深度阅读者 / 知识工作者（含 myatoms 用户） | 高亮分散在设备和 App 里，沉淀不下来 | 统一的笔记库，导出与 myatoms 推送 | 弱：myatoms 现有用户可以访谈验证 |
| P2 | 中文读者 | TXT 网文、扫描 PDF、简繁混杂、拼音排序 | 简繁互搜、拼音排序、编码识别 | 中：M0 已证实简繁不互通是真实问题 |
| 以后 | 多设备读者 | 进度和笔记不同步 | 同步与移动端（v1 之后） | — |

平台现实：Calibre 官方统计约 285 万活跃安装（60 天内启动过），其中 **Windows 约 75%、macOS 约 19%、其他约 6%**（[calibre-ebook.com/dynamic/calibre-usage](https://calibre-ebook.com/dynamic/calibre-usage)，2026-12-21 读取，页面未注明统计日期）。旧稿写的“约 290 万”基本一致；但**这个比例意味着 macOS 首发只覆盖约五分之一的目标用户**，Windows 必须在公开发布前达到同等质量（见 [ADR-0019](adr/0019-platform-order.md)）。

明确不以“只在手机上看书的轻度读者”为目标，Apple Books、Kindle、微信读书已经够好。

## 3. 不是什么（Non-goals）

以下在 v1 **不做**，其中带 ★ 的是永久不做：

- ★ 不做 DRM 移除，不提供相关插件接口或指引。遇到 DRM 文件只提示“受保护，无法打开”。
- ★ 不做书店，不提供盗版资源的发现或下载。
- ★ 不兼容 Calibre 插件；不复制 Calibre 源码（关于从 Calibre 导出的 schema 文件，见 [ADR-0015](adr/0015-license-gpl3-cla.md)）。
- ★ 不把活动中的 SQLite 数据库放进网盘同步（会损坏数据）。
- 不追求转换参数与 Calibre 对等；v1 的转换只做“发送到设备”需要的最少路径。
- v1 不做：自有云同步、移动端、插件系统、电子书编辑器、新闻抓取、内容服务器/OPDS、多用户、有声书、TTS、社交功能、多书库。
- v1 不写 Calibre 的 `metadata.db`，也不经 `calibredb` 回写。

## 4. 产品原则

沿用 `FEATURES.md` §0.2 的七条（默认就对、任务优先于工具、永远可撤销、快是功能、数据属于用户、AI 是助手、读过的要留下），补充两条在复核中暴露出的原则：

8. **先证据，后承诺。** 性能、平台、许可这类结论，只有实测或可引用的来源才能写成“已定”；否则标“暂定”并写明怎么确认。
9. **绝不伤害用户的现有书库。** 对 Calibre 书库目录零写入，用自动化测试守住（逐文件 sha256 前后一致）。

## 5. 怎样算成功

### 5.1 v1（公开 1.0）成功指标

| 指标 | 目标 | 怎么测 |
|---|---|---|
| 迁移门槛 | Calibre 用户从下载到看到自己书库的封面墙 ≤ 2 分钟，且 Calibre 目录零写入 | 首次启动漏斗埋点（需 opt-in）+ 自动化测试 |
| 替代程度 | Beta 用户中 ≥ 50% 自报“过去一周没有打开 Calibre” | 每周一题的应用内问卷 |
| 留存 | 30 日留存 ≥ 40%（以至少打开一次书库为活跃） | opt-in 统计 |
| 可靠性 | 零数据丢失报告；崩溃率 < 0.5% 会话 | 崩溃上报（opt-in）+ 用户反馈 |
| 性能 | [requirements.md §3](requirements.md#3-非功能需求) 中 P0 指标在 macOS 与 Windows 参考机上全部达标 | 基准脚本，见 [testing.md](testing.md) |

这些数字是**初定的目标**，不是基于数据的预测；Alpha 后用真实数据校准一次。

### 5.2 尚未验证的核心假设

| # | 假设 | 如果错了 | 怎么验证 | 最晚时间 |
|---|---|---|---|---|
| H1 | Calibre 重度用户愿意为“更快、更好看、阅读更好”换工具，即使转换和设备仍要靠 Calibre | 第一版价值不成立，需要更早做设备/转换 | 访谈 10–15 位书库 ≥ 5k 的 Calibre 用户；落地页 waitlist 转化 | M1 开始前 |
| H2 | 速度是主要卖点（“1 秒打开”） | 营销重点要换成阅读/笔记 | 访谈 + Alpha 用户自述 | M1 Alpha |
| H3 | 高亮流入 myatoms 对用户有价值 | myatoms 集成降级为普通导出 | myatoms 用户访谈；推送功能使用率 | M3 |
| H4 | 有人会为同步/AI 订阅付费 | 商业模式需调整（见 [ADR-0016](adr/0016-business-model.md)） | 定价页假门测试 / 预售意向 | v1 之后、做同步之前 |
| H5 | 中文用户是主场之一 | 中文元数据源和 CJK 投入可降级 | waitlist 语言分布 | M1 |

## 6. 早期用户获取

（自 `archive/DESIGN-v0.1.md` §6.5 迁移，内容未改，只补了与假设的对应。）

1. **建立期待（M0–M1）**：落地页 + waitlist，文案“1 秒打开你的 Calibre 书库”；公开开发日志与速度对比视频。→ 验证 H1、H2、H5。
2. **Alpha 招募（M1）**：从 waitlist 挑 20–50 位书库 ≥ 5,000 本的用户 + myatoms 用户；Discord/Telegram 群；应用内一键提交匿名性能报告。
3. **社区渠道（Beta）**：MobileRead、r/Calibre、r/ebooks、r/kobo、r/kindle、r/selfhosted、Hacker News、V2EX、少数派、豆瓣小组、Product Hunt。
4. **内容营销**：设备高亮进知识库教程、迁移指南、性能基准文章。
5. **与 myatoms 交叉导流**。
6. **衡量**：周活跃、书库规模分布、7/30 日留存、“不再打开 Calibre”自报比例、崩溃率。

## 7. 竞品与差异

- **Calibre**：仍在快速迭代（旧稿记录 9.20 于 2026-12-04 发布，M0 用的是 9.21）。护城河：转换、设备驱动、元数据抓取、插件。
- **Readest**：AGPL-3.0-or-later，Next.js + Tauri 2 + foliate-js，覆盖桌面、移动、Web（[GitHub readest/readest](https://github.com/readest/readest)，许可以仓库为准）。**技术栈和我们几乎相同，而且已经跨平台上线**，是最直接的威胁：如果他们补上书库管理，我们的差异只剩 Calibre 兼容深度、大书库性能和 myatoms。这一点在旧稿中被低估，列为风险 R9（见 [risks.md](risks.md)）。
- 其他：Apple Books、Kindle、KOReader、Moon+ Reader、Readwise Reader（知识侧）、calibre-web（Web 侧）。
