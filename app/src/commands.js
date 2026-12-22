// Command registry (palette ">" commands + shortcuts + context menus). Owned by W4.
// getCommands(): [{id, title, group, keys?, icon?, run(), when?(state)}] — built per call so titles follow the UI language.
// `keys` is display-only (shown in palette / shortcut sheet); actual bindings live in App.jsx + handleKey below.
// `accel` (Tauri accelerator) is the shortcut shown in the native macOS menu (shell/menu.js); with that menu
// installed the menu owns those keys and the keydown handlers skip them (shell/menuModel.js keyOwner).
import { get, set, nav, goBack, goFwd, openOverlay, closeOverlay } from './store.js'
import { toast, wip, MOD } from './ui/kit.jsx'
import { getDevices, sendSelected } from './screens/devices/devices.js'
import { switchLib, addLib, createLib, KIND } from './shell/libraries.js'
import { listMenu } from './screens/library/shelves.js'
import { t, tn } from './i18n.js'
import { openKindle, openConvert } from './screens/send/send.js'
import { startEdit, trashBooks, undoLast, redoLast, peekHistory, describe } from './screens/library/edit.js'

const M = MOD // '⌘' on mac, 'Ctrl+' elsewhere
const sel = s => (s && Array.isArray(s.selection) ? s.selection : [])
const hasSel = s => sel(s).length > 0
const oneSel = s => sel(s).length === 1
const selN = () => sel(get()).length
const firstSel = () => sel(get())[0]
const defaultDevice = () => getDevices().find(d => d.connected) || getDevices()[0]

function openBookPage() {
  const id = firstSel(); if (id == null) return
  nav('book', { id })
}
function readSelected() {
  const id = firstSel(); if (id == null) return
  nav('reader', { id })
}
function markDone() {
  const n = selN(); if (!n) return
  toast(tn('已将 {n} 本标为读完（演示）', n), { icon: 'done', undo: () => {} })
}
function trashSelected() {
  if (!selN()) return
  trashBooks(sel(get()))
}
const own = s => s?.lib?.kind === 'bookshelf'

