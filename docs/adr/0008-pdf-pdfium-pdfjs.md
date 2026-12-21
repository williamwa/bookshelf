# ADR-0008 PDF：核心用 PDFium，阅读视图用 pdf.js；二进制来源

- 状态：**暂定**（PDFium 核心用途有证据；阅读视图未实测）；二进制来源**已定**（William 2026-12-21，D7 选 a）
- 日期：2026-12-20 首次；2026-12-21 复核
- 相关：ADR-0015、需求 N-8、S-4、风险 R13、R15

## 背景

PDF 要在无 UI 时做封面、文本抽取、索引（核心），也要在阅读器里显示、选择、高亮（视图）。

## 考虑过的选项

| 选项 | 许可 | 用途 | 复核意见 |
|---|---|---|---|
| **PDFium + pdfium-render** | BSD-3（PDFium）；MIT/Apache-2.0（crate） | 核心：封面、文本、渲染 | M0 实测可用 |
| **pdf.js** | Apache-2.0 | 视图：文本层、选择现成 | foliate-js 已内置；**阅读视图性能未实测** |
| MuPDF | AGPL-3.0 或商业许可 | 两者 | 旧稿以“AGPL”排除。**复核**：客户端已定 GPL-3.0，GPL-3 第 13 条允许与 AGPL-3 模块组合，所以纯 GPL 发行版**可以**用 MuPDF；但这会使 CLA 带来的“另行授权（如 App Store 版）”失效，除非购买 MuPDF 商业许可。结论不变，但理由应写准确 |
| 全程 PDFium（自建选择层） | — | 视图 | 工作量大，留作 pdf.js 不达标时的方案 |

## 证据

- M0：PDFium 渲染 1600×2200 首页 102–210ms，跳页 77–341ms，封面 36–116ms；**dlopen 需 190ms，必须延迟加载**（M0 报告 §3、§4.6）。
- libpdfium 7.2MB。
- PDFium 来源：M0 用 [bblanchon/pdfium-binaries](https://github.com/bblanchon/pdfium-binaries)（仓库 MIT，GitHub Actions 每周自动构建，锁定 tag chromium/8179 与 sha256）。该仓库**没有声明构建来源证明、可复现性或签名**（2026-12-21 读取 README）。
- PDFium 捆绑组件许可：FreeType（FTL/GPL-2 双许可，选 FTL，FTL 与 GPL-3 兼容）、ICU、HarfBuzz、libjpeg-turbo、OpenJPEG 等，发布时必须附 `licenses/`（M0 报告附录；FTL 兼容性见 [GNU 许可列表](https://www.gnu.org/licenses/license-list.en.html)）。

## 当前方向

1. 核心继续用 PDFium，延迟加载。
2. 阅读视图 M1 用 pdf.js（经 foliate-js），**M1 必须实测**首页与跳页时间（N-8）；扫描版大 PDF 如不达标，再评估 PDFium 瓦片渲染。
3. **二进制来源（已定，2026-12-21，D7 选 a）**：开发期继续用 bblanchon 预编译包（锁哈希），**公开发布前**在我们自己的 CI 中从 PDFium 源码构建，发布版只用自建产物。理由：PDFium 解析不可信输入，是攻击面最大的依赖，供应链要可审计。

## 撤销成本

低到中：pdfium-render 之外的代码不依赖具体 PDF 引擎。
