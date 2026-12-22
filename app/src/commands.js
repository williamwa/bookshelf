// Command registry (palette ">" commands + shortcuts + context menus). Owned by W4.
// commands: [{id, title, group, keys?, icon?, run(), when?(state)}]
// `keys` is display-only (shown in palette / shortcut sheet); actual bindings live in App.jsx + handleKey below.
import { get, set, nav, goBack, goFwd, openOverlay } from './store.js'
import { toast, wip, MOD } from './ui/kit.jsx'
import { devices } from './mock.js'
import { switchLib, addLib, KIND } from './shell/libraries.js'

const M = MOD // '⌘' on mac, 'Ctrl+' elsewhere
const sel = s => (s && Array.isArray(s.selection) ? s.selection : [])
const hasSel = s => sel(s).length > 0
const oneSel = s => sel(s).length === 1
const selN = () => sel(get()).length
const firstSel = () => sel(get())[0]
const defaultDevice = () => devices.find(d => d.connected) || devices[0]

function openBookPage() {
  const id = firstSel(); if (id == null) return
  nav('book', { id })
}
function readSelected() {
  const id = firstSel(); if (id == null) return
  nav('reader', { id })
}
function sendSelected() {
  const n = selN(); const d = defaultDevice()
  if (!n) return
  toast(`已将 ${n} 本书加入发送队列 → ${d ? d.name : '默认设备'}（演示）`, { icon: 'dev' })
}
function markDone() {
  const n = selN(); if (!n) return
  toast(`已将 ${n} 本标为读完（演示）`, { icon: 'done', undo: () => {} })
}
function trashSelected() {
  const n = selN(); if (!n) return
  wip('移到回收站')
}

