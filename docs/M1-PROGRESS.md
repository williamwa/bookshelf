# M1 进度

## Slice 1 — Calibre 只读挂载 + 首屏快路径 + 变更检测（2026-12-21）

参考机：M2 Pro / 32GB（同 M0）。

### 只读挂载（`crates/bs-calibre/src/attach.rs`）

- **rollback-journal 模式**（Calibre 默认 `DELETE`）：直接 `mode=ro` 打开，不写任何文件。
- **WAL 模式**：读者也会写 `-shm`，所以不直接打开，而是复制一份快照到 sidecar 再读（`Snapshot`）。
- **有写事务进行中**（存在 hot journal）：重试 5 次，仍未结束就退回快照，读到的是上次提交的数据。
- **Sidecar 目录**：`<data_dir>/attached/<library uuid>/`，存快照和缩略图。
  - `data_dir` 默认是系统应用数据目录，可用 `BS_DATA_DIR` 覆盖。
  - 如果 `data_dir` 位于书库内部，直接拒绝。
- **验收测试**（`crates/bs-calibre/tests/readonly.rs`）：每个测试都对书库目录下所有文件做 sha256，在以下场景前后比对，确认没有任何文件被创建、修改或删除：
  - 直接挂载；
  - WAL 书库且写者一直开着；
  - 写事务未提交；
  - Calibre 写入后重新挂载。

  `BS_TEST_LIB=<绝对路径> cargo test -p bs-calibre --release -- --include-ignored` 可以对任意书库跑同一套检查。lib-2k 合成库（9,525 个文件，7.5GB）结果不变。

### 首屏快路径

- 挂载后用一条 SQL 取"最近添加"排序的前 240 行（`first_page`）。
  - 排序与全量索引的 `added` 排序逐行一致（`calibre-bench` 输出 `fast_first_page_matches_full_sort`）。
  - 50k：15ms，全量索引首屏为 206ms；100k：26ms，全量为 300ms。
- 全量索引在首屏送出后才开始构建（最多等 1s）。原因：索引构建会占满所有核，与 WebView 启动争 CPU，同时进行时首屏要慢约 30ms。

| 50k 热启动（spawn→首屏封面解码） | n | p50 | p95 |
|---|---|---|---|
| M0（先建全量索引；两次 n=5 运行合并） | 10 | 406 | 414 / 440（两次运行各自的 p95） |
| M1 slice 1 | 12 | 383 | **397** ✅ |
| M1，索引人为延后 600ms（模拟慢机器/更大书库） | 12 | 385 | 397，首屏全部走快路径 |

加入封面版本号（见下）后又复测一次（n=12），当时机器负载很高（Spotlight 占约 2.5 核，load average 7–8）：

- p50 397，p95 417。
- 封面供给时间（DOM 出现 tile → 封面解码完成）11.5 → 13ms，变化在噪声范围内。
- 本改动完全不涉及的 WebView 启动段从 242 → 253ms。

可见回退来自环境，不是代码。但这也说明 ≤400ms 对机器负载很敏感。bench 现在会在 `bench/tmp` 里放 `.metadata_never_index`。

这台机器上首屏的下限是 WebView 启动（约 350ms），不是索引。快路径的作用是让首屏**不再随书库规模和机器速度变慢**。≤400ms 只是勉强达标，M1/16GB 和 Windows 参考机仍需实测。

### 变更检测

- 后台线程每 1.5s 对 `metadata.db`、`-wal`、`-journal` 做一次 stat，比对 (len, mtime)。
- 发现变化后：重新挂载 → 重建索引 → 发出 `library-changed` 事件 → 前端原地重取已加载的页。
- 视图缓存按索引代数（generation）失效，并发请求不会把新旧索引混在一起。
- `bench/run.py --only app-reload` 端到端验证：在书库副本上模拟 Calibre 插入一本书（rollback 和切换到 WAL 两种情况）。新书出现在封面墙第一位，写入到 UI 约 2s，主要是轮询间隔。

### 封面失效

- `cover://` 的响应按 immutable 缓存。现在封面 URL 带 `?v=<last_modified>`。
  - Calibre 的 `set_cover` 会走 `_set_field` → `_mark_as_dirty` → `_update_last_modified`（已对本机 calibre.app 的字节码核实）。
- 磁盘缩略图的键改为 uuid + 封面文件 mtime/size，所以封面文件被替换后一定会重新生成。

### 已知限制 / 后续

- 旧缩略图不会被清理（只有换封面时才产生），以后由 GC 处理。
- 变更检测用轮询，没有用 FS 事件。三次 stat 开销可以忽略，但延迟约 1.5s。
- 快照模式下，每次变化都要整库复制一次。大型 WAL 书库（数百 MB）的开销还没有测。
