// App shell: toolbar / sidebar / main / inspector / status bar + overlays + global shortcuts.
// Owned by foundation. Screens plug in via the SCREENS map below.
import { useEffect } from 'react'
import '../styles/base.css'
import { useStore, set, get, nav, goBack, goFwd, openOverlay, closeOverlay } from '../store.js'
import { Icon, Toaster, MOD, isMac } from '../ui/kit.jsx'
import { shelves, smartShelves, devices } from '../mock.js'
import { handleKey } from '../commands.js'
import { refreshLibs, openLibMenu, KIND } from './libraries.js'
import { onLibraryChanged } from '../api.js'
import { LibraryView } from '../screens/library/LibraryView.jsx'
import { LibraryInspector } from '../screens/library/Inspector.jsx'
import { ImportPanel } from '../screens/library/ImportPanel.jsx'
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

const SCREENS = {
  home: { Main: Home, crumb: '首页' },
  library: { Main: LibraryView, Insp: LibraryInspector, crumb: '书库' },
  book: { Main: BookPage, crumb: '书籍' },
  notes: { Main: Notes, crumb: '笔记' },
  devices: { Main: Devices, crumb: '设备' },
  settings: { Main: Settings, crumb: '设置' },
  reader: { Main: Reader, full: true },
  onboarding: { Main: Onboarding, full: true },
}
const OVERLAYS = { palette: CommandPalette, shortcuts: Shortcuts, import: ImportPanel, export: ExportDialog, contextmenu: ContextMenu }

const LIB_FILTERS = {
  all: '全部', inbox: '待整理', reading: '在读', want: '想读', done: '读完',
  authors: '作者', series: '丛书', tags: '标签',
}