/** All commands, with titles/groups in the current UI language. */
export function getCommands() {
  const G = { nav: t('导航'), view: t('视图'), book: t('书籍|one'), lib: t('书库'), help: t('帮助') }
  return [
    // ---- 导航 ----
    { id: 'go.home', title: t('前往 首页'), group: G.nav, icon: 'home', run: () => nav('home') },
    { id: 'go.library', title: t('前往 书库'), group: G.nav, icon: 'lib', run: () => nav('library', { filter: 'all' }) },
    { id: 'go.inbox', title: t('前往 待整理'), group: G.nav, icon: 'inbox', run: () => nav('library', { filter: 'inbox' }) },
    { id: 'go.reading', title: t('前往 在读'), group: G.nav, icon: 'read', run: () => nav('library', { filter: 'reading' }) },
    { id: 'go.notes', title: t('前往 笔记'), group: G.nav, icon: 'note', run: () => nav('notes') },
    { id: 'go.devices', title: t('前往 设备'), group: G.nav, icon: 'dev', run: () => nav('devices', { id: defaultDevice()?.id }) },
    { id: 'go.settings', title: t('打开 设置'), group: G.nav, icon: 'gear', keys: M + ',', accel: 'CmdOrCtrl+,', run: () => nav('settings', { tab: 'general' }) },
    { id: 'go.back', title: t('后退'), group: G.nav, icon: 'back', keys: M + '[', when: s => s.back?.length > 0, run: goBack },
    { id: 'go.fwd', title: t('前进'), group: G.nav, icon: 'fwd', keys: M + ']', when: s => s.fwd?.length > 0, run: goFwd },

    // ---- 视图 ----
    { id: 'view.wall', title: t('切换到封面墙'), group: G.view, icon: 'grid', keys: M + '1', accel: 'CmdOrCtrl+1', run: () => { set({ view: 'wall' }); if (get().route.name !== 'library') nav('library', { filter: 'all' }) } },
    { id: 'view.list', title: t('切换到列表视图'), group: G.view, icon: 'list', keys: M + '2', accel: 'CmdOrCtrl+2', run: () => { set({ view: 'list' }); if (get().route.name !== 'library') nav('library', { filter: 'all' }) } },
    { id: 'view.sidebar', title: t('切换侧栏'), group: G.view, icon: 'side', keys: M + '⌥S', accel: 'CmdOrCtrl+Alt+S', run: () => set(s => ({ sidebar: !s.sidebar })) },
    { id: 'view.inspector', title: t('切换检查器'), group: G.view, icon: 'insp', keys: M + '⌥I', accel: 'CmdOrCtrl+Alt+I', run: () => set(s => ({ inspector: !s.inspector })) },
    { id: 'theme.dark', title: t('外观：深色'), group: G.view, icon: 'moon', when: s => s.theme !== 'dark', run: () => set({ theme: 'dark' }) },
    { id: 'theme.light', title: t('外观：浅色'), group: G.view, icon: 'sun', when: s => s.theme !== 'light', run: () => set({ theme: 'light' }) },
    { id: 'theme.system', title: t('外观：跟随系统'), group: G.view, icon: 'sun', when: s => s.theme !== 'system', run: () => set({ theme: 'system' }) },
    { id: 'view.bigger', title: t('放大封面'), group: G.view, icon: 'grid', when: s => (s.coverSize ?? 2) < 4, run: () => set(s => ({ coverSize: Math.min(4, (s.coverSize ?? 2) + 1) })) },
    { id: 'view.smaller', title: t('缩小封面'), group: G.view, icon: 'grid', when: s => (s.coverSize ?? 2) > 0, run: () => set(s => ({ coverSize: Math.max(0, (s.coverSize ?? 2) - 1) })) },

    // ---- 书籍（作用于选择） ----
    { id: 'book.read', title: t('阅读'), group: G.book, icon: 'book', keys: '↵', when: oneSel, run: readSelected },
    { id: 'book.page', title: t('打开书籍页'), group: G.book, icon: 'insp', keys: M + 'I', accel: 'CmdOrCtrl+I', when: oneSel, run: openBookPage },
    { id: 'book.send', title: t('发送到设备'), group: G.book, icon: 'dev', keys: M + '⇧D', accel: 'CmdOrCtrl+Shift+D', when: hasSel, run: sendSelected },
    { id: 'book.convert', title: t('转换格式…'), group: G.book, icon: 'sync', when: hasSel, run: () => openConvert() },
    { id: 'book.kindle', title: t('发送到 Kindle…'), group: G.book, icon: 'mail', when: hasSel, run: () => selN() && openKindle() },
    { id: 'book.edit', title: t('编辑元数据'), group: G.book, icon: 'edit', keys: M + 'E', accel: 'CmdOrCtrl+E', when: hasSel, run: () => startEdit() },
    { id: 'book.fetch', title: t('补全元数据（联网）'), group: G.book, icon: 'sparkle', when: hasSel, run: () => wip(t('联网补全元数据')) },
    { id: 'book.done', title: t('标为读完'), group: G.book, icon: 'done', keys: M + '⇧R', when: hasSel, run: markDone },
    { id: 'book.shelf', title: t('加入书单…'), group: G.book, icon: 'list', keys: M + 'L', when: hasSel, run: () => listMenu(get().selection) },
    { id: 'book.reveal', title: t('在访达中显示'), group: G.book, icon: 'folder', when: oneSel, run: () => wip(t('在访达中显示')) },
    { id: 'book.trash', title: t('移到废纸篓'), group: G.book, icon: 'trash', keys: '⌫', when: s => hasSel(s) && own(s), run: trashSelected },

    // ---- 书库 ----
    { id: 'edit.undo', title: peekHistory()?.undo ? t('撤销：{what}', { what: describe(peekHistory().undo) }) : t('撤销'), group: G.lib, icon: 'back', keys: M + 'Z', accel: 'CmdOrCtrl+Z', when: own, run: undoLast },
    { id: 'edit.redo', title: peekHistory()?.redo ? t('重做：{what}', { what: describe(peekHistory().redo) }) : t('重做'), group: G.lib, icon: 'sync', keys: M + '⇧Z', accel: 'CmdOrCtrl+Shift+Z', when: own, run: redoLast },
    { id: 'lib.trash', title: t('前往 废纸篓'), group: G.lib, icon: 'trash', when: own, run: () => nav('library', { filter: 'trash' }) },
    { id: 'lib.import', title: t('导入书籍…'), group: G.lib, icon: 'import', keys: M + 'O', accel: 'CmdOrCtrl+O', run: () => openOverlay('import') },
    { id: 'lib.export', title: t('导出全部笔记…'), group: G.lib, icon: 'export', run: () => openOverlay('export', { scope: 'all' }) },
    { id: 'lib.smart', title: t('保存当前搜索为智能书架'), group: G.lib, icon: 'smart', when: s => !!s.query, run: () => openOverlay('shelf', { kind: 'smart', query: get().query.trim() }) },
    { id: 'lib.new', title: t('新建 Bookshelf 书库…'), group: G.lib, icon: 'plus', run: () => createLib() },
    { id: 'lib.add', title: t('添加书库（Calibre 书库或电子书文件夹）…'), group: G.lib, icon: 'plus', run: () => addLib() },
    { id: 'lib.manage', title: t('管理书库…'), group: G.lib, icon: 'gear', run: () => nav('settings', { tab: 'library' }) },
    { id: 'lib.migrate', title: t('重新运行迁移向导…'), group: G.lib, icon: 'sync', run: () => nav('onboarding') },

    // ---- 帮助 ----
    { id: 'help.shortcuts', title: t('显示快捷键'), group: G.help, icon: 'keyboard', keys: M + '/', accel: 'CmdOrCtrl+/', run: () => openOverlay('shortcuts') },
    { id: 'help.palette', title: t('命令面板'), group: G.help, icon: 'search', keys: M + 'K', accel: 'CmdOrCtrl+K', run: () => get().overlay?.name === 'palette' ? closeOverlay() : openOverlay('palette') },
  ]
}

