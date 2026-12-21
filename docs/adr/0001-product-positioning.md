# ADR-0001 产品定位与 v1 范围

- 状态：**暂定**（定位方向保留；v1 范围收紧需 William 确认，见 DECISIONS D1）
- 日期：2026-12-20 首次；2026-12-21 复核
- 相关：[vision.md](../vision.md)、[requirements.md §1.4](../requirements.md#14-v1-明确砍掉相对-features-72)、[roadmap.md](../roadmap.md)、风险 R1、R10

## 背景

旧稿的定位是“Calibre 的继任者”，第一版目标是“一个 Calibre 用户在 10 分钟内完成迁移，之后一个月不需要再打开 Calibre”（FEATURES §7.1）。为达到这个目标，FEATURES §7.2 的第一版范围几乎包含了全部核心功能：迁移、导入、整理、元数据补全、全文搜索、8 种格式的阅读器、Kindle（USB+MTP+邮件）与 Kobo、自动格式转换、myatoms 双向同步、AI 四项。

团队是 William 一人加 AI 辅助（Q17），他同时还在做 myatoms（R10）。

## 考虑过的选项

| 选项 | 内容 | 优点 | 缺点 |
|---|---|---|---|
| A. 旧稿范围 | FEATURES §7.2 全部 | 一次满足“不再打开 Calibre” | 一人团队下首个公开版本可能拖到很晚；设备逆向和转换是 Calibre 的强项，最容易被比下去 |
| **B. 分层交付（建议）** | M1 只做“只读挂载 + 浏览/搜索 + 阅读/高亮”私测；M2 自有书库与迁移；M3 设备与 myatoms 后发 1.0 | 每一步都有可用产品和真实反馈；最早在 M1 就能验证核心假设 H1/H2 | 1.0 前不能宣称“替代 Calibre” |
| C. 只做阅读器 | 不做书库管理，和 Readest 正面竞争 | 最小 | 放弃最大的差异点（大书库与 Calibre 兼容），而 Readest 已跨平台上线 |

## 证据

- M0 证明“只读打开 5 万本书库 + 封面墙 + 阅读器 + 高亮”这条最小路径在 macOS 上性能可达（M0 报告 §3）。
- 没有用户访谈或 waitlist 数据支持“速度是首要卖点”或“Calibre 用户会为此迁移”（未验证假设 H1、H2）。
- Calibre 用户 75% 在 Windows（[calibre-usage](https://calibre-ebook.com/dynamic/calibre-usage)）。

## 决定 / 当前方向

保留 P0 用户与差异化方向不变。**建议**采用 B：v1（1.0）= M1 + M2 + M3，砍掉的项目见 requirements.md §1.4。M1 之前做 10–15 位 Calibre 重度用户访谈。

## 后果

- 好：每个里程碑都能独立发布；范围失控风险（R1）下降。
- 坏：1.0 的营销口径要从“Calibre 继任者”改为“为 Calibre 用户做的更快的书库与阅读器”；部分用户会因为缺少某个设备功能而不迁移。

## 撤销成本

低。这是范围和顺序的决定，代码层面没有锁定。

## 怎样确认

- 访谈和 waitlist 结果（M1 开始前）。
- M1 Alpha 用户两周使用后的自述：最缺的三个功能是什么。
