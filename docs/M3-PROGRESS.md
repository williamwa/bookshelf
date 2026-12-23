# M3 进度

> 本文写于改名之前：文中的 Bookshelf 就是现在的 Shelfmere（书屿），2026-12-23 改名。

## 集成总结（2026-12-22，分支 `m3/integrate` → PR #8）

| 功能 | 状态 |
|---|---|
| F-301 Kobo USB（KEPUB 自研、进度/高亮导入） | 完成；假设备测试通过，**未上实机** |
| F-302 Send to Kindle 邮件 | 完成；SMTP 未对真实 Amazon 地址发过 |
| F-303 Kindle USB（旧款）+ `My Clippings.txt` | 完成（9 种语言的剪贴格式）；**未上实机** |
| F-304 Kindle MTP | 识别后明确标为“不支持”，引导改用 Send to Kindle 邮件（m3/mtp-detect；三个系统都能识别，**未上实机**）；不做 MTP 传输 |
| F-305 调用 `ebook-convert` | 完成；转换结果作为新格式加入，可撤销 |
| F-306 myatoms 推送 | 按 ADR-0018 降级为笔记导出（Markdown / JSON `bookshelf.notes/1`），等 D12 |
| F-307 设备页 | 完成 |
| F-308 首页 | M2 已完成 |

- 测试：`cargo test --workspace` 全部通过；i18n 1699 键，17 种语言 100%（新增部分为机器草稿，未审校）。
- 不可见截图 `bench/shots.py --m3`，用 `BS_DEVICE_DIRS=<目录>` 挂假设备；目视检查后修了两处：
  - 转换对话框默认选中第一个至少有一本书能转的格式（原来固定 EPUB，书已有 EPUB 时显示“转换 0 本”）；
  - Kobo 数据库 `Attribution` 为空时用文件里的作者匹配书库。
- CI 在 Linux 上加装 `libdbus-1-dev`（钥匙串）。

**退出条件里做不到的部分（需要 William）**：Kobo / Kindle 2024 / 旧款 Kindle 实机；myatoms API（D12）；律师意见；macOS 公证与 Windows 签名（D11/D16/D17）；KEPUB 在实机上 ≥95% 可打开需实机验证。

**已知遗留**（PR #8 时）：导出 EPUB 时空字段不会清除原有标签/丛书；Kobo 高亮没有 CFI 位置；Windows/Linux 弹出未做。

## 集成后续（2026-12-23，PR #9 / #10 / #11）

- **PR #9 `bs-epubout` replace 模式**：`OutMeta.replace = true` 时，空的标签/丛书/出版社/简介会清除文件里的原值（标题、作者、语言永不清除）；Kindle / 设备发送统一用 `kindle::out_meta`。上一节第一条遗留已解决。
- **PR #10 弹出 + 原生菜单**：
  - `bs_device::eject`：macOS `diskutil`；Linux `udisksctl`（回退 `gio mount -e`）；Windows 锁卷 → 卸载 → `IOCTL_STORAGE_EJECT_MEDIA`（回退 Shell.Application，不弹窗口），之后轮询 5 秒确认。去掉了“请手动弹出”提示。Windows/Linux **未在真机上测过**。
  - macOS 原生应用菜单（Bookshelf / 文件 / 编辑 / 显示 / 书籍 / 窗口 / 帮助），由命令注册表生成，快捷键与 App 内一致；Windows/Linux 保持无原生菜单。`menu-test` 进 CI。
- **PR #11 错误码本地化**：Rust 返回 `E:CODE` / `E:CODE|{json}`，前端 `errMsg()`（`app/src/errors.js`）翻译；约 126 处报错，新增 42 条文案，18 种语言 100%（1763 键）。
- CI：macOS arm64 runner 经常因容量不足被取消，需要重跑；合并前要求所有检查都是 SUCCESS。

**仍然是中文 / 未做**：系统通知标题（`jobs.rs`）、`calibre_query` 报告原因、Doctor 日志、迁移报告；`bookshelf://` scheme 未注册；Kobo 高亮无 CFI；~~Kindle MTP（mac/win）~~（m3/mtp-detect 已能识别，标为不支持）。

## Slice — USB 电子阅读器（2026-12-22，分支 `m3/devices`）

范围：F-301 Kobo、F-303 Kindle（USB）、F-307 设备页，以及 F-304 Kindle MTP 的"暂不支持"提示。

### 做了什么

