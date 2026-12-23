# 现实环境：设备、账号与基础设施

> 状态：复核稿（2026-12-21）。§1–§2 移自 [DESIGN v0.1 §6.1–6.2](archive/DESIGN-v0.1.md#61-测试设备建议采购清单)，补充了更正和“何时需要”。许可与合规见 [ADR-0015](adr/0015-license-gpl3-cla.md)。

## 1. 测试设备

| 设备 | 用途 | 优先级 | 何时需要 |
|---|---|---|---|
| **Windows 实体机**（中档：4 核 i5 第 10 代或同级 / 16GB / NVMe；非虚拟机） | WebView2 性能、WPD/MTP | **P0** | 越早越好，最迟 M2 Windows 门槛前；临时先用 GitHub Actions runner（D9，实机来源未定） |
| **Apple M1 / 16GB Mac** | macOS 参考机（M0 用的是更快的 M2 Pro） | **P0** | M0 收尾 |
| Linux 机器或 VM（WebKitGTK） | 跨平台记录 | P1 | M1 期间 |
| Kobo Clara BW / Libra Colour（任选一台） | KEPUB、`KoboReader.sqlite` 进度和高亮读取、USB 大容量存储 | P0 | M3 前 |
| Kindle Paperwhite（2024 款，MTP） | 验证 MTP 路径；2024 款已取消网页端 USB 侧载，也需验证“发送到 Kindle” | P0 | M3 前 |
| 旧款 Kindle（USB 大容量存储，二手即可） | 老设备路径、`My Clippings.txt` | P1 | M3 前 |
| 文石 Boox（Android 电子墨水） | OPDS、KOReader、局域网推送 | P2 | v1 后 |
| PocketBook | 欧洲用户多，USB 大容量存储 | P2 | v1 后 |
| iPad + iPhone、一台中端 Android 手机 | 移动端 | — | 移动端里程碑前 |

## 2. 账号与基础设施

| 事项 | 说明 | 何时需要 | 核实状态 |
|---|---|---|---|
| **GitHub 仓库** | CI 依赖它 | 已有 | **已定（D10）**：William 个人账号下 `williamwa/shelfmere`，暂不建组织；2026-12-23 起公开 |
| **Apple Developer Program**（99 美元/年） | macOS 代码签名与公证（notarization）、TestFlight | M1（Alpha 需要签名公证） | 价格为旧稿数据，**未复核** |
| **Windows 代码签名** | 见 §2.1 | M2 前 | 见下 |
| Google Play 开发者账号（一次性 25 美元） | 移动端 | 移动端里程碑 | **未复核** |
| Amazon 账号 | 测试“发送到 Kindle”（需在 Amazon 中把发件邮箱加入“已认可的发件人”）。**发送方案**：用用户自己的 SMTP 或 Gmail/Outlook OAuth 发信，**不经我们的服务器中转用户的书文件**，以规避版权和隐私风险及邮件信誉问题 | M3 | — |
| 域名、官网、落地页 + waitlist；产品邮箱 | 项目主页与联系方式 | M1 前 | 域名 shelfmere.com 已购买并启用，官网已上线：https://www.shelfmere.com （源码在 [`website/`](../website/README.md)）。waitlist、产品邮箱，以及名称“Shelfmere”的商标和 App Store 重名检查尚未做（旧稿 Q16 的后续行动） |
| Tauri 更新签名密钥 | 离线保管、备份；丢失后已安装用户无法自动更新。配置步骤见 [updates.md](updates.md) | M2（自动更新上线前） | — |
| CI（GitHub Actions） | macOS/Windows/Linux 矩阵、签名流程 | M0 收尾 | — |
| 同步服务（v1 后） | 小型云主机或 Fly/Railway + 对象存储（如 Cloudflare R2）；隐私政策和用户协议（GDPR/个人信息保护法要求的数据导出与删除） | 同步里程碑 | — |
| myatoms | OAuth 或个人令牌流程，以及 API 的幂等写入能力 | M3 前（ADR-0018，D12） | **未确认** |
| 律师 | GPL/CLA、元数据源条款、隐私政策的书面意见 | M3（1.0）前；CLA 文本在接受第一个外部贡献前 | — |

### 2.1 Windows 代码签名（更正）

旧稿推荐 **Azure Artifact Signing（原 Trusted Signing）**，并写“需确认个人或公司主体的资格要求”。本次核实：

- 微软文档说明：以**个人**身份申请公共信任证书**目前仅限美国和加拿大**；组织需满足注册地等要求（[Azure Artifact Signing 快速入门](https://learn.microsoft.com/azure/artifact-signing/quickstart)，2026-12-21 访问；条款可能变动）。
- 因此如果 William 以中国大陆（或其他非美加地区）个人身份发布，**不能用这条路**。选项：
  1. 以公司主体申请 Azure Artifact Signing（需确认该公司注册地是否在支持范围）；
  2. 购买 OV 代码签名证书（2023 年起要求私钥存放在硬件令牌或云 HSM 中；价格与 SmartScreen 信誉积累速度**未核实**）；
  3. Alpha/Beta 阶段不签名，接受 SmartScreen 警告（只适合小范围测试）。
- 这是 D11，需在 M2 前决定。

### 2.2 macOS 签名与公证

- 需要 Developer ID 证书 + 公证；M0 发现新构建二进制首次运行 759ms，疑似 macOS 一次性校验，签名公证后需复测（[roadmap M1](roadmap.md#m1--私测-alpha更快的-calibre-书库浏览器--阅读器macos)）。
- 仓库已公开。如果接受外部 PR，签名密钥只能存在受保护的 CI 环境中，PR 构建不签名。
