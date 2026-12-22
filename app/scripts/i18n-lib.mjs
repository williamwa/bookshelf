// Shared helpers for scripts/i18n.mjs and scripts/i18n-test.mjs.
import { readFileSync, readdirSync, statSync, existsSync } from 'node:fs'
import { join, dirname } from 'node:path'
import { fileURLToPath } from 'node:url'
import { LOCALES, SOURCE } from '../src/i18n/locales.js'

export { LOCALES, SOURCE }
export const SRC = join(dirname(fileURLToPath(import.meta.url)), '..', 'src')
export const I18N = join(SRC, 'i18n')
export const CTX = /\|[a-z-]+$/

const walk = d => readdirSync(d).flatMap(f => { const p = join(d, f); return statSync(p).isDirectory() ? walk(p) : /\.(jsx?|mjs)$/.test(f) ? [p] : [] })

/** Every t('…') / tn('…') key in src/ → { keys: Map(key → first file), plural: Set(keys used with tn) } */
export function extract() {
  const keys = new Map(), plural = new Set()
  const RE = /\b(tn?)\(\s*'((?:[^'\\\n]|\\.)*)'/g
  for (const f of walk(SRC)) {
    let src = readFileSync(f, 'utf8')
    src = src.replace(/^\s*\/\/.*$/gm, '')  // skip line comments (doc examples)
    for (const m of src.matchAll(RE)) {
      const k = m[2].replace(/\\(.)/g, (_, c) => (c === 'n' ? '\n' : c))
      if (!keys.has(k)) keys.set(k, f.slice(SRC.length + 1))
      if (m[1] === 'tn') plural.add(k)
    }
  }
  return { keys, plural }
}

export const readJSON = p => JSON.parse(readFileSync(p, 'utf8'))
export const localePath = code => join(I18N, `${code}.json`)
export const loadLocale = code => existsSync(localePath(code)) ? readJSON(localePath(code)) : null

/** Sorted, `_meta` first, one key per line (diff-friendly). */
export function dump(o) {
  const ks = Object.keys(o).filter(k => k !== '_meta').sort()
  const out = o._meta ? { _meta: o._meta } : {}
  for (const k of ks) out[k] = o[k]
  return JSON.stringify(out, null, 1) + '\n'
}

/** Set of {placeholder} names in a string (or the union over a plural object's forms). */
export const placeholders = s => new Set([...String(s).matchAll(/\{(\w+)\}/g)].map(m => m[1]))

/** Plural categories Intl.PluralRules requires for a registry locale. */
export function pluralCats(code) {
  const l = LOCALES.find(x => x.code === code)
  return new Intl.PluralRules(l ? l.intl : code).resolvedOptions().pluralCategories
}

/** Translations that count as present (non-empty string or plural object). */
export const has = (d, k) => d && d[k] != null && d[k] !== ''
