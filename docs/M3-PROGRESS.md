# M3 进度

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
- 导入的高亮 `cfi` 为空：笔记页能看到；阅读器侧栏也能列出，但不会画在正文上，点击后也不会跳转。
- Kobo 的百分比进度只显示在设备页，不写进我们的阅读进度（没有 CFI）。
- Kindle 通过 USB 读不到阅读进度。
- 从 Kobo 删掉的书，在设备重新扫描之前仍留在它的数据库里（Kobo 自己会清理）。
- 设备上那些书库里没有的书，暂不提供"导入书库"。
- mock 页面里的"同步规则 / 格式偏好"开关没有接后端，只在浏览器预览里出现。
- F-304 MTP：只有 Linux gvfs 下能看到 MTP 设备（显示"暂不支持"）。macOS 和 Windows 上的 MTP Kindle 目前完全检测不到。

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
