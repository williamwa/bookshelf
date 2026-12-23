// Unit tests for src/shell/menuModel.js (native app menu): `node scripts/menu-test.mjs`
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import { normAccel, comboOf, accelsOf, keyOwner, undoTarget, isEditable, splitSpec, diffState } from '../src/shell/menuModel.js'

let n = 0
const test = (name, f) => { try { f(); n++ } catch (e) { console.log('FAIL: ' + name); throw e } }
const ev = (key, code, o = {}) => ({ key, code, metaKey: false, ctrlKey: false, altKey: false, shiftKey: false, ...o })
const cmd = (key, code, o = {}) => ev(key, code, { metaKey: true, ...o })

test('normAccel', () => {
  assert.equal(normAccel('CmdOrCtrl+Z'), 'Meta+Z')
  assert.equal(normAccel('CmdOrCtrl+Z', false), 'Ctrl+Z')
  assert.equal(normAccel('CmdOrCtrl+Shift+Z'), 'Shift+Meta+Z')
  assert.equal(normAccel('Shift+CmdOrCtrl+z'), 'Shift+Meta+Z')
  assert.equal(normAccel('CmdOrCtrl+Alt+S'), 'Alt+Meta+S')
  assert.equal(normAccel('CmdOrCtrl+,'), 'Meta+,')
  assert.equal(normAccel('CmdOrCtrl+Comma'), 'Meta+,')
  assert.equal(normAccel('Cmd+KeyK'), 'Meta+K')
  assert.equal(normAccel('CmdOrCtrl+Digit1'), 'Meta+1')
  assert.equal(normAccel('Hyper+K'), null)
  assert.equal(normAccel(''), null)
  assert.equal(normAccel(undefined), null)
})

test('comboOf follows AppKit key equivalents', () => {
  assert.equal(comboOf(cmd('z', 'KeyZ')), 'Meta+Z')
  assert.equal(comboOf(cmd('Z', 'KeyZ', { shiftKey: true })), 'Shift+Meta+Z')
  assert.equal(comboOf(cmd('z', 'KeyZ', { shiftKey: true })), 'Shift+Meta+Z')
  assert.equal(comboOf(cmd('ß', 'KeyS', { altKey: true })), 'Alt+Meta+S')       // ⌥ changes e.key on a Mac
  assert.equal(comboOf(cmd('ˆ', 'KeyI', { altKey: true })), 'Alt+Meta+I')
  assert.equal(comboOf(cmd(',', 'Comma')), 'Meta+,')
  assert.equal(comboOf(cmd('/', 'Slash')), 'Meta+/')
  assert.equal(comboOf(cmd('1', 'Digit1')), 'Meta+1')
  assert.equal(comboOf(cmd('z', 'KeyW')), 'Meta+Z')                              // AZERTY: the character, like NSMenu
  assert.equal(comboOf(ev('Meta', 'MetaLeft', { metaKey: true })), null)
  assert.equal(comboOf(ev('Enter', 'Enter')), 'ENTER')
})

const SPEC = [
  { label: 'Shelfmere', items: [{ native: 'about' }, { id: 'go.settings', label: 'Settings…', accel: 'CmdOrCtrl+,' }, { native: 'quit' }] },
  { label: 'Edit', items: [{ id: 'edit.undo', label: 'Undo: Edit metadata', accel: 'CmdOrCtrl+Z', enabled: true }, { id: 'edit.redo', label: 'Redo', accel: 'CmdOrCtrl+Shift+Z', enabled: true }, { sep: true }, { native: 'copy' }, { native: 'select_all' }] },
  { label: 'View', items: [{ id: 'view.sidebar', label: 'Toggle sidebar', accel: 'CmdOrCtrl+Alt+S' }, { id: 'view.wall', label: 'Covers', accel: 'CmdOrCtrl+1', checked: true },
    { label: 'Switch library', items: [{ id: 'lib.switch.a', label: 'A', checked: true }] }] },
  { label: 'Book', items: [{ id: 'book.edit', label: 'Edit metadata', accel: 'CmdOrCtrl+E', enabled: false }, { id: 'book.trash', label: 'Move to Trash', enabled: false }] },
]

test('accelsOf + keyOwner: one owner per shortcut', () => {
  const a = accelsOf(SPEC)
  assert.deepEqual([...a].sort(), ['Alt+Meta+S', 'Meta+,', 'Meta+1', 'Meta+E', 'Meta+Z', 'Shift+Meta+Z'].sort())
  // menu installed (macOS): its accelerators go to the menu, even when the item is disabled (⌘E)…
  for (const e of [cmd('z', 'KeyZ'), cmd('Z', 'KeyZ', { shiftKey: true }), cmd('ß', 'KeyS', { altKey: true }), cmd(',', 'Comma'), cmd('1', 'Digit1'), cmd('e', 'KeyE')])
    assert.equal(keyOwner(e, a), 'menu', comboOf(e))
  // …everything else stays with the web handlers: ⌘A (library select-all), ⌘= / ⌘- (cover size), ⌘L, ⇧⌘R, plain keys
  for (const e of [cmd('a', 'KeyA'), cmd('=', 'Equal'), cmd('-', 'Minus'), cmd('l', 'KeyL'), cmd('R', 'KeyR', { shiftKey: true }), cmd('z', 'KeyZ', { altKey: true }), ev('Backspace', 'Backspace'), ev('e', 'KeyE'), ev('z', 'KeyZ', { ctrlKey: true })])
    assert.equal(keyOwner(e, a), 'web', comboOf(e))
  // no native menu (Windows / Linux, browser preview, before menu_set resolved): the web handlers own every key
  assert.equal(keyOwner(cmd('z', 'KeyZ'), new Set()), 'web')
  // CmdOrCtrl means ⌘ on a Mac: ⌃Z is not the menu's
  assert.equal(keyOwner(ev('z', 'KeyZ', { ctrlKey: true }), a), 'web')
})

