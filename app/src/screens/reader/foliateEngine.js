// Reader adapter (ADR-0007): the ONLY module that talks to foliate-js (vendored at /foliate-js, pinned submodule).
// Everything else — the reader chrome, the bench probes, the highlight regression set — goes through this class,
// so a foliate-js upgrade (or a different engine) only has to keep this interface working.
//
// Interface (shared with DemoEngine where it makes sense):
//   open(typo) → {title, author, toc, fixed, sections, timing}     destroy()      setTypo(typo)
//   next() prev() left() right() goTo(target) goToFraction(f)
//   selection/highlights: hasSelection() clearSelection() highlight(color) recolor(id,c) setNote(id,has) remove(id)
//                         reveal(id) flash(id) isDrawn(id)
//   bookmarks: here() isHere(cfi)
//   search(query, {onProgress, onResults, index?}) → results[{cfi, pre, match, post, label}]; showResult(r); clearSearch()
//   footnotes: link clicks on note references call cb.footnote({rect, text, href}); followLink(href) navigates.
//   introspection for probes/regression: caps, contents(), sections(), selectRange(index, range), cfiOf(index, range),
//                         resolve(cfi) → {index, range, text}, textOf(index)
// Callbacks (cb): relocate, select, mark, pointerDown, footnote, key, activity.
import { FONTS, HL, THEMES } from './consts.js'
import { t } from '../../i18n.js'

let loading
// Path built at runtime: Vite dev refuses string-literal imports of files under /public.
const FOLIATE = '/foliate-js/'
const SHIM = '/reader-shim/'   // polyfills the vendored pdf.js needs on the system WebView (app/public/reader-shim)
function loadFoliate() {
  loading ||= (async () => {
    await import(/* @vite-ignore */ SHIM + 'polyfills.mjs')
    const { makeBook } = await import(/* @vite-ignore */ FOLIATE + 'view.js')
    const [{ Overlayer }, CFI] = await Promise.all([import(/* @vite-ignore */ FOLIATE + 'overlayer.js'), import(/* @vite-ignore */ FOLIATE + 'epubcfi.js')])
    return { Overlayer, CFI, makeBook }
  })().catch(e => { loading = null; throw e })
  return loading
}
let pdfReady
// pdf.js shares one worker port across documents; a new getDocument() throws while the previous
// document's destroy() is still pending, so the next PDF open waits for it.
let pdfClosing = Promise.resolve()
/** PDF: load foliate's pdf.js glue now and hand pdf.js a worker that applies the polyfills first. */
function preparePdf() {
  pdfReady ||= (async () => {
    await import(/* @vite-ignore */ FOLIATE + 'pdf.js')
    const opts = globalThis.pdfjsLib?.GlobalWorkerOptions
    if (opts && !opts.workerPort) opts.workerPort = new Worker(SHIM + 'worker.mjs', { type: 'module' })
  })().catch(e => { pdfReady = null; throw e })
  return pdfReady
}
const isPdf = async file => { try { return new TextDecoder().decode(await file.slice(0, 5).arrayBuffer()) === '%PDF-' } catch { return false } }

/** Preload the engine (e.g. when the reader route is about to open). */
export const preloadEngine = () => loadFoliate().catch(() => {})

// Book content is untrusted (ADR-0020). The app CSP (tauri.conf.json) is the main
// layer: sections are same-origin blob: iframes, which inherit it, and iframe
// sandbox is ignored by WebKit. Defense in depth on top, for EPUB and MOBI/KF8:
// script manifest items are never loaded, and every (X)HTML section gets its own
// meta CSP (policies intersect, so a book can only tighten it). External links
// are never followed by the WebView: the reader offers "open in browser" (system
// opener, http/https/mailto only) and the user decides.
// window.__bsBookCspOff (set only by the CSP probe) disables these extra layers
// so the probe can show the app CSP alone holds.
export const BOOK_CSP = "default-src 'none'; script-src 'none'; object-src 'none'; base-uri 'none'; form-action 'none'; "
  + "style-src 'self' 'unsafe-inline' blob:; img-src 'self' blob: data:; font-src 'self' blob: data:; media-src 'self' blob: data:; frame-src blob:"
