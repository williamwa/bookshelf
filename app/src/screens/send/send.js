// M3 send (F-302 Send to Kindle, F-305 convert): entry points + backend error text.
// Overlays: 'kindle' (SendKindleDialog), 'convert' (ConvertDialog); props {ids}.
import { get, openOverlay } from '../../store.js'
import { toast } from '../../ui/kit.jsx'
import { t, tErr } from '../../i18n.js'

export const CALIBRE_URL = 'https://calibre-ebook.com/download'
export const AMAZON_HELP = 'https://www.amazon.com/sendtokindle/email'

const ids = x => (Array.isArray(x) ? x : x != null ? [x] : get().selection || []).filter(v => v != null)
export function openKindle(x) { const v = ids(x); if (v.length) openOverlay('kindle', { ids: v }); else toast(t('没有选中的书')) }
export function openConvert(x) { const v = ids(x); if (v.length) openOverlay('convert', { ids: v }); else toast(t('没有选中的书')) }

// Backend messages are Chinese source text (bs-send / kindle.rs / convert.rs); the variable tail is kept.
const ERR = [
  [/^「(.+)」不是有效的邮箱地址$/, m => t('「{addr}」不是有效的邮箱地址', { addr: m[1] })],
  [/^Send to Kindle 邮箱应以 @kindle\.com 结尾/, () => t('Send to Kindle 邮箱应以 @kindle.com 结尾（在亚马逊“管理内容和设备 › 首选项 › 个人文档设置”中查看）')],
  [/^发件地址「(.+)」不是有效的邮箱地址$/, m => t('发件地址「{addr}」不是有效的邮箱地址', { addr: m[1] })],
  [/^请填写 SMTP 服务器地址$/, () => t('请填写 SMTP 服务器地址')],
  [/^请填写端口$/, () => t('请填写端口')],
  [/^请填写用户名$/, () => t('请填写用户名')],
  [/^请先填写密码$/, () => t('请先填写密码')],
  [/^请先填写 SMTP 服务器$/, () => t('请先填写 SMTP 服务器')],
  [/^请先在 设置 › 设备 中设置发件邮箱（SMTP）$/, () => t('请先在 设置 › 设备 中设置发件邮箱（SMTP）')],
  [/^请先在 设置 › 设备 中填写发件邮箱的密码$/, () => t('请先在 设置 › 设备 中填写发件邮箱的密码')],
  [/^请先添加 Kindle 邮箱$/, () => t('请先添加 Kindle 邮箱')],
  [/^登录被拒绝：[^。]*。\s*(.*)$/s, m => t('登录被拒绝：请检查用户名和密码（很多邮箱需要“应用专用密码”或“授权码”）。') + ' ' + m[1]],
  [/^连接超时：[^。]*。\s*(.*)$/s, m => t('连接超时：请检查服务器地址、端口和网络。') + ' ' + m[1]],
  [/^加密连接失败：[^。]*。\s*(.*)$/s, m => t('加密连接失败：请检查端口与加密方式（587 通常用 STARTTLS，465 用 SSL/TLS）。') + ' ' + m[1]],
  [/^邮件服务器拒绝了这封邮件：(.*)$/s, m => t('邮件服务器拒绝了这封邮件：{err}', { err: m[1] })],
  [/^无法连接到 (.+)$/, m => t('无法连接到 {server}', { server: m[1] })],
  [/^系统钥匙串不可用：(.*)$/s, m => t('系统钥匙串不可用：{err}', { err: m[1] })],
  [/^CALIBRE_MISSING$/, () => t('没有找到 Calibre 的 ebook-convert')],
  [/^不支持转换为 (.+)$/, m => t('不支持转换为 {fmt}', { fmt: m[1] })],
  [/^没有选中的书$/, () => t('没有选中的书')],
]
export function sendErr(e) {
  const s = String(e?.message ?? e)
  for (const [re, f] of ERR) { const m = s.match(re); if (m) return f(m) }
  return tErr(s)
}

export const fmtMB = b => (b / 1048576).toFixed(b >= 10 * 1048576 ? 0 : 1) + ' MB'
