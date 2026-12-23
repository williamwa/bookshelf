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
// Shelfmere's own store (Rust: userdata.db in the data dir, never in a library). Books of the active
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

/** TXT chapter rules a book was split with: {version, rule, current, stale} or null (never split yet). */
export async function txtRules(id) {
  if (!isTauri) return null
  return invoke('txt_rules', { id })
}

/** Re-split a TXT book with the current built-in chapter rules; returns the new txtRules(). */
export async function txtResplit(id) {
  if (!isTauri) return { version: 1, rule: 'auto', current: 1, stale: false }
  return invoke('txt_resplit', { id })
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
  const shelf = /^shelf:\d+$/.test(filter || '') ? filter : null   // F-207: shelves filter in lib_window
  if (!isTauri) {
    const { parseQuery, mockMatch } = await import('./screens/library/query.js')
    const cs = parseQuery(query)
    if (!status && !cs.some(c => c.field || c.neg || c.phrase)) return mock.libWindow({ sort, query, offset, limit })
    const all = await mock.libWindow({ sort, query: '', offset: 0, limit: 1e9 })
    const byId = new Map(mock.books.map(b => [b.id, b]))
    const rows = all.rows.filter(r => (!status || readingMeta(r.id).status === status) && mockMatch(byId.get(r.id), cs))
    return { total: rows.length, offset, rust_ms: 0, rows: rows.slice(offset, offset + limit) }
  }
  return invoke('lib_window', { sort, query, offset, limit, filter: status || shelf })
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
/** Open a link from a book in the system browser (http/https/mailto only; Rust re-checks). */
export async function openExternal(url) {
  if (!isTauri) { window.open(url, '_blank', 'noopener'); return }
  return invoke('open_external', { url })
}
// ---------------------------------------------------------------- bookshelf library (M2 slice 1, owner: library)
// Shelfmere's own, writable library (kind 'bookshelf'); Calibre/folder libraries stay read-only and
// these calls fail there with 'NOT_BOOKSHELF:<kind>' (check `isNotShelf(err)`).
// Preview: {items:[{idx, title, authors[], formats[], size, sources[], status:'new'|'duplicate'|'error',
//   duplicate_of:{book_id,title,in_trash}|null, duplicate_in_selection: idx|null, message, has_cover}],
//   new_count, duplicate_count, error_count, skipped:[[path, reason]], skipped_count, bytes_new, bytes_needed,
//   clone_supported, free_bytes, elapsed_ms}
// Progress (event 'import-progress'): {job_id, total, done, imported, duplicates, failed, current, state:'running'|'done'|'cancelled'|'failed'}
export const isNotShelf = err => String(err?.message ?? err).startsWith('NOT_BOOKSHELF')

let mockJob = 0
const mockProgress = new Set()
function mockPreview(paths) {
  const items = paths.map((p, idx) => {
    const name = String(p).split(/[\\/]/).pop(), m = /^(.*?)(?:\.([^.]+))?$/.exec(name)
    const parts = m[1].split(/\s+-\s+/)
    return { idx, title: parts[0], authors: parts[1] ? [parts[1]] : [], formats: [(m[2] || '').toUpperCase()], size: 1e5 + (idx * 7919) % 4e6,
      sources: [p], status: idx % 5 === 3 ? 'duplicate' : 'new', duplicate_of: idx % 5 === 3 ? { book_id: 1, title: parts[0], in_trash: false } : null,
      duplicate_in_selection: null, message: null, has_cover: idx % 2 === 0 }
  })
  const n = s => items.filter(i => i.status === s).length
  return { items, new_count: n('new'), duplicate_count: n('duplicate'), error_count: 0, skipped: [], skipped_count: 0,
    bytes_new: 0, bytes_needed: 0, clone_supported: true, free_bytes: 1e11, elapsed_ms: 12 }
}

/** Create an empty Shelfmere library at `path` and register it → entry (switch with librarySwitch). */
export async function shelfCreate(path) {
  if (!isTauri) { const e = { id: 'mock-bs-' + path, name: path.split('/').pop() || path, path, kind: 'bookshelf' }; MOCK_LIBS.push(e); return e }
  return invoke('shelf_create', { path })
}
/** {writable, kind, books, resumable:[job], history:{can_undo, can_redo, undo, redo}} for the active library. */
export async function shelfStatus() {
  if (!isTauri) { const k = MOCK_LIBS.find(l => l.id === mockCur)?.kind; return { writable: k === 'bookshelf', kind: k, books: 0, resumable: [], history: null } }
  return invoke('shelf_status')
}
/** Dry run: what importing these files/folders/ZIPs (absolute paths) would do. */
export async function shelfImportPreview(paths) {
  if (!isTauri) return mockPreview(paths)
  return invoke('shelf_import_preview', { paths })
}
/** Start importing; resolves with the job id. `skip`: preview idx values to leave out. */
export async function shelfImportStart(paths, skip = []) {
  if (!isTauri) {
    const job = ++mockJob, total = paths.length
    let done = 0
    const tick = () => {
      done = Math.min(total, done + 1)
      const p = { job_id: job, total, done, imported: done, duplicates: 0, failed: 0, current: String(paths[done - 1] || ''), state: done < total ? 'running' : 'done' }
      for (const f of mockProgress) f(p)
      if (done < total) setTimeout(tick, 150)
    }
    setTimeout(tick, 150)
    return job
  }
  return invoke('shelf_import_start', { paths, skip })
}
export async function shelfImportResume(job) { if (isTauri) return invoke('shelf_import_resume', { job }) }
export async function shelfImportCancel(job) { if (isTauri) return invoke('shelf_import_cancel', { job }) }
/** Recent jobs: [{id, kind, state, done, total, created_at, updated_at, error}] */
export async function shelfJobs() { return isTauri ? invoke('shelf_jobs') : [] }
/** Subscribe to import progress events. Returns unsubscribe fn. */
export function onImportProgress(cb) {
  if (!isTauri) { mockProgress.add(cb); return () => mockProgress.delete(cb) }
  const p = listen('import-progress', e => cb(e.payload))
  return () => { p.then(un => un()) }
}

// ---------------------------------------------------------------- Calibre → Shelfmere migration (F-202)
// Into the active Shelfmere library; the Calibre library is only read. Progress: 'import-progress' events
// (same shape, job_id = migration job). End: 'migrate-done' {job, ok, report:{report, summary, merged}, error}.
// report: MigrateReport (crates/bs-library/src/migrate.rs): {new, updated, unchanged, conflicts, failed,
//   deleted_in_source:[{book_id,calibre_uuid,title}], files, covers, custom_columns, shelves, annotations,
//   coverage:{percent, checked, matched, mismatch_count, ...}, skipped:[{what, reason}], warnings:[...]}.
/** Dry run → {books, new, changed, unchanged, conflicts, deleted:[...], formats, bytes, custom_columns, saved_searches, virtual_libraries, annotations, ...} */
export async function shelfMigratePreview(source) {
  if (!isTauri) return { books: 0, new: 0, changed: 0, unchanged: 0, conflicts: 0, deleted: [], formats: 0, missing_files: 0, bytes: 0, custom_columns: [], saved_searches: 0, virtual_libraries: 0, annotations: 0 }
  return invoke('shelf_migrate_preview', { source })
}
/** Plan (or resume) and start; resolves with the job id. */
/** Start (or resume) a migration → job id. importDuplicates: also import Calibre books already in the library. */
export async function shelfMigrateStart(source, importDuplicates = false) { return isTauri ? invoke('shelf_migrate_start', { source, importDuplicates }) : null }
/** {report, summary, merged} of a migration job (latest when job is null) or null. */
export async function shelfMigrateReport(job = null) { return isTauri ? invoke('shelf_migrate_report', { job }) : null }
export function onMigrateDone(cb) {
  if (!isTauri) return () => {}
  const p = listen('migrate-done', e => cb(e.payload))
  return () => { p.then(un => un()) }
}
/** Native picker for a Calibre library folder → path or null. */
export async function pickCalibre() {
  if (!isTauri) return null
  const { open } = await import('@tauri-apps/plugin-dialog')
  return open({ directory: true, multiple: false, title: t('选择 Calibre 书库文件夹（含 metadata.db）') })
}
/** Editable metadata: {id, uuid, title, title_sort, authors:[[name, sort]], series:[[name, idx]], tags, languages,
 *  identifiers:[[scheme, value]], publisher, pubdate, description, rating, files:[{format, name, size, sha256, role}], path, ...} */
export async function shelfBook(id) { return isTauri ? invoke('shelf_book', { id }) : null }
/** Update fields `{title, title_sort, authors:[name], author_sort, series:[{name, index}], tags, languages,
 *  identifiers:{scheme: value}, publisher, pubdate, description, rating:0-10}`. Returns undo group or null
 *  if nothing changed. Never renames files. */
export async function shelfUpdate(id, fields) { return isTauri ? invoke('shelf_update', { id, fields }) : null }
/** Inspector save: fields as shelfUpdate plus optional new cover (absolute image path). One undo group. */
export async function shelfEdit(id, fields, cover = null) { return isTauri ? invoke('shelf_edit', { id, fields, cover }) : null }
/** Preview of a picked cover image (as it would be stored, scaled down) → data: URL. Rejects images the library can't use. */
export async function shelfCoverPreview(path) { return isTauri ? invoke('shelf_cover_preview', { path }) : null }
/** Batch edit: `{set:{field: value}, add_tags:[], remove_tags:[], series:{name, start, step}}` over ids
 *  (series index increments in ids order). One undo group, all-or-nothing. */
export async function shelfBatch(ids, edit) { return isTauri ? invoke('shelf_batch', { ids, edit }) : null }
/** Native confirm sheet (OK/Cancel with custom labels) → boolean. `window.confirm` is replaced by the dialog
 *  plugin with an async version, so `if (!confirm(..))` never blocks; use this instead. */
export async function askConfirm(message, { title = '', ok = t('好'), cancel = t('取消'), warning = false } = {}) {
  if (!isTauri) return window.confirm(message)
  const { ask } = await import('@tauri-apps/plugin-dialog')
  return ask(message, { title, kind: warning ? 'warning' : 'info', okLabel: ok, cancelLabel: cancel })
}
/** Native message box (one OK button). */
export async function showMessage(message, { title = '', warning = false } = {}) {
  if (!isTauri) return window.alert(message)
  const { message: msg } = await import('@tauri-apps/plugin-dialog')
  return msg(message, { title, kind: warning ? 'warning' : 'info' })
}
/** Native picker for a cover image → path or null. */
export async function pickCoverImage() {
  if (!isTauri) return null
  const { open } = await import('@tauri-apps/plugin-dialog')
  const r = await open({ multiple: false, title: t('选择封面图片'), filters: [{ name: t('图片'), extensions: ['jpg', 'jpeg', 'png', 'gif', 'webp'] }] })
  return Array.isArray(r) ? r[0] ?? null : r
}
/** Move books to the trash (undoable). */
export async function shelfTrash(ids) { return isTauri ? invoke('shelf_trash', { ids }) : null }
export async function shelfRestore(ids) { return isTauri ? invoke('shelf_restore', { ids }) : null }
/** [{id, title, authors:[], deleted_at, formats:[], size}], newest first */
export async function shelfTrashList() { return isTauri ? invoke('shelf_trash_list') : [] }
/** Permanently delete the trash. Returns the number of books removed. */
export async function shelfTrashEmpty() { return isTauri ? invoke('shelf_trash_empty') : 0 }
/** Undo/redo the last edit, trash, restore or tidy → {grp, op, books, fields} or null. */
export async function shelfUndo() { return isTauri ? invoke('shelf_undo') : null }
export async function shelfRedo() { return isTauri ? invoke('shelf_redo') : null }
export async function shelfHistory() { return isTauri ? invoke('shelf_history') : { can_undo: false, can_redo: false } }
/** 整理文件名: rename folders/files to current metadata (ids or all). Undoable. → number renamed. */
export async function shelfTidy(ids = null) { return isTauri ? invoke('shelf_tidy', { ids }) : 0 }
/** 书库体检 (F-212) → {deep, books, files, bytes_hashed, ms, schema_version, issues:[{id, kind, severity, book_id, title, path, detail, fix, message}]} */
export async function shelfDoctor(deep = false) { return isTauri ? invoke('shelf_doctor', { deep }) : { deep, books: 0, files: 0, ms: 0, issues: [] } }
/** Apply the fixes of issue ids → {fixed, failed, results:[{id, ok, message}], log} */
export async function shelfDoctorFix(ids, deep = false) { return isTauri ? invoke('shelf_doctor_fix', { ids, deep }) : { fixed: 0, failed: 0, results: [] } }
/** Rebuild library.db from metadata.opf (old DB kept in .bookshelf/backup/) → RestoreReport */
/** Start rebuilding library.db from the OPFs as a background job (kind 'restore') → job id. path: a library that failed to open (default the active one). */
export async function shelfRebuildDb(path = null) { return isTauri ? invoke('shelf_rebuild_db', { path }) : null }
/** Native picker for files to import (multiple) or a folder → [path] or null. */
export async function pickImport(dir = false) {
  if (!isTauri) return null
  const { open } = await import('@tauri-apps/plugin-dialog')
  const r = await open(dir
    ? { directory: true, multiple: true, title: t('选择要导入的文件夹') }
    : { multiple: true, title: t('选择要导入的书'), filters: [{ name: t('电子书'), extensions: ['epub', 'pdf', 'mobi', 'azw3', 'azw', 'fb2', 'txt', 'cbz', 'zip'] }] })
  if (!r) return null
  return Array.isArray(r) ? r : [r]
}
/** Native folder picker for a new library's location → path or null. */
export async function pickNewLibFolder() {
  if (!isTauri) return prompt(t('新书库的位置（空文件夹或新文件夹路径）'), '~/Shelfmere Library')
  const { open } = await import('@tauri-apps/plugin-dialog')
  return open({ directory: true, multiple: false, title: t('选择一个空文件夹作为新书库') })
}

// ---------------------------------------------------------------- inbox / cleanup / merge / online (M2 slice 5)
// Suggestion: {id, book_id|null, title, authors, kind: metadata|duplicate|broken|weak, rule, field, old, new,
//   other_book, other_title, confidence, note, created_at}. Accepting edits is undoable (shelfUndo).
export async function inboxList() { return isTauri ? invoke('shelf_inbox_list') : [] }
/** Home reading stats (F-210 gaps): minutes per day (6 days ago … today), streak, finished this year. */
export async function readingStats() {
  const now = new Date()
  if (!isTauri) return { week: [42, 18, 0, 36, 55, 21, 14], streak: 4, finished_year: 3, finished_total: 9, reading: 2, minutes_year: 1260 }
  return invoke('reading_stats', { tz: -now.getTimezoneOffset(), yearStart: new Date(now.getFullYear(), 0, 1).getTime() })
}
export async function inboxCount() { return isTauri ? invoke('shelf_inbox_count') : 0 }
export async function inboxScan(ids = null) { return isTauri ? invoke('shelf_inbox_scan', { ids }) : 0 }
/** → {grp, applied, locked, stale, not_applicable} */
export async function inboxAccept(ids) { return isTauri ? invoke('shelf_inbox_accept', { ids }) : null }
export async function inboxAcceptRule(rule) { return isTauri ? invoke('shelf_inbox_accept_rule', { rule }) : null }
/** Reject (remembered: the same suggestion is not offered again). */
export async function inboxReject({ ids = null, rule = null }) { return isTauri ? invoke('shelf_inbox_reject', { ids, rule }) : 0 }
export function onInboxChanged(cb) {
  if (!isTauri) return () => {}
  const p = listen('inbox-changed', e => cb(e.payload))
  return () => { p.then(un => un()) }
}
/** {auto_rules: bool|null (null: no Shelfmere library open), auto_fetch, google_key} */
export async function inboxSettingsGet() { return isTauri ? invoke('shelf_inbox_settings_get') : { auto_rules: true, auto_fetch: false, google_key: '' } }
export async function inboxSettingsSet(patch) { if (isTauri) return invoke('shelf_inbox_settings_set', { autoRules: patch.auto_rules ?? null, autoFetch: patch.auto_fetch ?? null, googleKey: patch.google_key ?? null }) }
/** Locked fields of a book: online fetch and cleanup rules never change them. */
export async function locksGet(id) { return isTauri ? invoke('shelf_locks_get', { id }) : [] }
export async function locksSet(id, field, on) { return isTauri ? invoke('shelf_locks_set', { id, field, on }) : [] }
/** Merge `others` into `keep`; winners: {field: bookId | 'union'}. Undoable. → {grp, keep, trashed, files_added, fields} */
export async function shelfMerge(keep, others, winners) { return isTauri ? invoke('shelf_merge', { keep, others, winners }) : null }
/** → {query, current, locks, candidates:[{source, title, authors, …, cover_url, matched_by, score, fields}], errors:[[provider, msg]]} */
export async function onlineLookup(id, query = null) { return isTauri ? invoke('shelf_online_lookup', { id, query }) : { query: {}, current: {}, locks: [], candidates: [], errors: [] } }
/** Candidate cover as a data: URL (the webview cannot load remote images). */
export async function onlineCover(url) { return isTauri ? invoke('shelf_online_cover', { url }) : null }
/** Apply picked fields (+ optional cover url) as one undoable edit. → {grp, skipped:[locked fields]} */
export async function onlineApply(id, fields, coverUrl = null) { return isTauri ? invoke('shelf_online_apply', { id, fields, coverUrl }) : null }
// ---------------------------------------------------------------- M3 send (F-302 Kindle e-mail, F-305 convert, F-306 notes export)
const mockKindle = { addresses: [], smtp: null, has_password: false, max_bytes: 50 * 1024 * 1024, presets: [
  { id: 'gmail', name: 'Gmail', host: 'smtp.gmail.com', port: 587, security: 'starttls' },
  { id: 'outlook', name: 'Outlook / Hotmail', host: 'smtp-mail.outlook.com', port: 587, security: 'starttls' },
  { id: 'icloud', name: 'iCloud', host: 'smtp.mail.me.com', port: 587, security: 'starttls' },
  { id: 'qq', name: 'QQ 邮箱', host: 'smtp.qq.com', port: 465, security: 'tls' },
  { id: '163', name: '网易 163', host: 'smtp.163.com', port: 465, security: 'tls' }] }
/** Send to Kindle settings → {addresses[], smtp:{preset, host, port, security:'starttls'|'tls', username, from}|null,
 *  has_password, presets:[{id, name, host, port, security}], max_bytes}. The password lives in the OS keychain. */
export async function kindleConfigGet() { return isTauri ? invoke('kindle_config_get') : { ...mockKindle } }
/** Patch: {addresses?, smtp?, password? ('' removes it)} → same shape as kindleConfigGet. */
export async function kindleConfigSet({ addresses = null, smtp = null, password = null }) {
  if (!isTauri) { if (addresses) mockKindle.addresses = addresses; if (smtp) mockKindle.smtp = smtp; if (password != null) mockKindle.has_password = !!password; return { ...mockKindle } }
  return invoke('kindle_config_set', { addresses, smtp, password })
}
/** Log in to the SMTP server (stored password unless one is given). Rejects with a readable message. */
export async function kindleTest(smtp, password = null) { if (isTauri) return invoke('kindle_test', { smtp, password }) }
/** Send books (active library) to Kindle addresses as a background job → activity job id. */
export async function kindleSend(ids, to) { return isTauri ? invoke('kindle_send', { ids, to }) : null }
/** ebook-convert status → {exe|null, version|null, targets[], builtin[] (no Calibre needed)} */
export async function convertInfo() { return isTauri ? invoke('convert_info') : { exe: null, version: null, targets: ['EPUB', 'AZW3', 'MOBI', 'PDF', 'DOCX', 'TXT', 'KEPUB'], builtin: ['KEPUB'] } }
/** Convert books to `target` as a job (result = extra format, undoable) → job id.
 *  Rejects with 'NOT_BOOKSHELF:<kind>' (read-only library) or 'CALIBRE_MISSING'. */
export async function convertStart(ids, target) { return isTauri ? invoke('convert_start', { ids, target }) : null }
/** Render notes (keys [{lib, book, id}]) as 'md' | 'json' (schema bookshelf.notes/1). options: {notes, chapters, colors, dates, title, intro} */
export async function notesExport(format, keys, options) { return invoke('notes_export', { format, keys, options }) }

// ---------------------------------------------------------------- shelfmere:// links (src-tauri/src/deeplink.rs)
/** Queued links, oldest first: [{book, loc|null} | {error: 'E:…'}]. Drains the queue. */
export async function deeplinkTake() { return isTauri ? invoke('deeplink_take') : [] }
/** Book key (uuid) → {id, title} in the open library. Rejects with E:DEEPLINK_NOT_FOUND|{title}. */
export async function deeplinkResolve(book) { return invoke('deeplink_resolve', { book }) }
/** New links were queued (call deeplinkTake). Returns unsubscribe fn. */
export function onDeeplink(cb) {
  if (!isTauri) return () => {}
  const p = listen('deeplink', () => cb())
  return () => { p.then(un => un()) }
}