新 crate `crates/bs-device`（与 UI 无关，全部用假设备目录测试）：
- **识别设备**：扫描 macOS `/Volumes/*`、Windows 盘符 `D:\`…`Z:\`、Linux `/media/$USER/*` 和 `/run/media/$USER/*`。
  - Kobo：有 `.kobo/KoboReader.sqlite` 或 `.kobo/version`。从 version 文件读序列号、固件和型号（型号表按产品 id，未在真机上核对）。
  - Kindle：有 `system/` 和 `documents/`，再加一个标记文件（`system/version.txt`、`system/thumbnails` 等）。
  - 读取剩余空间和总容量。扫描只读，不写设备。
- **列出设备上的书**：书名、作者、格式、大小，EPUB 里的 identifier 和 ISBN。按（路径、大小、修改时间）缓存。Kobo 还从数据库读阅读进度、阅读状态和商店书。
- **发送**：Kobo 放进 `Bookshelf/`，Kindle 放进 `documents/`。
  - 文件名固定为 `书名 - 作者[ et al].扩展名`，同名时加 ` (<uuid 前 8 位>)`。
  - 先写临时文件 `.名字.bs-part`，再改名。不写任何附属文件。
- **删除**：只允许删除书文件，Kindle 的 `.sdr` 附属文件夹一起删除。拒绝 `..`、绝对路径、系统目录、`My Clippings.txt`。
- **格式选择** `plan_send`：
  - Kobo：已有 KEPUB 就直接复制；否则 EPUB 经 `bs_epubout::prepare(kepub: true)` 转成 `.kepub.epub`；再否则 PDF/CBZ/CBR/MOBI/TXT/RTF/HTML 原样复制。
  - Kindle：AZW3/AZW/MOBI 直接复制；只有 EPUB 时，找到 ebook-convert 就转成 AZW3（先用 `prepare` 写入元数据），否则 PDF/TXT；都不行就提示改用 Send to Kindle 邮件。
- **Kobo 数据库**：复制到临时目录（连同 `-wal`）后只读打开，不碰设备上的原文件。
  - 读 `content` 表（阅读进度/状态）和 `Bookmark` 表（高亮、笔记、折角）。
  - 缺的列按 `PRAGMA table_info` 跳过。
- **Kindle `My Clippings.txt`**：支持中/英/日/德/法/西/意/葡/俄的关键字和日期格式。
  - 被后来版本覆盖的旧高亮会丢掉；笔记合并到位置相同的高亮上。
  - id 用内容哈希（`kindle-<fnv64>`），所以重复导入是幂等的。
- **对应到书库**（`matcher`），依次尝试：
  1. 我们发送时记下的路径；
  2. EPUB 里的 `bookshelf` identifier（`prepare` 写入的书库 uuid）；
  3. ISBN（ISBN-10 会转成 13 位）；
  4. 书名 + 作者（与去重用同一套规范化）；
  5. 没有作者时，按唯一书名匹配。
- `pub fn find_ebook_convert() -> Option<PathBuf>`：查 PATH 和 Calibre 的常见安装位置。

App（`app/src-tauri/src/devices.rs`）：
- 命令：`devices_list`、`device_books`、`device_send`、`device_delete`、`device_import`、`device_eject`、`device_forget`、`device_converter`。
- 后台每 3 秒扫描一次，有变化时发出 `devices-changed` 事件。前端在窗口获得焦点时也会刷新。
- 已知设备和"发过哪些书"记在 `<数据目录>/devices.json`。
- 同一台设备同时只能做一件事（避免一边发送一边删除）。
- "发送到设备"和"导入设备笔记"在活动中心里作为任务运行，有进度、可取消。空间不足时整批停止。
- 导入笔记（`userdata::import_ann`）：
  - 只新增；如果本地笔记为空，补上设备上的批注；
  - 从不覆盖用户在 Bookshelf 里改过的内容。
  - 来源记在 `extra.source`（`kobo` / `kindle`）。
  - Kobo 的阅读状态：读完 → 已读；在读 → 在读，只往前推进。
- 弹出：只在 macOS 上用 `diskutil eject`，其他系统提示用户手动安全弹出。

前端：
- `screens/devices/devices.js`：设备列表、发送、导入、删除、弹出，以及任务结束时的提示。
- `UsbDevices.jsx`：三种视图——已连接、未连接、MTP。
- 已连接视图里的书单显示"在书库中 / 仅在设备上"、进度、格式和大小，可以删除书。
- 发送入口：
  - 书库右键菜单、`⌘⇧D`；
  - 检查器（单本、多本）、书籍页、`⌘K` 的书籍操作；
  - 同时连了多台设备时，先弹出选择菜单。
- 侧栏和状态栏显示真实设备；设置 › 设备 › 已知设备也是真实数据。
- 阅读器和笔记页的来源筛选加了"Kobo"。
- 浏览器预览仍用 mock，Send to Kindle 邮件部分不动（由 F-302/F-305 负责）。
- 新英文文案在 `app/src/i18n/incoming/devices.en.json`。

### 取舍

- 折角和书签解析了但不导入：没有能在我们的阅读器里定位的位置。
- ~~导入的高亮 `cfi` 为空~~（m3/kobo-cfi 已补）：Kindle 高亮仍为空；Kobo 高亮见下方「Kobo 高亮定位」，定位不到的仍为空，笔记页能看到但阅读器不会画在正文上。
- Kobo 的百分比进度只显示在设备页，不写进我们的阅读进度（没有 CFI）。
- Kindle 通过 USB 读不到阅读进度。
- 从 Kobo 删掉的书，在设备重新扫描之前仍留在它的数据库里（Kobo 自己会清理）。
- 设备上那些书库里没有的书，暂不提供"导入书库"。
- mock 页面里的"同步规则 / 格式偏好"开关没有接后端，只在浏览器预览里出现。
- ~~F-304 MTP：只有 Linux gvfs 下能看到 MTP 设备~~：见下方「Kindle MTP 识别」，三个系统都从 USB 总线识别。

### 测试

- `cargo test --release -p bs-device`：14 项，覆盖：
  - 假 Kobo / Kindle 目录；
  - 发送、列出、删除，以及非法路径；
  - Kobo 数据库（真实列名，缺列也能读）；
  - 多语言 My Clippings；
  - 匹配器；
  - `plan_send`；
  - Kepub 往返：用真实的 `bs-epubout` 生成 Kepub，按 uuid 匹配回书库。
- App 测试：`kobo_import_idempotent`、`kindle_import_idempotent`、`import_is_idempotent`。
- `cargo clippy`：本切片的代码 0 警告。`pnpm vite build` 通过。`i18n-test` 0 错误。

### 需要真机验证

- **Kobo**：
  - version 文件格式和型号表；
  - 不同固件的数据库结构（`Type`、`Color` 列）；
  - Kepub 的显示效果和统计；
  - 拔下后能否自动导入；
  - 弹出。
- **Kindle（USB）**：
  - 各语言的 My Clippings；
  - AZW3 转换后封面和元数据是否正确；
  - 删除时 `.sdr` 是否一起清掉。
- Windows 和 Linux 的挂载识别，以及空间读取。
- MTP Kindle（2024 年起的型号）在各系统上的表现。

### 合并注意

- `find_ebook_convert` 与 m3/send 里 `bs-send` 的同类函数重复，合并时统一。
- `⌘⇧D` 保留给"发送到设备"。
- m3/send 也创建了本文件，合并时把两节放在一起。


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

## Kobo 高亮定位（m3/kobo-cfi）

导入 Kobo 高亮时，在**库里**阅读器打开的那本 EPUB（无 EPUB 时用 KEPUB）上算出 foliate-js 格式的范围 CFI（`epubcfi(/6/N!/4/…,/1:a,/1:b)`）。算到的高亮以 CFI 作为 id 与位置（和阅读器自己的高亮、Calibre 迁移一致），`extra` 记 `index`、`koboId`；阅读器能画出并闪烁，笔记导出带 `loc` 返回链接。以前导入的 `kobo-<id>` 空位置记录会改成新 id，保留用户改过的颜色/笔记。

- `bs_epubout::cfi`：按 foliate epubcfi.js 的规则（相对 `<html>`、元素偶数步带 `[id]`、相邻文本合并、UTF-16 偏移、`buildRange` 公共前缀）生成 CFI；`kepub::span_map` 给出我们 KEPUB 写出的每个 `kobo.N.M` span 对应源文档的字节范围（写出是确定性的）。
- `bs_device::kobo_loc::locate` 顺序：ContentID 给出章节 → `StartContainerPath`/`EndContainerPath`（koboSpan id 或步进路径）+ 偏移映射，并用高亮文字核对；不符则在该章（或 `chapter_index` 章）搜文字，多处时取最接近 `ChapterProgress` 的；章节不明时全书搜索，只接受唯一命中；都不中则不写 CFI。
- 待真机确认：`StartOffset` 的单位（UTF-16 / 码点 / 字节；有文字核对与搜索兜底）；KEPUB 和普通 EPUB 的真实 ContentID 格式；普通 EPUB（RMSDK）容器路径的含义；非我们生成的 KEPUB（Kobo 商店、kepubify）只能靠文字搜索；非 XML 的 `text/html` 章节无法解析。

## Kindle MTP 识别（m3/mtp-detect）

M3 退出条件"Kindle MTP 不达标就明确标为不支持"：2024 年起的 Kindle 走 MTP、不挂载成 U 盘。现在三个系统都能认出它，在设备页显示为"已识别、不支持"，并引导用 Send to Kindle 邮件。**不做 MTP 文件传输。**

- **统一模型**：`bs_device::scan()` = 挂载卷探测 + `mtp::scan(已挂载 Kindle 数)`。MTP Kindle 是 `Kind::Mtp`、`supported: false`、`root` 为空、id `mtp-<fnv64(vid:pid:serial)>`。App 端 `devices.rs` 不变（MTP 设备不记入已知设备；对它发送/列书/弹出仍返回 `E:MTP_UNSUPPORTED`）。
- **枚举**（`crates/bs-device/src/usb.rs`，只用 std，可单独对任一 target 做类型检查）——都不起进程，3 秒轮询负担很小：
  - macOS：IOKit `IOUSBHostDevice`，读 `idVendor`/`idProduct`/产品名/序列号，子节点 `IOUSBHostInterface` 的 `bInterfaceClass` 和接口名。IOKit 失败时回退到 `system_profiler -json SPUSBDataType SPUSBHostDataType`（最多 30 秒一次）。
  - Windows：SetupAPI，`USB` 枚举器下当前存在的设备（含复合设备的 `&MI_xx` 子接口），只读 `VID_1949` 条目的 class / service / 名称。`WPD` 类或 `*WpdMtp` 驱动 → MTP；`USBSTOR` → U 盘。
  - Linux：`/sys/bus/usb/devices`（`idVendor`、接口的 `bInterfaceClass`）。原来的 gvfs `mtp:host=…` 目录探测已删掉，避免重复。
- **判定**（`mtp::detect`，纯函数）：只看 Amazon（0x1949）；有大容量存储接口（class 8）的跳过——那是旧款 Kindle，由挂载扫描显示；class 6 或名为 MTP 的接口 → MTP Kindle；接口未知时，只在没有已挂载 Kindle 时才算。产品名含 Fire / 以 `KF` 开头的（Fire 平板）跳过。
- **UI**：设备页 MTP 视图——"MTP 连接"+"不支持"标签，说明、三步引导（设置邮箱 → 加入认可列表 → 发送到 Kindle），按钮"用邮件发送所选 N 本 / 用邮件发送书籍…"（打开 Send to Kindle 对话框）、"设置 Send to Kindle"、"了解 Send to Kindle"。对 MTP 设备按 ⌘⇧D 的提示带"发送到 Kindle…"按钮；状态栏优先显示可用设备，MTP 显示"已连接（MTP，暂不支持）"；设置 › 设备 › 已知设备里标"不支持"。
- **假设备**：`BS_FAKE_MTP=1`（或 `=<产品名>`）加一台假 MTP Kindle。`bench/shots.py --m3` 默认设上它，并新增 `mtp` 场景（`shotMode.js`）。
- 新增 9 条英文文案（已并入 `en.json`；其他语言待翻译）。

测试（`cargo test --release -p bs-device`，新增 6 项）：`detect_rules`、`interface_classes`、`system_profiler_json`（含 MTP Kindle、挂载的旧款 Kindle、罗技接收器的 JSON 样本，以及 macOS 26 的 `USBDeviceKey*` 键）、`setupapi_lists`（单接口 WPD、复合设备、USBSTOR、无驱动、非 USB）、`sysfs_tree`（临时目录伪造 sysfs）、`fake_device_and_scan`（真实枚举不崩 + `BS_FAKE_MTP`）。`usb.rs` 对 `x86_64-pc-windows-msvc` / `x86_64-unknown-linux-gnu` / `aarch64-apple-darwin` 用 `rustc --emit metadata` 做过类型检查；本机 IOKit 调用跑通（无 Amazon 设备）。

需要真机验证：
- 各型号 Kindle（2024 Paperwhite / Colorsoft / Scribe）在 macOS 上是否有 `IOUSBHostInterface` 子节点（没有驱动时 macOS 可能不配置设备 → 接口未知，仍会显示，除非同时挂着旧款 Kindle）；产品名与序列号的实际字符串。
- Windows 上 MTP Kindle 的 instance id、class（`WPD`）与 service（`WUDFWpdMtp`）是否如假设；复合设备时名称取自哪个子节点。
- Linux 上 `bInterfaceClass` 是 06 还是 ff（接口名 `MTP`）。
- 解锁前 / 只充电模式下的表现；旧款 Kindle 插入但尚未挂载的那一两秒是否闪现 MTP 卡片（有 class 8 接口时不会）。
