# ADR-0021 CBR / RAR 支持

- 状态：**未定**（建议 v1 不支持 CBR）
- 日期：2026-12-21
- 相关：ADR-0015、需求 §1.4

## 背景

FEATURES §7.2 把 CBR 列入第一版阅读格式。CBR 是 RAR 压缩的漫画图片包。

## 证据

- unRAR 源码的许可为非自由许可，禁止用其重建 RAR 压缩算法；Fedora 不收录，与 GPL 的兼容性有争议（[Fedora](https://fedoraproject.org/wiki/Licensing:Unrar)，[SPDX](https://spdx.org/licenses/UnRAR.html)）。
- libarchive（BSD-2）支持读取 RAR 和 RAR5，但官方说明“有一些限制”；有 issue/PR 讨论对某些 RAR4 变体（如 solid 压缩）的支持不完整（[libarchive](https://github.com/libarchive/libarchive)，PR #2096）。**具体哪些 CBR 文件能打开，没有用真实语料测过。**
- 许多所谓的 .cbr 实际上是 ZIP（扩展名错误），可以按内容嗅探处理（经验，**未量化**）。

## 选项

| 选项 | 说明 |
|---|---|
| A. v1 不支持 CBR（只支持 CBZ，以及“扩展名为 .cbr 的 ZIP”） | 零许可风险 |
| B. libarchive | 许可干净；部分文件打不开 |
| C. 调用用户已安装的 `unrar` / `unar` / `7z` | 无链接问题；需要用户安装 |
| D. 链接 unrar 源码 | 许可风险，不建议 |

## 建议

v1 选 A；v1.x 做 B + C（libarchive 打不开时，若检测到外部工具则用它；还提供“转换为 CBZ”）。

## 撤销成本

低。
