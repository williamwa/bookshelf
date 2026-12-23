# Shelfmere 文档索引

> 产品名 **Shelfmere**，中文名**书屿**；原名 Bookshelf，2026-12-23 改名。历史文档（M0-REPORT、M1–M3-PROGRESS、archive、adr）保留当时的叫法。为了不丢用户数据，应用标识、数据目录、书库内的 `.bookshelf/` 等仍用旧名，清单见 [architecture.md §改名后保留的旧标识](architecture.md#改名后保留的旧标识)。

> 2026-12-21 重组。原 `docs/DESIGN.md` 已原样移到 [archive/DESIGN-v0.1.md](archive/DESIGN-v0.1.md)（保留 git 历史），内容拆分到下列文档；文件头有逐节对照表。
> 写作顺序遵循“先总体，再细节”：愿景 → 需求 → 架构 → 决定 → 计划 → 风险。

## 先看这个

- **[DECISIONS-FOR-WILLIAM.md](DECISIONS-FOR-WILLIAM.md)** — 只有 William 能回答的问题（选项、推荐、理由）。

## 总体

| 文档 | 内容 |
|---|---|
| [vision.md](vision.md) | 愿景与范围：定位、目标用户、不做什么、原则、成功指标、未验证假设、早期用户、竞品 |
| [requirements.md](requirements.md) | 需求：按里程碑的功能需求、v1 砍掉的内容、数据与兼容、统一的性能指标（含 M0 实测）、可靠性、安全、隐私；**文档之间的矛盾清单** |
| [architecture.md](architecture.md) | 架构概览：系统全景、信息来源与可信度、软件分层与模块、数据流、数据模型、Calibre 兼容策略 |
| [adr/](adr/README.md) | **决定记录（ADR）**：每个重要技术与产品决定一份，含选项、证据、后果、撤销成本和状态 |

## 计划与控制

| 文档 | 内容 |
|---|---|
| [roadmap.md](roadmap.md) | 里程碑：M0 收尾 → M1 → M2 → M3（1.0）→ v1 之后；每个都有进入/退出条件 |
| [risks.md](risks.md) | 风险登记表：可能性、影响、负责人、缓解、触发信号 |
| [testing.md](testing.md) | 测试与基准策略：测试层次、参考机、合成书库、语料、格式难例矩阵 |
| [real-world-setup.md](real-world-setup.md) | 现实配合：测试设备、账号、签名、基础设施，以及何时需要 |
| [open-questions.md](open-questions.md) | 全部未决问题（含旧 Q1–Q17 的去向和本次新发现的问题） |

## 产品与交互细节（保持原样）

| 文档 | 内容 |
|---|---|
| [FEATURES.md](FEATURES.md) | 功能设计：概念模型、信息架构、用户流程、模块功能；其 §10 决定的复核见 [ADR-0023](adr/0023-product-ui-batch-review.md) |
| [UI.md](UI.md) | 界面与交互设计；原型在 [`design/`](../design/)；其 §8 决定的复核见 ADR-0023 |
| [calibre-feature-checklist.md](calibre-feature-checklist.md) | Calibre 功能逐项对照 |

## 技术验证

- **M0-REPORT.md** — M0 技术验证结论（来自 M0 分支 `William/m0-spikes`，PR #1 已于 2026-12-21 合并；本 PR 不修改它）。基准代码在 `bench/`，合成书库生成器在 `tools/synth-library/`。
- 本目录中“M0 报告 §4.n”指该报告第 4 节（发现的风险）的第 n 条。

## 约定

- **决定只记录在 ADR 中**。其他文档引用 ADR，不重复决定理由；发现矛盾时以 ADR 为准，并在 [requirements §4](requirements.md#4-文档之间的矛盾复核时发现) 登记。
- ADR 状态：**已定** / **暂定**（写明什么证据能确认）/ **未定** / **待 William 复核**。见 [adr/README.md](adr/README.md)。
- 未核实的事实一律标“未核实”；外部来源给出链接和访问日期。
- 每个里程碑结束时复核 roadmap、risks、open-questions。
