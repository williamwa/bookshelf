// Spike ③: foliate-js in the Tauri WebView; highlight round-trip.
//
// hl-write  (process 1): open each book, pick a cross-element text range in a
//           mid-book section, store {CFI, text quote (exact/prefix/suffix)} via
//           Rust (`ann_save`, a JSON file on disk), draw the highlight, exit.
// hl-verify (process 2): reopen each book from scratch, resolve the stored CFI,
//           and check the resolved range text == stored quote, context matches,
//           the quote is still findable (fallback anchor), and it draws.
import { invoke, convertFileSrc } from '@tauri-apps/api/core'

const DEFAULT_BOOKS = [
  'se-frankenstein.epub',          // EPUB3 (Standard Ebooks)
  'pg2701-images.epub',            // EPUB2 (NCX)
  'pg24264-images-3.epub',         // Chinese, horizontal
  'derived-xiyouji-vertical.epub', // Chinese, vertical-rl + rtl spine
  'pg27166-images.epub',           // Chinese EPUB2
  'pg11-images-kf8.mobi',          // AZW3 / KF8
]
const CTX = 32

let foliate
async function loadFoliate() {
  if (!foliate) {
    await import(/* @vite-ignore */ '/foliate-js/view.js')
    foliate = await import(/* @vite-ignore */ '/foliate-js/overlayer.js')
  }
  return foliate
}

async function openBook(name) {
  const { Overlayer } = await loadFoliate()
  const t0 = performance.now()
  const res = await fetch(convertFileSrc(name, 'book'))
  if (!res.ok) throw new Error(`fetch ${name}: ${res.status}`)
  const file = new File([await res.blob()], name)
  const tFetch = performance.now() - t0
  const host = document.getElementById('reader')
  host.replaceChildren()
  const view = document.createElement('foliate-view')
  host.append(view)
  const drawn = []
  view.addEventListener('draw-annotation', e => {
    e.detail.draw(Overlayer.highlight, { color: 'rgba(255,220,0,.45)' })
    drawn.push(e.detail.annotation.value)
  })
  await view.open(file)
  const tParsed = performance.now() - t0
  const firstPage = new Promise(r => view.addEventListener('relocate', r, { once: true }))
  await view.init({ showTextStart: true })
  await firstPage
  return { view, drawn, open_ms: performance.now() - t0, fetch_ms: tFetch, parse_ms: tParsed - tFetch, layout_ms: performance.now() - t0 - tParsed, bytes: file.size }
}

const contents = (view, index) => view.renderer.getContents().find(c => c.index === index)

function textNodes(doc) {
  const w = doc.createTreeWalker(doc.body, NodeFilter.SHOW_TEXT)
  const out = []
  for (let n = w.nextNode(); n; n = w.nextNode()) if (n.data.trim().length) out.push(n)
  return out
}

function context(doc, range) {
  const before = doc.createRange()
  before.setStart(doc.body, 0)
  before.setEnd(range.startContainer, range.startOffset)
  const after = doc.createRange()
  after.setStart(range.endContainer, range.endOffset)
  after.setEnd(doc.body, doc.body.childNodes.length)
  return { prefix: before.toString().slice(-CTX), suffix: after.toString().slice(0, CTX) }
}

function pickSection(view) {
  const secs = view.book.sections
  const cands = secs.map((s, i) => [s, i]).filter(([s]) => s.linear !== 'no' && (s.size ?? 0) > 4000)
  return (cands[Math.floor(cands.length * 0.45)] ?? [null, Math.floor(secs.length / 2)])[1]
}

// A range that starts in one text node and ends in a later one, i.e. crosses
// element boundaries — the hard case for CFI.
function pickRange(doc) {
  const nodes = textNodes(doc).filter(n => n.data.trim().length >= 12)
  if (!nodes.length) throw new Error('no text nodes')
  const k = Math.floor(nodes.length / 2)
  const a = nodes[k]
  const b = nodes.slice(k + 1, k + 4).find(n => n.data.length >= 12) ?? a
  const r = doc.createRange()
  const s = Math.min(3, a.data.length - 1)
  r.setStart(a, s)
  r.setEnd(b, b === a ? Math.min(a.data.length, s + 40) : Math.min(10, b.data.length))
  return r
}

async function write(name) {
  const { view, drawn, open_ms, fetch_ms, parse_ms, layout_ms, bytes } = await openBook(name)
  const index = pickSection(view)
  await view.goTo(index)
  const c = contents(view, index)
  if (!c) throw new Error(`section ${index} not rendered`)
  const range = pickRange(c.doc)
  const exact = range.toString()
  const { prefix, suffix } = context(c.doc, range)
  const cfi = view.getCFI(index, range)
  await view.addAnnotation({ value: cfi })
  const pos = view.lastLocation?.cfi ?? null
  const rec = { cfi, exact, prefix, suffix, index, pos, at: new Date().toISOString() }
  await invoke('ann_save', { book: name, items: rec })
  view.close()
  return {
    book: name, bytes, open_ms, fetch_ms, parse_ms, layout_ms, index, sections: view.book.sections.length, cfi,
    exact_len: exact.length, exact_head: exact.slice(0, 40), drawn: drawn.includes(cfi),
    vertical: getComputedStyle(c.doc.documentElement).writingMode,
    cross_element: range.startContainer !== range.endContainer,
  }
}

async function verify(name) {
  const saved = await invoke('ann_load', { book: name })
  if (!saved) return { book: name, ok: false, error: 'nothing saved' }
  const { view, drawn, open_ms } = await openBook(name)
  const { index, anchor } = await view.resolveCFI(saved.cfi)
  await view.goTo(saved.cfi)
  const c = contents(view, index)
  if (!c) return { book: name, ok: false, error: `section ${index} not rendered` }
  const range = anchor(c.doc)
  const got = range.toString()
  const ctx = context(c.doc, range)
  const full = c.doc.body.textContent
  const needle = saved.prefix + saved.exact + saved.suffix
  const quoteHits = full.split(needle).length - 1
  await view.addAnnotation({ value: saved.cfi })
  const rects = range.getClientRects().length
  // reading position restore
  let posOk = null
  if (saved.pos) {
    const r = await view.resolveCFI(saved.pos)
    posOk = Number.isInteger(r?.index)
  }
  view.close()
  const res = {
    book: name, open_ms, index_saved: saved.index, index_resolved: index,
    exact_match: got === saved.exact, prefix_match: ctx.prefix === saved.prefix, suffix_match: ctx.suffix === saved.suffix,
    quote_unique_in_section: quoteHits === 1, drawn: drawn.includes(saved.cfi), client_rects: rects, position_resolves: posOk,
  }
  res.ok = res.exact_match && res.prefix_match && res.suffix_match && res.drawn && rects > 0 && index === saved.index
  if (!res.exact_match) res.got_head = got.slice(0, 40)
  return res
}

export async function runHighlightBench(cfg) {
  document.getElementById('root').innerHTML = '<div id="reader"></div>'
  const books = cfg.books ? cfg.books.split(',') : DEFAULT_BOOKS
  const results = []
  for (const b of books) {
    try {
      results.push(await (cfg.mode === 'hl-write' ? write(b) : verify(b)))
    } catch (e) {
      results.push({ book: b, ok: false, error: String(e?.stack ?? e).slice(0, 400) })
    }
  }
  const report = { bench: cfg.mode, ua: navigator.userAgent, results }
  if (cfg.mode === 'hl-verify') report.all_ok = results.every(r => r.ok)
  await invoke('bench_report', { report, exit: true })
}
