// Shelves (F-207) and full-text search (F-208): backend calls, the sidebar's shelf store, and
// pointer-based dragging of books onto lists.
//
// Shelf: {id, name, kind: 'manual'|'smart', query, builtin, count, error}. In routes a shelf is the
// library filter `shelf:<id>`; lib_window does the filtering (smart: query; manual: list order with sort 'list').
// Built-in smart shelves (builtin key) get their names translated here; users may rename them.
import { invoke } from '@tauri-apps/api/core'
import { listen } from '@tauri-apps/api/event'
import { useSyncExternalStore } from 'react'
import { isTauri, onLibraryChanged } from '../../api.js'
import * as mock from '../../mock.js'
import { toast } from '../../ui/kit.jsx'
import { get, openOverlay } from '../../store.js'
import { t, tn } from '../../i18n.js'
import { errMsg } from '../../errors.js'

// ---------------------------------------------------------------- shelves API
const call = (cmd, args) => invoke(cmd, args)
export const shelvesList = () => call('shelves_list')
export const shelvesPreview = query => call('shelves_preview', { query })
export const shelvesCreate = (name, kind, query = null) => call('shelves_create', { name, kind, query })
export const shelvesUpdate = (id, { name = null, query = null } = {}) => call('shelves_update', { id, name, query })
export const shelvesDelete = id => call('shelves_delete', { id })
export const shelvesOrder = ids => call('shelves_order', { ids })
export const shelvesAdd = (id, books) => call('shelves_add', { id, books })
export const shelvesRemove = (id, books) => call('shelves_remove', { id, books })
export const shelvesReorder = (id, books) => call('shelves_reorder', { id, books })
export const shelvesOfBook = book => call('shelves_of_book', { book })
export function onShelvesChanged(cb) {
  if (!isTauri) return () => {}
  const p = listen('shelves-changed', () => cb())
  return () => { p.then(un => un()) }
}

// ---------------------------------------------------------------- full-text API
/** {exists, stats: {books, ok, empty, failed, chunks, bytes}|null, books, running: progress|null, dir} */
export const ftsStatus = () => isTauri ? call('fts_status') : Promise.resolve({ exists: false, stats: null, books: 0, running: null, dir: '' })
export const ftsBuild = () => call('fts_build')
export const ftsCancel = () => call('fts_cancel')
export const ftsDelete = () => call('fts_delete')
/** {books: [{id, title, authors, cover, v, fmt, score, chunks, hits: [{sec, snippet: [{t, hl}]}]}], total_books, total_chunks, terms, ms, missing} */
export const ftsSearch = (q, offset = 0, limit = 30) => call('fts_search', { q, offset, limit })
/** Progress events: {lib, done, total, failed, bytes, elapsed_ms, finished, result, error}. */
export function onFtsProgress(cb) {
  if (!isTauri) return () => {}
  const p = listen('fts-progress', e => cb(e.payload))
  return () => { p.then(un => un()) }
}

// ---------------------------------------------------------------- shelf store
const BUILTIN = () => ({ recent: t('最近添加'), reading: t('在读'), unread: t('未读'), nocover: t('无封面'), nometa: t('缺少元数据') })
const subs = new Set()
let list = isTauri ? [] : [
  ...mock.shelves.map((s, i) => ({ id: i + 1, name: s.name, kind: 'manual', query: null, builtin: null, count: s.n, error: null })),
  ...mock.smartShelves.map((s, i) => ({ id: 100 + i, name: s.name, kind: 'smart', query: s.rule, builtin: null, count: 0, error: null })),
]
let ver = 0, loading = null, err = null
const emit = () => { ver++; subs.forEach(f => f()) }

/** Display name: built-ins keep a translated name unless renamed. */
export const shelfLabel = s => (s.builtin && BUILTIN()[s.builtin] && isBuiltinName(s) ? BUILTIN()[s.builtin] : s.name)
const ZH = { recent: '最近添加', reading: '在读', unread: '未读', nocover: '无封面', nometa: '缺少元数据' }
const isBuiltinName = s => s.name === ZH[s.builtin]

export function refreshShelves() {
  if (!isTauri) { emit(); return Promise.resolve(list) }
  const p = loading = shelvesList().then(v => {
    if (p !== loading) return list
    list = v; err = null; emit(); return list
  }, e => {
    if (p !== loading) return list
    list = []; err = errMsg(e); emit(); return list
  })
  return p
}
if (isTauri) {
  onLibraryChanged(() => refreshShelves())
  onShelvesChanged(() => refreshShelves())
}

/** React: the shelf list (sidebar order). */
export function useShelves() {
  useSyncExternalStore(f => { subs.add(f); return () => subs.delete(f) }, () => ver)
  return list
}
export const shelvesError = () => err
export const getShelves = () => list
/** Shelf for a library filter (`shelf:<id>`), or undefined. */
export function shelfOfFilter(filter) {
  const m = /^shelf:(\d+)$/.exec(String(filter || ''))
  return m ? list.find(s => s.id === +m[1]) : undefined
}

/** Add books (row ids) to a manual list with a toast. */
export async function addToList(shelf, ids) {
  try {
    const n = await shelvesAdd(shelf.id, ids)
    toast(n ? tn('已加入「{name}」：{n} 本', n, { name: shelfLabel(shelf) }) : t('这些书已在「{name}」中', { name: shelfLabel(shelf) }), { icon: 'list' })
  } catch (e) { toast(t('加入书单失败：{error}', { error: errMsg(e) }), { icon: 'x' }) }
}
export async function removeFromList(shelf, ids) {
  try {
    const n = await shelvesRemove(shelf.id, ids)
    toast(tn('已从「{name}」移除 {n} 本', n, { name: shelfLabel(shelf) }), { icon: 'list' })
  } catch (e) { toast(t('移除失败：{error}', { error: errMsg(e) }), { icon: 'x' }) }
}

