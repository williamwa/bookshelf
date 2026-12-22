// Backend API. Real Tauri commands when running in the app; mock data in a plain browser (vite dev).
// Owned by foundation. Workers: call these, don't invoke() directly. Missing backend → use mock.js / wip().
import { invoke, convertFileSrc } from '@tauri-apps/api/core'
import { listen } from '@tauri-apps/api/event'
import { useSyncExternalStore } from 'react'
import * as mock from './mock.js'
import { t } from './i18n.js'

export const isTauri = typeof window !== 'undefined' && !!window.__TAURI_INTERNALS__

/** Library window. sort: added|title|author|pubdate. Returns {total, offset, rows:[{id,title,authors,cover,v}]} */
export async function libWindow({ sort = 'added', query = '', offset = 0, limit = 240 }) {
  if (!isTauri) return mock.libWindow({ sort, query, offset, limit })
  return invoke('lib_window', { sort, query, offset, limit })
}

/** Cover thumbnail URL (280px) or null if the book has no cover → render a generated cover. */
export function coverUrl(row) {
  if (!row.cover) return null
  if (!isTauri) return null
  // cover:// responses are cached as immutable: key by library too (ids repeat across libraries)
  return `${convertFileSrc(String(row.id), 'cover')}?v=${row.v}&l=${libKey}`
}
let libKey = ''

/** Full metadata for one book:
 * {id, title, sort, authors[], author_sort, series, series_index, tags[], publisher, pubdate, timestamp,
 *  last_modified, languages[], formats:[{fmt, size}], rating(0-10), identifiers:{isbn:..}, comments(html), path, has_cover, v} */
export async function bookDetail(id) {
  if (!isTauri) return mock.bookDetail(id)
  try { return await invoke('book_detail', { id }) } catch (e) { console.warn('book_detail', e); return mock.bookDetail(id) }
}

/** URL to a book's format file in the Calibre library (read-only), for the reader. fmt e.g. 'EPUB'. */
export function bookFileUrl(id, fmt) {
  if (!isTauri) return null
  return convertFileSrc(`${id}/${fmt.toLowerCase()}`, 'bookfile')
}

/** Subscribe to library reloads (Calibre changed on disk). Returns unsubscribe fn. */
export function onLibraryChanged(cb) {
  if (!isTauri) return () => {}
  const p = listen('library-changed', e => cb(e.payload))
  return () => { p.then(un => un()) }
}

// ---------------------------------------------------------------- libraries
// Entry: {id, name, path, kind: 'calibre'|'folder'}. Both kinds are read-only.
const MOCK_LIBS = [
  { id: 'mock-calibre', name: 'Calibre Library', path: '~/Calibre Library', kind: 'calibre' },
  { id: 'mock-folder', name: 'books', path: '~/Documents/books', kind: 'folder' },
]
let mockCur = 'mock-calibre'

/** {current, libs:[entry], books, error} */
export async function libraries() {
  const r = isTauri ? await invoke('libraries') : { current: mockCur, libs: MOCK_LIBS, books: 5000, error: null }
  libKey = r.current || ''
  return r
}
/** Register a Calibre library or plain book folder by path (auto-detected). Returns entry. */
export async function libraryAdd(path) {
  if (!isTauri) { const e = { id: 'mock-' + path, name: path.split('/').pop() || path, path, kind: 'folder' }; MOCK_LIBS.push(e); return e }
  return invoke('library_add', { path })
}
/** Switch the active library. Resolves at once; 'library-changed' fires when it's loaded. */
export async function librarySwitch(id) {
  if (!isTauri) { mockCur = id; libKey = id; return MOCK_LIBS.find(l => l.id === id) }
  const e = await invoke('library_switch', { id })
  libKey = e.id
  return e
}
export async function libraryRemove(id) {
  if (!isTauri) { const i = MOCK_LIBS.findIndex(l => l.id === id); if (i >= 0) MOCK_LIBS.splice(i, 1); return }
  return invoke('library_remove', { id })
}
/** Native folder picker → path or null. */
export async function pickFolder() {
  if (!isTauri) return prompt(t('书库文件夹路径（Calibre 书库或普通电子书文件夹）'), '~/Documents/books')
  const { open } = await import('@tauri-apps/plugin-dialog')
  return open({ directory: true, multiple: false, title: t('选择 Calibre 书库或电子书文件夹') })
}

