// UI strings. Simplified Chinese is the source language: the Chinese text itself is the key.
//   t('首页')                     → 'Home' (en) / '首頁' (zh-TW) / 'ホーム' (ja)
//   t('已选 {n} 本', { n: 3 })     → placeholders in {braces}
//   t('添加|date')                → same Chinese, different English ('Added' vs 'Add'): '|ctx' is dropped when untranslated
//   tn('{n} 本书', count)          → plural-aware: the locale JSON value may be {one, few, many, other…}
//                                   (categories from Intl.PluralRules); {n} is formatted for the UI locale
// Rules: call t()/tn() at render time (not at module load), with a plain '…' string literal
// so scripts/i18n.mjs can extract keys. Lookup: current language → its fallback (en) → Chinese source.
// Languages live in i18n/locales.js; dates/numbers should go through fmtNum/fmtDate/uiLocale below.
import { get, set } from './store.js'
import { LOCALES, SOURCE, byCode, pluralCategory, matchLocale } from './i18n/locales.js'
import STATUS from './i18n/status.js'

const LOADERS = import.meta.glob('./i18n/*.json')
const loader = code => LOADERS[`./i18n/${code}.json`]
/** [[code, nativeName]] for every language with a dictionary (plus the source). */
export const LANGS = LOCALES.filter(l => l.code === SOURCE || loader(l.code)).map(l => [l.code, l.name])
/** LANGS for a picker, unreviewed (machine-made) translations marked as drafts. Call at render time. */
export const langOptions = () => LANGS.map(([c, n]) => [c, STATUS[c] && !STATUS[c].reviewed ? `${n} · ${t('草稿')}` : n])

let dicts = [] // [{ code, d }] in lookup order (current, fallback); the source is implicit
let meta = null
const CTX = /\|[a-z-]+$/

function lookup(s) {
  for (const { code, d } of dicts) { const v = d[s]; if (v != null && v !== '') return [v, code] }
  return [s.replace(CTX, ''), SOURCE]
}
const fill = (r, vars) => vars ? r.replace(/\{(\w+)\}/g, (m, k) => (k in vars ? vars[k] : m)) : r
const pick = (v, code, n) => typeof v === 'string' ? v : (v[pluralCategory(code, n)] ?? v.other ?? Object.values(v)[0])

export function t(s, vars) {
  const [v, code] = lookup(s)
  return fill(typeof v === 'string' ? v : pick(v, code, Number(String(vars?.n ?? '').replace(/[^\d.-]/g, '')) || 0), vars)
}

/** Plural-aware t(): `n` picks the form and is passed as {n}, formatted for the UI locale. */
export function tn(s, n, vars) {
  const [v, code] = lookup(s)
  return fill(pick(v, code, Number(n) || 0), { ...vars, n: fmtNum(n) })
}

/** Current language code ('zh' | 'en' | 'ja' | … — see i18n/locales.js). */
export const lang = () => get().lang
const cur = () => byCode[get().lang] || byCode[SOURCE]
/** BCP 47 tag for Intl / toLocale*String in the current UI language. */
export const uiLocale = () => cur().intl
export const isRTL = () => cur().dir === 'rtl'
/** `_meta` of the current dictionary ({status, reviewed}) — null for the source language. */
export const langMeta = () => meta
export const fmtNum = (n, o) => typeof n === 'number' ? n.toLocaleString(uiLocale(), o) : n
/** Date | ms | ISO string → localized date (`o` = Intl.DateTimeFormat options). */
export function fmtDate(d, o = { year: 'numeric', month: 'short', day: 'numeric' }) {
  const x = d instanceof Date ? d : new Date(d)
  return isNaN(x) ? '' : x.toLocaleDateString(uiLocale(), o)
}

async function load(code) {
  const l = byCode[code], out = []
  meta = null
  for (const c of [code, l?.fallback].filter(Boolean)) {
    const f = loader(c)
    if (!f) continue
    try {
      const d = (await f()).default
      if (c === code) meta = d._meta || null
      out.push({ code: c, d })
    } catch (e) { console.warn('i18n: failed to load', c, e) }
  }
  dicts = out
}

function applyDoc(code) {
  const l = byCode[code] || byCode[SOURCE], h = document.documentElement
  h.lang = l.html
  h.dir = l.dir
  for (const k of ['ui', 'serif']) l.font?.[k] ? h.style.setProperty('--' + k, l.font[k]) : h.style.removeProperty('--' + k)
}

/** Call once before the first render. First run: pick from navigator.languages. */
export async function initI18n() {
  let l = get().lang
  if (!byCode[l]) {
    l = matchLocale(navigator.languages?.length ? navigator.languages : [navigator.language]) || 'en'
    set({ lang: l })
  }
  await load(l)
  applyDoc(l)
  syncBackend(l)
}

// The backend sorts titles/authors with the UI language's collation (pinyin for zh): tell it.
function syncBackend(l) {
  if (!window.__TAURI_INTERNALS__) return
  import('@tauri-apps/api/core').then(({ invoke }) => invoke('prefs_set', { patch: { ui_lang: l } })).catch(() => {})
}

/** Locale-aware string compare in the UI language (pinyin order for zh); same rules as the backend sort. */
let coll = null
export function collate(a, b) {
  const l = uiLocale()
  if (coll?.l !== l) coll = { l, c: new Intl.Collator(l, { numeric: true }) }
  return coll.c.compare(a ?? '', b ?? '')
}

/** Switch language; the app shell is keyed on `lang`, so every screen re-renders. */
export async function setLang(l) {
  await load(l)
  applyDoc(l)
  syncBackend(l)
  set({ lang: l })
}

// Backend (Rust) error messages are Chinese source text with a variable part; map them here.
const ERR = [
  [/^(.+) 不是文件夹$/, m => t('{path} 不是文件夹', { path: m[1] })],
  [/^找不到文件夹 (.+)$/, m => t('找不到文件夹 {path}', { path: m[1] })],
  [/^不能把 Bookshelf 的数据目录所在的文件夹当作书库$/, () => t('不能把 Bookshelf 的数据目录所在的文件夹当作书库')],
  [/^未知书库$/, () => t('未知书库')],
  [/^不能移除正在使用的书库，请先切换到其他书库$/, () => t('不能移除正在使用的书库，请先切换到其他书库')],
]
/** Translate an error coming from the backend (falls back to the raw text). */
export function tErr(e) {
  const s = String(e?.message ?? e)
  for (const [re, f] of ERR) { const m = s.match(re); if (m) return f(m) }
  return s
}