/** Commands available in the current state. */
export function availableCommands(state = get()) {
  // one "switch to…" command per other registered library
  const libs = (state.libs || []).filter(l => l.id !== state.lib?.id).map(l => ({
    id: 'lib.switch.' + l.id, title: t('切换书库：{name}（{kind}）', { name: l.name, kind: KIND[l.kind] }), group: t('书库'), icon: l.kind === 'folder' ? 'folder' : 'lib', run: () => switchLib(l.id),
  }))
  return [...getCommands(), ...libs].filter(c => { try { return !c.when || c.when(state) } catch { return false } })
}
/** Run a command by id (used by context menus / other screens). */
export function runCommand(id) {
  const c = availableCommands().find(x => x.id === id) || getCommands().find(x => x.id === id)
  if (!c) return false
  try { c.run() } catch (e) { console.warn('command', id, e) }
  return true
}

function inEditable(el) {
  if (!el || !el.tagName) return false
  return el.isContentEditable || /^(INPUT|TEXTAREA|SELECT)$/.test(el.tagName)
}

/** Global key handler called by App before its built-in shortcuts. Return true if handled. */
export function handleKey(e) {
  try {
    const s = get()
    const mod = e.metaKey || e.ctrlKey
    if (!mod) return false            // single-key shortcuts belong to screens (library / reader)
    const route = s.route?.name
    if (route === 'reader' || route === 'onboarding') {
      // only the palette-with-commands shortcut is global inside full-window screens
      if (e.shiftKey && e.code === 'KeyP') { e.preventDefault(); openOverlay('palette', { prefix: '>' }); return true }
      return false
    }
    const k = (e.key || '').toLowerCase()
    // ⌘⇧P → palette in command mode (VS Code habit)
    if (e.shiftKey && e.code === 'KeyP') { e.preventDefault(); openOverlay('palette', { prefix: '>' }); return true }
    if (s.overlay) return false         // let overlays own the keyboard
    // ⌘I → book page (⌘⌥I is the inspector, handled by App)
    if (k === 'i' && !e.altKey && !e.shiftKey && oneSel(s)) { e.preventDefault(); openBookPage(); return true }
    if (e.shiftKey && !e.altKey && e.code === 'KeyR' && hasSel(s)) { e.preventDefault(); markDone(); return true }
    if (e.shiftKey && !e.altKey && e.code === 'KeyD' && hasSel(s)) { e.preventDefault(); sendSelected(); return true }
    if (k === 'l' && !e.shiftKey && !e.altKey && hasSel(s) && !inEditable(e.target)) { e.preventDefault(); listMenu(get().selection); return true }
    if (k === 'e' && !e.shiftKey && !e.altKey && hasSel(s) && !inEditable(e.target)) { e.preventDefault(); startEdit(); return true }
    // ⌘Z / ⇧⌘Z: library undo/redo (text fields keep their own undo)
    if (k === 'z' && !e.altKey && own(s) && !inEditable(e.target)) { e.preventDefault(); e.shiftKey ? redoLast() : undoLast(); return true }
  } catch (err) { console.warn('handleKey', err) }
  return false
}
