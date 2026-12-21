# ADR-0019 平台顺序与跨平台验证时机

- 状态：**已定**（发布顺序 macOS → Windows → Linux，DESIGN Q6）；**建议修改**（Windows 的性能验证提前到 M0 收尾）
- 日期：2026-12-20 首次；2026-12-21 复核
- 相关：ADR-0003、风险 R3

## 证据

- Calibre 官方统计（最近 60 天活跃安装约 285 万）：Windows 74.7%，macOS 18.9%，其他 6.4%（[calibre-usage](https://calibre-ebook.com/dynamic/calibre-usage)，页面未注明日期，2026-12-21 访问）。
- M0 的验收数据只在 macOS（M2 Pro）上测过。2026-12-21 起有了 GitHub Actions runner 数据（M0 报告 §3“CI runner 数据”，2000 本 smoke 书库）：Windows（WebView2）和 Linux（WebKitGTK）上构建、测试、16/16 本高亮恢复都通过；但 runner 没有 GPU，封面墙 fps（Windows 43–49、Linux 8–20）不能用于验收（M0 报告 §5）。Windows/Linux **实体机仍然没有数据**。
- Tauri 选型（ADR-0003）的最大未知数正是 Windows/Linux 的 WebView 表现。

## 问题

旧稿把 Windows 放在 M2（Beta）。但如果 Windows 上不达标，退路是换壳（Electron，ADR-0003），到 M2 才发现代价太大：M1 的全部前端工作都建立在这个假设上。

## 当前方向

1. 发布顺序不变：M1 Alpha 只发 macOS；M2 Beta 加 Windows；Linux 在 1.0 时“可用、指标只记录不设门槛”。
2. **M0 收尾增加退出条件**：在一台中档 Windows 实体机上跑完 M0 的 bench（启动、即时搜索、封面墙滚动、EPUB/PDF 打开），结果写入 M0 报告。
3. M1 期间 CI 在 Windows/Linux 上至少构建并跑核心测试。

## 2026-12-21 更新（D9 临时方案）

William 决定先用 GitHub Actions 的 Windows / Linux runner 获取第一批数据。runner 没有 GPU、CPU 共享，所以它的数据只能回答“能不能构建、功能是否正常、核心与启动的大致耗时”，**不能**回答封面墙 fps 和端到端延迟是否达标。实体机用谁的、买还是借仍未定；第 2 条的实机测量因此暂时挂起，最迟必须在 M2 的 Windows 性能门槛之前完成（建议越早越好，理由见上）。

## 撤销成本

低（只是提前测试）。