test('undoTarget', () => {
  const base = { editable: false, route: 'library', overlay: null, own: true }
  assert.equal(undoTarget(base), 'library')
  assert.equal(undoTarget({ ...base, editable: true }), 'native')
  assert.equal(undoTarget({ ...base, editable: true, own: false, route: 'reader', overlay: { name: 'kindle' } }), 'native')
  assert.equal(undoTarget({ ...base, own: false }), 'none')
  assert.equal(undoTarget({ ...base, overlay: { name: 'palette' } }), 'none')
  assert.equal(undoTarget({ ...base, route: 'reader' }), 'none')
  assert.equal(undoTarget({ ...base, route: 'onboarding' }), 'none')
  assert.equal(undoTarget({ ...base, route: 'book' }), 'library')
})

test('isEditable', () => {
  assert.equal(isEditable({ tagName: 'INPUT', type: 'text' }), true)
  assert.equal(isEditable({ tagName: 'INPUT', type: 'search' }), true)
  assert.equal(isEditable({ tagName: 'INPUT' }), true)
  assert.equal(isEditable({ tagName: 'INPUT', type: 'checkbox' }), false)
  assert.equal(isEditable({ tagName: 'INPUT', type: 'text', readOnly: true }), false)
  assert.equal(isEditable({ tagName: 'TEXTAREA' }), true)
  assert.equal(isEditable({ tagName: 'DIV', isContentEditable: true }), true)
  assert.equal(isEditable({ tagName: 'DIV' }), false)
  assert.equal(isEditable({ tagName: 'BODY' }), false)
  assert.equal(isEditable(null), false)
})

test('splitSpec / diffState', () => {
  const dyn = new Set(['edit.undo', 'edit.redo'])
  const a = splitSpec(SPEC, dyn)
  // enabled / checked / Undo label changes are state only …
  const s2 = structuredClone(SPEC)
  s2[1].items[0].label = 'Undo'
  s2[3].items[0].enabled = true
  s2[2].items[1].checked = false
  s2[2].items[2].items[0].checked = false
  const b = splitSpec(s2, dyn)
  assert.equal(a.struct, b.struct)
  assert.deepEqual(diffState(a.state, b.state), [
    { id: 'edit.undo', label: 'Undo' },
    { id: 'view.wall', checked: false },
    { id: 'lib.switch.a', checked: false },
    { id: 'book.edit', enabled: true },
  ])
  assert.deepEqual(diffState(a.state, a.state), [])
  // … labels (language change), new items and check-vs-plain are structure
  const s3 = structuredClone(SPEC); s3[3].items[1].label = 'In den Papierkorb'
  assert.notEqual(splitSpec(s3, dyn).struct, a.struct)
  const s4 = structuredClone(SPEC); s4[2].items[2].items.push({ id: 'lib.switch.b', label: 'B', checked: false })
  assert.notEqual(splitSpec(s4, dyn).struct, a.struct)
  const s5 = structuredClone(SPEC); delete s5[2].items[1].checked
  assert.notEqual(splitSpec(s5, dyn).struct, a.struct)
  // the spec itself is not mutated
  assert.equal(SPEC[1].items[0].label, 'Undo: Edit metadata')
  // a forgotten state (check item clicked) is re-sent
  assert.deepEqual(diffState({ ...a.state, 'view.wall': { checked: undefined } }, a.state), [{ id: 'view.wall', checked: true }])
})

test('commands.js: accel matches the displayed keys', () => {
  const src = readFileSync(new URL('../src/commands.js', import.meta.url), 'utf8')
  const rows = [...src.matchAll(/id: '([\w.]+)'.*?keys: M \+ '([^']+)', accel: '([^']+)'/g)]
  assert.ok(rows.length >= 12, 'found ' + rows.length)
  for (const [, id, keys, accel] of rows) {
    const mods = new Set(['Meta']); let k = keys
    if (k.includes('⌥')) mods.add('Alt'); if (k.includes('⇧')) mods.add('Shift')
    k = k.replace(/[⌥⇧]/g, '').toUpperCase()
    const want = ['Ctrl', 'Alt', 'Shift', 'Meta'].filter(m => mods.has(m)).join('+') + '+' + k
    assert.equal(normAccel(accel), want, id)
  }
  // no accel on bare keys (Enter / ⌫ belong to the library view; a menu accelerator would steal them from text fields)
  assert.ok(!/accel: '(Enter|Backspace|Delete|Return)'/.test(src))
})

console.log(`[menu-test] ${n} ok`)
