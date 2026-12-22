// E-readers over USB (F-301 Kobo / F-303 Kindle / F-307): client side of app/src-tauri/src/devices.rs.
// devices_list once (starts the backend's 3 s watcher), then 'devices-changed' events and a refresh on window focus.
// Sending / importing notes run as activity jobs ('device-send' / 'device-notes'); this module toasts their result.
// In a plain browser (vite dev) the list is mock.devices and actions are demos.
import { invoke } from '@tauri-apps/api/core'
import { listen } from '@tauri-apps/api/event'
import { useSyncExternalStore } from 'react'
import { isTauri, askConfirm } from '../../api.js'
import * as mock from '../../mock.js'
import { get, nav, openOverlay } from '../../store.js'
import { toast } from '../../ui/kit.jsx'
import { t, tn } from '../../i18n.js'

let list = isTauri ? [] : mock.devices
const subs = new Set()
const emit = () => subs.forEach(f => f())
const sub = f => (subs.add(f), () => subs.delete(f))
export const useDevices = () => useSyncExternalStore(sub, () => list)
export const getDevices = () => list

/** Connected devices Bookshelf can send to (USB Kobo / Kindle; the browser preview's mock USB device). */
export const usable = () => list.filter(d => d.connected && d.supported !== false && d.kind !== 'email')

let seen = null // ids connected at the last update (null = first load: no "connected" toast)
function apply(v) {
  if (!Array.isArray(v)) return
  const now = v.filter(d => d.connected).map(d => d.id)
  if (seen) for (const d of v) if (d.connected && !seen.includes(d.id)) {
    toast(d.supported ? t('{device} 已连接', { device: d.name }) : t('{device} 已连接（MTP，暂不支持）', { device: d.name }),
      { icon: 'dev', ms: 5000, action: { label: t('查看'), run: () => nav('devices', { id: d.id }) } })
  }
  seen = now
  list = v; emit()
}

export async function refreshDevices() {
  if (!isTauri) return list
  try { apply(await invoke('devices_list')) } catch (e) { console.warn('devices_list', e) }
  return list
}

// Error texts from devices.rs (Chinese source) → UI language; unknown texts pass through.
const ERR = [
  [/^这台设备正在进行另一项操作，请稍后再试$/, () => t('这台设备正在进行另一项操作，请稍后再试')],
  [/^设备未连接$/, () => t('设备未连接')],
  [/^弹出失败：(.*)$/s, m => t('弹出失败：{error}', { error: devErr(m[1]) })],
  [/^设备上有文件正在使用，请关闭使用这些文件的程序后再试$/, () => t('设备上有文件正在使用，请关闭使用这些文件的程序后再试')],
  [/^没有找到 udisksctl 或 gio，请在系统中弹出设备$/, () => t('没有找到 udisksctl 或 gio，请在系统中弹出设备')],
  [/^设备仍处于连接状态，请稍后再试$/, () => t('设备仍处于连接状态，请稍后再试')],
  [/^不是驱动器：(.*)$/s, m => t('不是驱动器：{path}', { path: m[1] })],
  [/^没有打开的书库$/, () => t('没有打开的书库')],
  [/^ebook-convert 转换失败：(.*)$/s, m => t('ebook-convert 转换失败：{error}', { error: m[1] })],
  [/^没有 (\S+) 文件$/, m => t('没有 {fmt} 文件', { fmt: m[1] })],
  [/^设备空间不足$/, () => t('设备空间不足')],
  [/^Kindle 不能直接读 EPUB.*$/s, () => t('Kindle 不能直接读 EPUB，且没有找到 Calibre 的 ebook-convert：请安装 Calibre，或改用 Send to Kindle 邮件发送')],
  [/^设备不支持这本书的格式（(.*)）$/, m => t('设备不支持这本书的格式（{fmts}）', { fmts: m[1] })],
  [/^暂不支持通过 MTP 连接的设备$/, () => t('暂不支持通过 MTP 连接的设备')],
  [/^读取 (KoboReader\.sqlite|My Clippings\.txt) 失败：(.*)$/s, m => t('读取 {file} 失败：{error}', { file: m[1], error: m[2] })],
  [/^My Clippings\.txt 过大$/, () => t('My Clippings.txt 过大')],
]
/** Translate an error from devices.rs; per-item errors are "item: message". */
export function devErr(e) {
  const s = String(e?.message ?? e ?? '')
  for (const [re, f] of ERR) { const m = s.match(re); if (m) return f(m) }
  const i = s.lastIndexOf(': ')
  if (i > 0) { const tail = s.slice(i + 2); if (tail === '书库中没有找到这本书') return s.slice(0, i) + ': ' + t('书库中没有找到这本书'); const tr = devErr(tail); if (tr !== tail) return s.slice(0, i) + ': ' + tr }
  return s
}

