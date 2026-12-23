// Backend (Rust) errors → the UI language. One helper for every toast / inline error: errMsg(e).
//
// Rust never returns prose for an error a user can see: it returns a code, `E:<CODE>` or
// `E:<CODE>|<json args>` (e.g. `E:EJECT_FAILED|{"error":"E:EJECT_BUSY"}`), anywhere inside the text —
// anyhow chains ("E:BAD_FROM|{…}: invalid domain") and per-item job errors ("Title: E:NOT_IN_LIBRARY")
// keep their raw parts. String args that are codes themselves are translated too. Unknown codes, OS
// and library errors pass through unchanged. The older bare codes NOT_BOOKSHELF:<kind> (see
// api.js isNotShelf) and CALIBRE_MISSING are understood as well.
// Adding an error: return "E:MY_CODE" (+ `|{json}`) in Rust, add MY_CODE below with its Chinese text as the t() key,
// and its English to i18n/incoming/*.en.json.
import { get } from './store.js'
import { t } from './i18n.js'

/** Why this library can't be edited (shown in the inspector, in toasts and for NOT_BOOKSHELF errors). */
export function readOnlyReason(kind = get().lib?.kind) {
  if (kind === 'calibre') return t('Calibre 书库只读：Bookshelf 不写入 Calibre 的数据库。要编辑元数据，请把书迁移到 Bookshelf 书库。')
  if (kind === 'folder') return t('文件夹书库只读：元数据来自文件本身。要编辑元数据，请把书导入 Bookshelf 书库。')
  return t('这个书库只读。')
}

