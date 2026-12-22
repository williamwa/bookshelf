// Tiny global store (no deps). Use: const s = useStore(); set({...}); nav('book', {id}).
// Owned by foundation — workers: add new keys via set(); don't restructure.
import { useSyncExternalStore } from 'react'

const saved = (() => { try { return JSON.parse(localStorage.getItem('bs-ui') || '{}') } catch { return {} } })()

let state = {
  // route: {name, params}. names: home | library | book | reader | notes | devices | settings | onboarding
  // first run → migration wizard (UI.md §5.7); afterwards Home (§8)
  route: localStorage.getItem('bs-onboarded') ? { name: 'home', params: {} } : { name: 'onboarding', params: {} },
  back: [], fwd: [],
  theme: saved.theme || 'system',            // light | dark | system
  sidebar: saved.sidebar ?? true,
  inspector: saved.inspector ?? (innerWidth >= 1280),
  view: saved.view || 'wall',                // wall | list
  coverSize: saved.coverSize ?? 2,           // 0..4 → 92/116/140/172/214 px
  sort: saved.sort || 'added',               // added | title | author | pubdate
  lang: saved.lang || '',                    // i18n/locales.js code; '' = first run → initI18n() detects from navigator.languages
  query: '',
  selection: [],                             // book ids (library)
  overlay: null,                             // {name: 'palette'|'shortcuts'|'import'|'export'|'contextmenu', props}
  libTotal: null,                            // set by library screen for status bar
  lib: null,                                 // active library {id, name, path, kind} (shell/libraries.js)
  libs: [],                                  // registered libraries
  libEpoch: 0,                               // bumps on library switch → screens remount
  status: '',                                // free-form status-bar text (e.g. "正在加载索引…")
}
const subs = new Set()
const PERSIST = ['theme', 'sidebar', 'inspector', 'view', 'coverSize', 'sort', 'lang']

export function get() { return state }
export function set(patch) {
  state = { ...state, ...(typeof patch === 'function' ? patch(state) : patch) }
  try { localStorage.setItem('bs-ui', JSON.stringify(Object.fromEntries(PERSIST.map(k => [k, state[k]])))) } catch {}
  subs.forEach(f => f())
}
/** Plain subscription (non-React callers, e.g. the native menu). Returns unsubscribe. */
export const subscribe = f => (subs.add(f), () => subs.delete(f))
export function useStore(sel = s => s) {
  return useSyncExternalStore(f => (subs.add(f), () => subs.delete(f)), () => sel(state))
}

export function nav(name, params = {}) {
  const r = state.route
  if (r.name === name && JSON.stringify(r.params) === JSON.stringify(params)) return
  set({ route: { name, params }, back: [...state.back, r].slice(-50), fwd: [], overlay: null })
}
export function goBack() {
  if (!state.back.length) return
  const back = state.back.slice(); const r = back.pop()
  set({ route: r, back, fwd: [state.route, ...state.fwd] })
}
export function goFwd() {
  if (!state.fwd.length) return
  const [r, ...fwd] = state.fwd
  set({ route: r, fwd, back: [...state.back, state.route] })
}
export const openOverlay = (name, props = {}) => set({ overlay: { name, props } })
export const closeOverlay = () => set({ overlay: null })

// theme → <html data-theme>
const mq = matchMedia('(prefers-color-scheme: dark)')
function applyTheme() {
  const t = state.theme === 'system' ? (mq.matches ? 'dark' : 'light') : state.theme
  document.documentElement.dataset.theme = t
}
subs.add(applyTheme); mq.addEventListener('change', applyTheme); applyTheme()
