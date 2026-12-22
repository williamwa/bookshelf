// Backend API. Real Tauri commands when running in the app; mock data in a plain browser (vite dev).
// Owned by foundation. Workers: call these, don't invoke() directly. Missing backend → use mock.js / wip().
import { invoke, convertFileSrc } from '@tauri-apps/api/core'
import { listen } from '@tauri-apps/api/event'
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

/** App-side reading data that Calibre doesn't have (status/progress/notes/device). Demo until M2. */
export const readingMeta = mock.readingMeta
