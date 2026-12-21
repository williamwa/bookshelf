# ADR-0007 阅读引擎：foliate-js

- 状态：**暂定**（技术上可行；维护风险未解决）
- 日期：2026-12-20 首次；2026-12-21 复核
- 相关：ADR-0003、ADR-0008、ADR-0020、风险 R11

## 背景

需要一个能在 WebView 里渲染 EPUB/MOBI/AZW3/FB2/CBZ、支持分页、CFI 和高亮的引擎，并且最好在桌面和移动端复用。

## 考虑过的选项

| 选项 | 许可 | 优点 | 缺点 |
|---|---|---|---|
| **foliate-js** | MIT（[README](https://github.com/johnfactotum/foliate-js)） | 一套覆盖多数格式；Readest 在 Tauri 中生产使用；M0 验证可用 | **README 明说“不稳定，API 随时会变”，没有任何发布**；单一维护者（johnfactotum，也是 GTK 阅读器 Foliate 的作者）；约 1.2k star |
| epub.js | BSD（具体条款未核实） | 历史久、用户多 | 维护慢；不支持 MOBI/AZW3 |
| Readium（ts-toolkit / swift / kotlin） | BSD-3 | 有基金会背书，规范实现严谨；原生移动端工具包成熟 | Web 版成熟度需核实（**未核实**）；不支持 MOBI/AZW3 |
| 自研 | — | 完全可控 | 工作量极大 |

## 证据

- M0：16/16 本在新进程中高亮精确恢复（EPUB2/3、MOBI、KF8、竖排、繁中，选区跨元素）；EPUB 打开 24–257ms（M0 报告 §3）。
- 版本状态：[releases 页](https://github.com/johnfactotum/foliate-js/releases)无发布；M0 已作为 submodule 锁定在 commit `78914ae`。
- foliate-js 内置 zip.js（BSD-3）、fflate（MIT）、pdf.js（Apache-2.0）。
- README 的 Security 一节：不支持书中脚本；书内容经 `blob:` 与应用同源；WebKit 上 iframe sandbox 无效，**必须用 CSP**（详见 ADR-0020）。这是使用 foliate-js 的硬性前提。

## 当前方向

继续使用，但把维护风险当真：

1. 锁定 commit；在我们的组织下建 fork，升级是有意识的动作（读 diff + 跑高亮回归）。
2. 在 Rust/前端之间定义一层**阅读器适配接口**（打开、跳转、选区 → 锚点、锚点 → 选区、主题），我们的代码只依赖这层接口。这使将来换 Readium 或自研成为可能。
3. 高亮回归语料（corpus-core）是升级的门槛。

## 后果

- 好：一个引擎覆盖几乎所有格式。
- 坏：上游破坏性变更需要我们吸收；上游停止维护时要自己接手（代码量可控，纯 JS）。

## 撤销成本

中。锚点模型（CFI + TextQuoteSelector）是标准的，换引擎后数据可以保留；主要成本是重写适配层与排版设置。

## 何时重新审视

上游 6 个月无提交，或一次升级导致高亮回归失败且无法简单修复时。