// code → (args) => text. Functions so t() runs at render time in the current language.
const CODES = {
  // libraries
  NO_LIBRARY: () => t('没有打开的书库'),
  NO_SHELF_LIBRARY: () => t('没有打开的 Bookshelf 书库'),
  NOT_A_FOLDER: a => t('{path} 不是文件夹', a),
  FOLDER_NOT_FOUND: a => t('找不到文件夹 {path}', a),
  DATA_DIR_LIBRARY: () => t('不能把 Bookshelf 的数据目录所在的文件夹当作书库'),
  UNKNOWN_LIBRARY: () => t('未知书库'),
  LIBRARY_IN_USE: () => t('不能移除正在使用的书库，请先切换到其他书库'),
  IS_CALIBRE_LIBRARY: () => t('这是一个 Calibre 书库，请选择一个空文件夹'),
  NOT_CALIBRE_LIBRARY: a => t('{path} 不是 Calibre 书库（没有 metadata.db）', a),
  NO_SELECTION: () => t('没有选中的书'),
  BOOK_GONE: () => t('书已不在书库中'),
  BOOK_NO_FILES: () => t('这本书没有文件'),
  FILE_TOO_BIG: () => t('文件过大'),
  FORMAT_UNSUPPORTED: a => t('不支持的格式：{fmt}', a),
  CANCELLED: () => t('已取消'),
  // reading data / notes export
  NO_BOOK: () => t('缺少书籍'),
  NO_READING_DATA: () => t('这本书没有阅读数据'),
  USERDATA: a => t('读写阅读数据失败：{error}', a),
  BAD_STATUS: a => t('未知的阅读状态：{value}', a),
  ANN_NO_ID: () => t('标注缺少 id'),
  ANN_KIND_UNKNOWN: a => t('未知的标注类型：{kind}', a),
  ANN_INVALID: a => t('无效的标注：{id}', a),
  EXPORT_FORMAT_UNSUPPORTED: a => t('不支持的导出格式 {fmt}', a),
  // Calibre viewer annotations that can't be migrated (bs_library::migrate::map_annotation)
  CAL_HL_EMPTY: a => t('{fmt} 中的高亮没有文字也没有批注，无可导入', a),
  CAL_BOOKMARK_UNMAPPED: a => t('{fmt} 中的书签：Calibre 记录的是它自己转换出的副本中的位置，无法对应到这本书', a),
  CAL_BOOKMARK_UNREADABLE: () => t('书签位置无法读取'),
  CAL_POSITION_UNMAPPED: a => t('{fmt} 中的阅读位置：Calibre 记录的是它自己转换出的副本中的位置，无法对应到这本书', a),
  CAL_POSITION_UNREADABLE: () => t('阅读位置无法读取'),
  CAL_ANN_TYPE: a => t('未知的 Calibre 标注类型：{type}', a),
  // bookshelf:// links (deeplink.rs)
  DEEPLINK_INVALID: () => t('无法打开这个 bookshelf:// 链接'),
  DEEPLINK_NOT_FOUND: a => a.title ? t('当前书库中找不到《{title}》，请切换到包含这本书的书库后再打开链接', a) : t('当前书库中找不到链接指向的书，请切换到包含这本书的书库后再打开链接'),
  PATH_NOT_ABSOLUTE: a => t('{path}: 需要绝对路径', a),
  DIR_MISSING: a => t('{path}: 目录不存在', a),
  NO_WRITE_IN_LIBRARY: () => t('不能写入书库文件夹，请换一个位置'),
  // shelves and the query language
  SHELF_NOT_FOUND: () => t('书架不存在'),
  SHELF_NO_QUERY: () => t('书单没有查询条件'),
  NAME_EMPTY: () => t('名称不能为空'),
  SHELF_KIND_UNKNOWN: a => t('未知的书架类型：{kind}', a),
  SMART_SHELF_FIXED: () => t('智能书架不能手动添加或移除书籍'),
  Q_OR_MISSING: () => t('OR 后面缺少条件'),
  Q_NOT_MISSING: () => t('NOT 后面缺少条件'),
  Q_EXTRA_PAREN: () => t('多余的右括号“)”'),
  Q_PAREN_MISSING: () => t('缺少右括号“)”'),
  Q_MISSING: () => t('缺少条件'),
  Q_BAD_DATE: a => t('无法识别的日期：{value}', a),
  Q_BAD_RATING: a => t('无法识别的评分范围：{value}', a),
  Q_COVER_BOOL: () => t('cover: 只接受 true 或 false'),
  // full-text search
  FTS_BUSY: () => t('全文索引正在更新'),
  FTS_BUSY_STOP: () => t('全文索引正在更新，请先停止'),
  FTS_OPEN: a => a.error ? t('打开全文索引失败：{error}', a) : t('打开全文索引失败'),
  FTS_DELETE: a => t('删除全文索引失败：{error}', a),
  PDFIUM_MISSING: () => t('PDFium 不可用'),
  PDF_TEXT_UNAVAILABLE: () => t('PDF 文本提取不可用'),
  // activity / jobs / updates / inbox
  JOB_NOT_CANCELLABLE: () => t('这个任务已经结束或不能取消'),
  JOB_NOT_FOUND: () => t('找不到这个任务'),
  JOB_RUNNING: () => t('任务还在进行中'),
  JOB_SWITCH_LIBRARY: a => t('请先切换到书库「{name}」再重试', a),
  JOB_NOT_RETRYABLE: () => t('这个任务不能重试'),
  JOB_NO_SOURCE: () => t('缺少迁移来源'),
  UPDATER_UNCONFIGURED: () => t('自动更新尚未配置'),
  UP_TO_DATE: () => t('已是最新版本'),
  ONLINE_RATE_LIMITED: () => t('在线来源限流（HTTP 429），已停止'),
  // Send to Kindle (bs-send / kindle.rs)
  KEYCHAIN_UNAVAILABLE: a => t('系统钥匙串不可用：{err}', { err: a.error }),
  KEYCHAIN_READ: a => t('读取系统钥匙串失败：{err}', { err: a.error }),
  KEYCHAIN_WRITE: a => t('写入系统钥匙串失败：{err}', { err: a.error }),
  KEYCHAIN_DELETE: a => t('删除钥匙串项目失败：{err}', { err: a.error }),
  SMTP_HOST_FIRST: () => t('请先填写 SMTP 服务器'),
  PASSWORD_FIRST: () => t('请先填写密码'),
  SMTP_NOT_SET: () => t('请先在 设置 › 设备 中设置发件邮箱（SMTP）'),
  SMTP_PASSWORD_NOT_SET: () => t('请先在 设置 › 设备 中填写发件邮箱的密码'),
  NO_KINDLE_ADDRESS: () => t('请先添加 Kindle 邮箱'),
  KINDLE_NO_FORMAT: a => t('没有 Kindle 接收的格式（有 {fmts}）。可先用“转换格式…”转成 EPUB', a),
  KINDLE_FORMAT_RETIRED: a => t('Amazon 已不再接收 {fmt} 邮件附件，请先转换为 EPUB 再发送', a),
  KINDLE_FORMAT_UNSUPPORTED: a => t('Send to Kindle 不支持 {fmt} 格式（支持 EPUB、PDF、DOCX、TXT、RTF、HTML 和图片）', a),
  KINDLE_TOO_BIG: a => t('文件 {mb} MB，超过 Send to Kindle 的 50 MB 上限', a),
  FILE_EMPTY: () => t('文件是空的'),
  PREPARE_EPUB: a => t('准备 EPUB 失败：{error}', a),
  BAD_ADDRESS: a => t('「{addr}」不是有效的邮箱地址', a),
  NOT_KINDLE_ADDRESS: () => t('Send to Kindle 邮箱应以 @kindle.com 结尾（在亚马逊“管理内容和设备 › 首选项 › 个人文档设置”中查看）'),
  SMTP_HOST_REQUIRED: () => t('请填写 SMTP 服务器地址'),
  SMTP_PORT_REQUIRED: () => t('请填写端口'),
  SMTP_USER_REQUIRED: () => t('请填写用户名'),
  BAD_FROM_ADDRESS: a => t('发件地址「{addr}」不是有效的邮箱地址', a),
  BAD_FROM: a => t('发件地址「{addr}」无效', a),
  BAD_TO: a => t('收件地址「{addr}」无效', a),
  TLS_PARAMS: () => t('TLS 参数'),
  SMTP_AUTH: a => tail(t('登录被拒绝：请检查用户名和密码（很多邮箱需要“应用专用密码”或“授权码”）。'), a.error),
  SMTP_TIMEOUT: a => tail(t('连接超时：请检查服务器地址、端口和网络。'), a.error),
  SMTP_TLS: a => tail(t('加密连接失败：请检查端口与加密方式（587 通常用 STARTTLS，465 用 SSL/TLS）。'), a.error),
  SMTP_REJECTED: a => t('邮件服务器拒绝了这封邮件：{err}', { err: a.error }),
  SMTP_CONNECT: a => t('无法连接到 {server}', a),
  // conversion (convert.rs / bs-send convert)
  CONVERT_TARGET_UNSUPPORTED: a => t('不支持转换为 {fmt}', a),
  FORMAT_EXISTS: a => t('已有 {fmt} 格式', a),
  KEPUB_NEEDS_EPUB: () => t('KEPUB 需要 EPUB 格式'),
  NO_CONVERTIBLE: a => t('没有可转换的格式（有 {fmts}）', a),
  CANNOT_START: a => t('无法启动 {path}', a),
  EBOOK_CONVERT_FAILED: a => t('ebook-convert 失败（{status}）：{error}', a),
  EBOOK_CONVERT_NO_OUTPUT: () => t('ebook-convert 没有生成输出文件'),
  // devices (devices.rs / bs-device)
  DEVICE_BUSY: () => t('这台设备正在进行另一项操作，请稍后再试'),
  DEVICE_GONE: () => t('设备未连接'),
  MTP_UNSUPPORTED: () => t('暂不支持通过 MTP 连接的设备'),
  NO_SPACE: () => t('设备空间不足'),
  NEEDS_CONVERTER: () => t('Kindle 不能直接读 EPUB，且没有找到 Calibre 的 ebook-convert：请安装 Calibre，或改用 Send to Kindle 邮件发送'),
  DEVICE_UNSUPPORTED: a => t('设备不支持这本书的格式（{fmts}）', a),
  NO_FORMAT_FILE: a => t('没有 {fmt} 文件', a),
  CONVERT_FAILED: a => t('ebook-convert 转换失败：{error}', a),
  DEVICE_READ: a => t('读取 {file} 失败：{error}', a),
  CLIPPINGS_TOO_BIG: () => t('My Clippings.txt 过大'),
  NOT_IN_LIBRARY: () => t('书库中没有找到这本书'),
  EJECT_FAILED: a => t('弹出失败：{error}', a),
  EJECT_BUSY: () => t('设备上有文件正在使用，请关闭使用这些文件的程序后再试'),
  EJECT_NO_TOOL: () => t('没有找到 udisksctl 或 gio，请在系统中弹出设备'),
  EJECT_STILL_MOUNTED: () => t('设备仍处于连接状态，请稍后再试'),
  NOT_A_DRIVE: a => t('不是驱动器：{path}', a),
  // Calibre query conversion (bs-calibre calibre_query.rs R_* / A_*): why a migrated smart shelf part was dropped or approximated
  CQ_R_FIELD: () => t('不支持的字段'),
  CQ_R_REGEX: () => t('正则表达式过于复杂'),
  CQ_R_DATE: () => t('无法识别的日期'),
  CQ_R_REL_DATE: () => t('不支持的相对日期'),
  CQ_R_CUSTOM: () => t('未迁移的自定义列'),
  CQ_R_SEARCH: () => t('找不到引用的保存搜索或虚拟书库'),
  CQ_R_CYCLE: () => t('保存搜索循环引用'),
  CQ_R_IDENT: () => t('只支持 ISBN 标识符'),
  CQ_R_VALUE: () => t('不支持的取值'),
  CQ_A_TAG_TREE: () => t('层级标签按前缀近似匹配'),
  CQ_A_REGEX: () => t('正则表达式按文字近似匹配'),
  CQ_A_YESTERDAY: () => t('“昨天”按最近 2 天近似'),
  CQ_A_PARENS: () => t('括号不匹配，已自动修正'),
  CQ_A_IDENT: () => t('“有任何标识符”按“有 ISBN”近似'),
  CQ_A_TODAY_EQ: () => t('按天比较的相对日期按时间段近似'),
  // library doctor (bs-library doctor.rs `detail`)
  DB_MISSING: () => t('library.db 不存在'),
  // rebuilding library.db from metadata.opf (app doctor.rs shelf_rebuild_db)
  DB_UNREADABLE: a => t('书库数据库无法读取（{detail}），可以从每本书的 metadata.opf 重建', a),
  NOT_SHELF_LIBRARY: a => t('{path} 不是 Bookshelf 书库', a),
  RESTORE_RUNNING: () => t('这个书库正在重建数据库'),
  LIBRARY_LOCKED: () => t('书库正被另一个 Bookshelf 窗口或进程使用'),
  RESTORE_SKIP_NO_BOOK_FILE: a => t('{path}：文件夹里没有书的文件，已跳过', a),
  RESTORE_SKIP_HALF_IMPORTED: a => t('{path}：导入未完成，已跳过', a),
}
const tail = (s, x) => x ? s + ' ' + x : s

