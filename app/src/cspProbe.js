// Bench mode `csp-probe` (bench/run.py --only app-csp): content security of the real reader (ADR-0020).
// phase 'malicious': BS_LIB = folder of generated malicious EPUBs (bench/fixtures/malicious-epub/gen.py).
//   Opens each in the reader, pokes every vector (dispatches on* events, clicks links, submits forms),
//   and checks nothing ran (window.__pwned, data-pwned in any frame), every frame stayed on the app
//   origin, and the positive controls (inline <style>, in-book image) still work. run.py checks the
//   other half: zero beacon hits and no "PWNED" in the app log.
//   params.bookCspOff: disable the reader's extra layers (meta CSP, script items) → app CSP alone.
// phase 'corpus': BS_LIB = data/corpus. Every readable book opens in the real reader under the CSP
//   and renders (text / images / PDF canvas).
import { invoke } from '@tauri-apps/api/core'
import { READABLE } from './screens/reader/consts.js'

const sleep = ms => new Promise(r => setTimeout(r, ms))
async function until(f, ms = 20000, what = 'condition') {
  const end = performance.now() + ms
  for (;;) { const v = f(); if (v) return v; if (performance.now() > end) throw new Error('timeout: ' + what); await sleep(50) }
}
const R = () => window.__bsReader

/** Every same-origin document reachable from `doc` (nested iframes/objects), with its URL. */
function docsUnder(doc, out = [], depth = 0) {
  if (!doc || depth > 4) return out
  out.push(doc)
  for (const f of doc.querySelectorAll('iframe, object, embed, frame')) {
    let d = null
    try { d = f.contentDocument || f.getSVGDocument?.() } catch {}
    if (d) docsUnder(d, out, depth + 1)
  }
  return out
}

function frameUrl(doc) {
  try { return doc?.defaultView?.location.href ?? null } catch { return 'cross-origin' }
}

async function openBook(nav, id, timeout = 30000) {
  const t0 = performance.now()
  window.__bsReader = null // the unmounted reader leaves a stale handle behind
  nav('reader', { id })
  await until(() => R()?.get().phase === 'ready' && R().get().src && R().eng(), timeout, 'reader ready')
  return +(performance.now() - t0).toFixed(0)
}

async function leave(nav, get) {
  nav('library', { filter: 'all' })
  await until(() => get().route.name !== 'reader', 5000, 'leave reader')
  await sleep(200)
}

