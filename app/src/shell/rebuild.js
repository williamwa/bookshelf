// Rebuild a Bookshelf library's library.db from the books' metadata.opf (bs_library::restore), as a
// background job (activity centre kind 'restore'). Offered when a library fails to open with
// E:DB_UNREADABLE (shell/libraries.js) and from Settings › 书库 › 维护 (Doctor.jsx).
// Never deletes anything: the old database is moved to .bookshelf/backup/, book files are not touched.
import { askConfirm, showMessage, shelfRebuildDb } from '../api.js'
import { waitJob } from '../screens/activity/activity.js'
import { t, tn } from '../i18n.js'
import { errMsg } from '../errors.js'

const SHOW = 10

const reason = r => ({ no_book_file: t('文件夹里没有书的文件'), half_imported: t('导入未完成') }[r] || r)

/** The end-of-job summary: books restored, folders skipped with their reasons, where the old database went. */
export function restoreSummary(s) {
  const lines = [t('已恢复 {n} 本书（其中废纸篓 {m} 本）。', { n: (s.books ?? 0) + (s.trashed ?? 0), m: s.trashed ?? 0 })]
  const skips = s.skips || []
  if (skips.length) {
    lines.push('', tn('跳过 {n} 个文件夹（未改动）：', skips.length))
    for (const k of skips.slice(0, SHOW)) lines.push(`· ${k.path} — ${reason(k.reason)}`)
    if (skips.length > SHOW) lines.push(tn('另有 {n} 项', skips.length - SHOW))
  }
  if (s.without_opf?.length) lines.push('', tn('{n} 本书没有可读的 metadata.opf，书名取自文件夹名。', s.without_opf.length))
  if (s.backup) lines.push('', t('旧数据库已移到 {path}', { path: s.backup }))
  return lines.join('\n')
}

/**
 * Confirm, run the job, wait for it, show the summary. `path`: a library that failed to open (null: the
 * active one). Resolves with the RestoreReport, or null when the user declined; throws the job's error.
 */
export async function rebuildLibrary({ path = null, name = '', why = '' } = {}) {
  const ask = (why ? why + '\n\n' : '') + t('从每本书文件夹里的 metadata.opf 重建书库数据库？现有数据库会移到 .bookshelf/backup/ 保留。书架和自定义字段会尽量从旧数据库复制。')
  if (!await askConfirm(ask, { title: name, ok: t('重建') })) return null
  const id = await shelfRebuildDb(path)
  if (id == null) return null
  const j = await waitJob(id)
  if (j.state !== 'done') throw j.error || t('重建失败')
  await showMessage(restoreSummary(j.summary || {}), { title: name ? t('已重建「{name}」', { name }) : t('已重建数据库') })
  return j.summary
}

/** A library failed to open because its library.db is missing or unreadable: offer the rebuild (once per library and session). */
const offered = new Set()
export async function offerRebuild(error, lib) {
  if (!String(error).includes('E:DB_UNREADABLE') || !lib || offered.has(lib.path)) return false
  offered.add(lib.path)
  try {
    await rebuildLibrary({ path: lib.path, name: lib.name, why: t('无法打开「{name}」：{error}', { name: lib.name, error: errMsg(error) }) })
  } catch (e) { offered.delete(lib.path); await showMessage(errMsg(e), { title: t('重建失败'), warning: true }) }
  return true
}