// end index (exclusive) of the JSON object starting at s[i] === '{', or -1
function jsonEnd(s, i) {
  let depth = 0, str = false
  for (let k = i; k < s.length; k++) {
    const c = s[k]
    if (str) { if (c === '\\') k++; else if (c === '"') str = false }
    else if (c === '"') str = true
    else if (c === '{') depth++
    else if (c === '}' && --depth === 0) return k + 1
  }
  return -1
}

function translate(s) {
  if (s === 'CALIBRE_MISSING') return t('没有找到 Calibre 的 ebook-convert')
  const ns = /^NOT_BOOKSHELF(?::(\w+))?$/.exec(s)
  if (ns) return readOnlyReason(ns[1])
  const re = /(^|[^\w])E:([A-Z][A-Z0-9_]*)/g
  let out = '', last = 0, m
  while ((m = re.exec(s))) {
    const at = m.index + m[1].length, f = CODES[m[2]]
    let end = at + 2 + m[2].length, args = {}
    if (s[end] === '|' && s[end + 1] === '{') {
      const j = jsonEnd(s, end + 1)
      if (j > 0) try { args = JSON.parse(s.slice(end + 1, j)); end = j } catch { /* not ours: leave as text */ }
    }
    if (!f) continue
    for (const k in args) if (typeof args[k] === 'string') args[k] = translate(args[k])
    out += s.slice(last, at) + f(args)
    last = re.lastIndex = end
  }
  return out + s.slice(last)
}

/** Translate an error from the backend (Error, string or anything else) into the UI language. */
export function errMsg(e) {
  if (e == null) return ''
  return translate(String(e?.message ?? e))
}
