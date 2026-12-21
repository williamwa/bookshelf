# ADR-0018 myatoms 集成深度

- 状态：**未定**（取决于 myatoms API 现状，只有 William 知道）
- 日期：2026-12-20 提出（DESIGN Q9、FEATURES §6）；2026-12-21 复核
- 相关：需求 C2、F-2xx；ADR-0017

## 背景

- DESIGN Q9 推荐：M2 先单向推送（Bookshelf → myatoms），按 `external_id` 幂等 upsert，之后再评估双向。
- FEATURES §6.2：双向（myatoms 中的批注、标签修改回写；在 myatoms 删除原子时 Bookshelf 只断开关联，§10 #4 已决定）。

## 前提（未确认）

myatoms 的 Personal REST API 是否已支持：按 `external_id` 幂等 upsert；删除；来源元数据（书名、作者、ISBN、位置、回链 `bookshelf://open?book=…&loc=…`）；OAuth 或个人令牌。**本仓库内没有 myatoms API 的文档，无法核实。**

## 选项

| 选项 | 优点 | 缺点 |
|---|---|---|
| **v1 单向推送** | 简单、幂等即可 | myatoms 中的修改不会回到 Bookshelf |
| v1 双向 | 体验完整 | 冲突语义复杂；依赖 myatoms 提供变更流 |
| v1 只导出 Markdown/JSON | 无依赖 | 失去“知识链路”这一差异化 |

## 建议

v1 单向推送（与需求 §1.4 一致）；双向放到同步里程碑一起设计（同样的冲突语义问题）。若 myatoms API 在 M2 开始前不具备幂等 upsert，则 v1 降级为导出。

## 需 William 回答

myatoms API 现在支持哪些？谁负责补齐？（DECISIONS-FOR-WILLIAM.md）

## 撤销成本

低。