const META = `<meta http-equiv="Content-Security-Policy" content="${BOOK_CSP}"/>`
export function withBookCsp(html) {
  if (/<head\b[^>]*\/>/i.test(html)) return html.replace(/<head\b([^>]*)\/>/i, `<head$1>${META}</head>`)
  if (/<head\b[^>]*>/i.test(html)) return html.replace(/<head\b[^>]*>/i, m => m + META)
  if (/<html\b[^>]*>/i.test(html)) return html.replace(/<html\b[^>]*>/i, m => `${m}<head>${META}</head>`)
  return META + html
}
// SVG documents ignore <meta> CSP, so strip what could run: <script>, on* handlers, javascript: links.
// (The app CSP already blocks these; this is the second layer when an SVG is a spine item.)
export function defangSvg(str) {
  const doc = new DOMParser().parseFromString(str, 'image/svg+xml')
  if (doc.querySelector('parsererror')) return '<svg xmlns="http://www.w3.org/2000/svg"/>'
  for (const el of [...doc.querySelectorAll('script')]) el.remove()
  for (const el of doc.querySelectorAll('*')) for (const a of [...el.attributes]) {
    if (/^on/i.test(a.localName) || (/href$/i.test(a.localName) && /^\s*javascript:/i.test(a.value))) el.removeAttributeNode(a)
  }
  return new XMLSerializer().serializeToString(doc)
}

function guardBook(book) {
  if (globalThis.__bsBookCspOff) return
  const tt = book.transformTarget; if (!tt) return
  tt.addEventListener('load', e => { if (e.detail.isScript) e.detail.allow = false })
  tt.addEventListener('data', e => {
    const d = e.detail
    if (/html/.test(d.type)) d.data = Promise.resolve(d.data).then(x => typeof x === 'string' ? withBookCsp(x) : x)
    else if (/svg/.test(d.type)) d.data = Promise.resolve(d.data).then(x => typeof x === 'string' ? defangSvg(x) : x)
  })
}

const langStr = x => !x ? '' : typeof x === 'string' ? x : x[Object.keys(x)[0]] || ''
const contributor = a => !a ? '' : Array.isArray(a) ? a.map(contributor).filter(Boolean).join(' & ')
  : typeof a === 'string' ? a : langStr(a.name)

function flattenToc(items, depth = 0, out = []) {
  for (const it of items || []) {
    out.push({ label: (it.label || '').trim() || '—', target: it.href, depth })
    if (it.subitems?.length) flattenToc(it.subitems, depth + 1, out)
  }
  return out
}

// ---------- footnotes (detection logic follows foliate-js footnotes.js, MIT) ----------
const OPS = 'http://www.idpf.org/2007/ops'
const typesOf = el => new Set(el?.getAttributeNS?.(OPS, 'type')?.split(/\s+/))
const rolesOf = el => new Set(el?.getAttribute?.('role')?.split(/\s+/))
const isSuper = el => {
  if (!el || el.nodeType !== 1) return false
  if (el.matches('sup')) return true
  const win = el.ownerDocument?.defaultView; if (!win) return false
  const va = win.getComputedStyle(el).verticalAlign
  return va === 'super' || va === 'top' || va === 'text-top' || /^\d/.test(va)
}
/** 'yes' (marked as a note reference), 'maybe' (looks like one: superscript link), or null. */
function noteRefKind(a) {
  const ty = typesOf(a), ro = rolesOf(a)
  if (['noteref', 'biblioref', 'glossref'].some(x => ty.has(x)) || ['doc-noteref', 'doc-biblioref', 'doc-glossref'].some(x => ro.has(x))) return 'yes'
  if (ty.has('backlink') || ro.has('doc-backlink')) return null
  if (isSuper(a) || (a.children.length === 1 && isSuper(a.children[0])) || isSuper(a.parentElement)) return 'maybe'
  return null
}
const INLINE = 'a, span, sup, sub, em, strong, i, b, small, big'
/** The note's text: the target element (climbing out of inline wrappers), minus back links. */
function noteText(doc, target) {
  let el = target
  if (!el) return ''
  if (el.startContainer) return el.toString().trim()
  while (el.matches?.(INLINE) && el.parentElement && el.parentElement !== doc.body) el = el.parentElement
  if (el === doc.body) return ''
  const c = el.cloneNode(true)
  for (const b of c.querySelectorAll('a')) {
    const ty = typesOf(b), ro = rolesOf(b)
    if (ty.has('backlink') || ro.has('doc-backlink') || /^\s*[↩↑^]\s*$/.test(b.textContent)) b.remove()
  }
  // keep paragraph breaks
  for (const p of c.querySelectorAll('p, div, li, br')) p.after(doc.createTextNode('\n'))
  return c.textContent.replace(/[ \t\r\f]+/g, ' ').replace(/\n\s*\n+/g, '\n').trim()
}