const mine = new Map() // job id → device id (jobs started here; their end is toasted here)
/** The running send / import job of a device (from activity.js useJobs()). */
export const deviceJobs = (jobs, id) => jobs.find(j => j.state === 'running' && mine.get(j.id) === id) || null
const early = new Map()
function track(job, id) {
  if (early.has(job)) { const j = early.get(job); early.delete(job); jobDone(j) } else mine.set(job, id)
}

let started = false
export function initDevices() {
  if (started || !isTauri) return
  started = true
  refreshDevices()
  listen('devices-changed', e => apply(e.payload))
  addEventListener('focus', () => refreshDevices())
  listen('job-update', e => {
    const j = e.payload
    if (!j || j.state === 'running' || !String(j.kind).startsWith('device-')) return
    if (!mine.has(j.id)) { early.set(j.id, j); return } // finished before invoke() returned its id
    mine.delete(j.id)
    jobDone(j)
  })
}

function jobDone(j) {
  const s = j.summary || {}
  const device = s.device || t('设备')
  if (j.kind === 'device-send') {
    if (j.state === 'cancelled') return toast(t('已取消发送'), { icon: 'x' })
    if (j.state === 'failed') return toast(t('发送失败：{error}', { error: devErr(j.error || j.errors?.[0] || '') }), { icon: 'x', ms: 8000 })
    const msg = j.failed ? tn('已发送 {n} 本到 {device}，{failed} 本失败', s.sent || 0, { device, failed: j.failed }) : tn('已发送 {n} 本到 {device}', s.sent || 0, { device })
    toast(msg, { icon: j.failed ? 'pulse' : 'done', ms: j.failed ? 8000 : 4000, action: j.failed ? { label: t('查看'), run: () => openActivity() } : { label: t('查看'), run: () => nav('devices', { id: s.deviceId }) } })
    refreshBooks(s.deviceId)
  } else if (j.kind === 'device-notes') {
    if (j.state === 'cancelled') return toast(t('已取消导入'), { icon: 'x' })
    if (j.state === 'failed') return toast(t('导入笔记失败：{error}', { error: devErr(j.error || '') }), { icon: 'x', ms: 8000 })
    const r = s.summary || {}
    const n = (r.added || 0) + (r.filled || 0)
    const parts = [n ? tn('导入 {n} 条新笔记', n) : t('没有新的笔记')]
    if (r.status) parts.push(tn('更新 {n} 本书的阅读状态', r.status))
    if (r.unmatched?.length) parts.push(tn('{n} 本书不在书库中', r.unmatched.length))
    toast(parts.join(t('，')), { icon: 'note', ms: 6000, action: n ? { label: t('查看笔记'), run: () => nav('notes') } : undefined })
  }
}

async function openActivity() { const m = await import('../activity/activity.js'); m.setPanel(true) }

// books-on-device listeners (the devices page reloads after a send / delete)
const bookSubs = new Set()
export const onDeviceBooks = f => (bookSubs.add(f), () => bookSubs.delete(f))
const refreshBooks = id => bookSubs.forEach(f => f(id))

export async function deviceBooks(id) { return isTauri ? invoke('device_books', { id }) : [] }

