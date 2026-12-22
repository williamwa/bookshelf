// Metadata editing actions (F-203): edit / batch / trash / undo / redo for Bookshelf libraries.
// Calibre and folder libraries are read-only: every action explains why instead of failing.
// Undo history lives in the library's edit_log (bs-library); `useHistory()` mirrors shelf_history.
import { useSyncExternalStore } from 'react'
import { get, set, nav } from '../../store.js'
import { shelfTrash, shelfRestore, shelfUndo, shelfRedo, shelfHistory, onLibraryChanged, isNotShelf } from '../../api.js'
import { toast } from '../../ui/kit.jsx'
import { t, tn } from '../../i18n.js'

export const canEdit = (s = get()) => s.lib?.kind === 'bookshelf'
/** Why this library can't be edited (shown in the inspector and in toasts). */
export function readOnlyReason(kind = get().lib?.kind) {
  if (kind === 'calibre') return t('Calibre 书库只读：Bookshelf 不写入 Calibre 的数据库。要编辑元数据，请把书迁移到 Bookshelf 书库。')
  if (kind === 'folder') return t('文件夹书库只读：元数据来自文件本身。要编辑元数据，请把书导入 Bookshelf 书库。')
  return t('这个书库只读。')
}
const errText = e => String(e?.message ?? e)
export function fail(e, what) {
  if (isNotShelf(e)) return toast(readOnlyReason(), { ms: 6000 })
  toast(t('{what}失败：{err}', { what, err: errText(e) }), { ms: 6000 })
}

// ---- undo history mirror ----
let hist = null          // {can_undo, can_redo, undo:{grp, op, books, fields}, redo} | null
const subs = new Set()
let seq = 0
export function refreshHistory() {
  const my = ++seq
  if (!canEdit()) { if (hist) { hist = null; subs.forEach(f => f()) } return Promise.resolve(null) }
  return shelfHistory().then(h => h, () => null).then(h => { if (my === seq) { hist = h; subs.forEach(f => f()) } return h })
}
onLibraryChanged(() => refreshHistory())
export const peekHistory = () => hist
/** Subscribe to history changes (native menu's "Undo <what>" label). Returns unsubscribe. */
export const onHistory = f => (subs.add(f), () => subs.delete(f))
export function useHistory() { return useSyncExternalStore(f => (subs.add(f), () => subs.delete(f)), () => hist) }

/** Human description of an undo group ({op, books, fields}). */
export function describe(g) {
  if (!g) return ''
  const n = g.books?.length || 0
  if (g.op === 'trash') return tn('移到废纸篓（{n} 本）', n)
  if (g.op === 'restore') return tn('从废纸篓恢复（{n} 本）', n)
  if (g.op === 'rename') return tn('整理文件名（{n} 本）', n)
  if (g.op === 'add_format') return t('添加转换后的格式')
  if (g.op === 'cover' && !(g.fields || []).some(f => f !== 'cover')) return t('更换封面')
  return n > 1 ? tn('批量编辑（{n} 本）', n) : t('编辑元数据')
}

/** ⌘Z: undo the newest change in the library's history. */
export async function undoLast() {
  if (!canEdit()) return toast(readOnlyReason(), { ms: 5000 })
  try {
    const g = await shelfUndo()
    refreshHistory()
    if (!g) return toast(t('没有可撤销的操作'))
    toast(t('已撤销：{what}', { what: describe(g) }), { icon: 'back', action: { label: t('重做'), run: redoLast } })
  } catch (e) { fail(e, t('撤销')) }
}
/** ⇧⌘Z: redo the last undone change. */
export async function redoLast() {
  if (!canEdit()) return toast(readOnlyReason(), { ms: 5000 })
  try {
    const g = await shelfRedo()
    refreshHistory()
    if (!g) return toast(t('没有可重做的操作'))
    toast(t('已重做：{what}', { what: describe(g) }), { action: { label: t('撤销'), run: undoLast } })
  } catch (e) { fail(e, t('重做')) }
}
/** Undo exactly group `grp` (toast "撤销" buttons): only if it is still the newest change. */
export async function undoGroup(grp) {
  const h = await refreshHistory()
  if (h?.undo?.grp !== grp) return toast(t('无法撤销：之后还有其他修改。请用 {key} 逐步撤销。', { key: (navigator.platform.includes('Mac') ? '⌘' : 'Ctrl+') + 'Z' }), { ms: 5000 })
  return undoLast()
}
/** Toast after a successful change with an Undo button bound to that group. */
export function doneToast(msg, grp) {
  refreshHistory()
  toast(msg, { icon: 'done', ms: 6000, ...(grp != null ? { action: { label: t('撤销'), run: () => undoGroup(grp) } } : {}) })
}

// ---- trash ----
export async function trashBooks(ids) {
  ids = [...new Set(ids)]
  if (!ids.length) return
  if (!canEdit()) return toast(readOnlyReason(), { ms: 6000 })
  try {
    const grp = await shelfTrash(ids)
    const gone = new Set(ids)
    set(s => ({ selection: s.selection.filter(x => !gone.has(x)), editing: gone.has(s.editing) ? null : s.editing }))
    doneToast(tn('已将 {n} 本书移到废纸篓', ids.length), grp)
  } catch (e) { fail(e, t('移到废纸篓')) }
}
export async function restoreBooks(ids) {
  try {
    const grp = await shelfRestore(ids)
    doneToast(tn('已恢复 {n} 本书', ids.length), grp)
    return true
  } catch (e) { fail(e, t('恢复')); return false }
}

// ---- edit mode ----
/** F2 / ⌘E / context menu: open the inspector edit form (one book) or focus batch edit (several). */
export function startEdit(ids = get().selection) {
  if (!ids?.length) return
  if (!canEdit()) return toast(readOnlyReason(), { ms: 6000 })
  const patch = { inspector: true, editing: ids.length === 1 ? ids[0] : 'batch' }
  if (!(ids.length === get().selection.length && ids.every(x => get().selection.includes(x)))) patch.selection = ids
  if (get().route.name !== 'library') nav('library', { filter: 'all' })
  set(patch)
}
export const stopEdit = () => set({ editing: null })
