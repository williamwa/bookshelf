// App shell: toolbar / sidebar / main / inspector / status bar + overlays + global shortcuts.
// Owned by foundation. Screens plug in via the SCREENS map below.
import { useEffect, useState } from 'react'
import '../styles/base.css'
import { useStore, set, get, nav, goBack, goFwd, openOverlay, closeOverlay } from '../store.js'
import { Icon, Toaster, MOD, isMac } from '../ui/kit.jsx'
import { handleKey } from '../commands.js'
import { initMenu, menuOwnsKey } from './menu.js'
import { initDeeplink } from './deeplink.js'
import { refreshLibs, openLibMenu, KIND } from './libraries.js'
import { onLibraryChanged, isTauri, inboxCount, onInboxChanged } from '../api.js'

// Devices: real USB readers in the app (screens/devices/devices.js), mock.devices in the browser preview.
import { useDevices, initDevices } from '../screens/devices/devices.js'
import { t, tn, fmtNum } from '../i18n.js'
import { LibraryView } from '../screens/library/LibraryView.jsx'
import { LibraryInspector } from '../screens/library/Inspector.jsx'
import { ImportPanel } from '../screens/library/ImportPanel.jsx'
import { MigratePanel } from '../screens/library/MigratePanel.jsx'
import { BookPage } from '../screens/book/BookPage.jsx'
import { Reader } from '../screens/reader/Reader.jsx'
import { Home } from '../screens/home/Home.jsx'
import { Notes } from '../screens/notes/Notes.jsx'
import { ExportDialog } from '../screens/notes/ExportDialog.jsx'
import { Devices } from '../screens/devices/Devices.jsx'
import { Settings } from '../screens/settings/Settings.jsx'
import { Onboarding } from '../screens/onboarding/Onboarding.jsx'
import { CommandPalette } from '../ui/CommandPalette.jsx'
import { Shortcuts } from '../ui/Shortcuts.jsx'
import { ContextMenu } from '../ui/ContextMenu.jsx'
import { MergeDialog } from '../screens/inbox/MergeDialog.jsx'
import { OnlineDialog } from '../screens/inbox/OnlineDialog.jsx'
import { ShelvesSection, ShelfEditor } from './Shelves.jsx'
import { ActivityButton } from '../screens/activity/Activity.jsx'
import { SendKindleDialog } from '../screens/send/SendKindleDialog.jsx'
import { ConvertDialog } from '../screens/send/ConvertDialog.jsx'
import { useShelves, shelfOfFilter, shelfLabel } from '../screens/library/shelves.js'

const SCREENS = {
  home: { Main: Home, crumb: () => t('首页') },
  library: { Main: LibraryView, Insp: LibraryInspector, crumb: () => t('书库') },
  book: { Main: BookPage, crumb: () => t('书籍|one') },
  notes: { Main: Notes, crumb: () => t('笔记') },
  devices: { Main: Devices, crumb: () => t('设备') },
  settings: { Main: Settings, crumb: () => t('设置') },
  reader: { Main: Reader, full: true },
  onboarding: { Main: Onboarding, full: true },
}
const OVERLAYS = { palette: CommandPalette, shortcuts: Shortcuts, import: ImportPanel, migrate: MigratePanel, export: ExportDialog, contextmenu: ContextMenu, merge: MergeDialog, online: OnlineDialog, shelf: ShelfEditor, kindle: SendKindleDialog, convert: ConvertDialog }

const libFilters = () => ({
  content: t('全文搜索'), all: t('全部'), inbox: t('待整理'), reading: t('在读'), want: t('想读'), done: t('读完'),
  authors: t('作者|plural'), series: t('丛书'), tags: t('标签'), trash: t('废纸篓'),
})

