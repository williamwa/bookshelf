# ADR-0003 桌面壳：Tauri 2 + 系统 WebView

- 状态：**暂定**（macOS 有证据；Windows/Linux 无实测，见“怎样确认”）
- 日期：2026-12-20 首次（Q3 连同 React 一起决定）；2026-12-21 复核
- 相关：ADR-0004、ADR-0019、风险 R3、需求 N-1…N-6

## 背景

阅读 EPUB 本质上是排版 HTML/CSS，WebView 是现成最好的排版引擎；书库界面又要求原生级的滚动和搜索手感。

## 考虑过的选项

| 选项 | 优点 | 缺点 | 复核意见 |
|---|---|---|---|
| **Tauri 2（系统 WebView）** | 包小（M0：二进制 13.5MB + PDFium 7.2MB）；Rust 原生；同一套 UI 理论上可用于移动端 | 三个平台三种 WebView（WKWebView / WebView2 / WebKitGTK），行为和性能不同；Linux WebKitGTK 普遍被认为偏弱（**未实测**） | 选择合理，但“三种引擎”的风险只在 macOS 上排除了 |
| Electron | 自带 Chromium，三平台行为一致；成熟 | 体积约 100MB 级；内存高；与“比 Calibre 快”的形象冲突；没有移动端 | **应作为 Windows/Linux 不达标时的真实备选**，UI 代码可大部分复用，核心可通过 N-API 或子进程接入 |
| 原生（SwiftUI / WinUI / GTK） | 性能最好 | 一人团队维护多套 UI 不现实；EPUB 仍需嵌 WebView | 否 |
| Flutter | 全平台、渲染一致 | EPUB 仍要 WebView 插件，混合渲染下文本选择与高亮很难做 | 否 |
| Qt / Slint | 原生性能 | Qt WebEngine 大，LGPL/商业许可；Slint 无富文本 | 否 |
| Dioxus / egui | 纯 Rust | 生态浅；CJK 输入法、无障碍不成熟 | 否 |

## 证据

- **macOS（M2 Pro，WKWebView）**：封面墙 59.9fps、掉帧 0.21%；占位替换 p95 14–20ms；冷启动约 0.54s；即时搜索 p95 28–30ms（零余量）；热启动 p95 414–440ms（**不达标**）。来源：M0 报告 §3。
- **Windows（WebView2）、Linux（WebKitGTK）**：**没有任何数据**。CI 已写好但一次未运行；CI 虚拟机无 GPU，fps 不能作为验收（M0 报告 §4.1、§5）。
- WebKit 对后台窗口重度节流（M0 报告 §4.2）→ 后台工作必须在 Rust 侧（架构铁律 6）。
- Tauri 移动端的成熟度见 ADR-0014；这里只讨论桌面。

## 当前方向

继续 Tauri 2。**M0 的结论“现在不启用 R3 应急方案”成立，但只对 macOS 成立。**

## 后果

- 好：小包体、低内存；阅读器与 UI 同一技术栈。
- 坏：每个 UI 性能问题都要在三种引擎上分别验证；WKWebView 默认限 60Hz，120Hz 不可控。

## 撤销成本

当前**低到中**：UI 只有 spike；换 Electron 主要是重写 IPC 层与自定义协议。M2 之后变高（每个平台的打包、更新、签名流程都已建立）。所以**必须在 M1 结束前拿到 Windows 实机数据**。

## 怎样确认

在 Windows 实机（不是虚拟机）上跑完整基准：封面墙 ≥ 58fps 且掉帧 < 1%、即时搜索 p95 ≤ 30ms、冷启动 ≤ 1.0s。若不达标且无法通过降级（减少动画、降低封面分辨率）修复，触发 R3：评估 Windows 用 Electron 构建。Linux 只记录数据。