// ---------------------------------------------------------------- pointer drag of books
// Native HTML5 drag-and-drop is taken over by the Tauri webview's file-drop handling, so book drags are done
// with pointer events: past a few pixels a ghost follows the pointer; drop targets are elements with
// data-shelf-drop="<id>" (sidebar lists) or, when `onDropRow` is given, rows/cards ([data-i]) of the view.
let dragging = null
export const isDragging = () => !!dragging

/**
 * Start a potential drag from a pointerdown on a book. `ids()` → book ids to drag (evaluated once the
 * drag starts). `onDropRow(index)` (optional) handles drops onto another book of the same view (list reorder).
 */
export function bookDrag(e, { ids, label, onDropRow }) {
  if (e.button !== 0 || e.metaKey || e.ctrlKey || e.shiftKey || !isTauri && !list.length) return
  const x0 = e.clientX, y0 = e.clientY
  let ghost = null, over = null, books = null
  const target = ev => {
    const el = document.elementFromPoint(ev.clientX, ev.clientY)
    const s = el?.closest('[data-shelf-drop]')
    if (s) return { el: s, shelf: +s.dataset.shelfDrop }
    if (onDropRow) { const r = el?.closest('[data-i]'); if (r) return { el: r, row: +r.dataset.i } }
    return null
  }
  const setOver = o => {
    if (over?.el === o?.el) return
    over?.el.classList.remove('drop'); over = o; over?.el.classList.add('drop')
  }
  const move = ev => {
    if (!ghost) {
      if (Math.hypot(ev.clientX - x0, ev.clientY - y0) < 6) return
      books = ids()
      if (!books?.length) return end()
      ghost = document.createElement('div')
      ghost.className = 'shelf-ghost'
      ghost.textContent = books.length > 1 ? tn('{n} 本书', books.length) : (label || t('1 本书'))
      document.body.appendChild(ghost)
      dragging = { books }
      document.documentElement.classList.add('shelf-dragging')
    }
    ev.preventDefault()
    ghost.style.transform = `translate(${ev.clientX + 12}px, ${ev.clientY + 10}px)`
    setOver(target(ev))
  }
  const up = ev => {
    const o = ghost ? target(ev) : null
    const was = !!ghost
    end()
    if (!was) return
    // swallow the click that follows a drag
    const stop = c => { c.stopPropagation(); c.preventDefault() }
    addEventListener('click', stop, { capture: true, once: true })
    setTimeout(() => removeEventListener('click', stop, { capture: true }), 0)
    if (!o) return
    if (o.shelf != null) {
      const s = list.find(x => x.id === o.shelf)
      if (s?.kind === 'manual') addToList(s, books)
    } else if (o.row != null) onDropRow?.(o.row, books)
  }
  const end = () => {
    removeEventListener('pointermove', move, true); removeEventListener('pointerup', up, true); removeEventListener('pointercancel', end, true)
    setOver(null); ghost?.remove(); ghost = null; dragging = null
    document.documentElement.classList.remove('shelf-dragging')
  }
  addEventListener('pointermove', move, true); addEventListener('pointerup', up, true); addEventListener('pointercancel', end, true)
}

// ---------------------------------------------------------------- indexing progress (shared by sidebar + content search)
const fsubs = new Set()
let fts = null, fver = 0
const femit = () => { fver++; fsubs.forEach(f => f()) }
if (isTauri) {
  onFtsProgress(p => { fts = p.finished ? null : p; femit() })
  onLibraryChanged(() => { fts = null; femit() })
}
/** Seed the shared progress from fts_status().running (the event stream only reports changes). */
export const setFtsRunning = p => { fts = p || null; femit() }
/** React: current indexing progress ({done, total, …}) or null. */
export function useFtsProgress() {
  useSyncExternalStore(f => { fsubs.add(f); return () => fsubs.delete(f) }, () => fver)
  return fts
}

// ---------------------------------------------------------------- "加入书单…" menu
// Opened from the book context menu (after it closed), ⌘L or the palette: at the last pointer position.
let lastPt = { x: innerWidth / 2 - 100, y: innerHeight / 3 }
addEventListener('pointerdown', e => { lastPt = { x: e.clientX, y: e.clientY } }, true)
addEventListener('contextmenu', e => { lastPt = { x: e.clientX, y: e.clientY } }, true)

/** Book ids for a menu on `row`: the selection if the row is part of it, else just the row. */
export const menuIds = row => { const sel = get().selection; return row && !sel.includes(row.id) ? [row.id] : sel.length ? sel : row ? [row.id] : [] }

/** Context menu listing manual lists (+ "新建书单…") that adds `ids` to the chosen one. */
export function listMenu(ids, pt = lastPt) {
  if (!ids?.length) return
  if (!isTauri) { toast(t('书单仅在桌面应用中可用'), { icon: 'list' }); return }
  const lists = list.filter(s => s.kind === 'manual')
  openOverlay('contextmenu', {
    x: pt.x, y: pt.y, items: [
      { header: ids.length > 1 ? tn('将 {n} 本加入书单', ids.length) : t('加入书单') },
      ...lists.map(s => ({ label: shelfLabel(s), icon: 'list', run: () => addToList(s, ids) })),
      ...(lists.length ? [{ sep: true }] : []),
      { label: t('新建书单…'), icon: 'plus', run: () => openOverlay('shelf', { kind: 'manual', then: s => addToList(s, ids) }) },
    ],
  })
}
