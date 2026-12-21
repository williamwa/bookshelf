# 风险登记表

> 状态：复核稿（2026-12-21）。替代 [DESIGN v0.1 §8.1](archive/DESIGN-v0.1.md#81-风险清单)。R1–R14 沿用旧编号（内容已更新），R15 起为新增。
> 可能性 / 影响：低 · 中 · 高（影响另有“极高”）。**负责人**：当前项目只有 William 一人（加 AI 辅助），所以多数风险的负责人是 William；“工程”指当时负责实现的人或 agent，审核仍由 William 负责。
> 每个里程碑结束时复核一次（[roadmap.md](roadmap.md#范围控制规则)）。

| # | 风险 | 可能性 | 影响 | 负责人 | 缓解措施 | 触发信号 / 检查点 |
|---|---|---|---|---|---|---|
| R1 | **范围失控**：Calibre 积累了 18 年功能，用户会要求逐项对等 | 高 | 高 | William | v1 范围已收紧（[requirements §1.4](requirements.md#14-v1-明确砍掉相对-features-72)）；长尾交给 `ebook-convert`；“加一项必须减一项”规则 | 任一里程碑工期超过原估计 50% |
| R2 | **数据损坏或丢失**，毁掉信任 | 中 | 极高 | 工程 | Calibre 只读挂载（ADR-0009）；原件不可变；WAL + 每日备份；迁移前快照；sha256 前后对比测试；断电测试（R-1） | 任何一例损坏报告 → 停止发布 |
| R3 | **WebView 跨平台差异**（WebView2、WebKitGTK） | 中 | 高 | William（提供设备）/ 工程 | 先用 CI runner 出第一批数据（无 GPU，不能判 fps）；Windows 实机（来源未定，D9）尽早测；不达标则启动 Electron 对比（ADR-0003）；Linux 降级（减少动画） | Windows 封面墙 < 50fps 或搜索 > 45ms |
| R4 | **Tauri 移动端成熟度不足** | 中 | 中 | William | 移动端推迟到 v1 后；核心保持 UniFFI 可导出（ADR-0014） | 移动端决策门 |
| R5 | **设备碎片化**（MTP 不稳、固件改行为、Amazon 收紧侧载） | 高 | 中 | 工程 | 聚焦 Kobo USB + Send to Kindle；MTP 可降级为“不支持”；实机清单测试 | 固件更新后实机清单失败 |
| R6 | **转换质量**不如 Calibre | 中 | 中 | 工程 | 默认调用 `ebook-convert`；自研只做 KEPUB 与元数据写入；语料回归门槛（ADR-0012） | KEPUB 实机打开率 < 95% |
| R7 | **许可合规**：GPL/CLA 的后果理解错（捆绑、MuPDF、unrar、Calibre schema 片段、未签 CLA 的贡献） | 低 | 高 | William | 后果已逐项写明（ADR-0015）；`cargo-deny` 许可检查；CLA 机器人；发布前律师意见 | 新依赖的许可不在白名单 |
| R8 | **元数据源条款或接口变动**（Google 配额、豆瓣） | 中 | 中 | 工程 | 多源；缓存；用户自带 key；不内置豆瓣抓取（ADR-0022） | 共享 key 配额用尽 |
| R9 | **竞品**：Readest（同栈、AGPL、已有桌面+移动+同步）补齐书库管理；Calibre 改进 UI | **中→高** | 高 | William | 差异化放在大书库性能、Calibre 零迁移、设备工作流、myatoms；尽早 Alpha；每个里程碑对比一次 Readest 的发布说明 | Readest 发布“Calibre 书库导入/管理”类功能 |
| R10 | **单人带宽**（还有 myatoms） | 高 | 高 | William | v1 收紧；核心 + CLI 便于 AI 辅助开发和自动化测试；M1 后用 Alpha 反馈决定是否招人（Q17） | 连续两个月里程碑无进展 |
| R11 | **foliate-js**：无发布、作者明说 API 会变、单一维护者 | 中 | 中 | 工程 | 锁定 commit + 自有 fork；适配层；升级回归测试集（ADR-0007） | 上游重大重构；fork 落后 > 6 个月 |
| R12 | **CJK 体验被低估**（简繁、匹配语义、拼音、竖排、OCR 空格） | 中 | 中 | 工程 | M1 退出条件包含简繁折叠与匹配语义测试集（ADR-0006） | 中文 Alpha 用户的搜索投诉 |
| R13 | **恶意文件与书内脚本** | 中 | 高 | 工程 | 严格 CSP（WebKit 上 iframe sandbox 无效，见 ADR-0020；M1 退出条件）；解压限额；cargo-fuzz | 恶意样本集任一项未被阻止 |
| R14 | **AI 成本与隐私争议** | 低（v1 不含 AI 时） | 中 | William | v1 不含 AI（D5 已定）；以后默认关闭 + BYOK（ADR-0017） | — |
| R15 | **PDFium 二进制供应链**：第三方每周构建（bblanchon），无签名、无 provenance 声明 | 中 | 高 | 工程 | 已锁定 tag + sha256；公开发布前在自己的 CI 中从源码构建（D7 已定，ADR-0008） | 上游仓库停更或被接管 |
| R16 | **热启动与即时搜索无余量**：M0 在更快的机器上已经贴线/不达标 | 高 | 中 | 工程 | 首屏快路径；React 提交预算；必要时热路径组件改用原生 DOM（ADR-0004，D6 已同意）；在 M1/16GB 上复测 | M1/16GB 上 N-2 > 0.4s 或 N-3 > 30ms |
| R17 | **Windows 签名与 SmartScreen**：Azure Artifact Signing 的个人公共信任证书仅限美国/加拿大 | 中 | 中 | William | 以公司主体申请，或购买 OV 证书；尽早开始积累信誉（[real-world-setup §2](real-world-setup.md#2-账号与基础设施)） | M2 前没有可用签名方式 |
| R18 | **核心假设未验证**：Calibre 用户是否真的愿意换（H1）、是否付费（H4） | 中 | 高 | William | M1 前访谈 10–15 位重度用户（D2 已定，找人者未定）；M2 付费意愿问卷（vision §5.2） | Alpha 用户 2 周留存 < 30% |
| R19 | **真实 Calibre 书库与合成书库的差异**（插件写入的列、损坏的记录、超长路径、网络盘） | 中 | 高 | 工程 | M0 收尾先挂载 William 的书库；Alpha 招募大书库用户；匿名“书库体检报告” | 挂载失败或明显变慢的报告 |
| R20 | **同步过早定型**：在没有实现与测试前锁定协议 | 中 | 中 | William | 推迟选型到同步里程碑（ADR-0013，D8）；v1 只做与方案无关的准备（UUIDv7、HLC、墓碑） | — |
| R21 | **文档与决定漂移**：FEATURES/UI/DESIGN 之间已出现 9 处矛盾 | 中 | 中 | William | 以 ADR 为唯一决定记录；旧文档只保留交互细节；每个里程碑复核 | 新矛盾出现 |
