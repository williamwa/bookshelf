// Built-in paginated / scrolled HTML reader for the demo book (ported from design/reader.html).
// Same interface as FoliateEngine so the React chrome doesn't care which one is running.
import { DEMO } from './demoBook.js'
import { FONTS, HL } from './consts.js'
import { t } from '../../i18n.js'

let seq = 0
const rectOf = r => ({ left: r.left, top: r.top, right: r.right, bottom: r.bottom, width: r.width, height: r.height })

export class DemoEngine {
  kind = 'demo'
  constructor(host, cb) {
    this.host = host; this.cb = cb
    this.page = 0; this.pages = 1; this.step = 1; this.cols = 1; this.scroll = false
    this.range = null
  }

  async open(typo) {
    const root = document.createElement('div')
    root.className = 'rd-dpage'
    root.innerHTML = '<article class="rd-flow"></article>'
    this.host.replaceChildren(root)
    this.root = root; this.flow = root.firstChild
    this.flow.innerHTML = DEMO.chapters.map((c, i) =>
      `<h2 data-ch="${i}"><small>第 ${c[0]} 章</small>${c[1]}</h2>` +
      c[2].map((p, j) => `<p data-ch="${i}" data-p="${j}">${p}</p>`).join('')).join('')
    this.hs = [...this.flow.querySelectorAll('h2')]
    this.toc = DEMO.chapters.map((c, i) => ({ label: `第 ${c[0]} 章　${c[1]}`, target: i, depth: 0 }))

    this.on(this.flow, 'mousedown', () => this.cb.pointerDown())
    this.on(this.flow, 'mouseup', e => setTimeout(() => this.#afterMouseUp(e), 0))
    this.on(this.flow, 'click', e => {
      const a = e.target.closest('a[data-fn]'); if (!a) return
      e.preventDefault()
      this.cb.footnote({ rect: rectOf(a.getBoundingClientRect()), text: DEMO.footnotes[a.dataset.fn] || '' })
    })
    let raf = 0
    this.on(root, 'scroll', () => { if (this.scroll) { cancelAnimationFrame(raf); raf = requestAnimationFrame(() => this.#report()) } })
    this.ro = new ResizeObserver(() => this.paginate())
    this.ro.observe(root)
    this.setTypo(typo)

    // preset highlights (simulate existing notes, incl. one "recovered from Kindle")
    const presets = []
    for (const [ch, pi, sub, color, note, time] of DEMO.presets) {
      const p = this.flow.querySelector(`p[data-ch="${ch}"][data-p="${pi}"]`)
      const tn = p && [...p.childNodes].find(n => n.nodeType === 3 && n.textContent.includes(sub))
      if (!tn) continue
      const r = document.createRange(); const i = tn.textContent.indexOf(sub)
      r.setStart(tn, i); r.setEnd(tn, i + sub.length)
      const h = this.#wrap(r, color)
      if (h) { if (note) this.setNote(h.id, true); presets.push({ ...h, note, time }) }
    }
    requestAnimationFrame(() => this.paginate(false))
    return { title: DEMO.title, author: DEMO.author, toc: this.toc, highlights: presets }
  }

  on(el, ev, fn) { el.addEventListener(ev, fn); (this.offs ||= []).push(() => el.removeEventListener(ev, fn)) }
  destroy() { this.ro?.disconnect(); this.offs?.forEach(f => f()); this.host.replaceChildren() }

  // ---- typography / layout ----
  setTypo(t) {
    const s = this.root.style, mine = t.mode !== 'pub'
    s.setProperty('--fs', (mine ? t.fs : 18) + 'px')
    s.setProperty('--lh', mine ? t.lh : 1.75)
    s.setProperty('--font', mine ? (FONTS[t.font] || FONTS.serif).css : FONTS.serif.css)
    s.setProperty('--margin', t.margin + 'px')
    this.root.classList.toggle('spaced', mine && t.para === 'spaced')
    this.root.classList.toggle('left', mine && t.align === 'left')
    const scroll = t.layout === 'scroll'
    if (scroll !== this.scroll) {
      const frac = this.fraction()
      this.scroll = scroll; this.root.classList.toggle('scroll', scroll)
      requestAnimationFrame(() => { this.paginate(); this.goToFraction(frac) })
    } else requestAnimationFrame(() => this.paginate())
  }

  paginate(keepRatio = true) {
    const { flow, root } = this
    if (!flow) return
    if (this.scroll) {
      flow.style.columnWidth = flow.style.columnGap = flow.style.width = flow.style.transform = ''
      this.#report(); return
    }
    const ratio = this.pages > 1 ? this.page / (this.pages - 1) : 0
    const W = root.clientWidth; if (!W) return
    this.cols = W >= 760 ? 2 : 1
    const gap = this.cols === 2 ? Math.max(56, W * 0.08) : 80
    const colW = this.cols === 2 ? (W - gap) / 2 : W
    flow.style.columnWidth = colW + 'px'; flow.style.columnGap = gap + 'px'; flow.style.width = W + 'px'
    this.step = W + gap
    this.pages = Math.max(1, Math.ceil((flow.scrollWidth + gap - 1) / this.step))
    if (keepRatio) this.page = Math.round(ratio * (this.pages - 1))
    this.go(this.page, true)
  }

  go(p, instant) {
    if (this.scroll) return
    this.page = Math.max(0, Math.min(this.pages - 1, p))
    if (instant) { this.flow.style.transition = 'none'; requestAnimationFrame(() => { if (this.flow) this.flow.style.transition = '' }) }
    this.flow.style.transform = `translateX(${-this.page * this.step}px)`
    this.#report()
  }

  #pageOf(el) {
    const fr = this.flow.getBoundingClientRect(), r = el.getBoundingClientRect()
    return Math.max(0, Math.floor((r.left - fr.left + 2) / this.step))
  }
  #fracOf(el) {
    if (this.scroll) { const max = this.root.scrollHeight - this.root.clientHeight; return max > 0 ? Math.min(1, el.offsetTop / max) : 0 }
    return this.pages > 1 ? this.#pageOf(el) / (this.pages - 1) : 0
  }
  fraction() {
    if (this.scroll) { const max = this.root.scrollHeight - this.root.clientHeight; return max > 0 ? this.root.scrollTop / max : 1 }
    return this.pages > 1 ? this.page / (this.pages - 1) : 1
  }
  #curChapter() {
    let cur = 0
    if (this.scroll) { const y = this.root.scrollTop + 40; this.hs.forEach((h, i) => { if (h.offsetTop <= y) cur = i }) }
    else this.hs.forEach((h, i) => { if (this.#pageOf(h) <= this.page) cur = i })
    return cur
  }

  #report() {
    const ch = this.#curChapter(), c = DEMO.chapters[ch]
    let minutes, left
    if (this.scroll) {
      const next = this.hs[ch + 1], end = next ? next.offsetTop : this.root.scrollHeight
      minutes = Math.max(1, Math.round((end - this.root.scrollTop) / 900))
      left = t('第 {n} / {total} 章', { n: ch + 1, total: this.hs.length })
    } else {
      const next = this.hs[ch + 1], endP = next ? this.#pageOf(next) : this.pages
      minutes = Math.max(1, ((endP - this.page) * this.cols * 1.2) | 0)
      left = t('第 {n} / {total} 屏', { n: this.page + 1, total: this.pages })
    }
    this.cb.relocate({
      fraction: this.fraction(), chapterLabel: `第 ${c[0]} 章 ${c[1]}`, tocIdx: ch, left, minutes,
      ticks: this.hs.slice(1).map(h => ({ f: this.#fracOf(h), label: h.lastChild?.textContent || '' })),
      tocFracs: this.hs.map(h => this.#fracOf(h)),
    })
  }

  // ---- navigation ----
  next() { this.scroll ? this.root.scrollBy({ top: this.root.clientHeight * 0.9, behavior: 'smooth' }) : this.go(this.page + 1) }
  prev() { this.scroll ? this.root.scrollBy({ top: -this.root.clientHeight * 0.9, behavior: 'smooth' }) : this.go(this.page - 1) }
  right() { this.next() } left() { this.prev() }
  goTo(target) {
    const h = this.hs[target]; if (!h) return
    this.scroll ? h.scrollIntoView({ behavior: 'smooth' }) : this.go(this.#pageOf(h))
  }
  goToFraction(f) {
    f = Math.max(0, Math.min(1, f || 0))
    if (this.scroll) this.root.scrollTop = f * (this.root.scrollHeight - this.root.clientHeight)
    else this.go(Math.round(f * (this.pages - 1)))
  }

  // ---- selection & highlights ----
  #afterMouseUp(e) {
    const s = window.getSelection()
    if (s.rangeCount && !s.isCollapsed && this.flow.contains(s.anchorNode) && s.toString().trim()) {
      this.range = s.getRangeAt(0).cloneRange()
      this.cb.select({ rect: rectOf(this.range.getBoundingClientRect()), text: this.range.toString() })
      return
    }
    const m = e.target.closest?.('mark.rd-hl')
    if (m) this.cb.mark({ id: m.dataset.id, rect: rectOf(m.getBoundingClientRect()) })
  }
  hasSelection() {
    const s = window.getSelection()
    return !!(s.rangeCount && !s.isCollapsed && this.flow.contains(s.anchorNode))
  }
  clearSelection() { window.getSelection().removeAllRanges(); this.range = null }

  highlight(color) {
    let r = this.range
    if (this.hasSelection()) r = window.getSelection().getRangeAt(0).cloneRange()
    if (!r || !r.toString().trim()) return null
    const h = this.#wrap(r, color)
    this.clearSelection()
    return h
  }
  #wrap(range, color) {
    const text = range.toString().trim(); if (!text) return null
    const id = 'd' + (++seq)
    const startEl = range.startContainer.nodeType === 1 ? range.startContainer : range.startContainer.parentNode
    const p = startEl.closest?.('[data-ch]')
    const ch = p ? +p.dataset.ch : 0, pi = p?.dataset.p ? +p.dataset.p : 0
    const order = ch * 1e6 + pi * 1e3 + (range.startOffset || 0)
    const rootNode = range.commonAncestorContainer.nodeType === 1 ? range.commonAncestorContainer : range.commonAncestorContainer.parentNode
    const walker = document.createTreeWalker(rootNode, NodeFilter.SHOW_TEXT)
    const nodes = []
    while (walker.nextNode()) { const n = walker.currentNode; if (range.intersectsNode(n) && n.textContent.trim() !== '') nodes.push(n) }
    const sc = range.startContainer, so = range.startOffset, ec = range.endContainer, eo = range.endOffset
    nodes.forEach(n => {
      let s = 0, e = n.length
      if (n === sc) s = so
      if (n === ec) e = eo
      if (s >= e) return
      const mid = n.splitText(s); mid.splitText(e - s)
      const m = document.createElement('mark')
      m.className = 'rd-hl'; m.dataset.id = id; m.style.setProperty('--c', HL[color] || color)
      mid.parentNode.insertBefore(m, mid); m.appendChild(mid)
    })
    const c = DEMO.chapters[ch]
    return { id, color, text, chapter: `第 ${c[0]} 章 · ${c[1]}`, chapterIdx: ch, order }
  }
  #marks(id) { return [...this.flow.querySelectorAll(`mark.rd-hl[data-id="${id}"]`)] }
  recolor(id, color) { this.#marks(id).forEach(m => m.style.setProperty('--c', HL[color] || color)) }
  setNote(id, has) { this.#marks(id).forEach(m => m.classList.toggle('has-note', !!has)) }
  remove(id) { this.#marks(id).forEach(m => m.replaceWith(...m.childNodes)); this.flow.normalize() }
  reveal(id) {
    const m = this.#marks(id)[0]; if (!m) return
    this.scroll ? m.scrollIntoView({ behavior: 'smooth', block: 'center' }) : this.go(this.#pageOf(m))
    setTimeout(() => { m.classList.remove('flash'); void m.offsetWidth; m.classList.add('flash') }, 300)
  }
}