// ---------------------------------------------------------------- reading data
// Bookshelf's own store (Rust: userdata.db in the data dir, never in a library). Books of the active
// library are addressed by numeric id. Annotation (ann):
//   {id, kind:'hl'|'bookmark', cfi, color, text, note, chapter, pos, fraction, extra, created, updated}
//   id: highlights use their CFI; bookmarks 'bm:' + CFI. pos orders them in the book. created/updated: unix ms.
// In a plain browser everything below runs on an in-memory mock (seeded from mock.notes).

const rsubs = new Set()
let rmap = new Map(), rver = 0, rloading = null
function bump() { rver++; for (const f of rsubs) f() }

/** Reload the per-book reading index of the active library (status/progress/highlight counts).
 *  Called on startup, library switch/change and after every mutation below. */
export function refreshReading() {
  if (!isTauri) { bump(); return Promise.resolve() }
  rloading = invoke('reading_list').then(list => {
    rmap = new Map(list.filter(x => x.id != null).map(x => [x.id, x])); bump()
  }).catch(e => console.warn('reading_list', e))
  return rloading
}
if (isTauri) { refreshReading(); listen('library-changed', () => refreshReading()) }

/** React: re-render when reading data changes. `const v = useReadingVersion()` */
export function useReadingVersion() {
  return useSyncExternalStore(f => { rsubs.add(f); return () => rsubs.delete(f) }, () => rver)
}

const DAY = 86400e3
/** Sync lookup for badges/lists: {status:''|'want'|'reading'|'done', progress 0-100, notes (highlight count),
 *  onDevice (always false until devices exist), lastRead (days ago | null), opened (ms|null)}. */
export function readingMeta(id) {
  if (!isTauri) return mock.readingMeta(id)
  const x = rmap.get(id)
  if (!x) return { status: '', progress: 0, notes: 0, onDevice: false, lastRead: null, opened: null }
  const last = Math.max(x.opened || 0, x.updated || 0)
  return {
    status: x.status || '', progress: x.fraction != null ? Math.round(x.fraction * 100) : 0, notes: x.hls || 0,
    onDevice: false, lastRead: last ? Math.max(0, Math.floor((Date.now() - last) / DAY)) : null, opened: x.opened || null,
  }
}

/** Books of the active library with reading data, most recently read first:
 *  [{id (null if no longer in the library), title, authors, status, fraction, cfi, opened, updated, hls}] */
export async function readingList() {
  if (!isTauri) return mockReadingList()
  return invoke('reading_list')
}

/** One book: {cfi, fraction, status, opened, updated, counts:{hl, note, bookmark}, anns:[ann]}.
 *  touch=true records "opened now" (the reader calls it once per open). */
export async function readingGet(id, touch = false) {
  if (!isTauri) return mockGet(id)
  const r = await invoke('reading_get', { id, touch })
  if (touch) refreshReading()
  return r
}

/** Save the reading position (call debounced, and once on close). A book without status becomes 'reading'. */
export async function saveProgress(id, cfi, fraction) {
  if (!isTauri) { const m = mockBook(id); m.cfi = cfi; m.fraction = fraction; m.status ||= 'reading'; m.updated = Date.now(); return }
  await invoke('reading_progress', { id, cfi, fraction })
}

/** status: 'want'|'reading'|'done'|null */
export async function setReadingStatus(id, status) {
  if (!isTauri) { mockBook(id).status = status; mockStatus.set(id, status); bump(); return }
  await invoke('reading_status', { id, status: status || null })
  await refreshReading()
}

