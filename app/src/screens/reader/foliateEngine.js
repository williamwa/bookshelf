// Real-book engine: wraps <foliate-view> (vendored at /foliate-js, loaded at runtime — patterns from src/reader.js).
// Same interface as DemoEngine.
import { FONTS, HL, THEMES } from './consts.js'
import { t } from '../../i18n.js'

let loading
// Path built at runtime: Vite dev refuses string-literal imports of files under /public.
const FOLIATE = '/foliate-js/'
function loadFoliate() {
  loading ||= (async () => {
    await import(/* @vite-ignore */ FOLIATE + 'view.js')
    const [{ Overlayer }, CFI] = await Promise.all([import(/* @vite-ignore */ FOLIATE + 'overlayer.js'), import(/* @vite-ignore */ FOLIATE + 'epubcfi.js')])
    return { Overlayer, CFI }
  })().catch(e => { loading = null; throw e })
  return loading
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

export class FoliateEngine {
  kind = 'foliate'
  /** opts: {file, saved: [{id, color, index, note}], lastLocation: cfi} */
  constructor(host, cb, opts) { this.host = host; this.cb = cb; this.opts = opts; this.anns = new Map(); this.sel = null; this.loc = null }

  async open(typo) {
    const { Overlayer, CFI } = await loadFoliate()
    this.CFI = CFI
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
    view.addEventListener('load', e => this.#onLoad(e.detail))
    view.addEventListener('relocate', e => this.#onRelocate(e.detail))
    view.addEventListener('draw-annotation', e => {
      const { draw, annotation } = e.detail
      draw(drawHL, { color: HL[annotation.color] || annotation.color || HL.yellow, note: !!annotation.note, flash: !!annotation.flash })
    })
    view.addEventListener('create-overlay', e => {
      for (const a of this.anns.values()) if (a.index === e.detail.index) view.addAnnotation(a).catch(() => {})
    })
    view.addEventListener('show-annotation', e => {
      const { value, range } = e.detail
      if (this.anns.has(value)) this.cb.mark({ id: value, rect: this.#rectOf(range) })
    })
    await view.open(this.opts.file)
    const book = view.book
    this.toc = flattenToc(book.toc)
    for (const h of this.opts.saved || []) if (h?.id) this.anns.set(h.id, { value: h.id, color: h.color, index: h.index, note: !!h.note })
    this.setTypo(typo)
    await view.init({ lastLocation: this.opts.lastLocation || undefined, showTextStart: true })
    return { title: langStr(book.metadata?.title), author: contributor(book.metadata?.author), toc: this.toc, highlights: null }
  }

  destroy() { clearTimeout(this.flashT); try { this.view?.close() } catch {} this.view?.remove(); this.host.replaceChildren() }

  setTypo(t) {
    const r = this.view?.renderer; if (!r) return
    const th = THEMES[t.theme] || THEMES.paper
    r.setAttribute('flow', t.layout === 'scroll' ? 'scrolled' : 'paginated')
    r.setAttribute('gap', Math.round(Math.max(2, Math.min(14, t.margin / 12))) + '%')
    r.setAttribute('margin', '28px')
    r.setAttribute('max-inline-size', (t.layout === 'scroll' ? 760 : 680) + 'px')
    r.setAttribute('max-column-count', '2')
    r.setStyles?.(css(t))
    this.host.style.setProperty('--overlayer-highlight-opacity', th.dark ? '.32' : '.5')
    this.host.style.setProperty('--overlayer-highlight-blend-mode', th.dark ? 'normal' : 'multiply')
  }

  #rectOf(range) {
    const r = range.getBoundingClientRect()
    const fe = range.startContainer?.ownerDocument?.defaultView?.frameElement
    const f = fe ? fe.getBoundingClientRect() : { left: 0, top: 0 }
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
    const tocIdx = d.tocItem?.href ? this.toc.findIndex(t => t.target === d.tocItem.href) : -1
    const loc = d.location
    this.cb.relocate({
      fraction: d.fraction ?? 0, chapterLabel: label, tocIdx,
      left: loc ? t('位置 {n} / {total}', { n: (loc.current ?? 0) + 1, total: loc.total ?? '?' }) : '',
      minutes: d.time?.section != null ? Math.max(1, Math.round(d.time.section)) : null,
      ticks: (this.view.getSectionFractions?.() || []).slice(1, -1).map(f => ({ f, label: '' })),
      tocFracs: null, cfi: d.cfi,
    })
  }

  next() { return this.view?.next() }
  prev() { return this.view?.prev() }
  right() { return this.view?.goRight() }
  left() { return this.view?.goLeft() }
  goTo(target) { return this.view?.goTo(target) }
  goToFraction(f) { return this.view?.goToFraction(Math.max(0, Math.min(1, f || 0))) }

  hasSelection() {
    const s = this.sel?.doc.getSelection()
    return !!(s && s.rangeCount && !s.isCollapsed)
  }
  clearSelection() { try { this.view?.deselect() } catch {} this.sel = null }

  highlight(color) {
    if (!this.sel) return null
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
  remove(id) { const a = this.anns.get(id); if (!a) return; this.anns.delete(id); this.view.deleteAnnotation(a).catch(() => {}) }
  reveal(id) { this.view?.goTo(id) }
  /** Briefly outline a highlight (after opening at it from another screen). */
  flash(id) {
    const a = this.anns.get(id); if (!a || !this.view) return
    a.flash = true; this.view.addAnnotation(a).catch(() => {})
    clearTimeout(this.flashT)
    this.flashT = setTimeout(() => { a.flash = false; this.view?.addAnnotation(a).catch(() => {}) }, 1800)
  }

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
}
