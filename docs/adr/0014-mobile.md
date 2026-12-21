# ADR-0014 移动端路线

- 状态：**未定**（推迟到移动端里程碑开始时的决策门；旧稿 Q15 本来就未决定）
- 日期：2026-12-20 提出；2026-12-21 复核
- 相关：ADR-0002、ADR-0003、ADR-0007、ADR-0013、ADR-0015

## 背景

旧稿推荐：先试 Tauri 2 mobile 复用 React 阅读器 + foliate-js；退路是 SwiftUI/Compose 原生壳经 UniFFI 调 Rust 核心，阅读器嵌 WebView 或换 Readium。

## 证据

- Tauri 官方在 2.0 RC 公告中承认曾“过度承诺移动端为一等公民”，并说明**并非所有桌面功能和插件都已移植到移动端**（[Tauri 2.0 RC 公告](https://v2.tauri.app/blog/tauri-2-0-0-release-candidate/)）。二手来源称已有生产应用使用 Tauri 移动端，但移动端仍是较新的路径（[2026-07 概述](https://www.mayhemcode.com/2026/07/build-mobile-and-desktop-apps-from-one.html)，非官方）。
- Readest 用 Tauri 2 + foliate-js 已上架移动端（说明路线 A 可行；具体体验**未评估**）。
- App Store 与 GPL 的关系见 ADR-0015。

## 选项

| 选项 | 优点 | 缺点 |
|---|---|---|
| A. Tauri mobile | 一套代码；阅读器直接复用 | 插件缺口；iOS 文件导入、后台同步需自写原生插件 |
| B. 原生壳 + UniFFI + WebView 中的 foliate-js | 原生手感；阅读器仍复用 | 两套 UI |
| C. 原生壳 + Readium | 阅读器原生、成熟 | 阅读器不复用；不支持 MOBI/AZW3 |

## 当前方向

不选。保留两条低成本的准备：核心 API 保持 UniFFI 可导出（ADR-0002）；阅读器适配层（ADR-0007）。决策门：移动端里程碑开始时 2–3 周 spike，按首屏时间、翻页流畅度、选择/高亮手感、包体积、审核风险打分。

## 撤销成本

现在为零。