function css(t) {
  const th = THEMES[t.theme] || THEMES.paper, mine = t.mode !== 'pub'
  const font = (FONTS[t.font] || FONTS.serif).css
  return `
@namespace epub "http://www.idpf.org/2007/ops";
html { color-scheme: ${th.dark ? 'dark' : 'light'}; }
html, body { background: ${th.bg} !important; color: ${th.fg} !important; }
${th.dark ? 'body :is(p, div, span, li, h1, h2, h3, h4, h5, h6, blockquote, td, th, em, strong, i, b) { color: inherit !important; background-color: transparent !important; }' : ''}
a:any-link { color: ${th.dark ? '#F0703A' : '#C2410C'} !important; }
::selection { background: rgba(194, 65, 12, .26); }
${mine ? `
html { font-size: ${t.fs}px !important; }
body { font-family: ${font} !important; font-size: 1rem !important; }
body :is(p, div, span, li, blockquote, dd, dt, td) { font-family: inherit !important; }
p, li, blockquote, dd { line-height: ${t.lh} !important; text-align: ${t.align === 'left' ? 'start' : 'justify'} !important; }
${t.para === 'spaced' ? 'p { text-indent: 0 !important; margin: 0 0 .9em !important; }' : ''}` : ''}
p, li, blockquote, dd { hanging-punctuation: allow-end last; widows: 2; orphans: 2; -webkit-hyphens: auto; hyphens: auto; }
pre { white-space: pre-wrap !important; }
aside[epub|type~="endnote"], aside[epub|type~="footnote"], aside[epub|type~="note"], aside[epub|type~="rearnote"] { display: none; }
`
}

const MAX_RESULTS = 1000

export class FoliateEngine {
  kind = 'foliate'
  /** opts: {file, saved: [{id, color, index, note}], lastLocation: cfi} */
  constructor(host, cb, opts) {
    this.host = host; this.cb = cb; this.opts = opts
    this.anns = new Map(); this.drawn = new Set(); this.sel = null; this.loc = null; this.searchGen = 0
  }

