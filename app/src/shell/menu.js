// Native application menu (macOS menu bar), built from the command registry (commands.js).
// The front end owns the labels: the spec is rebuilt whenever the language, the library list or the state
// it shows changes, and sent to Rust (src-tauri/src/menu.rs): structure changes → menu_set (full rebuild),
// enabled / checked / "Undo <what>" changes → menu_state (per item). Clicks come back as the `menu` event.
// Shortcuts: with the menu installed, its accelerators belong to the menu and App.jsx's keydown handler
// skips them (menuOwnsKey); on Windows/Linux there is no native menu (menu_set → false) and nothing changes.
import { invoke } from '@tauri-apps/api/core'
import { listen } from '@tauri-apps/api/event'
import { get, set, subscribe } from '../store.js'
import { getCommands } from '../commands.js'
import { t } from '../i18n.js'
import { isTauri, openExternal } from '../api.js'
import { switchLib, KIND } from './libraries.js'
import { undoLast, redoLast, onHistory } from '../screens/library/edit.js'
import { accelsOf, keyOwner, undoTarget, isEditable, splitSpec, diffState } from './menuModel.js'

const SITE = 'https://github.com/williamwa/bookshelf'
const ISSUES = SITE + '/issues/new'
const DYN_LABELS = new Set(['edit.undo', 'edit.redo'])

// Book commands act on the library selection: not from the reader / onboarding or under a dialog
// (the same places ⌘-shortcuts were refused in commands.js handleKey).
const free = s => !s.overlay && s.route?.name !== 'reader' && s.route?.name !== 'onboarding'
const isDark = () => document.documentElement.dataset.theme === 'dark'
const focusEditable = () => isEditable(document.activeElement)

function canRun(c, s) {
  if (c.id.startsWith('book.') && !free(s)) return false
  try { return !c.when || !!c.when(s) } catch { return false }
}

/** Menu spec for the current state and language (see menu.rs `Node`). */
export function buildSpec(s = get()) {
  const C = Object.fromEntries(getCommands().map(c => [c.id, c]))
  const item = (id, o = {}) => {
    const c = C[id]
    return { id, label: o.label ?? c.title, accel: c.accel, enabled: o.enabled ?? canRun(c, s), ...(o.checked != null && { checked: o.checked }) }
  }
  const sep = { sep: true }
  const native = (n, label) => ({ native: n, label })
  // Undo/Redo stay enabled: with focus in a text field they are the field's own undo.
  const ed = focusEditable()
  const libs = (s.libs || []).map(l => ({ id: 'lib.switch.' + l.id, label: `${l.name} · ${KIND[l.kind]}`, checked: l.id === s.lib?.id }))
  return [
    { label: 'Bookshelf', role: 'app', items: [
      native('about', t('关于 Bookshelf')), sep,
      item('go.settings', { label: t('设置…'), enabled: true }), sep,
      native('services', t('服务|menu')), sep,
      native('hide', t('隐藏 Bookshelf')), native('hide_others', t('隐藏其他')), native('show_all', t('全部显示')), sep,
      native('quit', t('退出 Bookshelf')),
    ] },
    { label: t('文件|menu'), items: [
      item('lib.import'), sep,
      item('lib.new'), item('lib.add', { label: t('添加书库…') }),
      ...(libs.length ? [{ label: t('切换书库'), items: libs }] : []),
      item('lib.manage'), sep,
      item('lib.export'), sep,
      native('close_window', t('关闭窗口')),
    ] },
    { label: t('编辑'), items: [
      item('edit.undo', { enabled: true, label: ed ? t('撤销') : undefined }),
      item('edit.redo', { enabled: true, label: ed ? t('重做') : undefined }), sep,
      native('cut', t('剪切')), native('copy', t('拷贝')), native('paste', t('粘贴')), native('select_all', t('全选')),
    ] },
    { label: t('视图'), items: [
      item('view.sidebar'), item('view.inspector'), sep,
      item('view.wall', { label: t('封面墙'), checked: s.view !== 'list' }),
      item('view.list', { label: t('列表'), checked: s.view === 'list' }), sep,
      item('view.bigger'), item('view.smaller'), sep,
      { id: 'view.dark', label: t('深色模式'), checked: isDark() }, sep,
      item('help.palette'), sep,
      native('fullscreen', t('进入全屏幕')),
    ] },
    { label: t('书籍|one'), items: [
      item('book.read'), item('book.page'), item('book.edit'), sep,
      item('book.send'), item('book.kindle'), item('book.convert'), sep,
      item('book.trash'),
    ] },
    { label: t('窗口'), role: 'window', items: [
      native('minimize', t('最小化')), native('zoom', t('缩放')), sep,
      native('bring_all_to_front', t('前置全部窗口')),
    ] },
    { label: t('帮助'), role: 'help', items: [
      item('help.shortcuts'), sep,
      { id: 'help.website', label: t('Bookshelf 网站') },
      { id: 'help.issue', label: t('报告问题…') },
    ] },
  ]
}

