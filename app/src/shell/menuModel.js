// Pure helpers for the native app menu (shell/menu.js): accelerator matching, undo routing, spec diffing.
// No DOM / store imports, so `node scripts/menu-test.mjs` can test them.

// Tauri accelerator ("CmdOrCtrl+Shift+Z") → canonical combo ("Meta+Shift+Z" on mac, "Ctrl+Shift+Z" elsewhere).
const MOD_ORDER = ['Ctrl', 'Alt', 'Shift', 'Meta']
const MOD_ALIAS = {
  CMDORCTRL: m => m ? 'Meta' : 'Ctrl', COMMANDORCONTROL: m => m ? 'Meta' : 'Ctrl', COMMANDORCTRL: m => m ? 'Meta' : 'Ctrl', CMDORCONTROL: m => m ? 'Meta' : 'Ctrl',
  CMD: () => 'Meta', COMMAND: () => 'Meta', SUPER: () => 'Meta', META: () => 'Meta',
  CTRL: () => 'Ctrl', CONTROL: () => 'Ctrl', ALT: () => 'Alt', OPTION: () => 'Alt', SHIFT: () => 'Shift',
}
const KEY_ALIAS = { COMMA: ',', PERIOD: '.', SLASH: '/', BACKSLASH: '\\', BRACKETLEFT: '[', BRACKETRIGHT: ']', MINUS: '-', EQUAL: '=', SEMICOLON: ';', QUOTE: "'", BACKQUOTE: '`', PLUS: '=' }
const canon = (mods, key) => [...MOD_ORDER.filter(m => mods.has(m)), key].join('+')

export function normAccel(accel, mac = true) {
  if (!accel) return null
  const parts = accel.split('+').map(s => s.trim()).filter(Boolean)
  if (!parts.length) return null
  const mods = new Set()
  for (const p of parts.slice(0, -1)) {
    const f = MOD_ALIAS[p.toUpperCase()]
    if (!f) return null
    mods.add(f(mac))
  }
  let key = parts[parts.length - 1].toUpperCase()
  key = KEY_ALIAS[key] || key.replace(/^KEY(?=[A-Z]$)/, '').replace(/^DIGIT(?=\d$)/, '')
  return canon(mods, key)
}

// e.code → key name, for keys whose e.key changes with ⌥ / ⇧ on a Mac ("ß" for ⌥S, "!" for ⇧1).
const CODE_KEY = { Comma: ',', Period: '.', Slash: '/', Backslash: '\\', BracketLeft: '[', BracketRight: ']', Minus: '-', Equal: '=', Semicolon: ';', Quote: "'", Backquote: '`' }
const codeKey = c => /^Key[A-Z]$/.test(c) ? c.slice(3) : /^Digit\d$/.test(c) ? c.slice(5) : CODE_KEY[c] || null

/** KeyboardEvent (or {key, code, metaKey, ctrlKey, altKey, shiftKey}) → canonical combo, or null for a bare modifier. */
export function comboOf(e) {
  if (/^(Meta|Control|Alt|Shift|OS)$/.test(e.key || '')) return null
  const mods = new Set()
  if (e.ctrlKey) mods.add('Ctrl')
  if (e.altKey) mods.add('Alt')
  if (e.shiftKey) mods.add('Shift')
  if (e.metaKey) mods.add('Meta')
  // Like AppKit's key equivalents: the typed character for plain/⌘ letters (follows the keyboard layout),
  // the physical key when ⌥ or ⇧ turned it into something else.
  const k = e.key || ''
  const key = /^[a-z0-9]$/i.test(k) ? k.toUpperCase() : (codeKey(e.code) || (k.length === 1 ? k.toUpperCase() : k.toUpperCase()))
  return canon(mods, key)
}

/** Every accelerator in a menu spec, as canonical combos. */
export function accelsOf(spec, mac = true) {
  const out = new Set()
  const walk = ns => { for (const n of ns || []) { if (n.items) walk(n.items); else if (n.accel) { const c = normAccel(n.accel, mac); if (c) out.add(c) } } }
  walk(spec)
  return out
}

/**
 * Who handles this keydown. With a native menu installed (macOS), every accelerator shown in the menu
 * belongs to the menu: the web handlers must leave the event alone (no preventDefault), WebKit then hands
 * it to NSMenu, and the item runs exactly once — also when it is disabled (then nothing runs, like any
 * Mac app). Everything else, and every key on Windows/Linux, stays with the web keydown handlers.
 */
export const keyOwner = (e, accels) => (accels && accels.size && accels.has(comboOf(e)) ? 'menu' : 'web')

/**
 * Edit ▸ Undo / Redo (menu item or ⌘Z): text field focused → the field's own undo (execCommand);
 * otherwise library undo — the same rules ⌘Z had in commands.js: only on a Shelfmere library,
 * not under an overlay, not in the reader / onboarding.
 */
export function undoTarget({ editable, route, overlay, own }) {
  if (editable) return 'native'
  if (overlay || route === 'reader' || route === 'onboarding') return 'none'
  return own ? 'library' : 'none'
}

export function isEditable(el) {
  if (!el || !el.tagName) return false
  if (el.isContentEditable) return true
  if (el.tagName === 'TEXTAREA') return !el.readOnly && !el.disabled
  if (el.tagName !== 'INPUT') return false
  return !el.readOnly && !el.disabled && !/^(button|checkbox|color|file|hidden|image|radio|range|reset|submit)$/i.test(el.type || 'text')
}

const DYN = ['enabled', 'checked']
/**
 * Split a spec into its structure (what needs a full menu_set) and per-item state (cheap menu_state).
 * Items listed in `dynLabels` keep their label in the state part (e.g. "Undo: Edit metadata").
 */
export function splitSpec(spec, dynLabels = new Set()) {
  const state = {}
  const strip = ns => ns.map(n => {
    if (n.items) return { ...n, items: strip(n.items) }
    if (!n.id) return n
    const s = {}, o = { ...n }
    for (const k of DYN) if (k in n) { s[k] = n[k]; o[k] = k === 'checked' ? false : undefined }
    if (dynLabels.has(n.id)) { s.label = n.label; o.label = '·' }
    state[n.id] = s
    return o
  })
  return { struct: JSON.stringify(strip(spec)), state }
}

/** Patch list for menu_state: items whose state differs from what was last applied. */
export function diffState(prev, next) {
  const out = []
  for (const [id, s] of Object.entries(next)) {
    const p = prev?.[id] || {}, d = {}
    for (const k of Object.keys(s)) if (p[k] !== s[k]) d[k] = s[k]
    if (Object.keys(d).length) out.push({ id, ...d })
  }
  return out
}
