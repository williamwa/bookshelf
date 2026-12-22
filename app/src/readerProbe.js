// Bench mode `reader-adapter` (bench/run.py --only app-reader-adapter): the ADR-0007 regression set.
// Exercises ONLY the reader adapter (screens/reader/foliateEngine.js) — never foliate-js directly — so a
// foliate-js upgrade is accepted when this passes on every format:
//   write  (process 1): per book: open (timing), TOC jump → current chapter, CFI round trip (goTo cfi →
//          same text), highlight add (drawn), search (results + jump), footnote text; fixed layout (PDF/CBZ):
//          page navigation. Highlight CFIs are stored via `ann_save` (BS_ANN).
//   verify (process 2): reopen each text book from scratch → stored highlight resolves to the same text and
//          is drawn; the same search gives the same results.
//   open   (fresh process per run): open timing only (PDF first page for N-8), `repeat` opens per process.
import { invoke, convertFileSrc } from '@tauri-apps/api/core'
import { FoliateEngine } from './screens/reader/foliateEngine.js'
import { DEFAULT_TYPO } from './screens/reader/consts.js'

const sleep = ms => new Promise(r => setTimeout(r, ms))
async function until(f, ms = 8000) {
  const end = performance.now() + ms
  for (;;) { const v = await f(); if (v) return v; if (performance.now() > end) return null; await sleep(30) }
}

async function openBook(name, saved = []) {
  const t0 = performance.now()
  const res = await fetch(convertFileSrc(name, 'book'))
  if (!res.ok) throw new Error(`fetch ${name}: ${res.status}`)
  const file = new File([await res.blob()], name)
  const fetch_ms = +(performance.now() - t0).toFixed(1)
  const host = document.getElementById('reader')
  host.replaceChildren()
  const state = { loc: null, notes: [] }
  const cb = new Proxy({
    relocate: l => { state.loc = l },
    footnote: f => state.notes.push(f),
  }, { get: (o, k) => o[k] || (() => {}) })
  const eng = new FoliateEngine(host, cb, { file, saved })
  const info = await eng.open(DEFAULT_TYPO)
  return { eng, info, state, fetch_ms, bytes: file.size }
}

// a range crossing element boundaries in a mid-book section (same picking rule as the M0 hl spike)
function textNodes(doc) {
  const w = doc.createTreeWalker(doc.body, NodeFilter.SHOW_TEXT)
  const out = []
  for (let n = w.nextNode(); n; n = w.nextNode()) if (n.data.trim().length >= 12) out.push(n)
  return out
}
function pickRange(doc) {
  const nodes = textNodes(doc)
  if (!nodes.length) return null
  const k = Math.floor(nodes.length / 2), a = nodes[k]
  const b = nodes.slice(k + 1, k + 4).find(n => n.data.length >= 12) ?? a
  const r = doc.createRange(), s = Math.min(3, a.data.length - 1)
  r.setStart(a, s)
  r.setEnd(b, b === a ? Math.min(a.data.length, s + 40) : Math.min(10, b.data.length))
  return r
}
const pickSection = eng => {
  const secs = eng.sections()
  const c = secs.map((s, i) => [s, i]).filter(([s]) => s.linear && s.text && (s.size ?? 0) > 3000)
  return (c[Math.floor(c.length * 0.45)] ?? [null, Math.floor(secs.length / 2)])[1]
}
const wordOf = text => (text.match(/[\p{L}]{6,}/u) || text.match(/[\p{L}]{4,}/u) || text.match(/\p{Script=Han}{2}/u) || [null])[0]