export function App() {
  const route = useStore(s => s.route)
  const sidebar = useStore(s => s.sidebar)
  const inspector = useStore(s => s.inspector)
  const overlay = useStore(s => s.overlay)
  const libEpoch = useStore(s => s.libEpoch)
  const scr = SCREENS[route.name] || SCREENS.library

  useEffect(() => { refreshLibs(); return onLibraryChanged(() => refreshLibs()) }, [])
  useEffect(() => { initDevices() }, [])
  useEffect(() => { initMenu() }, [])
  useEffect(() => { initDeeplink() }, [])

  useEffect(() => {
    const onKey = e => {
      if (menuOwnsKey(e)) return // macOS: the native menu item handles it (shell/menu.js), once
      if (handleKey(e)) return
      const mod = e.metaKey || e.ctrlKey
      if (!mod) { if (e.key === 'Escape' && get().overlay) { closeOverlay(); e.preventDefault() } return }
      const k = e.key.toLowerCase()
      if (k === 'k') { e.preventDefault(); get().overlay?.name === 'palette' ? closeOverlay() : openOverlay('palette') }
      else if (k === '/') { e.preventDefault(); openOverlay('shortcuts') }
      else if (e.altKey && (e.code === 'KeyS')) { e.preventDefault(); set(s => ({ sidebar: !s.sidebar })) }
      else if (e.altKey && (e.code === 'KeyI')) { e.preventDefault(); set(s => ({ inspector: !s.inspector })) }
      else if (k === '1') { e.preventDefault(); set({ view: 'wall' }); if (get().route.name !== 'library') nav('library', { filter: 'all' }) }
      else if (k === '2') { e.preventDefault(); set({ view: 'list' }); if (get().route.name !== 'library') nav('library', { filter: 'all' }) }
      else if (k === '[') { e.preventDefault(); goBack() }
      else if (k === ']') { e.preventDefault(); goFwd() }
      else if (k === ',') { e.preventDefault(); nav('settings', { tab: 'general' }) }
      else if (k === 'o') { e.preventDefault(); openOverlay('import') }
    }
    addEventListener('keydown', onKey)
    return () => removeEventListener('keydown', onKey)
  }, [])

  const Ov = overlay && OVERLAYS[overlay.name]
  if (scr.full) return <><scr.Main params={route.params} key={libEpoch} />{Ov && <Ov {...overlay.props} />}<Toaster /></>

  const cls = ['app', !sidebar && 'no-side', !(inspector && scr.Insp) && 'no-insp'].filter(Boolean).join(' ')
  return <>
    <div className={cls}>
      <Toolbar crumb={scr.crumb?.()} route={route} hasInsp={!!scr.Insp} />
      <Sidebar route={route} />
      <main className="main"><scr.Main params={route.params} key={libEpoch + route.name + JSON.stringify(route.params)} /></main>
      <aside className="insp">{scr.Insp && inspector && <scr.Insp params={route.params} key={libEpoch} />}</aside>
      <StatusBar />
    </div>
    {Ov && <Ov {...overlay.props} />}
    <Toaster />
  </>
}

function Toolbar({ crumb, route, hasInsp }) {
  const back = useStore(s => s.back.length), fwd = useStore(s => s.fwd.length)
  const query = useStore(s => s.query), theme = useStore(s => s.theme), inspector = useStore(s => s.inspector)
  const sub = route.name === 'library' ? libFilters()[route.params.filter] || shelfName(route.params.filter) : route.params.title
  useShelves()
  const dark = document.documentElement.dataset.theme === 'dark'
  return <header className="titlebar" data-tauri-drag-region>
    {isMac && <div className="tb-lights" style={{ width: 64, flex: 'none' }} data-tauri-drag-region />}
    <button className="icon-btn" title={t('切换侧栏') + ` ${MOD}⌥S`} onClick={() => set(s => ({ sidebar: !s.sidebar }))}><Icon name="side" /></button>
    <button className="icon-btn" title={t('后退') + ` ${MOD}[`} disabled={!back} style={{ opacity: back ? 1 : .35 }} onClick={goBack}><Icon name="back" /></button>
    <button className="icon-btn" title={t('前进') + ` ${MOD}]`} disabled={!fwd} style={{ opacity: fwd ? 1 : .35 }} onClick={goFwd}><Icon name="fwd" /></button>
    <div className="crumb"><b>{crumb}</b>{sub && <><span className="sep">›</span><span>{sub}</span></>}</div>
    <label className="search" title={t('搜索书名、作者、标签（{key} 打开命令面板）', { key: MOD + 'K' })}>
      <Icon name="search" />
      <input placeholder={t('搜索书名、作者、丛书、标签…')} autoComplete="off" spellCheck={false} value={query}
        onChange={e => { set({ query: e.target.value }); if (get().route.name !== 'library') nav('library', { filter: 'all' }) }}
        onKeyDown={e => { if (e.key === 'Escape') { query ? set({ query: '' }) : e.target.blur() } }} />
      <kbd>{MOD}K</kbd>
    </label>
    <div className="tb-btns">
      <ActivityButton />
      <button className="icon-btn" title={t('导入') + ` ${MOD}O`} onClick={() => openOverlay('import')}><Icon name="import" /></button>
      <button className="icon-btn" title={t('切换深浅色')} onClick={() => set({ theme: dark ? 'light' : 'dark' })}><Icon name={dark ? 'sun' : 'moon'} /></button>
      {hasInsp && <button className={'icon-btn' + (inspector ? ' on' : '')} title={t('切换检查器') + ` ${MOD}⌥I`} onClick={() => set(s => ({ inspector: !s.inspector }))}><Icon name="insp" /></button>}
    </div>
  </header>
}
const shelfName = k => { const s = shelfOfFilter(k); return s && shelfLabel(s) }