/** Edit ▸ Undo / Redo and ⌘Z / ⇧⌘Z on macOS. */
export function undoRedo(redo) {
  const s = get()
  const to = undoTarget({ editable: focusEditable(), route: s.route?.name, overlay: s.overlay, own: s.lib?.kind === 'bookshelf' })
  if (to === 'native') document.execCommand(redo ? 'redo' : 'undo')
  else if (to === 'library') redo ? redoLast() : undoLast()
}

function run(id) {
  const s = get()
  if (id === 'edit.undo' || id === 'edit.redo') return undoRedo(id === 'edit.redo')
  if (id === 'view.dark') return set({ theme: isDark() ? 'light' : 'dark' })
  if (id === 'help.website') return openExternal(SITE).catch(e => console.warn('menu', e))
  if (id === 'help.issue') return openExternal(ISSUES).catch(e => console.warn('menu', e))
  if (id.startsWith('lib.switch.')) {
    const l = (s.libs || []).find(x => 'lib.switch.' + x.id === id)
    return l && switchLib(l.id)
  }
  const c = getCommands().find(x => x.id === id)
  if (!c || !canRun(c, s)) return
  try { c.run() } catch (e) { console.warn('menu', id, e) }
}

// ---- sync with Rust ----
let accels = new Set()      // accelerators of the installed native menu (empty: none / not macOS)
let applied = null          // { struct, state } last sent
let queued = false, chain = Promise.resolve(), started = false, off = false

/** True when this keydown belongs to the native menu (App.jsx then leaves it alone). */
export const menuOwnsKey = e => keyOwner(e, accels) === 'menu'

function sync() {
  if (queued || off) return
  queued = true
  queueMicrotask(() => {
    queued = false
    chain = chain.then(push, push)
  })
}
async function push() {
  let spec
  try { spec = buildSpec() } catch (e) { console.warn('menu spec', e); return }
  const next = splitSpec(spec, DYN_LABELS)
  try {
    if (!applied || applied.struct !== next.struct) {
      // false: no native menu on this platform (Windows/Linux) → stop syncing, web handlers keep every key
      if (!await invoke('menu_set', { spec })) { off = true; accels = new Set(); return }
      accels = accelsOf(spec)
    } else {
      const patch = diffState(applied.state, next.state)
      if (patch.length) await invoke('menu_state', { patch })
    }
    applied = { struct: next.struct, state: next.state }
  } catch (e) { console.warn('menu', e); applied = null; accels = new Set() }
}

/** Install the native menu and keep it in sync. Idempotent (the shell remounts on language change). */
export function initMenu() {
  if (!isTauri || started) return
  started = true
  listen('menu', e => {
    const id = String(e.payload)
    run(id)
    // check items flip themselves when clicked: re-send their real state
    if (applied?.state?.[id] && 'checked' in applied.state[id]) applied.state[id] = { ...applied.state[id], checked: undefined }
    sync()
  })
  subscribe(sync)
  onHistory(sync)
  addEventListener('focusin', sync); addEventListener('focusout', sync)
  matchMedia('(prefers-color-scheme: dark)').addEventListener('change', sync)
  sync()
}
