// F-210 activity centre: client side of the Rust job registry (app/src-tauri/src/jobs.rs).
// jobs_list once, then 'job-update' events (one job each; null = history cleared).
// Also: the long-job "finished" toast, and the toolbar panel's open state.
import { invoke } from '@tauri-apps/api/core'
import { listen } from '@tauri-apps/api/event'
import { useSyncExternalStore } from 'react'
import { isTauri } from '../../api.js'
import { get } from '../../store.js'
import { toast } from '../../ui/kit.jsx'
import { t, tn } from '../../i18n.js'

export const LONG_MS = 5000

let jobs = [], panel = false
const subs = new Set()
const emit = () => subs.forEach(f => f())
const sub = f => (subs.add(f), () => subs.delete(f))

export const useJobs = () => useSyncExternalStore(sub, () => jobs)
export const useRunning = () => useSyncExternalStore(sub, () => running)
export const usePanel = () => useSyncExternalStore(sub, () => panel)
export function setPanel(v) { panel = typeof v === 'function' ? v(panel) : v; emit() }
let running = 0
const recount = () => { running = jobs.filter(j => j.state === 'running').length }

/** Jobs started/retried from the activity centre (their screens don't toast them). */
const mine = new Set()
// kinds whose own screens already toast the end (import / migration panels, content search)
const toastedElsewhere = j => j.kind === 'import' || j.kind === 'migrate' || (j.kind === 'fts' && get().route?.params?.filter === 'content') || j.kind === 'online-lookup' || j.kind.startsWith('device-') || j.kind === 'restore' // device jobs: screens/devices/devices.js; restore: shell/rebuild.js

let started = false
export function initActivity() {
  if (started || !isTauri) return
  started = true
  invoke('jobs_list').then(v => { jobs = v; recount(); emit() }).catch(() => {})
  listen('job-update', e => {
    const j = e.payload
    if (!j) { invoke('jobs_list').then(v => { jobs = v; recount(); emit() }).catch(() => {}); return }
    const prev = jobs.find(x => x.id === j.id)
    jobs = [j, ...jobs.filter(x => x.id !== j.id)]
    jobs.sort((a, b) => (b.state === 'running') - (a.state === 'running') || b.started - a.started)
    recount(); emit()
    if (prev?.state === 'running' && j.state !== 'running') finished(j)
  })
}

function finished(j) {
  const long = (j.ended || 0) - j.started >= LONG_MS
  if (!mine.has(j.id) && (!long || toastedElsewhere(j))) return
  mine.delete(j.id)
  const what = kindLabel(j.kind)
  const msg = j.state === 'done' ? (j.failed ? tn('{what}完成，{n} 项失败', j.failed, { what }) : t('{what}完成', { what }))
    : j.state === 'cancelled' ? t('{what}已取消', { what }) : t('{what}失败', { what })
  toast(msg, { icon: j.state === 'done' && !j.failed ? 'done' : j.state === 'cancelled' ? 'x' : 'pulse', ms: 6000, action: { label: t('查看'), run: () => setPanel(true) } })
}

export const kindLabel = k => ({
  import: t('导入'), migrate: t('从 Calibre 迁移'), fts: t('全文索引'), 'inbox-scan': t('待整理检查'),
  'online-lookup': t('联网查询元数据'), autofetch: t('联网补全元数据'),
  'kindle-send': t('发送到 Kindle'), convert: t('格式转换'), 'device-send': t('发送到设备'), 'device-notes': t('导入设备笔记'),
  restore: t('重建书库数据库'),
}[k] || t('后台任务'))

/** Send the system-notification strings (jobs.rs `notify`) in the current language; i18n.js calls this on start and on a language change. */
export function pushNotifyStrings() {
  if (!isTauri) return
  const kinds = Object.fromEntries(['import', 'migrate', 'fts', 'inbox-scan', 'online-lookup', 'autofetch', 'kindle-send', 'convert', 'device-send', 'device-notes', 'restore'].map(k => [k, kindLabel(k)]))
  const w = { what: '{what}' }
  invoke('set_notify_strings', { strings: { kinds, other: t('后台任务'), done: t('{what}完成', w), done_failed: t('{what}完成，有项目失败', w), cancelled: t('{what}已取消', w), failed: t('{what}失败', w) } }).catch(() => {})
}

export const kindIcon = k => ({ import: 'import', migrate: 'lib', fts: 'search', 'inbox-scan': 'inbox', 'online-lookup': 'sparkle', autofetch: 'sync', 'kindle-send': 'mail', convert: 'sync', 'device-send': 'dev', 'device-notes': 'note', restore: 'lib' }[k] || 'pulse')

export const stateLabel = s => ({ running: t('进行中'), done: t('已完成'), failed: t('失败'), cancelled: t('已取消'), interrupted: t('已中断') }[s] || s)

/** Retry is offered for failed items, failed jobs and interrupted imports/migrations. */
export const canRetry = j => j.state !== 'running' && (
  ((j.kind === 'import' || j.kind === 'migrate') && (j.failed > 0 || j.state === 'interrupted' || j.state === 'failed' || j.state === 'cancelled')) ||
  (j.kind === 'fts' && j.state !== 'done') || (j.kind === 'inbox-scan' && j.state === 'failed'))

/** A job the user just started from a screen without its own end toast (send, convert): toast when it ends. */
export function watchJob(id) { if (id != null) mine.add(id) }

/** Resolve with the job once it is no longer running (from the registry's 'job-update' events). */
export function waitJob(id) {
  return new Promise(resolve => {
    let un = null, done = false
    const end = j => { if (done || !j || j.id !== id || j.state === 'running') return; done = true; un?.(); resolve(j) }
    listen('job-update', e => end(e.payload)).then(f => { un = f; if (done) f(); invoke('jobs_list').then(v => end(v.find(j => j.id === id))).catch(() => {}) })
  })
}

export async function cancelJob(id) { return invoke('job_cancel', { id }) }
export async function retryJob(id) { mine.add(id); try { await invoke('job_retry', { id }) } catch (e) { mine.delete(id); throw e } }
export async function jobErrors(id) { return invoke('job_errors', { id }) }
export async function clearJobs() { return invoke('jobs_clear') }

// browser preview (vite dev): a few sample jobs so the panel can be designed
if (!isTauri) {
  const now = Date.now()
  jobs = [
    { id: 3, kind: 'fts', lib: 'm', lib_name: 'Calibre Library', state: 'running', done: 2310, total: 12480, failed: 0, current: '', started: now - 95000, cancellable: true, errors: [] },
    { id: 2, kind: 'import', lib: 'm', lib_name: 'Shelfmere', ext: 4, state: 'done', done: 120, total: 120, failed: 2, started: now - 3600e3, ended: now - 3540e3, errors: ['bad.epub: 不是有效的 EPUB 文件', 'x.pdf: 文件已损坏'], summary: { imported: 112, duplicates: 6, failed: 2 } },
    { id: 1, kind: 'migrate', lib: 'm', lib_name: 'Shelfmere', ext: 3, state: 'done', done: 5000, total: 5000, failed: 0, started: now - 86400e3, ended: now - 86000e3, errors: [], summary: { imported: 5000, duplicates: 0, failed: 0 } },
  ]
  recount()
}