function useInboxCount() {
  const lib = useStore(s => s.lib)
  const [n, setN] = useState(null)
  useEffect(() => {
    if (!isTauri) return
    const load = () => inboxCount().then(setN, () => setN(null))
    load()
    const a = onInboxChanged(x => setN(x)), b = onLibraryChanged(load)
    return () => { a(); b() }
  }, [lib?.id])
  return isTauri ? (n ? fmtNum(n) : null) : 12
}

function Sidebar({ route }) {
  const total = useStore(s => s.libTotal)
  const own = useStore(s => s.lib?.kind === 'bookshelf')
  const inboxN = useInboxCount()
  const devices = useDevices()
  const on = (name, params) => route.name === name && Object.entries(params).every(([k, v]) => route.params[k] === v)
  const Item = ({ icon, label, name, params = {}, n, badge, dot, match = params }) =>
    <div className={'nav' + (on(name, match) ? ' on' : '')}
      onClick={() => nav(name, params)}>
      <Icon name={icon} /><span>{label}</span>
      {dot && <i style={{ width: 6, height: 6, borderRadius: 3, background: '#3FA34D', marginInlineStart: 4 }} />}
      {n != null && <span className="n">{fmtNum(n)}</span>}{badge && <span className="badge">{badge}</span>}
    </div>
  return <nav className="side">
    <LibSwitcher />
    <Item icon="home" label={t('首页')} name="home" />
    <Item icon="lib" label={t('书库')} name="library" params={{ filter: 'all' }} n={total} />
    <Item icon="inbox" label={t('待整理')} name="library" params={{ filter: 'inbox' }} badge={inboxN} />
    <Item icon="note" label={t('笔记')} name="notes" />
    <h6>{t('阅读|section')}</h6>
    <Item icon="read" label={t('在读')} name="library" params={{ filter: 'reading' }} />
    <Item icon="want" label={t('想读')} name="library" params={{ filter: 'want' }} />
    <Item icon="done" label={t('读完')} name="library" params={{ filter: 'done' }} />
    <h6>{t('浏览')}</h6>
    <Item icon="user" label={t('作者|plural')} name="library" params={{ filter: 'authors' }} />
    <Item icon="series" label={t('丛书')} name="library" params={{ filter: 'series' }} />
    <Item icon="tag" label={t('标签')} name="library" params={{ filter: 'tags' }} />
    <ShelvesSection route={route} />
    {devices.length > 0 && <h6>{t('设备')}</h6>}
    {devices.map(d => <Item key={d.id} icon={d.kind === 'email' ? 'mail' : 'dev'} label={d.name} name="devices" params={{ id: d.id }} dot={d.connected && d.kind !== 'email'} />)}
    <div style={{ height: 12 }} />
    {own && <Item icon="trash" label={t('废纸篓')} name="library" params={{ filter: 'trash' }} />}
    <Item icon="gear" label={t('设置')} name="settings" params={{ tab: 'general' }} match={{}} />
  </nav>
}

function LibSwitcher() {
  const lib = useStore(s => s.lib)
  return <button className="lib-sw" title={t('切换书库')} onClick={e => openLibMenu(e.currentTarget)}>
    <span className="ic"><Icon name={lib?.kind === 'folder' ? 'folder' : 'lib'} /></span>
    <span className="tx"><b dir="auto">{lib?.name || t('书库')}</b><small>{lib ? (lib.kind === 'bookshelf' ? KIND.bookshelf : t('{kind} · 只读', { kind: KIND[lib.kind] })) : t('加载中…')}</small></span>
    <svg className="chev" viewBox="0 0 16 16" width="12" height="12" fill="none" stroke="currentColor" strokeWidth="1.6"><path d="m5 6.5 3 3 3-3" /></svg>
  </button>
}

function StatusBar() {
  const devs = useDevices().filter(d => d.connected && d.kind !== 'email')
  const dev = devs.find(d => d.supported !== false) || devs[0] // a usable reader first; else an MTP Kindle (unsupported)
  const total = useStore(s => s.libTotal), sel = useStore(s => s.selection.length), status = useStore(s => s.status)
  return <footer className="status">
    <span>{total != null ? tn('{n} 本书', total) : t('加载中…')}{sel > 1 ? ' · ' + t('已选 {n}', { n: sel }) : ''}</span>
    <span>{status}</span>
    <span className="sp" />
    <LibLabel />
    {dev && <span style={{ cursor: "pointer" }} onClick={() => nav("devices", { id: dev.id })}>· ▣ {dev.supported === false ? t('{device} 已连接（MTP，暂不支持）', { device: dev.name }) : t('{device} 已连接', { device: dev.name })}</span>}
  </footer>
}

function LibLabel() {
  const lib = useStore(s => s.lib)
  return <span title={lib?.path}>{lib ? `${lib.name} · ` + (lib.kind === 'bookshelf' ? KIND.bookshelf : t('{kind} · 只读', { kind: KIND[lib.kind] })) : t('{kind} · 只读', { kind: t('Calibre 书库') })}</span>
}
