// Library registry + switching: Calibre libraries and plain book folders (read-only) and Bookshelf libraries (ours, writable).
// UI: sidebar switcher (App.jsx), Settings › 书库, command palette.
import { get, set, nav, openOverlay } from '../store.js'
import { libraries, libraryAdd, librarySwitch, libraryRemove, pickFolder, shelfCreate, pickNewLibFolder } from '../api.js'
import { toast } from '../ui/kit.jsx'
import { t, tn } from '../i18n.js'
import { errMsg } from '../errors.js'
import { offerRebuild } from './rebuild.js'

// Getters so `KIND[kind]` is translated at read time (not frozen at import).
export const KIND = {
  get calibre() { return t('Calibre 书库') },
  get folder() { return t('文件夹') },
  get bookshelf() { return t('Bookshelf 书库') },
}

/** Pick a location (empty or new folder), create a Bookshelf library there, switch to it. */
export async function createLib(path) {
  path = path ?? await pickNewLibFolder()
  if (!path) return
  try {
    const e = await shelfCreate(path)
    await refreshLibs()
    await switchLib(e.id)
    toast(t('已新建 Bookshelf 书库「{name}」，把书拖进窗口即可导入', { name: e.name }), { icon: 'done', ms: 5000 })
    return e
  } catch (err) { toast(t('无法新建书库：{err}', { err: errMsg(err) }), { icon: 'x', ms: 6000 }) }
}

let first = true
export async function refreshLibs() {
  try {
    const r = await libraries()
    const lib = r.libs.find(l => l.id === r.current) || get().lib
    set({ libs: r.libs, lib })
    // at startup: a library whose library.db is gone or unreadable gets the rebuild offer
    if (first) { first = false; if (lib) whenLoaded(get().libEpoch, lib.name, true) }
    return r
  } catch (e) { console.warn('libraries', e) }
}

// Poll until the backend has loaded the active library (or failed), then report (`quiet`: only failures).
async function whenLoaded(epoch, name, quiet = false) {
  for (let i = 0; i < 240; i++) {
    await new Promise(r => setTimeout(r, i < 8 ? 120 : 500))
    if (get().libEpoch !== epoch) return
    const r = await libraries().catch(() => null)
    if (!r) continue
    if (r.error) {
      set({ status: '' })
      if (await offerRebuild(r.error, r.libs.find(l => l.id === r.current))) return
      if (!quiet) toast(t('无法打开「{name}」：{error}', { name, error: errMsg(r.error) }), { icon: 'x', ms: 6000 })
      return
    }
    if (r.books != null) { set({ status: '', libTotal: r.books }); if (!quiet) toast(tn('已切换到「{name}」· {n} 本书', r.books, { name }), { icon: 'lib' }); return }
  }
}

export async function switchLib(id) {
  if (get().lib?.id === id) return
  try {
    const e = await librarySwitch(id)
    const epoch = get().libEpoch + 1
    // Old routes point at books of the previous library: drop history, leave book/reader screens.
    const r = get().route
    set({ lib: e, libEpoch: epoch, libTotal: null, selection: [], query: '', back: [], fwd: [], status: t('正在打开「{name}」…', { name: e.name }) })
    if (r.name === 'book' || r.name === 'reader') nav('library', { filter: 'all' })
    whenLoaded(epoch, e.name)
  } catch (err) { toast(t('无法切换：{err}', { err: errMsg(err) }), { icon: 'x', ms: 6000 }) }
}

/** Ask for a folder (native picker), register it, switch to it. */
export async function addLib(path) {
  path = path ?? await pickFolder()
  if (!path) return
  try {
    const e = await libraryAdd(path)
    await refreshLibs()
    await switchLib(e.id)
    return e
  } catch (err) { toast(t('无法添加书库：{err}', { err: errMsg(err) }), { icon: 'x', ms: 6000 }) }
}

export async function removeLib(id) {
  try { await libraryRemove(id); await refreshLibs(); toast(t('已从列表移除（文件未改动）')) }
  catch (err) { toast(errMsg(err), { icon: 'x', ms: 5000 }) }
}

/** Dropdown under the sidebar switcher. */
export function openLibMenu(el) {
  const r = el.getBoundingClientRect()
  const { libs, lib } = get()
  openOverlay('contextmenu', {
    x: r.left, y: r.bottom + 4, items: [
      { header: t('切换书库') },
      ...libs.map(l => ({ label: `${l.name}`, icon: l.id === lib?.id ? 'done' : (l.kind === 'folder' ? 'folder' : 'lib'), kbd: KIND[l.kind], run: () => switchLib(l.id) })),
      { sep: true },
      { label: t('新建 Bookshelf 书库…'), icon: 'plus', run: () => createLib() },
      { label: t('添加书库…'), icon: 'folder', run: () => addLib() },
      lib?.kind === 'calibre'
        ? { label: t('迁移到 Bookshelf 书库…'), icon: 'import', run: () => openOverlay('migrate', { source: lib.path }) }
        : { label: t('从 Calibre 迁移…'), icon: 'import', run: () => openOverlay('migrate') },
      { label: t('管理书库…'), icon: 'gear', run: () => nav('settings', { tab: 'library' }) },
    ],
  })
}
