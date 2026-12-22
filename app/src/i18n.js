// UI strings. Simplified Chinese is the source language: the Chinese text itself is the key.
//   t('首页')                     → 'Home' (en) / '首頁' (zh-TW)
//   t('已选 {n} 本', { n: 3 })     → placeholders in {braces}
//   t('添加|date')                → same Chinese, different English ('Added' vs 'Add'): '|ctx' is dropped when untranslated
// Rules: call t() at render time (not at module load), with a plain '…' string literal
// so scripts/i18n.mjs can extract keys. Missing translations fall back to Chinese.
import { get, set } from './store.js'

const LOADERS = { en: () => import('./i18n/en.json'), 'zh-TW': () => import('./i18n/zh-TW.json') }
export const LANGS = [['zh', '简体中文'], ['zh-TW', '繁體中文'], ['en', 'English']]
let dict = null
const CTX = /\|[a-z-]+$/

export function t(s, vars) {
  let r = (dict && dict[s]) || s.replace(CTX, '')
  if (vars) r = r.replace(/\{(\w+)\}/g, (m, k) => (k in vars ? vars[k] : m))
  return r
}

/** Current language code ('zh' | 'zh-TW' | 'en'). */
export const lang = () => get().lang

async function load(l) { dict = LOADERS[l] ? (await LOADERS[l]()).default : null }

/** Call once before the first render. */
export async function initI18n() {
  const l = (LOADERS[get().lang] || get().lang === 'zh') ? get().lang : 'zh'
  try { await load(l) } catch { dict = null }
  document.documentElement.lang = l === 'en' ? 'en' : l === 'zh-TW' ? 'zh-Hant' : 'zh-Hans'
}

/** Switch language; the app shell is keyed on `lang`, so every screen re-renders. */
export async function setLang(l) {
  await load(l)
  document.documentElement.lang = l === 'en' ? 'en' : l === 'zh-TW' ? 'zh-Hant' : 'zh-Hans'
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
