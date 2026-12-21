// Backend API. Real Tauri commands when running in the app; mock data in a plain browser (vite dev).
// Owned by foundation. Workers: call these, don't invoke() directly. Missing backend → use mock.js / wip().
import { invoke, convertFileSrc } from '@tauri-apps/api/core'
import { listen } from '@tauri-apps/api/event'
import * as mock from './mock.js'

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
  return `${convertFileSrc(String(row.id), 'cover')}?v=${row.v}`
}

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

/** App-side reading data that Calibre doesn't have (status/progress/notes/device). Demo until M2. */
export const readingMeta = mock.readingMeta
