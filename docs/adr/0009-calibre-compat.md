# ADR-0009 Calibre 兼容：只读挂载 + 可重复迁移，不回写

- 状态：**已定**（兼容深度：不直接写 `metadata.db`；首次启动默认只读挂载——William 2026-12-21 选 D3 a）
- 日期：2026-12-20 首次（DESIGN Q4、FEATURES §10 #3、UI §8 #9）；2026-12-21 复核
- 相关：需求 F-101、F-102、F-202、C1、风险 R2

## 背景

P0 用户的全部资产在 Calibre 书库里。三种兼容模式见 [architecture.md §4.4](../architecture.md#44-与-calibre-metadatadb-的兼容与迁移策略)：A 只读挂载、B 导入/迁移、C 经 `calibredb` 有限回写。

## 考虑过的选项

| 选项 | 优点 | 缺点 |
|---|---|---|
| **只读挂载 + 可重复迁移，回写后置** | 对用户书库零风险；试用期可并行使用 | 挂载期间用户不能在 Bookshelf 里改 Calibre 的元数据 |
| 1.0 就做双向 | 用户可以两边都用 | 语义不一致导致“拉锯”；直接写 `metadata.db` 风险高（其触发器依赖 Calibre 注册的 SQL 函数如 `title_sort()`，M0 生成器为此自己注册了这些函数） |
| 只做一次性导入 | 最简单 | 用户无法试用，迁移是单向赌注 |

## 证据

- M0 已证明只读打开 5 万本合成书库（按真实 Calibre 9.21 schema 生成并经 Calibre `CheckLibrary` 校验）性能达标。
- **真实用户书库尚未测试**（M0 报告 §5）。
- `calibredb` 可以直接操作书库路径，也可以连接运行中的 Content server（`--with-library` URL；[官方文档](https://manual.calibre-ebook.com/generated/en/calibredb.html)）。旧稿说“Calibre GUI 运行时 calibredb 不能操作本地书库”，官方 calibredb 文档页**没有写明这一点**；据经验 Calibre 会提示另一个 calibre 程序正在运行，但**本次未核实**。

## 复核发现的矛盾（C1）

- DESIGN：M1 只读挂载，M2 才有迁移。
- FEATURES §3.1 / §10 #3 与原型 `design/migrate.html`：首次启动就让用户选“复制到新书库（推荐）/ 原地接管”，默认复制。
- 两者在“用户第一次打开 Bookshelf 看到什么”上不一致。复制 1 万本书要几分钟到十几分钟、占双倍空间（APFS 上 reflink 不占空间，但 Windows NTFS 不支持 reflink），这与“1 秒打开你的 Calibre 书库”的承诺冲突。

## 决定（William 2026-12-21，D3 选 a）

这一决定替代了 FEATURES §10 #3 / 原型里“首次启动默认复制迁移”的做法。

1. **首次启动默认只读挂载**：发现 Calibre 书库 → 立即打开（秒级），不复制任何东西。
2. “迁移为 Bookshelf 书库”是之后的显式动作（M2），默认复制（APFS/Btrfs/XFS 上用 reflink），保留可重复增量迁移。
3. FEATURES 的“原地接管”与模式 A 是同一件事，合并命名为“直接打开（只读）”。
4. 回写（模式 C）从路线图上移除，只在 Beta 用户强烈要求时重新评估。
5. 多个 Calibre 书库（UI §8 #9 决定合并迁移）：挂载阶段一次只挂一个；合并只发生在迁移时（一次一个还是一次多个，见 D15，未定）。

## 后果

- 好：首次体验兑现“秒开”；对书库零风险。
- 坏：挂载模式下用户的元数据修改无处保存——需要明确的 UI 提示（“这是 Calibre 书库，只读；迁移后可编辑”），否则会被误认为 bug。

## 撤销成本

低：这是产品流程，不影响数据模型。
