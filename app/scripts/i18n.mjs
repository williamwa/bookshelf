// i18n maintenance: `node scripts/i18n.mjs [extra-en.json ...]`
//  - extracts every t('…') key from src/
//  - merges optional English translation files into src/i18n/en.json
//  - regenerates src/i18n/zh-TW.json from the Simplified keys with OpenCC (cn → twp)
//  - reports keys missing an English translation (exit 1 with --check)
import { readFileSync, writeFileSync, readdirSync, statSync } from 'node:fs'
import { join, dirname } from 'node:path'
import { fileURLToPath } from 'node:url'
import * as OpenCC from 'opencc-js'

const ROOT = join(dirname(fileURLToPath(import.meta.url)), '..', 'src')
const args = process.argv.slice(2), check = args.includes('--check')
const walk = d => readdirSync(d).flatMap(f => { const p = join(d, f); return statSync(p).isDirectory() ? walk(p) : /\.(jsx?|mjs)$/.test(f) ? [p] : [] })

const keys = new Map() // key → first file
const RE = /\bt\(\s*'((?:[^'\\\n]|\\.)*)'/g
for (const f of walk(ROOT)) {
  let src = readFileSync(f, 'utf8')
  src = src.replace(/^\s*\/\/.*$/gm, '')  // skip line comments (doc examples)
  for (const m of src.matchAll(RE)) {
    const k = m[1].replace(/\\(.)/g, (_, c) => (c === 'n' ? '\n' : c))
    if (!keys.has(k)) keys.set(k, f.slice(ROOT.length + 1))
  }
}

const enPath = join(ROOT, 'i18n', 'en.json')
const en = JSON.parse(readFileSync(enPath, 'utf8'))
for (const f of args.filter(a => !a.startsWith('--'))) Object.assign(en, JSON.parse(readFileSync(f, 'utf8')))
const sorted = o => Object.fromEntries(Object.keys(o).sort().map(k => [k, o[k]]))
const out = {}; for (const k of keys.keys()) if (en[k] != null) out[k] = en[k]
writeFileSync(enPath, JSON.stringify(sorted(out), null, 1) + '\n')

const conv = OpenCC.Converter({ from: 'cn', to: 'twp' })
const tw = {}; for (const k of keys.keys()) { const base = k.replace(/\|[a-z-]+$/, ''), v = conv(base); if (v !== base) tw[k] = v }
writeFileSync(join(ROOT, 'i18n', 'zh-TW.json'), JSON.stringify(sorted(tw), null, 1) + '\n')

const missing = [...keys].filter(([k]) => en[k] == null)
const unused = Object.keys(en).filter(k => !keys.has(k))
console.log(`[i18n] ${keys.size} keys · en ${Object.keys(out).length} · zh-TW ${Object.keys(tw).length} · missing en ${missing.length} · dropped unused ${unused.length}`)
for (const [k, f] of missing) console.log(`  missing: ${f}: ${k}`)
if (check && missing.length) process.exit(1)