export const commands = [
  // ---- 导航 ----
  { id: 'go.home', title: '前往 首页', group: '导航', icon: 'home', run: () => nav('home') },
  { id: 'go.library', title: '前往 书库', group: '导航', icon: 'lib', run: () => nav('library', { filter: 'all' }) },
  { id: 'go.inbox', title: '前往 待整理', group: '导航', icon: 'inbox', run: () => nav('library', { filter: 'inbox' }) },
  { id: 'go.reading', title: '前往 在读', group: '导航', icon: 'read', run: () => nav('library', { filter: 'reading' }) },
  { id: 'go.notes', title: '前往 笔记', group: '导航', icon: 'note', run: () => nav('notes') },
  { id: 'go.devices', title: '前往 设备', group: '导航', icon: 'dev', run: () => nav('devices', { id: defaultDevice()?.id }) },
  { id: 'go.settings', title: '打开 设置', group: '导航', icon: 'gear', keys: M + ',', run: () => nav('settings', { tab: 'general' }) },
  { id: 'go.back', title: '后退', group: '导航', icon: 'back', keys: M + '[', when: s => s.back?.length > 0, run: goBack },
  { id: 'go.fwd', title: '前进', group: '导航', icon: 'fwd', keys: M + ']', when: s => s.fwd?.length > 0, run: goFwd },

  // ---- 视图 ----
  { id: 'view.wall', title: '切换到封面墙', group: '视图', icon: 'grid', keys: M + '1', run: () => { set({ view: 'wall' }); if (get().route.name !== 'library') nav('library', { filter: 'all' }) } },
  { id: 'view.list', title: '切换到列表视图', group: '视图', icon: 'list', keys: M + '2', run: () => { set({ view: 'list' }); if (get().route.name !== 'library') nav('library', { filter: 'all' }) } },
  { id: 'view.sidebar', title: '切换侧栏', group: '视图', icon: 'side', keys: M + '⌥S', run: () => set(s => ({ sidebar: !s.sidebar })) },
  { id: 'view.inspector', title: '切换检查器', group: '视图', icon: 'insp', keys: M + '⌥I', run: () => set(s => ({ inspector: !s.inspector })) },
  { id: 'theme.dark', title: '外观：深色', group: '视图', icon: 'moon', when: s => s.theme !== 'dark', run: () => set({ theme: 'dark' }) },
  { id: 'theme.light', title: '外观：浅色', group: '视图', icon: 'sun', when: s => s.theme !== 'light', run: () => set({ theme: 'light' }) },
  { id: 'theme.system', title: '外观：跟随系统', group: '视图', icon: 'sun', when: s => s.theme !== 'system', run: () => set({ theme: 'system' }) },
  { id: 'view.bigger', title: '放大封面', group: '视图', icon: 'grid', when: s => (s.coverSize ?? 2) < 4, run: () => set(s => ({ coverSize: Math.min(4, (s.coverSize ?? 2) + 1) })) },
  { id: 'view.smaller', title: '缩小封面', group: '视图', icon: 'grid', when: s => (s.coverSize ?? 2) > 0, run: () => set(s => ({ coverSize: Math.max(0, (s.coverSize ?? 2) - 1) })) },

  // ---- 书籍（作用于选择） ----
  { id: 'book.read', title: '阅读', group: '书籍', icon: 'book', keys: '↵', when: oneSel, run: readSelected },
  { id: 'book.page', title: '打开书籍页', group: '书籍', icon: 'insp', keys: M + 'I', when: oneSel, run: openBookPage },
  { id: 'book.send', title: '发送到 Kindle', group: '书籍', icon: 'dev', keys: M + '⇧D', when: hasSel, run: sendSelected },
  { id: 'book.convert', title: '转换格式…', group: '书籍', icon: 'sync', when: hasSel, run: () => wip('格式转换') },
  { id: 'book.edit', title: '编辑元数据', group: '书籍', icon: 'edit', keys: M + 'E', when: hasSel, run: () => wip(selN() > 1 ? '批量编辑' : '编辑元数据') },
  { id: 'book.fetch', title: '补全元数据（联网）', group: '书籍', icon: 'sparkle', when: hasSel, run: () => wip('联网补全元数据') },
  { id: 'book.done', title: '标为读完', group: '书籍', icon: 'done', keys: M + '⇧R', when: hasSel, run: markDone },
  { id: 'book.shelf', title: '加入书单…', group: '书籍', icon: 'list', keys: M + 'L', when: hasSel, run: () => wip('加入书单') },
  { id: 'book.reveal', title: '在访达中显示', group: '书籍', icon: 'folder', when: oneSel, run: () => wip('在访达中显示') },
  { id: 'book.trash', title: '移到回收站', group: '书籍', icon: 'trash', keys: '⌫', when: hasSel, run: trashSelected },

  // ---- 书库 ----
  { id: 'lib.import', title: '导入书籍…', group: '书库', icon: 'import', keys: M + 'O', run: () => openOverlay('import') },
  { id: 'lib.export', title: '导出全部笔记…', group: '书库', icon: 'export', run: () => openOverlay('export', { scope: 'all' }) },
  { id: 'lib.smart', title: '保存当前搜索为智能书架', group: '书库', icon: 'smart', when: s => !!s.query, run: () => wip('智能书架') },
  { id: 'lib.add', title: '添加书库（Calibre 书库或电子书文件夹）…', group: '书库', icon: 'plus', run: () => addLib() },
  { id: 'lib.manage', title: '管理书库…', group: '书库', icon: 'gear', run: () => nav('settings', { tab: 'library' }) },
  { id: 'lib.migrate', title: '重新运行迁移向导…', group: '书库', icon: 'sync', run: () => nav('onboarding') },

  // ---- 帮助 ----
  { id: 'help.shortcuts', title: '显示快捷键', group: '帮助', icon: 'keyboard', keys: M + '/', run: () => openOverlay('shortcuts') },
  { id: 'help.palette', title: '命令面板', group: '帮助', icon: 'search', keys: M + 'K', run: () => openOverlay('palette') },
]

/** Commands available in the current state. */
export function availableCommands(state = get()) {
  // one "切换到…" command per other registered library
  const libs = (state.libs || []).filter(l => l.id !== state.lib?.id).map(l => ({
    id: 'lib.switch.' + l.id, title: `切换书库：${l.name}（${KIND[l.kind]}）`, group: '书库', icon: l.kind === 'folder' ? 'folder' : 'lib', run: () => switchLib(l.id),
  }))
  return [...commands, ...libs].filter(c => { try { return !c.when || c.when(state) } catch { return false } })
}
/** Run a command by id (used by context menus / other screens). */
export function runCommand(id) {
  const c = availableCommands().find(x => x.id === id) || commands.find(x => x.id === id)
  if (!c) return false
  try { c.run() } catch (e) { console.warn('command', id, e) }
  return true
}

function inEditable(t) {
  if (!t || !t.tagName) return false
  return t.isContentEditable || /^(INPUT|TEXTAREA|SELECT)$/.test(t.tagName)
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
    if (k === 'l' && !e.shiftKey && !e.altKey && hasSel(s) && !inEditable(e.target)) { e.preventDefault(); wip('加入书单'); return true }
    if (k === 'e' && !e.shiftKey && !e.altKey && hasSel(s) && !inEditable(e.target)) { e.preventDefault(); wip(selN() > 1 ? '批量编辑' : '编辑元数据'); return true }
  } catch (err) { console.warn('handleKey', err) }
  return false
}