async function write(name, opts) {
  const r = { book: name, checks: {} }
  const ck = (k, ok, info) => { r.checks[k] = { ok: !!ok, ...(info === undefined ? {} : { info }) } }
  const { eng, info, state, fetch_ms, bytes } = await openBook(name)
  Object.assign(r, { bytes, fetch_ms, timing: info.timing, title: info.title, fixed: info.fixed, sections: info.sections, toc: info.toc.length, caps: info.caps })
  ck('open', info.sections > 0 && state.loc, { sections: info.sections })

  // TOC navigation → current-chapter indicator
  const toc = info.toc
  const ti = toc.length > 1 ? toc.findIndex((x, k) => k >= Math.floor(toc.length / 2) && x.target) : -1
  if (ti >= 0) {
    const t0 = performance.now()
    await eng.goTo(toc[ti].target)
    const got = await until(() => state.loc && (state.loc.tocIdx === ti || state.loc.chapterLabel === toc[ti].label.trim()), 5000)
    ck('toc_jump', got, { i: ti, label: toc[ti].label, tocIdx: state.loc?.tocIdx, chapter: state.loc?.chapterLabel, ms: +(performance.now() - t0).toFixed(0) })
  } else r.toc_note = 'no TOC'

  if (info.fixed) {
    // page navigation in fixed layout (no text CFIs / highlights / search in foliate's fixed-layout renderer)
    await eng.goTo(0); await sleep(100)
    const p0 = state.loc?.left
    await eng.next(); await until(() => state.loc?.left !== p0, 3000)
    ck('page_next', state.loc?.left && state.loc.left !== p0, { from: p0, to: state.loc?.left })
    const tf = performance.now()
    await eng.goToFraction(0.5)
    await until(() => (state.loc?.fraction ?? 0) > 0.3, 3000)
    ck('goto_fraction', (state.loc?.fraction ?? 0) > 0.3, { fraction: state.loc?.fraction, label: state.loc?.left, ms: +(performance.now() - tf).toFixed(0) })
    ck('no_highlight_caps', !info.caps.highlights && !info.caps.search)
    eng.destroy()
    return r
  }

  // CFI round trip on a cross-element range
  const index = pickSection(eng)
  await eng.goTo(index)
  const c = await until(() => eng.contents().find(x => x.index === index), 5000)
  const range = c && pickRange(c.doc)
  if (!range) { ck('cfi_roundtrip', false, { error: 'no range', index }); eng.destroy(); return r }
  const exact = range.toString()
  const cfi = eng.cfiOf(index, range)
  await eng.goToFraction(0.05)
  const back = await eng.resolve(cfi)
  ck('cfi_roundtrip', back.index === index && back.text === exact, { index, back: back.index, exact: exact.slice(0, 40), got: back.text?.slice(0, 40) })

  // highlight add → drawn
  const c2 = eng.contents().find(x => x.index === index)
  const r2 = c2 && pickRange(c2.doc)
  eng.selectRange(index, r2)
  const h = eng.highlight('yellow')
  const drawn = h && await until(() => eng.isDrawn(h.id), 3000)
  ck('highlight_add', h && h.id === cfi && drawn, { id: h?.id, chapter: h?.chapter })

  // search: a word from the highlighted text
  const word = wordOf(exact)
  const ts = performance.now()
  let res = await eng.search(word) || []
  const search_ms = +(performance.now() - ts).toFixed(0)
  const lw = (word || '').toLowerCase()
  ck('search', word && res.length > 0 && res.every(x => x.match.toLowerCase() === lw || x.match.toLowerCase().includes(lw)), { word, n: res.length, ms: search_ms, first: res[0] })
  if (res.length) {
    const k = Math.floor(res.length / 2)
    await eng.showResult(res[k])
    const here = await until(() => eng.isHere(res[k].cfi), 4000)
    ck('search_jump', here, { k, cfi: res[k].cfi })
  }
  eng.clearSearch()

  // footnotes
  const refs = await eng.noteRefs(3)
  if (refs.length || opts.footnotes) {
    const txt = refs.length ? await eng.footnote(refs[0].href) : ''
    ck('footnote', txt && txt.length > 5, { refs: refs.length, href: refs[0]?.href, text: txt?.slice(0, 80) })
  }

  await invoke('ann_save', { book: name, items: { cfi, exact, index, word, n: res.length } })
  eng.destroy()
  return r
}

async function verify(name) {
  const r = { book: name, checks: {} }
  const ck = (k, ok, info) => { r.checks[k] = { ok: !!ok, ...(info === undefined ? {} : { info }) } }
  const saved = await invoke('ann_load', { book: name })
  if (!saved) { ck('saved', false); return r }
  const { eng, info } = await openBook(name, [{ id: saved.cfi, color: 'yellow', index: saved.index }])
  r.timing = info.timing
  const got = await eng.resolve(saved.cfi)
  ck('highlight_restore', got.index === saved.index && got.text === saved.exact, { exact: saved.exact.slice(0, 40), got: got.text?.slice(0, 40) })
  ck('highlight_drawn', await until(() => eng.isDrawn(saved.cfi), 3000))
  const res = await eng.search(saved.word) || []
  ck('search_stable', res.length === saved.n, { word: saved.word, n: res.length, was: saved.n })
  eng.destroy()
  return r
}

// diagnostics for slow PDF paints: which main-thread fetches (cMaps / standard fonts) are still pending
const pending = new Map()
function trackFetch() {
  if (window.__bsFetchTracked) return
  window.__bsFetchTracked = true
  const orig = window.fetch
  window.fetch = (...a) => {
    const url = String(a[0]?.url ?? a[0]); const t = performance.now(); pending.set(url, t)
    return orig(...a).finally(() => { pending.delete(url) })
  }
}
async function openOnly(name, repeat) {
  trackFetch()
  const runs = []
  for (let i = 0; i < repeat; i++) {
    const { eng, info, fetch_ms, bytes } = await openBook(name)
    const slow = info.timing.first_page_ms > 3000
    runs.push({ ...info.timing, fetch_ms, bytes, sections: info.sections,
      ...(slow ? { pending: [...pending.keys()].map(u => u.slice(-80)), fonts: [...document.fonts].map(f => `${f.family}:${f.status}`).slice(0, 20) } : {}) })
    eng.destroy()
    await sleep(50)
  }
  return { book: name, runs }
}

export async function runReaderAdapterProbe(cfg) {
  document.getElementById('root').innerHTML = '<div id="reader" style="position:fixed;inset:0"></div>'
  const p = cfg.params || {}
  const books = p.books || []
  const results = []
  for (const b of books) {
    try {
      const work = p.phase === 'open' ? openOnly(b, p.repeat || 1)
        : p.phase === 'verify' ? (/\.(pdf|cbz)$/i.test(b) ? null : verify(b))
          : write(b, { footnotes: (p.footnotes || []).includes(b) })
      // one stuck book must not hide everyone else's results
      results.push(await Promise.race([work, new Promise((_, no) => setTimeout(() => no(new Error('book timeout 60s')), 60000))]))
    } catch (e) {
      results.push({ book: b, error: String(e?.stack ?? e).slice(0, 600), checks: { run: { ok: false } } })
    }
  }
  const rs = results.filter(Boolean)
  for (const r of rs) if (r.checks) r.ok = Object.values(r.checks).every(c => c.ok)
  const report = { bench: cfg.mode, phase: p.phase, results: rs, ok: p.phase === 'open' ? rs.every(r => !r.error) : rs.every(r => r.ok) }
  await invoke('bench_report', { report, exit: true })
}
