// i18n maintenance.
//   node scripts/i18n.mjs [extra-en.json ...]   update mode:
//     - extracts every t('…') / tn('…') key from src/
//     - merges src/i18n/incoming/*.en.json (new keys from feature slices) and any extra files into en.json
//     - drops keys no longer used from every locale file
//     - regenerates zh-TW.json (OpenCC cn → twp) and zh-HK.json (cn → hk) from the Simplified keys
//     - writes src/i18n/missing/<lang>.json: the keys each language still lacks, with the English text,
//       ready to be translated in a batch and applied with --apply
//   node scripts/i18n.mjs --check               read-only: per-language coverage; exit 1 if English lacks keys
//                                                (keys covered by incoming/*.en.json count as present)
//   node scripts/i18n.mjs --apply <lang> <file>  merge a translated worklist (same shape as missing/<lang>.json)
//                                                into src/i18n/<lang>.json
import { writeFileSync, readdirSync, existsSync, mkdirSync, unlinkSync, rmdirSync } from 'node:fs'
import { join } from 'node:path'
import * as OpenCC from 'opencc-js'
import { LOCALES, SOURCE, I18N, CTX, extract, readJSON, localePath, loadLocale, dump, has, pluralCats } from './i18n-lib.mjs'

const args = process.argv.slice(2), check = args.includes('--check')
const { keys, plural } = extract()

if (args[0] === '--apply') {
  const [, code, file] = args
  const d = loadLocale(code) || { _meta: { status: 'draft-machine', reviewed: false } }
  let n = 0
  for (const [k, v] of Object.entries(readJSON(file))) if (!k.startsWith('_') && keys.has(k) && v != null && v !== '') { d[k] = v; n++ }
  writeFileSync(localePath(code), dump(d))
  console.log(`[i18n] applied ${n} translations to ${code}.json — now run \`node scripts/i18n.mjs\` and \`node scripts/i18n-test.mjs\``)
  process.exit(0)
}

// English: en.json + incoming/*.en.json + extra files on the command line
const en = loadLocale('en')
const incDir = join(I18N, 'incoming')
const incoming = existsSync(incDir) ? readdirSync(incDir).filter(f => f.endsWith('.en.json')).map(f => join(incDir, f)) : []
let merged = 0
for (const f of [...incoming, ...args.filter(a => !a.startsWith('--'))]) {
  for (const [k, v] of Object.entries(readJSON(f))) if (keys.has(k) && !has(en, k)) { en[k] = v; merged++ }
}
// tn() keys that are still a plain English string can't be pluralized: flag them (test fails on them too)
const enNotPlural = [...plural].filter(k => typeof en[k] === 'string')

const OPENCC = { 'zh-TW': 'twp', 'zh-HK': 'hk' }
const gen = {}
for (const [code, to] of Object.entries(OPENCC)) {
  const conv = OpenCC.Converter({ from: 'cn', to })
  const d = { _meta: { status: 'opencc', reviewed: false } }
  for (const k of keys.keys()) { const base = k.replace(CTX, ''), v = conv(base); if (v !== base) d[k] = v }
  gen[code] = d
}

// every locale: keep used keys only, compute coverage + worklist
const total = keys.size
const rows = [], missingEn = []
for (const l of LOCALES) {
  if (l.code === SOURCE) continue
  const d = l.code === 'en' ? en : gen[l.code] || loadLocale(l.code)
  if (!d) continue
  const kept = d._meta ? { _meta: d._meta } : {}
  for (const k of keys.keys()) if (has(d, k)) kept[k] = d[k]
  const miss = [...keys.keys()].filter(k => !has(kept, k))
  // zh variants only list keys OpenCC changes; the rest fall back to the identical source text
  const covered = gen[l.code] ? total : total - miss.length
  rows.push([l.code, covered, kept._meta?.status ?? (l.code === 'en' ? 'source-en' : '?'), kept._meta?.reviewed])
  if (l.code === 'en') missingEn.push(...miss)
  if (check) continue
  writeFileSync(localePath(l.code), dump(kept))
  if (gen[l.code] || l.code === 'en') continue
  const mdir = join(I18N, 'missing'), mp = join(mdir, `${l.code}.json`)
  if (miss.length) {
    mkdirSync(mdir, { recursive: true })
    const w = { _note: `Translate the values (English → ${l.name}); keep {placeholders}. Plural values need exactly: ${pluralCats(l.code).join(', ')}. Then: node scripts/i18n.mjs --apply ${l.code} src/i18n/missing/${l.code}.json` }
    for (const k of miss) w[k] = en[k] ?? k.replace(CTX, '')
    writeFileSync(mp, JSON.stringify(w, null, 1) + '\n')
  } else if (existsSync(mp)) unlinkSync(mp)
}
const mdir = join(I18N, 'missing')
if (!check && existsSync(mdir) && !readdirSync(mdir).length) rmdirSync(mdir)

const pct = n => (100 * n / total).toFixed(1).padStart(5) + '%'
console.log(`[i18n] ${total} keys (${plural.size} plural) · incoming files ${incoming.length}${check ? '' : ` · merged ${merged} English`}`)
for (const [code, n, st, rev] of rows) console.log(`  ${code.padEnd(6)} ${pct(n)}  ${String(n).padStart(5)}/${total}  ${st}${rev === false ? ' (unreviewed)' : ''}`)
for (const k of missingEn) console.log(`  missing en: ${keys.get(k)}: ${k}`)
for (const k of enNotPlural) console.log(`  tn() key without plural forms in en.json: ${k}`)
if (check && (missingEn.length || enNotPlural.length)) process.exit(1)
