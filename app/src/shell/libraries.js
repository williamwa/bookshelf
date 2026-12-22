// Library registry + switching (Calibre libraries and plain book folders, both read-only).
// UI: sidebar switcher (App.jsx), Settings › 书库, command palette.
import { get, set, nav, openOverlay } from '../store.js'
import { libraries, libraryAdd, librarySwitch, libraryRemove, pickFolder } from '../api.js'
import { toast } from '../ui/kit.jsx'

export const KIND = { calibre: 'Calibre 书库', folder: '文件夹' }

export async function refreshLibs() {
  try {
    const r = await libraries()
    set({ libs: r.libs, lib: r.libs.find(l => l.id === r.current) || get().lib })
    return r
  } catch (e) { console.warn('libraries', e) }
}

// Poll until the backend has loaded the active library (or failed), then report.
async function whenLoaded(epoch, name) {
  for (let i = 0; i < 240; i++) {
    await new Promise(r => setTimeout(r, i < 8 ? 120 : 500))
    if (get().libEpoch !== epoch) return
    const r = await libraries().catch(() => null)
    if (!r) continue
    if (r.error) { set({ status: '' }); toast(`无法打开「${name}」：${r.error}`, { icon: 'x', ms: 6000 }); return }
    if (r.books != null) { set({ status: '', libTotal: r.books }); toast(`已切换到「${name}」· ${r.books.toLocaleString()} 本书`, { icon: 'lib' }); return }
  }
}

export async function switchLib(id) {
  if (get().lib?.id === id) return
  try {
    const e = await librarySwitch(id)
    const epoch = get().libEpoch + 1
    // Old routes point at books of the previous library: drop history, leave book/reader screens.
    const r = get().route
    set({ lib: e, libEpoch: epoch, libTotal: null, selection: [], query: '', back: [], fwd: [], status: `正在打开「${e.name}」…` })
    if (r.name === 'book' || r.name === 'reader') nav('library', { filter: 'all' })
    whenLoaded(epoch, e.name)
  } catch (err) { toast(`无法切换：${err}`, { icon: 'x', ms: 6000 }) }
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
  } catch (err) { toast(`无法添加书库：${err}`, { icon: 'x', ms: 6000 }) }
}

export async function removeLib(id) {
  try { await libraryRemove(id); await refreshLibs(); toast('已从列表移除（文件未改动）') }
  catch (err) { toast(String(err), { icon: 'x', ms: 5000 }) }
}

/** Dropdown under the sidebar switcher. */
export function openLibMenu(el) {
  const r = el.getBoundingClientRect()
  const { libs, lib } = get()
  openOverlay('contextmenu', {
    x: r.left, y: r.bottom + 4, items: [
      { header: '切换书库' },
      ...libs.map(l => ({ label: `${l.name}`, icon: l.id === lib?.id ? 'done' : (l.kind === 'folder' ? 'folder' : 'lib'), kbd: KIND[l.kind], run: () => switchLib(l.id) })),
      { sep: true },
      { label: '添加书库…', icon: 'plus', run: () => addLib() },
      { label: '管理书库…', icon: 'gear', run: () => nav('settings', { tab: 'library' }) },
    ],
  })
}
