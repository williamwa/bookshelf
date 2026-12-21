# ADR-0002 核心语言 Rust（UI 无关 crate + CLI）

- 状态：**已定**
- 日期：2026-12-20 首次；2026-12-21 复核
- 相关：ADR-0003、ADR-0005、ADR-0006、ADR-0014

## 背景

核心要解析大量不可信文件（zip、XML、PDF），要在 5 万–10 万本规模下做到亚 10ms 的过滤与排序，还要能被桌面壳、CLI、测试以及将来的移动端复用。

## 考虑过的选项

| 选项 | 优点 | 缺点 |
|---|---|---|
| **Rust** | 内存安全；性能；Tauri 原生；UniFFI 可导出 Swift/Kotlin；生态有 rusqlite、Tantivy、pdfium-render、ICU4X | 编译慢、学习曲线；MOBI/FB2 等解析要自写 |
| Go | 开发快；kepubify 用 Go | 移动端嵌入和 GUI 绑定弱，与 Tauri 不同栈 |
| C++ | 生态大（MuPDF、PoDoFo） | 解析不可信输入的安全性差 |
| TypeScript（Electron/Node 主进程） | 与 myatoms 同栈 | 大书库内存和 CPU 吃紧；移动端无法复用 |
| Swift | Apple 平台一流 | Windows 是 Calibre 用户主力平台（75%） |

这张表在旧稿中已有，比较是充分的。

## 证据（M0）

- 5 万本内存扫描搜索最差 p95 2.4ms；Rust 过滤 0.1–4ms；ICU 排序 12.6–41.7ms（M0 报告 §3）。
- 冷索引加载 5 万本 252–263ms（顺序预读后）。
- 核心常驻内存 107–118MB（5 万本）。
- 依赖许可全部与 GPL-3.0 兼容（M0 报告附录，530 个 crate）。

## 决定

Rust 核心，按 crate 拆分（bs-library、bs-search、bs-calibre…），附带 CLI；API 形状保持“UniFFI 可导出”（同步/异步边界清晰、数据结构平铺），为移动端保留选择。

## 后果

- 好：性能有余量；CLI 让测试和 AI 辅助开发容易。
- 坏：William 一人维护 Rust + React 两套技术栈；招人（Q17）时 Rust 桌面经验较稀缺。

## 撤销成本

高，且随代码量增长。目前只有 spike 代码，但没有理由撤销。

## 何时重新审视

只有在出现“Rust 生态缺失关键库且无法自写”时。目前没有迹象。