/** Send library books to a device. Several connected → a menu at (x, y) to pick one. */
export async function sendToDevice(ids, { deviceId = null, x = null, y = null } = {}) {
  ids = (ids || []).filter(i => i != null)
  if (!ids.length) return
  if (!isTauri) {
    const d = usable()[0]
    toast(tn('已将 {n} 本书加入发送队列 → {device}（演示）', ids.length, { device: d ? d.name : t('默认设备') }), { icon: 'dev' })
    return
  }
  if (!list.length) await refreshDevices()
  const cands = usable()
  let d = deviceId ? cands.find(x => x.id === deviceId) : cands.length === 1 ? cands[0] : null
  if (!d && !deviceId && cands.length > 1) {
    openOverlay('contextmenu', {
      x: x ?? innerWidth / 2 - 100, y: y ?? innerHeight / 3,
      items: [{ header: tn('发送 {n} 本到…', ids.length) }, ...cands.map(c => ({ label: c.name, icon: 'dev', run: () => sendToDevice(ids, { deviceId: c.id }) }))],
    })
    return
  }
  if (!d) {
    const mtp = list.find(x => x.connected && !x.supported)
    toast(mtp ? t('{device} 通过 MTP 连接，暂不支持直接发送；可改用 Send to Kindle 邮件发送', { device: mtp.name }) : t('没有连接的电子阅读器：用 USB 连接 Kobo 或 Kindle 后再试'), { icon: 'dev', ms: 6000 })
    return
  }
  try {
    const job = await invoke('device_send', { id: d.id, books: ids })
    track(job, d.id)
    toast(tn('正在发送 {n} 本到 {device}…', ids.length, { device: d.name }), { icon: 'dev' })
  } catch (e) { toast(t('发送失败：{error}', { error: devErr(e) }), { icon: 'x', ms: 6000 }) }
}

/** Send from a button/element: a device chooser (if needed) opens under it. */
export function sendAt(el, ids) { const b = el?.getBoundingClientRect?.(); sendToDevice(ids, b ? { x: b.left, y: b.bottom + 4 } : {}) }

/** Send the current selection (⌘⇧D). */
export const sendSelected = () => sendToDevice(get().selection || [])

export async function deleteFromDevice(d, books) {
  if (!books.length) return false
  const one = books.length === 1
  const ok = await askConfirm(one ? t('从 {device} 删除《{title}》？', { device: d.name, title: books[0].title }) : tn('从 {device} 删除 {n} 本书？', books.length, { device: d.name }),
    { title: t('从设备删除'), ok: t('删除'), warning: true })
  if (!ok) return false
  try {
    await invoke('device_delete', { id: d.id, paths: books.map(b => b.path) })
    toast(tn('已从设备删除 {n} 本', books.length), { icon: 'trash' })
  } catch (e) { toast(t('删除失败：{error}', { error: devErr(e) }), { icon: 'x', ms: 6000 }) }
  refreshBooks(d.id); refreshDevices()
  return true
}

export async function importNotes(d) {
  if (!isTauri) { toast(t('已回收 {notes} 条新笔记、{books} 本书的阅读进度（示例）', { notes: 12, books: 3 }), { icon: 'sync' }); return }
  try {
    const job = await invoke('device_import', { id: d.id })
    track(job, d.id)
  } catch (e) { toast(t('导入笔记失败：{error}', { error: devErr(e) }), { icon: 'x', ms: 6000 }) }
}

export async function ejectDevice(d) {
  if (!isTauri) { toast(t('已弹出 {device}', { device: d.name }), { icon: 'dev' }); return }
  try {
    await invoke('device_eject', { id: d.id })
    toast(t('已弹出 {device}，可以拔下了', { device: d.name }), { icon: 'done' })
    refreshDevices()
  } catch (e) {
    toast(devErr(e), { icon: 'x', ms: 8000 })
    refreshDevices()
  }
}

export async function forgetDevice(d) {
  const ok = await askConfirm(t('忘记 {device}？下次连接时会重新识别。', { device: d.name }), { title: t('忘记此设备'), ok: t('忘记') })
  if (!ok) return false
  if (isTauri) await invoke('device_forget', { id: d.id }).catch(() => {})
  await refreshDevices()
  return true
}

export async function converterPath() { return isTauri ? invoke('device_converter').catch(() => null) : null }

/** Bytes → "1.2 GB" / "340 MB". */
export function fmtBytes(n) {
  if (n == null) return '—'
  if (n >= 1e9) return (n / 1e9).toFixed(1) + ' GB'
  if (n >= 1e6) return (n / 1e6).toFixed(n >= 1e8 ? 0 : 1) + ' MB'
  return Math.max(1, Math.round(n / 1e3)) + ' KB'
}
