# M3 进度

## 发送到 Kindle / 格式转换 / 笔记导出（2026-12-22，分支 `m3/send`）

范围：F-302（Send to Kindle 邮件发送）、F-305（调用用户已安装的 Calibre `ebook-convert`）、F-306（myatoms 按 ADR-0018 降级为笔记导出）。新 crate `crates/bs-send`（`kindle` / `convert` / `notes` 三个模块），App 侧 `src-tauri/src/{kindle,convert,export}.rs`，前端 `app/src/screens/send/`。

### F-302 发送到 Kindle（邮件）
- 设置 › 设备 新增两块：
  - **Send to Kindle 邮箱**：可添加、删除。地址必须是合法邮箱且以 `@kindle.com` 结尾。
  - **发件邮箱（SMTP）**：服务器、端口、STARTTLS / SSL-TLS、用户名、发件地址。
    - 预设：Gmail / Outlook / iCloud / QQ / 163，各带"应用专用密码 / 授权码"提示。
    - 页面会提示把发件地址加进亚马逊"已认可的发件人列表"，并链接到亚马逊帮助页。
- 配置保存在 `<数据目录>/kindle.json`，**不含密码**。
  - 密码存系统钥匙串（`keyring` 3；service `Bookshelf`，account `smtp:<user>@<host>`）。macOS 用 Keychain，Windows 用 Credential Manager，Linux 用 Secret Service。
  - 修改账户时，旧密码会迁移到新账户名下；提交空密码即删除。
- **测试连接**：只登录，不发送邮件。错误分成四类，都给出中文说明：登录被拒绝、连接超时、加密连接失败、服务器拒收。
- 发送使用 `lettre` 0.11（rustls + webpki-roots，不依赖 OpenSSL），每本书一封邮件。
  - 格式优先级：EPUB > PDF > DOCX/DOC > RTF > TXT > HTML > 图片（PNG/JPG/GIF/BMP）。
  - EPUB 先经过 `bs_epubout::prepare(src, tmp, &meta, cover, &Options::default())` 处理。
  - 超过 50 MB 时报错，并写明实际大小。
  - 只有 MOBI/AZW/AZW3 的书会被拒绝，提示"先转换为 EPUB"；对话框里有"转换为 EPUB…"按钮，直接打开转换对话框。
- 发送在活动中心作为任务运行（`kindle-send`）：有进度条、可以取消，每本书单独报错；完成后显示"已发送 N 封邮件 → 地址"。
- 入口：
  - 书库右键菜单"发送到 Kindle…"；
  - 检查器（单本、多本）；
  - ⌘K 命令"发送到 Kindle"（⌘⇧D）；
  - ⌘K 中单本书的 Tab 操作。
- **不自建邮件中转**：邮件只经由用户自己的邮箱发出（隐私、成本、反垃圾邮件信誉，都是推荐方案；需 William 最终确认）。

### F-305 格式转换（ebook-convert）
- 查找顺序：环境变量 `BS_EBOOK_CONVERT` → `PATH` → 各平台标准安装位置：
  - macOS：`/Applications/calibre.app/Contents/MacOS/ebook-convert`，以及 `~/Applications` 下的同一路径；
  - Windows：`Program Files\Calibre2`；
  - Linux：`/opt/calibre`、`/usr/bin`、`/usr/local/bin`。
- **不附带 Calibre**。
- "转换格式…"对话框：
  - 目标格式：EPUB、AZW3、MOBI、PDF、DOCX、TXT，以及 KEPUB。KEPUB 由 `bs_epubout` 生成，不需要 Calibre。
  - 没装 Calibre 时，说明原因并给出 calibre-ebook.com 下载链接（`open_external`）。
  - 非 Bookshelf 书库（Calibre 书库、文件夹书库）只读：按钮禁用，并显示 `readOnlyReason()`。
- 转换在活动中心作为任务运行（`convert`）：
  - 解析 `NN%` 进度行；
  - 取消时会杀掉子进程；
  - Windows 下用 `CREATE_NO_WINDOW`，不弹出控制台窗口；
  - 失败时附上 stderr 的末尾几行。
- 转换结果作为同一本书的**新格式**加入书库：`Shelf::add_format`，edit_log 操作为 `add_format`，可以撤销/重做。
  - 撤销时，文件移到 `.bookshelf/stash/`；重做时移回。
  - 不再被引用的 stash 文件会被清理（`gc_stash`）。
  - 每本书一个撤销组。

### F-306 笔记导出（myatoms 降级）
- 按 ADR-0018，不对接 myatoms API。`bs_send::notes` 定义了一个小的 `Exporter` trait（`id / extension / render`），目前有两个实现：
  - **Markdown**：与笔记页原有 JS 导出的版式一致，并为每条高亮加上返回链接。
  - **JSON**：稳定 schema `bookshelf.notes/1`。
    - 顶层：`schema, app, exported_at, count, books[]`。
    - 每本书：`id, library, local_id, title, authors[], isbn, highlights[]`。
    - 每条高亮：`id, text, note, color, chapter, location{cfi, fraction}, created, updated, link`。
    - 空值一律为 `null`；测试锁定了字段顺序。
- 返回链接格式为 `bookshelf://open?book=<uuid>&loc=<cfi>`（经百分号编码）。**URL scheme 还没有在系统里注册**，留给后续深链接工作。
- 笔记页（全部 / 单本）和阅读器里已有"导出…"入口。在 App 里，Markdown/JSON 改由后端 `notes_export` 生成；浏览器预览和其他格式仍走原来的 JS `build()`。

### 测试
`cargo test --release -p bs-send`，共 14 项：
- 邮箱与 `@kindle.com` 校验；MIME 类型；格式选择；50 MB 上限。
- 本地假 SMTP 服务器：测试连接、发送、登录失败。
- 用 shell 脚本伪造 `ebook-convert`：进度解析、失败输出、取消。
- JSON schema 稳定性；Markdown 快照。

`cargo test --release -p bs-library`：新增 `add_format_is_undoable`。

`cargo clippy --release --workspace --all-targets`：新增代码无警告。

`pnpm -s vite build` 通过。`node scripts/i18n-test.mjs` 结果为 0 错误。
- 新增 88 条英文译文，放在 `app/src/i18n/incoming/send.en.json`，未改动其他语言文件。
- `i18n-test` 修正：未使用的键只算警告，不再因为带复数对象而报错。原因是演示用的"已将 {n} 本书加入发送队列…"不再使用，但各语言文件里还有它。

测试不发真实邮件，也不使用真实凭据。

### 待办 / 需要决定
- Linux 构建 App 需要 `libdbus-1-dev`（keyring 的 Secret Service）。CI 不构建 App，所以没有改 ci.yml；打包时需要装上。
- ⌘⇧D 现在打开 Send to Kindle。USB 设备发送（另一个切片）合并时，需要商定快捷键归属。
- KEPUB 依赖 `bs_epubout` 骨架，目前只是复制文件；等 bs-epubout 实现 kepub span 后自动生效。
- `bookshelf://` scheme 注册与深链接打开。
- 批量发送暂时每本书一封邮件；以后可以合并成一封多附件的邮件（总大小仍受 50 MB 限制）。
