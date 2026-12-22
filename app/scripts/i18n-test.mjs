// Validates every locale file in src/i18n (run in CI: `node scripts/i18n-test.mjs`).
//  - valid JSON, values are non-empty strings (or plural objects for tn() keys)
//  - placeholders in each translation are exactly those in the source key
//    (plural forms 'zero' / 'one' / 'two' may omit {n}: "a book", "كتاب واحد")
//  - plural objects carry exactly the categories Intl.PluralRules needs for that locale
//  - each locale file is listed in i18n/locales.js
import { readdirSync, readFileSync } from 'node:fs'
import { join } from 'node:path'
import { LOCALES, I18N, CTX, extract, placeholders, pluralCats } from './i18n-lib.mjs'

const { keys, plural } = extract()
const errors = [], warn = []
const eqSet = (a, b) => a.size === b.size && [...a].every(x => b.has(x))
const fmt = s => [...s].map(x => `{${x}}`).join(' ') || '∅'

for (const f of readdirSync(I18N).filter(f => f.endsWith('.json')).sort()) {
  const code = f.replace(/\.json$/, '')
  const err = (k, m) => errors.push(`${f}: ${JSON.stringify(k)}: ${m}`)
  if (!LOCALES.some(l => l.code === code)) err('', 'not in src/i18n/locales.js')
  let d
  try { d = JSON.parse(readFileSync(join(I18N, f), 'utf8')) } catch (e) { err('', 'invalid JSON: ' + e.message); continue }
  if (!d || typeof d !== 'object' || Array.isArray(d)) { err('', 'not an object'); continue }
  const cats = pluralCats(code)
  let n = 0
  for (const [k, v] of Object.entries(d)) {
    if (k === '_meta') {
      if (typeof v !== 'object' || typeof v.reviewed !== 'boolean') err(k, '_meta needs {status, reviewed: boolean}')
      continue
    }
    n++
    if (!keys.has(k)) warn.push(`${f}: unused key ${JSON.stringify(k)} (run node scripts/i18n.mjs)`)
    const want = placeholders(k.replace(CTX, ''))
    const checkStr = (s, cat) => {
      if (typeof s !== 'string') return err(k, `${cat ? cat + ': ' : ''}expected a string, got ${typeof s}`)
      if (!s.trim()) return err(k, `${cat ? cat + ': ' : ''}empty string`)
      const got = placeholders(s)
      const ok = eqSet(got, want) || (['zero', 'one', 'two'].includes(cat) && eqSet(new Set([...got, 'n']), want))
      if (!ok) err(k, `${cat ? cat + ': ' : ''}placeholders ${fmt(got)} ≠ source ${fmt(want)}`)
    }
    if (v && typeof v === 'object' && !Array.isArray(v)) {
      if (!plural.has(k) && keys.has(k)) { err(k, 'plural object for a key not used with tn()'); continue } // unused keys are only a warning (pruned by i18n.mjs)
      const have = Object.keys(v)
      const lack = cats.filter(c => !(c in v)), extra = have.filter(c => !cats.includes(c))
      if (lack.length) err(k, `plural forms missing: ${lack.join(', ')} (Intl.PluralRules ${code}: ${cats.join(', ')})`)
      if (extra.length) err(k, `plural forms not used by ${code}: ${extra.join(', ')}`)
      for (const [c, s] of Object.entries(v)) checkStr(s, c)
    } else checkStr(v)
  }
  console.log(`  ${f.padEnd(11)} ${String(n).padStart(5)} strings`)
}

for (const w of warn.slice(0, 20)) console.log('warn: ' + w)
if (warn.length > 20) console.log(`warn: … ${warn.length - 20} more`)
for (const e of errors) console.log('FAIL: ' + e)
console.log(`[i18n-test] ${keys.size} keys · ${errors.length} errors · ${warn.length} warnings`)
process.exit(errors.length ? 1 : 0)