export function App() {
  const route = useStore(s => s.route)
  const sidebar = useStore(s => s.sidebar)
  const inspector = useStore(s => s.inspector)
  const overlay = useStore(s => s.overlay)
  const libEpoch = useStore(s => s.libEpoch)
  const scr = SCREENS[route.name] || SCREENS.library

  useEffect(() => { refreshLibs(); return onLibraryChanged(() => refreshLibs()) }, [])

  useEffect(() => {
    const onKey = e => {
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
      <Toolbar crumb={scr.crumb} route={route} hasInsp={!!scr.Insp} />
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
  const sub = route.name === 'library' ? LIB_FILTERS[route.params.filter] || shelfName(route.params.filter) : route.params.title
  const dark = document.documentElement.dataset.theme === 'dark'
  return <header className="titlebar" data-tauri-drag-region>
    {isMac && <div style={{ width: 64, flex: 'none' }} data-tauri-drag-region />}
    <button className="icon-btn" title={`切换侧栏 ${MOD}⌥S`} onClick={() => set(s => ({ sidebar: !s.sidebar }))}><Icon name="side" /></button>
    <button className="icon-btn" title={`后退 ${MOD}[`} disabled={!back} style={{ opacity: back ? 1 : .35 }} onClick={goBack}><Icon name="back" /></button>
    <button className="icon-btn" title={`前进 ${MOD}]`} disabled={!fwd} style={{ opacity: fwd ? 1 : .35 }} onClick={goFwd}><Icon name="fwd" /></button>
    <div className="crumb"><b>{crumb}</b>{sub && <><span className="sep">›</span><span>{sub}</span></>}</div>
    <label className="search" title={`搜索书名、作者、标签（${MOD}K 打开命令面板）`}>
      <Icon name="search" />
      <input placeholder="搜索书名、作者、丛书、标签…" autoComplete="off" spellCheck={false} value={query}
        onChange={e => { set({ query: e.target.value }); if (get().route.name !== 'library') nav('library', { filter: 'all' }) }}
        onKeyDown={e => { if (e.key === 'Escape') { query ? set({ query: '' }) : e.target.blur() } }} />
      <kbd>{MOD}K</kbd>
    </label>
    <div className="tb-btns">
      <button className="icon-btn" title={`导入 ${MOD}O`} onClick={() => openOverlay('import')}><Icon name="import" /></button>
      <button className="icon-btn" title="切换深浅色" onClick={() => set({ theme: dark ? 'light' : 'dark' })}><Icon name={dark ? 'sun' : 'moon'} /></button>
      {hasInsp && <button className={'icon-btn' + (inspector ? ' on' : '')} title={`切换检查器 ${MOD}⌥I`} onClick={() => set(s => ({ inspector: !s.inspector }))}><Icon name="insp" /></button>}
    </div>
  </header>
}
const shelfName = k => [...shelves, ...smartShelves].find(s => s.id === k)?.name

function Sidebar({ route }) {
  const total = useStore(s => s.libTotal)
  const on = (name, params) => route.name === name && Object.entries(params).every(([k, v]) => route.params[k] === v)
  const Item = ({ icon, label, name, params = {}, n, badge, dot, match = params }) =>
    <div className={'nav' + (on(name, match) ? ' on' : '')}
      onClick={() => nav(name, params)}>
      <Icon name={icon} /><span>{label}</span>
      {dot && <i style={{ width: 6, height: 6, borderRadius: 3, background: '#3FA34D', marginLeft: 4 }} />}
      {n != null && <span className="n">{n.toLocaleString()}</span>}{badge && <span className="badge">{badge}</span>}
    </div>
  return <nav className="side">
    <LibSwitcher />
    <Item icon="home" label="首页" name="home" />
    <Item icon="lib" label="书库" name="library" params={{ filter: 'all' }} n={total} />
    <Item icon="inbox" label="待整理" name="library" params={{ filter: 'inbox' }} badge={12} />
    <Item icon="note" label="笔记" name="notes" />
    <h6>阅读</h6>
    <Item icon="read" label="在读" name="library" params={{ filter: 'reading' }} />
    <Item icon="want" label="想读" name="library" params={{ filter: 'want' }} />
    <Item icon="done" label="读完" name="library" params={{ filter: 'done' }} />
    <h6>浏览</h6>
    <Item icon="user" label="作者" name="library" params={{ filter: 'authors' }} />
    <Item icon="series" label="丛书" name="library" params={{ filter: 'series' }} />
    <Item icon="tag" label="标签" name="library" params={{ filter: 'tags' }} />
    <h6>书单</h6>
    {shelves.map(s => <Item key={s.id} icon="list" label={s.name} name="library" params={{ filter: s.id }} n={s.n} />)}
    <h6>智能书架</h6>
    {smartShelves.map(s => <Item key={s.id} icon="smart" label={s.name} name="library" params={{ filter: s.id }} />)}
    <h6>设备</h6>
    {devices.map(d => <Item key={d.id} icon={d.kind === 'email' ? 'mail' : 'dev'} label={d.name} name="devices" params={{ id: d.id }} dot={d.connected && d.kind === 'usb'} />)}
    <div style={{ height: 12 }} />
    <Item icon="gear" label="设置" name="settings" params={{ tab: 'general' }} match={{}} />
  </nav>
}

function LibSwitcher() {
  const lib = useStore(s => s.lib)
  return <button className="lib-sw" title="切换书库" onClick={e => openLibMenu(e.currentTarget)}>
    <span className="ic"><Icon name={lib?.kind === 'folder' ? 'folder' : 'lib'} /></span>
    <span className="tx"><b>{lib?.name || '书库'}</b><small>{lib ? `${KIND[lib.kind]} · 只读` : '加载中…'}</small></span>
    <svg className="chev" viewBox="0 0 16 16" width="12" height="12" fill="none" stroke="currentColor" strokeWidth="1.6"><path d="m5 6.5 3 3 3-3" /></svg>
  </button>
}

function StatusBar() {
  const total = useStore(s => s.libTotal), sel = useStore(s => s.selection.length), status = useStore(s => s.status)
  return <footer className="status">
    <span>{total != null ? `${total.toLocaleString()} 本书` : '加载中…'}{sel > 1 ? ` · 已选 ${sel}` : ''}</span>
    <span>{status}</span>
    <span className="sp" />
    <LibLabel />
    <span>· ▣ Kindle Paperwhite 已连接</span>
  </footer>
}

function LibLabel() {
  const lib = useStore(s => s.lib)
  return <span title={lib?.path}>{lib ? `${lib.name} · ${KIND[lib.kind]} · 只读` : 'Calibre 书库 · 只读'}</span>
}
