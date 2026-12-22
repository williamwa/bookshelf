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

## Slice 2 — 阅读数据：进度、状态、高亮、批注、书签（2026-12-22）

### 存储（`app/src-tauri/src/userdata.rs`）

- 一个 SQLite 文件 `<data_dir>/userdata.db`（WAL），**不写进任何书库**；首次使用时才打开，不占启动路径。
- 书的键是 `(书库注册 id, 书 uuid)`：Calibre 用 `books.uuid`，文件夹书库用相对路径派生的稳定 id。数字 id 只作提示（`bid`），因为不同书库的 id 会重复——旧版把高亮按数字 id 存在 localStorage，切换书库会串到别的书上，这一版修掉了（首次打开时自动迁移旧数据）。
- 保存标题/作者快照：书不在当前书库（或书库已移除）时，笔记页仍能显示。
- 表：`books`（进度 CFI、fraction、状态 想读/在读/读完、打开/更新时间）、`anns`（`hl` 高亮含批注、`bookmark` 书签；CFI、颜色、原文、章节、排序位置、引擎附加数据）。
- 命令（`reading.rs`）：`reading_get`、`reading_progress`、`reading_status`、`ann_put`、`ann_del`、`reading_list`、`notes_list`（当前书库 / 全部书库）、`save_text`（导出，拒绝写入书库目录）。

### 界面

- 阅读器：打开时恢复位置和高亮/批注；高亮、换色、批注、删除逐条写入；位置防抖 1s 保存，退出时补存；书签真实可用（⌘D 切换，笔记面板中列出）；可按 CFI 打开（从笔记跳转）。
- 笔记页：真实数据，当前书库/全部书库切换，编辑批注、删除（可撤销）；其他书库的笔记标明书库名。
- 导出：Markdown / HTML / CSV（Anki、Readwise）经系统保存对话框写文件。PDF 导出仍为"开发中"。
- 首页"继续阅读"和"最近笔记"、书籍页、检查器、封面角标、列表进度列：真实数据；阅读状态按钮可用。去掉了假的设备标记和剩余时间估算。

### 验证

- 单元测试 3 个（键隔离、进度/状态规则、文件持久化）。
- `bench/run.py --only app-userdata`：真实 app 中写入 → 重启 → 读回，并在第二个书库（相同数字 id）中确认看不到第一个书库的数据。✅
- `bench/run.py --only app-reader-ui`：真实阅读器（foliate-js）打开语料 EPUB，翻到 30%、高亮、批注、书签、退出 → 新进程重开：位置、高亮（已绘制）、批注、书签全部恢复；按高亮 CFI 打开落在该位置。✅
- 两项合并为 bench 验收项"阅读数据跨进程保存、书库间隔离"，已加入 CI 的 app smoke。

### 已知限制 / 后续

- 侧栏"在读/想读/读完"筛选还没有接到 `lib_window`（需要后端按状态过滤）。
- 批量设置状态是逐本调用（检查器多选上限 200 本）。
- 删除是硬删除；以后做同步时需要墓碑记录。
- 旧 localStorage 数据迁移只在该书没有任何新数据时进行；迁移中途失败不会重试（会提示）。

## Slice 6 — 多语言（2026-12-22）

### 基础设施

- 语言注册表 `app/src/i18n/locales.js`：代码、本地名、Intl 标签、`<html lang>`、方向（ltr/rtl）、回退语言、字体栈。复数规则直接用 `Intl.PluralRules`，不手写。
- 语言文件按需加载（`import.meta.glob`，每种语言一个 chunk），启动只加载当前语言和它的回退语言。
- 回退链：当前语言 → en → 源字符串（简体中文）。繁体（zh-TW / zh-HK）直接回退到源字符串，文件里只存 OpenCC 改动过的键。
- 复数：`tn('{n} 本书', n)`；语言文件里写成 `{one, few, many, other…}` 对象，类别必须和 `Intl.PluralRules` 对该语言给出的完全一致（ar 六类，ru/uk/pl 四类，fr/es/it/pt-BR 三类，ja/ko/zh/vi/id 只有 other）。转换了 35 个计数字符串。
- 数字和日期统一走 `fmtNum` / `fmtDate`（Intl，跟随界面语言；ar 用 `ar-u-nu-latn` 拉丁数字）。阅读器、首页、笔记月份、书籍页、导入向导、状态栏、导出对话框、检查器已改。
- RTL：`<html dir>` 随语言切换；`base.css`、`palette.css` 和各页面 CSS 改成逻辑属性（`margin-inline-start`、`inset-inline-end`、`text-align:start` 等）。另外加了 `[dir=rtl]` 规则：开关滑块、方向图标镜像（返回/前进/侧栏/目录等）、macOS 红绿灯占位留在左侧、封面墙整体镜像、书名等用户数据用 `unicode-bidi:plaintext`（拉丁书名在 RTL 界面里从末尾截断，而不是开头）。
- CJK 字体：`<html lang>` 设为 ja / ko / zh-Hant / zh-HK，并按语言设置 `--ui` / `--serif` 字体栈。日语优先 Hiragino Sans / Yu Gothic，不会用中文字形显示汉字。
- 首次启动按 `navigator.languages` 选语言（zh-HK/zh-MO → 港繁，zh-TW/Hant → 台繁，pt → pt-BR，其余按基础语言匹配），匹配不到时用简体。之后以用户的选择为准。
- 设置 → 语言：未审校的语言在下拉框中标"草稿"，并在下方提示"翻译草稿（机器翻译 / 由简体自动转换），欢迎帮助改进"。