  async open(typo) {
    const t0 = performance.now()
    const { Overlayer, CFI, makeBook } = await loadFoliate()
    if (await isPdf(this.opts.file)) {
      await preparePdf()
      // previous PDF's destroy should settle in a few ms; if it is stuck, swap in a fresh worker
      const settled = await Promise.race([pdfClosing.then(() => true), new Promise(r => setTimeout(() => r(false), 1000))])
      const opts = globalThis.pdfjsLib?.GlobalWorkerOptions
      if (!settled && opts) { opts.workerPort?.terminate?.(); opts.workerPort = new Worker(SHIM + 'worker.mjs', { type: 'module' }); pdfClosing = Promise.resolve() }
    }
    this.CFI = CFI; this.Overlayer = Overlayer
    const tEngine = performance.now()
    // Highlight; annotated ones (note) also get a thin dotted underline, like the demo engine's .has-note.
    const drawHL = (rects, o) => {
      const g = Overlayer.highlight(rects, o)
      if (!o.note && !o.flash) return g
      const wrap = document.createElementNS('http://www.w3.org/2000/svg', 'g')
      wrap.append(g)
      if (o.note) {
        const u = Overlayer.underline(rects, { color: o.color, width: 1.5 })
        u.style.opacity = '.9'
        wrap.append(u)
      }
      if (o.flash) wrap.append(Overlayer.outline(rects, { color: o.color, width: 2, radius: 3 }))
      return wrap
    }
    const view = document.createElement('foliate-view')
    this.host.replaceChildren(view)
    this.view = view
    const firstLoad = new Promise(r => view.addEventListener('load', r, { once: true }))
    view.addEventListener('load', e => this.#onLoad(e.detail))
    view.addEventListener('relocate', e => this.#onRelocate(e.detail))
    view.addEventListener('link', e => this.#onLink(e))
    view.addEventListener('external-link', e => { e.preventDefault(); this.cb.externalLink?.(e.detail.a?.href) })
    view.addEventListener('draw-annotation', e => {
      const { draw, annotation } = e.detail
      this.drawn.add(annotation.value)
      draw(drawHL, { color: HL[annotation.color] || annotation.color || HL.yellow, note: !!annotation.note, flash: !!annotation.flash })
    })
    view.addEventListener('create-overlay', e => {
      for (const a of this.anns.values()) if (a.index === e.detail.index) view.addAnnotation(a).catch(() => {})
    })
    view.addEventListener('show-annotation', e => {
      const { value, range } = e.detail
      if (this.anns.has(value)) this.cb.mark({ id: value, rect: this.#rectOf(range) })
    })
    const opened = await makeBook(this.opts.file)
    guardBook(opened)
    await view.open(opened)
    const tParsed = performance.now()
    const book = view.book
    this.fixed = !!view.isFixedLayout
    this.toc = flattenToc(book.toc)
    // annotations need text sections (EPUB/MOBI/FB2); fixed-layout books (PDF, CBZ) have no overlay in foliate-js
    this.caps = {
      fixed: this.fixed,
      highlights: !this.fixed,
      search: !this.fixed && book.sections.some(s => s.createDocument),
      scrolled: !this.fixed,
      typography: !this.fixed,
    }
    for (const h of this.opts.saved || []) if (h?.id) this.anns.set(h.id, { value: h.id, color: h.color, index: h.index, note: !!h.note })
    this.setTypo(typo)
    const located = new Promise(r => view.addEventListener('relocate', r, { once: true }))
    await view.init({ lastLocation: this.opts.lastLocation || undefined, showTextStart: true })
    // first page shown = first section document loaded and a location reported
    const waited = await Promise.race([Promise.all([firstLoad, located]).then(() => 'ok'), new Promise(r => setTimeout(() => r('timeout'), 15000))])
    let tShown = performance.now()
    const tLocated = tShown
    // Fixed layout: the page raster (pdf.js canvas / comic image) lands after 'load'; wait for it so the
    // timing is "first page actually painted", not "frame created".
    if (this.fixed) {
      const painted = () => this.contents().some(({ doc }) => doc.querySelector('#canvas canvas') || [...doc.images].some(i => i.complete && i.naturalWidth))
      const end = tShown + 15000
      while (!painted() && performance.now() < end) await new Promise(r => setTimeout(r, 4))
      tShown = performance.now()
      if (!painted()) this.paintTimeout = true
    }
    this.timing = { engine_ms: +(tEngine - t0).toFixed(1), parse_ms: +(tParsed - tEngine).toFixed(1), first_page_ms: +(tShown - tParsed).toFixed(1), total_ms: +(tShown - t0).toFixed(1), located_ms: +(tLocated - tParsed).toFixed(1), ...(waited === 'ok' ? {} : { located: waited }), ...(this.paintTimeout ? { painted: false } : {}) }
    return {
      title: langStr(book.metadata?.title), author: contributor(book.metadata?.author), toc: this.toc, highlights: null,
      fixed: this.fixed, sections: book.sections.length, caps: this.caps, timing: this.timing,
    }
  }

  destroy() {
    clearTimeout(this.flashT); this.searchGen++
    try { this.view?.close() } catch {}
    try {
      const done = this.view?.book?.destroy?.()
      if (done?.then) pdfClosing = done.catch(() => {})
    } catch {}
    this.view?.remove(); this.host.replaceChildren()
  }

  setTypo(t) {
    const r = this.view?.renderer; if (!r) return
    const th = THEMES[t.theme] || THEMES.paper
    if (this.fixed) {
      r.setAttribute('zoom', t.zoom === 'fit-width' ? 'fit-width' : 'fit-page')
      return
    }
    r.setAttribute('flow', t.layout === 'scroll' ? 'scrolled' : 'paginated')
    r.setAttribute('gap', Math.round(Math.max(2, Math.min(14, t.margin / 12))) + '%')
    r.setAttribute('margin', '28px')
    r.setAttribute('max-inline-size', (t.layout === 'scroll' ? 760 : 680) + 'px')
    r.setAttribute('max-column-count', '2')
    r.setStyles?.(css(t))
    this.host.style.setProperty('--overlayer-highlight-opacity', th.dark ? '.32' : '.5')
    this.host.style.setProperty('--overlayer-highlight-blend-mode', th.dark ? 'normal' : 'multiply')
  }

  #frameOffset(doc) {
    const fe = doc?.defaultView?.frameElement
    return fe ? fe.getBoundingClientRect() : { left: 0, top: 0 }
  }
  #rectOf(range) {
    const r = range.getBoundingClientRect()
    const f = this.#frameOffset(range.startContainer?.ownerDocument || range.ownerDocument)
    return { left: r.left + f.left, top: r.top + f.top, right: r.right + f.left, bottom: r.bottom + f.top, width: r.width, height: r.height }
  }

  #onLoad({ doc, index }) {
    doc.addEventListener('keydown', e => this.cb.key(e))
    doc.addEventListener('mousemove', () => this.cb.activity())
    doc.addEventListener('pointerdown', () => { this.sel = null; this.cb.pointerDown() })
    doc.addEventListener('pointerup', () => setTimeout(() => {
      const s = doc.getSelection()
      if (!s || !s.rangeCount || s.isCollapsed) return
      const range = s.getRangeAt(0)
      if (!range.toString().trim()) return
      this.sel = { index, range: range.cloneRange(), doc }
      this.cb.select({ rect: this.#rectOf(range), text: range.toString() })
    }, 10))
  }

  #onRelocate(d) {
    this.loc = d
    const label = d.tocItem?.label?.trim() || ''
    const tocIdx = d.tocItem?.href ? this.toc.findIndex(x => x.target === d.tocItem.href) : -1
    const loc = d.location
    const n = this.view.book.sections.length
    const page = this.fixed ? (d.section?.current ?? null) : null
    this.cb.relocate({
      fraction: d.fraction ?? 0, chapterLabel: label, tocIdx,
      left: this.fixed && page != null ? t('第 {n} / {total} 页', { n: page + 1, total: n })
        : loc ? t('位置 {n} / {total}', { n: (loc.current ?? 0) + 1, total: loc.total ?? '?' }) : '',
      minutes: d.time?.section != null ? Math.max(1, Math.round(d.time.section)) : null,
      ticks: this.fixed ? [] : (this.view.getSectionFractions?.() || []).slice(1, -1).map(f => ({ f, label: '' })),
      tocFracs: null, cfi: d.cfi,
    })
  }

  // ---------- footnotes ----------
  #onLink(e) {
    const { a, href } = e.detail
    const kind = a ? noteRefKind(a) : null
    if (!kind || this.fixed) return               // ordinary link: let foliate navigate
    e.preventDefault()
    const rect = (() => { const r = a.getBoundingClientRect(), f = this.#frameOffset(a.ownerDocument); return { left: r.left + f.left, top: r.top + f.top, right: r.right + f.left, bottom: r.bottom + f.top, width: r.width, height: r.height } })()
    this.footnote(href).then(text => {
      if (text) this.cb.footnote({ rect, text, href })
      else this.followLink(href)
    }).catch(err => { console.warn('footnote', err); this.followLink(href) })
  }
  /** Text of the note an href points at ('' when it can't be extracted). */
  async footnote(href) {
    const book = this.view.book
    const { index, anchor } = await book.resolveHref(href)
    const sec = book.sections[index]
    if (!sec?.createDocument || typeof anchor !== 'function') return ''
    const doc = await sec.createDocument()
    let el = null
    try { el = anchor(doc) } catch {}
    if (!el || el === doc || el === doc.body || el === doc.documentElement) return ''
    return noteText(doc, el).slice(0, 4000)
  }
  followLink(href) { return this.view?.goTo(href) }

  // ---------- navigation ----------
  next() { return this.view?.next() }
  prev() { return this.view?.prev() }
  right() { return this.view?.goRight() }
  left() { return this.view?.goLeft() }
  goTo(target) { return this.view?.goTo(target) }
  goToFraction(f) { return this.view?.goToFraction(Math.max(0, Math.min(1, f || 0))) }

  // ---------- selection & highlights ----------
  hasSelection() {
    const s = this.sel?.doc.getSelection()
    return !!(s && s.rangeCount && !s.isCollapsed)
  }
  clearSelection() { try { this.view?.deselect() } catch {} this.sel = null }

  highlight(color) {
    if (!this.sel || !this.caps?.highlights) return null
    const { index, range, doc } = this.sel
    const text = range.toString().trim(); if (!text) return null
    let cfi
    try { cfi = this.view.getCFI(index, range) } catch (e) { console.warn('getCFI', e); return null }
    const ann = { value: cfi, color, index }
    this.anns.set(cfi, ann)
    this.view.addAnnotation(ann).catch(e => console.warn('addAnnotation', e))
    let offset = 0
    try { const pre = doc.createRange(); pre.setStart(doc.body, 0); pre.setEnd(range.startContainer, range.startOffset); offset = pre.toString().length } catch {}
    const chapter = this.view.getProgressOf?.(index, range)?.tocItem?.label?.trim() || this.loc?.tocItem?.label?.trim() || t('第 {n} 节', { n: index + 1 })
    this.clearSelection()
    return { id: cfi, color, text, chapter, order: index * 1e8 + offset, index }
  }
  recolor(id, color) { const a = this.anns.get(id); if (!a) return; a.color = color; this.view.addAnnotation(a).catch(() => {}) }
  setNote(id, has) { const a = this.anns.get(id); if (!a) return; a.note = !!has; this.view.addAnnotation(a).catch(() => {}) }
  remove(id) { const a = this.anns.get(id); if (!a) return; this.anns.delete(id); this.drawn.delete(id); this.view.deleteAnnotation(a).catch(() => {}) }
  reveal(id) { return this.view?.goTo(id) }
  /** Has the highlight been drawn into a rendered section? */
  isDrawn(id) { return this.drawn.has(id) }
  /** Briefly outline a highlight (after opening at it from another screen). */
  flash(id) {
    const a = this.anns.get(id); if (!a || !this.view) return
    a.flash = true; this.view.addAnnotation(a).catch(() => {})
    clearTimeout(this.flashT)
    this.flashT = setTimeout(() => { a.flash = false; this.view?.addAnnotation(a).catch(() => {}) }, 1800)
  }

  // ---------- bookmarks ----------
  /** Bookmark anchor for the current page: the start of the visible range (a point CFI). */
  here() {
    const cfi = this.loc?.cfi; if (!cfi) return null
    let point = cfi
    try { point = this.CFI.collapse(cfi) } catch {}
    return { cfi: point, fraction: this.loc.fraction ?? 0, chapter: this.loc.tocItem?.label?.trim() || '' }
  }
  /** Is `cfi` (a bookmark point) on the currently visible page? */
  isHere(cfi) {
    const cur = this.loc?.cfi; if (!cfi || !cur) return false
    try {
      const { compare, collapse } = this.CFI
      const p = collapse(cfi)
      return compare(p, collapse(cur)) >= 0 && compare(p, collapse(cur, true)) <= 0
    } catch { return cfi === cur }
  }

  // ---------- in-book search ----------
  /** Search the whole book. Matches are outlined in the text as sections render. Returns all results,
   *  or null if superseded by another search / clearSearch(). onResults gets the growing list. */
  async search(query, { onProgress, onResults, index } = {}) {
    const gen = ++this.searchGen
    const results = []
    if (!this.caps?.search || !query?.trim()) { this.view?.clearSearch(); return results }
    const iter = this.view.search({ query: query.trim(), ...(Number.isInteger(index) ? { index } : {}), draw: this.Overlayer.outline, drawOptions: { color: '#C2410C', width: 2, radius: 3 } })
    for await (const r of iter) {
      if (gen !== this.searchGen) return null
      if (r === 'done') break
      if (r.progress != null) onProgress?.(r.progress)
      if (r.subitems) {
        for (const s of r.subitems) results.push({ cfi: s.cfi, pre: s.excerpt?.pre || '', match: s.excerpt?.match || '', post: s.excerpt?.post || '', label: (r.label || '').trim() })
        onResults?.(results.slice())
        if (results.length >= MAX_RESULTS) break
      } else if (r.cfi) {   // single-section search (index) yields matches directly
        results.push({ cfi: r.cfi, pre: r.excerpt?.pre || '', match: r.excerpt?.match || '', post: r.excerpt?.post || '', label: '' })
        onResults?.(results.slice())
        if (results.length >= MAX_RESULTS) break
      }
    }
    onProgress?.(1)
    return gen === this.searchGen ? results : null
  }
  /** Jump to a search result and select its text. */
  showResult(r) { return this.view?.select(r.cfi) }
  clearSearch() { this.searchGen++; try { this.view?.clearSearch() } catch {} }

  // ---------- introspection (bench probes / regression set) ----------
  /** Rendered section documents: [{index, doc}]. */
  contents() { return (this.view?.renderer?.getContents?.() || []).filter(c => c.doc).map(({ index, doc }) => ({ index, doc })) }
  /** [{index, linear, size}] */
  sections() { return (this.view?.book?.sections || []).map((s, index) => ({ index, linear: s.linear !== 'no', size: s.size ?? 0, text: !!s.createDocument })) }
  /** Make `range` (in a rendered section) the current selection target for highlight(). */
  selectRange(index, range) { const c = this.contents().find(x => x.index === index); if (!c) return false; this.sel = { index, range, doc: c.doc }; return true }
  cfiOf(index, range) { return this.view.getCFI(index, range) }
  /** Go to a CFI and resolve it in the rendered document: {index, range, text}. */
  async resolve(cfi) {
    const { index, anchor } = await this.view.resolveCFI(cfi)
    await this.view.goTo(cfi)
    const c = this.contents().find(x => x.index === index)
    if (!c) return { index, range: null, text: null }
    const range = anchor(c.doc)
    return { index, range, text: range?.toString?.() ?? null }
  }
  /** Section index a CFI points into (no navigation); null if it doesn't resolve. */
  async sectionOf(cfi) { try { const r = await this.view.resolveCFI(cfi); return Number.isInteger(r?.index) ? r.index : null } catch { return null } }
  /** Note references (footnote/endnote links) found in the first sections: [{index, href}] (href resolved, as in 'link'). */
  async noteRefs(max = 10, maxSections = 80) {
    const out = [], secs = this.view?.book?.sections || []
    for (let i = 0; i < secs.length && i < maxSections && out.length < max; i++) {
      const s = secs[i]; if (!s.createDocument) continue
      let doc; try { doc = await s.createDocument() } catch { continue }
      for (const a of doc.querySelectorAll('a[href]')) {
        if (noteRefKind(a) !== 'yes') continue
        const raw = a.getAttribute('href')
        out.push({ index: i, href: s.resolveHref?.(raw) ?? raw, label: a.textContent.trim() })
        if (out.length >= max) break
      }
    }
    return out
  }
  /** Plain text of a section (loads it without rendering). */
  async textOf(index) {
    const s = this.view.book.sections[index]
    if (!s?.createDocument) return ''
    return (await s.createDocument()).body?.textContent || ''
  }
}
