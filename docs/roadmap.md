# 路线图

> 状态：复核稿（2026-12-21）。替代 [DESIGN v0.1 §7](archive/DESIGN-v0.1.md#7-分阶段路线图里程碑级)。
> 不承诺周数。每个里程碑有**进入条件**（开始前必须为真）和**退出条件**（可测量，全部满足才算完成）。功能清单见 [requirements.md §1](requirements.md#1-功能需求按里程碑)，性能指标编号 N-x 见 [requirements.md §3.1](requirements.md#31-统一的性能目标)。

## 0. 与旧路线图相比的变化

| 变化 | 理由 |
|---|---|
| 新增 **M0 收尾**，把 M0 未覆盖的验证补上 | M0 只在 macOS（M2 Pro）测过；Windows/Linux、M1/16GB、CI 都是空白（[M0 报告 §5](M0-REPORT.md)） |
| v1（1.0）= M1 + M2 + M3，**不含同步** | 同步是最大、风险最高的一块，且 v1 用户价值未验证（ADR-0013） |
| 旧 M2（Beta）拆为 M2（自有书库、迁移、整理）和 M3（设备、知识链路、1.0） | 旧 M2 的范围是一个“日常可替代 Calibre”的全集，单人做不完 |
| Windows 验证提前到 M0 收尾；发布仍在 M2 | Calibre 用户 75% 在 Windows（ADR-0019） |
| 正文全文搜索从旧 M3 提前到 M2（P1） | Tantivy 已在 M0 验证 |
| AI、CBR、myatoms 双向、今日回顾、原地监视文件夹移出 v1 | 见 [requirements.md §1.4](requirements.md#14-v1-明确砍掉相对-features-72) |
| 公开仓库建议从 1.0 提前到 M2 Beta | 自由软件的信任是获客杠杆，需要尽早可见（ADR-0015） |

```mermaid
flowchart LR
  M0[M0 技术验证 ✅] --> M0c[M0 收尾<br/>Windows/M1-16GB/CI]
  M0c --> M1[M1 私测 Alpha<br/>Calibre 浏览器 + 阅读器<br/>macOS]
  M1 --> M2[M2 公开 Beta<br/>自有书库 + 迁移 + 整理<br/>macOS + Windows]
  M2 --> M3[M3 = 1.0<br/>设备 + 知识链路<br/>+ Linux 可用]
  M3 --> P[v1 之后<br/>同步 → 移动端 → 插件 / AI]
```

---

## M0 — 技术验证（已完成，2026-12）

结论与数据见 [M0-REPORT.md](M0-REPORT.md)（PR #1，2026-12-21 已合并到 main）。要点：
- 达标：冷启动、排序、封面墙 60fps、EPUB 打开、正文检索、高亮往返、内存。
- **未达标**：热启动 p95 0.414–0.440s（目标 0.4s）。
- **零余量**：即时搜索 p95 28–30ms（目标 30ms）。
- **否决**：FTS5 trigram 用于 1–2 字中文查询（回退为 LIKE 扫描）。
- **发现**：简繁不互通；子串 vs 词首匹配结果差异巨大；spike 中 `csp: null`、书内脚本可执行；WebKit 严重节流后台窗口；新构建二进制首次运行 759ms。

## M0 收尾 — 把 M0 没测的补上

**进入条件**：M0 分支合并（✅ 2026-12-21，PR #1）。

**工作**：
1. ✅ 仓库已在 William 个人账号下（`williamwa/shelfmere`，私有；D10 已定），CI 已运行。
2. **临时方案（D9）**：✅ 已在 GitHub Actions 的 Windows / Linux runner 上跑 M0 bench（2000 本 smoke 书库），数据见 [M0 报告 §3“CI runner 数据”](M0-REPORT.md#3-结果)：功能三平台都通过；性能数字因无 GPU 只作参考，其中 Linux（WebKitGTK）软件渲染下明显差于 Windows（WebView2）。实体机（Windows 中档、M1/16GB Mac，见 [real-world-setup.md §1](real-world-setup.md#1-测试设备)）用谁的、买还是借仍未定；到位后在实体机上跑启动、即时搜索、封面墙、EPUB/PDF 打开。
3. 在 M1/16GB 上复测热启动与即时搜索。
4. ✅ CI 在三平台上跑通构建 + 核心测试 + 无头基准（基准只看趋势，不作门槛，因为 CI 虚拟机没有 GPU）。
5. 在 William 的真实 Calibre 书库上做一次只读挂载（逐文件 sha256 前后对比）。
6. **用户访谈（D2 已定）**：访谈 10–15 位书库 ≥ 5,000 本的 Calibre 重度用户，结论写入 vision §5.2（H1、H2）。由谁找人、谁来访谈未定。可与第 2–5 项并行。

**退出条件**：
- ✅ Windows / Linux runner：构建与核心测试通过，无头计时写入 M0 报告（只作参考，不作门槛）。
- Windows 实体机（到位后；最迟在 M2 Windows 门槛前）：N-1、N-3、N-5 的实测数据写入报告；若 N-5 < 50fps 或 N-3 > 45ms，触发 ADR-0003 的壳复核（Electron 对比 spike，2 周）。
- M1/16GB：N-2、N-3 实测数据入报告。
- ✅ CI 绿灯，三平台（PR #1）。
- 真实书库挂载：零写入，打开时间记录在案。
- William 回答 [DECISIONS-FOR-WILLIAM.md](DECISIONS-FOR-WILLIAM.md) 中标为“M1 前”的问题（✅ 除 D9 实体机外均已回答，2026-12-21）。
- 访谈结论已写入（D2）；若明显否定 H1/H2，先回到 ADR-0001 重新评估，再开工 M1。

---

## M1 — 私测 Alpha：更快的 Calibre 书库浏览器 + 阅读器（macOS）

**目标**：Calibre 用户把 Shelfmere 指向现有书库，1 秒内打开，比 Calibre 更快地找书和读书。

**进入条件**：M0 收尾完成；D1（v1 范围）、D3（首次启动默认）、D6（React 热路径）已回答（2026-12-21 均已回答）；D2 的用户访谈已完成并写成结论（10–15 位，书库 ≥ 5,000 本）。

**范围**：requirements F-101..F-113。不含自有书库、编辑、迁移。

**必须同时完成的 M0 遗留项**：
| 项目 | 来源 | 退出时的度量 |
|---|---|---|
| 热启动快路径（首屏 SQL 或 mmap 索引快照） | M0 §4.5 | N-2 ≤ 0.4s（M1/16GB） |
| 即时搜索余量 | M0 §4.5；ADR-0004 | N-3 ≤ 30ms 且 React 提交 ≤ 10ms（M1/16GB），或执行 D6 的热路径方案 |
| 简繁折叠 | M0 §4.3；ADR-0006 | “简体查繁体”“繁体查简体”测试集 100% 召回 |
| 匹配语义（词首优先 + 子串兜底） | M0 §4.4；ADR-0006 | 有书面规则和测试集 |
| CSP（WebKit 上 iframe sandbox 无效，CSP 是唯一防线） | M0 §4.7；ADR-0020 | `csp` 非 null；epub-test 与恶意样本集全部被阻止 |
| 扫描 PDF 的 OCR 文本规范化（去掉汉字间空格） | M0 §4.3 | 测试集中的扫描样本可被中文词检索命中 |
| 排序键在加载时预计算；PDFium 延迟加载 | M0 §4.6 | 启动路径上无 PDFium dlopen（trace 验证） |
| 后台任务全部在 Rust 侧 | M0 §4.2 | 窗口在后台 60s 后，导入速度下降 < 20% |
| 签名公证后复测首次运行（M0 测得新构建首次 759ms） | M0 §4.6 | 签名版本首次启动 ≤ 1.5s |
| foliate-js fork 与适配层 | ADR-0007 | 阅读器只通过适配接口调用 foliate-js；升级回归测试集存在 |

**退出条件**：
- N-1..N-7 在 macOS 参考机（M1/16GB）上达标（P0 行）。
- 挂载前后 Calibre 目录逐文件 sha256 一致（CI 自动化）。
- ≥ 20 位 Alpha 用户（书库 ≥ 5,000 本优先）用真实书库 2 周，零数据损坏报告。
- macOS 版已签名并公证。
- 收集到 ≥ 10 份 Alpha 访谈或问卷，回答“你还会打开 Calibre 吗，为什么”（验证 vision H1、H2）。

---

## M2 — 公开 Beta：自有书库、迁移与整理（macOS + Windows）

**目标**：用户可以把 Calibre 书库迁移到 Shelfmere，并在 Shelfmere 里整理元数据。

**进入条件**：M1 退出；D4（书库布局）已回答（布局一旦发布就很难改）；Windows 签名主体已解决（D11）。

**范围**：F-201..F-212。

**退出条件**：
- 迁移 ≥ 3 个真实大书库（≥ 2 万本）：可映射字段覆盖率 ≥ 99%，不可映射项全部出现在迁移报告中；迁移可重复执行（第二次只处理增量）。
- N-1..N-7 在 Windows 参考机上达标；Linux 只记录。
- 崩溃率 < 0.5% 会话（opt-in 上报的样本）。
- 断电测试：导入与编辑中强杀进程 100 次，零库损坏（R-1）。
- ≥ 100 名 Beta 用户；≥ 30% 自报“本周没有打开 Calibre”（旧稿 50% 对单人项目的 Beta 偏高，**建议值，可调**）。
- 付费意愿问卷完成（ADR-0016 / vision H4）。
- 公开 GPL-3.0 仓库与 CLA 流程（若 William 同意 ADR-0015 的建议）。
- 用于分发的 PDFium 由我们自己的 CI 从源码构建（D7 已定；最迟在公开发布前）。

---

## M3 — 1.0：设备与知识链路（+ Linux 可用）

**目标**：完成“收书 → 整理 → 读 → 带到设备 → 笔记沉淀”的闭环。

**进入条件**：M2 退出；设备实机到位（Kobo、Kindle 2024、旧款 Kindle）；myatoms API 现状已确认（D12）。

**范围**：F-301..F-308。

**退出条件**：
- 设备矩阵（Kobo USB、Send to Kindle、旧款 Kindle USB）在 macOS 与 Windows 上的端到端清单全部通过；Kindle MTP 若未达标则明确标为“不支持”。
- 自研 EPUB→KEPUB 在 corpus-core 上 ≥ 95% 可在 Kobo 实机打开。
- myatoms 推送幂等（重复推送不产生重复 atom），或已按 ADR-0018 降级为导出。
- Linux：安装包可用，N 指标记录在案（不作门槛）。
- 律师书面意见（GPL/CLA、元数据源条款、隐私政策）。
- 所有 P0 指标在 macOS 与 Windows 上连续 2 个发布周期无回退。

---

## v1 之后（顺序可调，每项开始时设决策门）

| 阶段 | 内容 | 开始前的决策门 |
|---|---|---|
| 同步 | 元数据、进度、笔记跨桌面同步；可选书文件同步；托管 + 自托管 | ADR-0013 的方案对比（自研 op-log vs 现成方案）；付费意愿证据（ADR-0016） |
| 移动端伴侣 | 浏览、阅读、高亮、进度；复习入口 | ADR-0014 的 spike；同步已上线 |
| myatoms 双向、FSRS 复习 | — | Q10（复习放在哪一侧） |
| 插件 | WASM 组件模型：元数据源、导入导出、设备配置 | Q14 |
| AI | 默认关闭（D5 已定）；BYOK | ADR-0017 |
| 长尾 | CBR（ADR-0021）、原地监视文件夹、自定义字段编辑、多书库、OPDS、KOReader kosync、竖排专项、MOBI/AZW3 自研转换、`calibredb` 回写 | 用户需求排序 |

## 范围控制规则

1. 任何新功能进入 v1 之前，必须指出它替换掉哪一项，或证明不影响当前里程碑的退出条件。
2. 每个里程碑结束时复核本文件、[risks.md](risks.md) 和 [open-questions.md](open-questions.md)。