/** Insert/update an annotation. `target`: numeric id (active library) or {lib, book} (notes page, any library).
 *  Returns the stored ann (created/updated filled). */
export async function annPut(target, ann) {
  if (!isTauri) { const b = mockBook(target); b.anns = b.anns.filter(a => a.id !== ann.id).concat({ created: Date.now(), ...ann, updated: Date.now() }); bump(); return ann }
  const r = await invoke('ann_put', typeof target === 'object' ? { key: target, ann } : { id: target, ann })
  refreshReading()
  return r
}
export async function annDel(target, annId) {
  if (!isTauri) { const b = mockBook(target); b.anns = b.anns.filter(a => a.id !== annId); bump(); return true }
  const r = await invoke('ann_del', typeof target === 'object' ? { key: target, annId } : { id: target, annId })
  refreshReading()
  return r
}

/** Highlights/notes (kind 'hl'), newest first, of the active library or of all libraries (all=true):
 *  [{...ann, id: ann id, bookId (numeric id in the active library | null), lib, lib_name, book, title, authors}]
 *  Note: the ann's own `id` stays `id`; the book's numeric id is `bookId`. Address edits with {lib, book}. */
export async function notesList({ all = false } = {}) {
  if (!isTauri) return mockNotesList()
  const rows = await invoke('notes_list', { all })
  return rows.map(r => ({ ...r, bookId: r.book_id ?? null }))
}

/** Save text to a file the user picks (native save dialog). Returns the path, or null if cancelled.
 *  In a browser: downloads the file. ext e.g. 'md', 'json', 'csv', 'html'. */
export async function saveTextFile(defaultName, text, ext) {
  if (!isTauri) {
    const a = document.createElement('a'); a.href = URL.createObjectURL(new Blob([text], { type: 'text/plain' })); a.download = defaultName; a.click()
    setTimeout(() => URL.revokeObjectURL(a.href), 1000); return defaultName
  }
  const { save } = await import('@tauri-apps/plugin-dialog')
  const path = await save({ defaultPath: defaultName, filters: ext ? [{ name: ext.toUpperCase(), extensions: [ext] }] : [] })
  if (!path) return null
  await invoke('save_text', { path, text })
  return path
}

// ---- browser mock (in-memory; good enough for UI work and headless screenshots)
const mockBooks = new Map(), mockStatus = new Map()
function mockBook(id) {
  const key = typeof id === 'object' ? id.book : id
  if (!mockBooks.has(key)) {
    const m = mock.readingMeta(Number(key) || 0), d = mock.books.find(b => b.id === Number(key))
    const anns = mock.notes.filter(n => n.bookId === Number(key)).map((n, i) => ({
      id: n.id, kind: 'hl', cfi: n.id, color: n.color, text: n.text, note: n.note, chapter: n.chapter, pos: i, fraction: null, extra: null,
      created: Date.parse(n.at), updated: Date.parse(n.at),
    }))
    mockBooks.set(key, { id: Number(key), title: d?.title || '', authors: d?.authors?.join(' & ') || '', status: m.status || null,
      fraction: m.progress ? m.progress / 100 : null, cfi: null, opened: m.lastRead != null ? Date.now() - m.lastRead * DAY : null, updated: null, anns })
  }
  return mockBooks.get(key)
}
function mockGet(id) {
  const b = mockBook(id), hl = b.anns.filter(a => a.kind === 'hl')
  return Promise.resolve({ cfi: b.cfi, fraction: b.fraction, status: b.status, opened: b.opened, updated: b.updated,
    counts: { hl: hl.length, note: hl.filter(a => a.note).length, bookmark: b.anns.length - hl.length }, anns: b.anns.slice().sort((x, y) => x.pos - y.pos) })
}
function mockReadingList() {
  const ids = mock.books.slice(0, 400).map(b => b.id).filter(id => mock.readingMeta(id).status)
  return Promise.resolve(ids.map(id => { const b = mockBook(id); return { ...b, id, hls: b.anns.filter(a => a.kind === 'hl').length } })
    .sort((x, y) => (y.opened || 0) - (x.opened || 0)))
}
function mockNotesList() {
  for (const n of mock.notes) mockBook(n.bookId)
  const out = []
  for (const b of mockBooks.values()) for (const a of b.anns) if (a.kind === 'hl')
    out.push({ ...a, bookId: b.id, lib: 'mock-calibre', lib_name: 'Calibre Library', book: String(b.id), title: b.title, authors: b.authors })
  return Promise.resolve(out.sort((x, y) => y.created - x.created))
}