### 语言

| 语言 | 覆盖 | 状态 |
|---|---|---|
| 简体中文 | 源 | — |
| English | 1057/1057 | 人工（项目内维护） |
| 繁體中文（台灣）、繁體中文（香港） | 1057/1057 | OpenCC 自动转换（twp / hk 词汇），未审校 |
| 日本語、한국어、Deutsch、Français、Español、Português (Brasil)、Italiano、Nederlands、Polski、Русский、Українська、Türkçe、Tiếng Việt、Bahasa Indonesia、العربية | 各 1057/1057 | 机器翻译草稿（`_meta.status = draft-machine`, `reviewed:false`） |

**诚实说明**：15 种语言全部是机器草稿，没有经过母语者审校。用语一致性、语气、长度都只做了自动检查（占位符、复数类别、非空）。正式发布前每种语言都需要母语者过一遍。几个已知的取舍：ar 翻译把字符串里的箭头也镜像了（如"→ رجوع"）；ru/pl/uk/tr 里不走 `tn()` 的 `{n}` 字符串改写成了"标签：{n}"，以避开语法上的数格变化；搜索语法关键字（`tag:`、`rating:` 等）没有翻译。

### 工具

- `node scripts/i18n.mjs`：从源码提取键（`t('…')` / `tn('…')`），把 `src/i18n/incoming/*.en.json` 合并进 en.json，重新生成 zh-TW / zh-HK，清理不再使用的键，为每种语言写出 `src/i18n/missing/<lang>.json` 待翻译清单（全部翻完时删除），生成 `status.js`（供语言选择器显示"草稿"），并打印各语言覆盖率。
- `node scripts/i18n.mjs --check`：只读；en 缺键，或者 `tn` 键在 en 中不是复数对象时，返回非 0。
- `node scripts/i18n.mjs --apply <lang> <file>`：把翻译好的清单合并进语言文件。
- `node scripts/i18n-test.mjs`：检查每个语言文件：JSON 合法、已在注册表中、`_meta` 格式正确；占位符与源字符串完全一致；复数对象的类别与 `Intl.PluralRules` 一致（zero/one/two 可以不含 `{n}`）；没有空字符串。已加入 CI（Build Tauri app 之后）。

### 加一种语言

1. 在 `locales.js` 的 `LOCALES` 中加一行（代码、本地名、Intl 标签、方向、回退语言，需要时加字体栈）。
2. 新建 `src/i18n/<code>.json`，内容为 `{"_meta": {"status": "draft-machine", "reviewed": false}}`。
3. 运行 `node scripts/i18n.mjs`，得到 `src/i18n/missing/<code>.json`。清单的 `_note` 列出了这种语言需要的复数类别。
4. 翻译清单，运行 `node scripts/i18n.mjs --apply <code> 清单.json`。
5. 运行 `node scripts/i18n-test.mjs` 和 `node scripts/i18n.mjs`（确认 100%），然后在真实 app 中看一遍。母语者审校后，把 `_meta.reviewed` 改为 `true`。

### 验证

- `i18n-test.mjs`：19 个语言文件，1057 个键，0 错误 0 警告。`i18n.mjs --check` 通过。`vite build` 通过。
- 真实 app 截图（`bench/shots.py --i18n`，阿拉伯语，Public Domain Classics 书库）：侧栏、标题栏、书籍页、详情表、状态栏、首页、笔记页的镜像都正确。截图发现的问题：封面墙在 RTL 下被推出可视区、拉丁书名从开头截断、列表焦点条方向反了、设置页和命令面板截图为空白。前三个已用 CSS 修复。最后一个是截图环境的问题（后台窗口里 CSS 动画停在第 0 帧，内容透明度为 0），已在截图模式中关闭动画。**这些修复还没有重新截图确认；ja / de 截图也还没拍**（为了不在 William 屏幕上反复弹窗，统一留到最后一次后台截图）。

### 已知限制 / 后续

- `reader.css` 和旧的 `app.css` 还没有改成逻辑属性；阅读器在 RTL 下没有检查过（截图时阅读器场景超时，原因未查）。
- 分组视图的书堆用内联 `left` 偏移（`LibraryView.jsx` 由别的 slice 在改，这次没动）。
- 列表视图的列最小宽度合计约 880px，窄窗口打开检查器时最后几列会被裁掉。这个问题与语言无关，在 RTL 下更明显。
- `LibraryView` 的排序仍是 `localeCompare(…, 'zh')`，没有随界面语言变化。
- 演示用的中文内容（如笔记页空状态的示例引文、侧栏里的示例书单名）是数据，不是界面文字，所以没有翻译。
- **待 William 决定**：要不要上社区翻译平台。Weblate / Crowdin 对开源项目免费，但仓库在 M2 之前是私有的。这是后续事项，现在没有定。
