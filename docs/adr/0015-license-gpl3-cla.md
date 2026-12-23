# ADR-0015 许可证：客户端 GPL-3.0 + CLA

- 状态：**待 William 复核**（方向保留；本次补齐了几处旧稿没写清的后果，请确认能接受）
- 日期：2026-12-20 首次（DESIGN Q1、§6.3–6.4）；2026-12-21 复核
- 相关：ADR-0008、ADR-0012、ADR-0016、ADR-0021、风险 R7

> 本文不是法律意见。下面区分了“许可证文本或权威机构明说的”和“我们的推断”。发布前仍需律师书面意见。

## 背景

William 于 2026-12-20 决定：客户端 GPL-3.0 开源，外部贡献签 CLA，保留双许可与 App Store 上架能力。理由：Calibre 用户群认同自由软件；社区可贡献长尾；闭源竞品不能直接拿走。

## 考虑过的选项（旧稿 §6.4）

GPL-3.0 + CLA（选定）、MIT/Apache、开放核心、闭源。旧稿的比较是合理的，本次不重做，只补后果。

## 证据（已核实）

- GNU 许可证兼容列表（[gnu.org/licenses/license-list](https://www.gnu.org/licenses/license-list.html)）：Apache-2.0 与 GPLv3 兼容（与 GPLv2 不兼容）；LGPLv2.1 与 GPLv3 兼容；FreeType 许可（FTL）与 GPLv3 兼容；MPL-2.0 可间接兼容；AGPLv3 可依 GPLv3 第 13 条与 GPLv3 程序组合。
- unRAR 许可为非自由许可，禁止用其源码重建 RAR 压缩算法；Fedora 因此不收录（[Fedora Licensing:Unrar](https://fedoraproject.org/wiki/Licensing:Unrar)，[SPDX UnRAR](https://spdx.org/licenses/UnRAR.html)）。
- VLC 在 2011 年 1 月从 App Store 下架，起因是 VLC 一位版权持有人援引 GPL 投诉；FSF 认为 App Store 条款与 GPL 冲突。这些来源都是 2010–2011 年的，App Store 条款此后有变化，**目前是否仍冲突没有权威结论**。
- Readest（AGPL-3.0）在 App Store 上架（据其官网，**未核实其如何处理许可证问题**）。

## 补齐的后果

| 事项 | 结论 | 依据强度 |
|---|---|---|
| 调用 Calibre 的 `ebook-convert` / `calibredb` | 两个 GPL-3 程序，无许可冲突（旧稿把它当风险是因为当时客户端许可未定） | 推断，强 |
| 捆绑 Calibre | GPL-3 下允许（需提供对应源码）；但会让未来的非 GPL 版本（CLA 双许可的用途）不能捆绑 | 推断，强 |
| PDFium（BSD 类，含 FreeType 等第三方组件） | 与 GPL-3 兼容；与非 GPL 版本也兼容 | 许可证文本 |
| MuPDF（AGPL-3 或商业） | 技术上可与 GPL-3 组合（§13），但会让整体受 AGPL 网络条款影响，且**破坏 CLA 双许可**（除非购买 Artifex 商业许可）。所以“不用 MuPDF”的结论不变，理由更正为此 | GNU 列表 + 推断 |
| unrar 源码 | 非自由许可，与 GPL 的兼容性有争议，**不链接** | Fedora/SPDX |
| libmtp（LGPL-2.1） | GPL-3 下兼容；非 GPL 版本必须动态链接 | GNU 列表 |
| `tools/synth-library/schema/calibre-9.21.sql`（M0 从 Calibre 运行结果抓取的 schema） | 这是测试工具，不随应用分发。若将来迁移代码内嵌 Calibre 的触发器/SQL 函数定义，可能被视为 Calibre（GPL-3）的衍生内容：GPL 版本无问题，CLA 双许可版本需要律师确认。**建议：发布代码中只读 schema，不复制 Calibre 的 SQL 定义** | 推断，弱 |
| CLA 的范围 | CLA 只覆盖贡献者的代码；任何**第三方 GPL 代码**（非我们持有版权）一旦进入代码库，双许可就不可能。需要 CI 检查依赖许可证（如 `cargo-deny`） | 推断，强 |
| App Store | 作为唯一版权持有人，可以以非 GPL 条款单独发布 App Store 版本；这正是 CLA 的用途 | 推断，强 |

## 仍需 William 决定的细节

1. **GPL-3.0-only 还是 GPL-3.0-or-later**：旧稿没写。or-later 便于将来与 GPL-4 代码组合，但把部分控制交给 FSF；有 CLA 时差别不大。建议 **or-later**。（Calibre 仓库的 LICENSE 是 GPLv3 全文，源码头写 `__license__ = 'GPL v3'`，是否含“或更高版本”**未核实**，不作为依据。）
2. **CLA 形式**：版权转让式还是许可授予式（如 Apache ICLA 风格）。许可授予式对贡献者更友好，也足够支持双许可。建议许可授予式 + CLA Assistant。
3. ✅ **何时公开仓库**：已定，仓库自 2026-12-23 起公开（William 决定）。原讨论：旧稿是 M3（1.0），建议 M2 Beta 时公开，以便社区渠道（MobileRead、r/Calibre）获得信任——这是“自由软件是获客杠杆”这一理由的前提。

## 撤销成本

在第一个外部贡献之前：低。之后：靠 CLA 可以重新许可，成本中等。若有未签 CLA 的贡献进入：高。