// ---------------------------------------------------------------- search slice (F-104 / F-105)
/** libWindow plus the reading-status filter. filter: 'want'|'reading'|'done' (anything else = no filter).
 *  Query syntax (author: title: tag: series: publisher: isbn: format: rating:>=4, "phrase", -neg) is parsed in Rust. */
export async function libWindowFiltered({ sort = 'added', query = '', offset = 0, limit = 240, filter = null }) {
  const status = ['want', 'reading', 'done'].includes(filter) ? filter : null
  if (!isTauri) {
    const { parseQuery, mockMatch } = await import('./screens/library/query.js')
    const cs = parseQuery(query)
    if (!status && !cs.some(c => c.field || c.neg || c.phrase)) return mock.libWindow({ sort, query, offset, limit })
    const all = await mock.libWindow({ sort, query: '', offset: 0, limit: 1e9 })
    const byId = new Map(mock.books.map(b => [b.id, b]))
    const rows = all.rows.filter(r => (!status || readingMeta(r.id).status === status) && mockMatch(byId.get(r.id), cs))
    return { total: rows.length, offset, rust_ms: 0, rows: rows.slice(offset, offset + limit) }
  }
  return invoke('lib_window', { sort, query, offset, limit, filter: status })
}
// ---------------------------------------------------------------- reader prefs (slice 5 — reader)
// Typography/theme/layout: a global set + optional per-book override (Rust: reader-prefs.json in the data dir).
// readerPrefsGet(id) → {global: {...}|null, book: {...}|null}; readerPrefsSet(id|null, prefs|null) — null id = global,
// null prefs on a book = drop its override.
const LS_RPREFS = 'bs-reader-prefs-mock'
const rpMock = () => { try { return JSON.parse(localStorage.getItem(LS_RPREFS)) || {} } catch { return {} } }
export async function readerPrefsGet(id) {
  if (!isTauri) { const m = rpMock(); return { global: m.global || null, book: id != null ? m.books?.[id] || null : null } }
  return invoke('reader_prefs_get', { id: id ?? null })
}
export async function readerPrefsSet(id, prefs) {
  if (!isTauri) {
    const m = rpMock()
    if (id == null) m.global = prefs || undefined
    else { m.books ||= {}; if (prefs) m.books[id] = prefs; else delete m.books[id] }
    try { localStorage.setItem(LS_RPREFS, JSON.stringify(m)) } catch {}
    return
  }
  return invoke('reader_prefs_set', { id: id ?? null, prefs: prefs ?? null })
}
// macOS traffic lights while reading: windowButtons(visible) hides/shows them (Rust chrome::window_buttons, no-op
// off macOS); windowButtonsInfo() → {hidden, fullscreen, center_y, right_x} in CSS px, or null (not macOS / browser).
let wbLast = null
export async function windowButtons(visible) {
  if (!isTauri || wbLast === visible) return
  wbLast = visible
  try { await invoke('window_buttons', { visible }) } catch (e) { wbLast = null; throw e }
}
export async function windowButtonsInfo() {
  if (!isTauri) return null
  return invoke('reader_traffic_lights')
}