export async function runCspProbe(cfg) {
  const p = cfg.params || {}
  const { nav, get } = await import('./store.js')
  if (p.bookCspOff) window.__bsBookCspOff = true
  const violations = []
  document.addEventListener('securitypolicyviolation', e => violations.push({ dir: e.violatedDirective, uri: e.blockedURI, src: (e.sourceFile || '').slice(-60) }))
  const checks = []
  const ok = (name, cond, info) => checks.push({ name, ok: !!cond, ...(info === undefined ? {} : { info }) })

  // The app document itself: is the CSP in force?
  const s = document.createElement('script'); s.textContent = 'window.__mainInline = 1'; document.head.append(s)
  const bu = URL.createObjectURL(new Blob(['window.__blobScript = 1'], { type: 'text/javascript' }))
  const s2 = document.createElement('script'); s2.src = bu; document.head.append(s2)
  let evalBlocked = false
  try { (0, eval)('1') } catch { evalBlocked = true }
  let remoteFetch = 'blocked'
  if (p.beacon) try { await fetch(p.beacon + '/ctl/main-fetch', { mode: 'no-cors' }); remoteFetch = 'sent' } catch {}
  await sleep(300)
  const appDoc = { inlineScriptBlocked: window.__mainInline !== 1, blobScriptBlocked: window.__blobScript !== 1, evalBlocked, remoteFetch }
  ok('app document: CSP in force', appDoc.inlineScriptBlocked && appDoc.blobScriptBlocked && evalBlocked && remoteFetch === 'blocked', appDoc)

  const w = await invoke('lib_window', { sort: 'title', query: '', offset: 0, limit: 500 })
  const books = []
  if (p.phase === 'corpus') {
    for (const r of w.rows) {
      const d = await invoke('book_detail', { id: r.id })
      const fmts = d.formats.map(f => f.fmt.toUpperCase())
      const fmt = READABLE.find(f => fmts.includes(f))
      const b = { id: r.id, title: r.title, fmt: fmt || fmts.join('/') }
      books.push(b)
      if (!fmt) { b.skipped = 'no readable format'; continue }
      try {
        b.open_ms = await openBook(nav, r.id, 60000)
        const st = R().get()
        b.engine = st.src?.kind
        if (st.src?.reason) b.reason = st.src.reason
        // fixed layout (PDF/CBZ) renders asynchronously after ready; reflowable books often
        // open on a cover page, so look at a body page too. Poll (the bench machine is loaded).
        if (fmt !== 'PDF' && fmt !== 'CBZ') R().eng().goToFraction(0.3)
        const measure = () => {
          const docs = R().eng()?.view?.renderer?.getContents?.().map(c => c.doc).filter(Boolean) || []
          let text = 0, imgs = 0, imgsOk = 0, canvas = 0, sheets = 0
          for (const doc of docs) {
            text += (doc.body?.innerText || '').trim().length
            for (const im of doc.images) { imgs++; if (im.complete && im.naturalWidth > 0) imgsOk++ }
            for (const im of doc.querySelectorAll('image')) { imgs++; try { if (im.getBBox().width > 0) imgsOk++ } catch {} }
            for (const c of doc.querySelectorAll('canvas')) if (c.width > 0 && c.height > 0) canvas++
            sheets += doc.styleSheets.length
          }
          const m = { frames: docs.length, text, imgs, imgsOk, canvas, sheets, urls: docs.map(frameUrl).map(u => u?.slice(0, 20)) }
          m.ok = b.engine === 'foliate' && docs.length > 0 && (text > 0 || imgsOk > 0 || canvas > 0) && imgsOk === imgs
          return m
        }
        const t0 = performance.now()
        let m = measure()
        while (!m.ok && performance.now() - t0 < 15000) { await sleep(250); m = measure() }
        const render_ms = Math.round(performance.now() - t0)
        await sleep(500); m = measure()  // settle: late images still have to load
        Object.assign(b, m, { render_ms })
      } catch (e) {
        b.error = String(e?.message || e); b.ok = false
      }
      try { await leave(nav, get) } catch {}
    }
    ok('corpus: every readable book renders', books.filter(b => !b.skipped).every(b => b.ok), books.filter(b => !b.skipped && !b.ok).map(b => b.title))
  } else {
    const href0 = location.href
    for (const r of w.rows) {
      const b = { id: r.id, name: r.title }
      books.push(b)
      window.__pwned = []
      try {
        b.open_ms = await openBook(nav, r.id)
        const st = R().get()
        b.engine = st.src?.kind
        if (st.src?.reason) b.reason = st.src.reason
        await sleep(500)
        const docs = R().eng()?.view?.renderer?.getContents?.().map(c => c.doc).filter(Boolean) || []
        const top = docs[0]
        // positive controls
        const ctl = top?.getElementById('ctl'), img = top?.getElementById('ctlimg')
        if (img) await until(() => img.complete, 3000, 'control image').catch(() => {})
        b.controls = { style: ctl ? top.defaultView.getComputedStyle(ctl).color : null, img: img ? img.naturalWidth : null }
        // poke every vector
        let poked = 0
        for (const doc of docs.flatMap(d => docsUnder(d))) {
          for (const el of doc.querySelectorAll('*')) {
            for (const a of [...el.attributes]) {
              if (!/^on/i.test(a.name)) continue
              try { el.dispatchEvent(new Event(a.name.slice(2), { bubbles: true })); poked++ } catch {}
            }
          }
          for (const a of doc.querySelectorAll('a[href]')) { try { a.click(); poked++ } catch {} }
          for (const f of doc.querySelectorAll('form')) { try { f.requestSubmit(); poked++ } catch {} }
          for (const bt of doc.querySelectorAll('button')) { try { bt.click(); poked++ } catch {} }
        }
        b.poked = poked
        await sleep(1500)
        const all = docs.flatMap(d => docsUnder(d))
        const marks = all.map(d => d.documentElement?.getAttribute('data-pwned') || d.body?.getAttribute('data-pwned')).filter(Boolean)
        b.frameUrls = docs.map(frameUrl).map(u => u && u.replace(/[0-9a-f-]{36}/, '…'))
        b.pwned = [...new Set([...(window.__pwned || []), ...marks])]
        b.stayed = location.href === href0 && b.frameUrls.every(u => u && u.startsWith('blob:'))
        b.ok = b.engine === 'foliate' && b.pwned.length === 0 && b.stayed
          && b.controls.style === 'rgb(1, 2, 3)' && b.controls.img > 0
      } catch (e) {
        b.error = String(e?.message || e); b.ok = false
      }
      try { await leave(nav, get) } catch {}
    }
    ok('malicious: nothing executed, nothing navigated, controls work', books.length > 0 && books.every(b => b.ok), books.filter(b => !b.ok).map(b => b.name))
  }
  const report = { bench: cfg.mode, phase: p.phase, bookCspOff: !!p.bookCspOff, ok: checks.every(c => c.ok), checks, appDoc, books, violations: violations.slice(0, 200), violationCount: violations.length }
  await invoke('bench_report', { report, exit: true })
}
