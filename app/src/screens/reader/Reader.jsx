// Reader screen (UI.md §4.4–4.6), ported from design/reader.html. Rendered full-window (no shell).
// Content: real file via foliate-js when bookfile:// serves it; otherwise the built-in demo book.
import { useEffect, useLayoutEffect, useMemo, useRef, useState } from 'react'
import { get, goBack, nav, openOverlay } from '../../store.js'
import { annDel, annPut, bookDetail, bookFileUrl, readerPrefsGet, readerPrefsSet, readingGet, saveProgress, windowButtons, windowButtonsInfo, openExternal } from '../../api.js'
import { Icon, toast, MOD } from '../../ui/kit.jsx'
import { DemoEngine } from './demoEngine.js'
import { FoliateEngine } from './foliateEngine.js'
import { DEFAULT_TYPO, FONTS, HL, HL_KEYS, HL_NAMES, READABLE, THEMES } from './consts.js'
import { lang, t, tn } from '../../i18n.js'
import './reader.css'
import { errMsg } from '../../errors.js'

const LS_TYPO = 'bs-reader-typo' // pre-slice-5 global typography (localStorage); migrated into reader prefs once
const lsGet = (k, d) => { try { const v = JSON.parse(localStorage.getItem(k)); return v ?? d } catch { return d } }
const lsSet = (k, v) => { try { localStorage.setItem(k, JSON.stringify(v)) } catch {} }

// ---------- reading data (api.js "reading data"; persisted for real books only, never for the demo book) ----------
const locale = () => ({ zh: 'zh-CN', ar: 'ar-u-nu-latn' })[lang()] || lang()
/** Short localized time label: today → 14:05; this year → Mar 3 / 3月3日; else with year. */
function timeLabel(ms) {
  if (!ms) return ''
  const d = new Date(ms), now = new Date()
  if (d.toDateString() === now.toDateString()) return d.toLocaleTimeString(locale(), { hour: '2-digit', minute: '2-digit' })
  return d.toLocaleDateString(locale(), d.getFullYear() === now.getFullYear() ? { month: 'short', day: 'numeric' } : { year: 'numeric', month: 'short', day: 'numeric' })
}
/** Stored ann (kind 'hl') → reader/engine highlight. */
const annToHl = a => ({ id: a.id, cfi: a.cfi ?? a.id, color: a.color || 'yellow', index: a.extra?.index, text: a.text || '', chapter: a.chapter || '',
  order: a.pos ?? 0, note: a.note || '', fraction: a.fraction ?? null, created: a.created, time: timeLabel(a.created),
  extra: a.extra && typeof a.extra === 'object' ? a.extra : null, source: a.extra?.source === 'kindle' || a.extra?.source === 'kobo' ? a.extra.source : 'reader' })
/** Reader highlight → stored ann. `created` is omitted when unknown (the store fills it). */
function hlToAnn(h) {
  // cfi '' = unlocated (Kobo / Calibre-imported highlight without a position): keep it that way
  const a = { id: h.id, kind: 'hl', cfi: h.cfi ?? h.id, color: h.color || 'yellow', text: h.text || '', note: h.note || '', chapter: h.chapter || '',
    pos: Number(h.order) || 0, fraction: h.fraction ?? null, extra: null }
  // keep whatever else the store had in extra (source, tags, …)
  const extra = { ...(h.extra || {}), ...(h.index != null ? { index: h.index } : {}) }
  if (Object.keys(extra).length) a.extra = extra
  if (h.created) a.created = h.created
  return a
}
const annToBm = a => ({ id: a.id, cfi: a.cfi, fraction: a.fraction ?? 0, chapter: a.chapter || '', created: a.created, time: timeLabel(a.created) })
const bmToAnn = b => {
  const a = { id: b.id, kind: 'bookmark', cfi: b.cfi, color: null, text: '', note: '', chapter: b.chapter || '',
    pos: Math.round((b.fraction || 0) * 1e9), fraction: b.fraction ?? null, extra: null }
  if (b.created) a.created = b.created
  return a
}

/** One-time import of what the pre-store reader kept in localStorage (bs-rd-hl-<id>, bs-rd-pos-<id>).
 *  Only when the store has nothing for the book yet; keys are removed once everything was written. */
async function migrateLegacy(id, rd) {
  const kHl = `bs-rd-hl-${id}`, kPos = `bs-rd-pos-${id}`
  let rawHl, rawPos
  try { rawHl = localStorage.getItem(kHl); rawPos = localStorage.getItem(kPos) } catch { return rd }
  if (rawHl == null && rawPos == null) return rd
  if (rd.anns?.length || rd.cfi) return rd       // store already has data for this book: leave the old keys alone
  const hls = (lsGet(kHl, []) || []).filter(h => h?.id), pos = lsGet(kPos, null)
  const anns = []
  for (const h of hls) anns.push(await annPut(id, hlToAnn(h)) || hlToAnn(h))
  if (typeof pos === 'string' && pos) await saveProgress(id, pos, 0)
  try { localStorage.removeItem(kHl); localStorage.removeItem(kPos) } catch {}
  return { ...rd, cfi: typeof pos === 'string' ? pos : rd.cfi, anns }
}

/** Reader prefs: DEFAULT_TYPO ← global ← this book's override ("仅本书"). The pre-slice-5 localStorage
 *  typography is imported as the global set once (only when the data dir has none; the key is left alone). */
async function loadPrefs(id) {
  let p = null
  try { p = await readerPrefsGet(id ?? null) } catch (e) { console.warn('readerPrefsGet', e) }
  let global = p?.global || null
  if (!global) {
    const legacy = lsGet(LS_TYPO, null)
    if (legacy && typeof legacy === 'object') { global = legacy; readerPrefsSet(null, legacy).catch(() => {}) }
  }
  return { typo: { ...DEFAULT_TYPO, ...(global || {}), ...(p?.book || {}) }, scope: p?.book ? 'book' : 'all' }
}
const DEMO_CAPS = { fixed: false, highlights: true, search: false, scrolled: true, typography: true }

async function loadBookFile(id, want) {
  const d = await bookDetail(id).catch(() => null)
  const fmts = (d?.formats || []).map(f => String(f?.fmt || '').toUpperCase()).filter(Boolean)
  want = String(want || '').toUpperCase()
  const fmt = READABLE.includes(want) && fmts.includes(want) ? want : READABLE.find(f => fmts.includes(f))
  if (!fmt) return { detail: d, reason: fmts.length ? t('暂不支持在阅读器中打开 {formats}', { formats: fmts.join(' / ') }) : t('这本书没有可读的文件') }
  const url = bookFileUrl(id, fmt)
  if (!url || d?.demo) return { detail: d, reason: t('浏览器预览模式无法读取书库文件') }
  try {
    const res = await fetch(url)
    if (!res.ok) throw new Error(`HTTP ${res.status}`)
    const blob = await res.blob()
    if (!blob.size) throw new Error('empty')
    return { detail: d, fmt, file: new File([blob], `book.${fmt === 'TXT' ? 'epub' : fmt.toLowerCase()}`, { type: blob.type }) }
  } catch (e) {
    console.warn('bookfile', e)
    return { detail: d, reason: t('书库文件服务（bookfile://）暂不可用：{error}', { error: errMsg(e) }) }
  }
}

/** liveRef.skip sentinel: don't save progress (a jump is in flight). */
const HOLD = Symbol('hold')

export function Reader({ params = {} }) {
  const id = params.id
  const hostRef = useRef(null), engRef = useRef(null)
  // liveRef: {id, skip} while a real (foliate) book is open; null for the demo book → nothing is saved.
  const liveRef = useRef(null), progRef = useRef(null), progT = useRef(0)
  const [typo, setTypo] = useState(DEFAULT_TYPO)
  const typoRef = useRef(typo); typoRef.current = typo
  const [scope, setScope] = useState('all')        // typography applies to 'all' books or this 'book' only
  // {loaded, id, last (JSON of what's stored), t (debounce timer), pending}
  const prefsRef = useRef({ loaded: false, id: null, last: '', t: 0, pending: null })
  const [caps, setCaps] = useState(DEMO_CAPS)
  const [phase, setPhase] = useState('loading')
  const [src, setSrc] = useState(null)            // {kind:'foliate'|'demo', fmt?, reason?}
  const [meta, setMeta] = useState({ title: params.title || '', author: '' })
  const [toc, setToc] = useState([])
  const [loc, setLoc] = useState({ fraction: 0, chapterLabel: '', left: '', minutes: null, ticks: [], tocIdx: -1, tocFracs: null })
  const [hls, setHls] = useState([])
  const [bms, setBms] = useState([])               // bookmarks {id, cfi, fraction, chapter, created, time}
  const [tocOpen, setTocOpen] = useState(false)
  const [notesOpen, setNotesOpen] = useState(false)
  const [side, setSide] = useState(null)          // {kind:'ai'|'dict', text} shown instead of notes list
  const [typoOpen, setTypoOpen] = useState(false)
  const [bar, setBar] = useState(null)            // {mode:'new'|'mark', rect, id?, text?}
  const [noteFor, setNoteFor] = useState(null)    // {id, rect}
  const [fn, setFn] = useState(null)              // footnote popover {rect, text, href?}
  const [leftTab, setLeftTab] = useState('toc')   // left panel: 'toc' | 'search'
  const [sq, setSq] = useState('')                // search query
  const [sres, setSres] = useState(null)          // search results [{cfi, pre, match, post, label}] | null (not searched)
  const [sprog, setSprog] = useState(1)           // search progress 0..1 (1 = idle/done)
  const [scur, setScur] = useState(-1)            // index of the result last jumped to
  const searchIn = useRef(null)
  const [idle, setIdle] = useState(false)
  const [help, setHelp] = useState(() => !lsGet('bs-reader-help-off', false))

  // ---------- engine callbacks (always call latest closures) ----------
  const cbRef = useRef({})
  const cb = useMemo(() => Object.fromEntries(['relocate', 'select', 'mark', 'pointerDown', 'footnote', 'key', 'activity', 'externalLink']
    .map(k => [k, (...a) => cbRef.current[k]?.(...a)])), [])

  // ---------- open book ----------
  useEffect(() => {
    let dead = false, eng = null
    setPhase('loading'); setHls([]); setBms([]); setBar(null); setNoteFor(null); setSide(null); setFn(null)
    setSres(null); setSq(''); setScur(-1); setSprog(1)
    liveRef.current = null
    prefsRef.current = { loaded: false, id: null, last: '', t: 0, pending: null }
    ;(async () => {
      const prefsP = loadPrefs(id)
      let r = { reason: t('没有指定书籍') }
      if (id != null) r = await loadBookFile(id, params.fmt).catch(e => ({ reason: errMsg(e) }))
      const pr = await prefsP
      if (dead) return
      typoRef.current = pr.typo; setTypo(pr.typo); setScope(pr.scope)
      prefsRef.current = { loaded: true, id: id ?? null, last: JSON.stringify([pr.typo, pr.scope]), t: 0, pending: null }
      if (r.detail) setMeta(m => ({ title: r.detail.title || m.title, author: (r.detail.authors || []).join(' & ') }))
      let info = null
      if (r.file) {
        let rd = null
        try {
          rd = await readingGet(id, true)
          try { rd = await migrateLegacy(id, rd) } catch (e) { console.warn('migrate', e); toast(t('旧笔记导入失败：{error}', { error: errMsg(e) }), { icon: 'x', ms: 6000 }) }
        } catch (e) {
          console.warn('readingGet', e)
          toast(t('无法读取阅读记录：{error}', { error: errMsg(e) }), { icon: 'x', ms: 6000 })
        }
        if (dead) return
        const anns = rd?.anns || []
        const saved = anns.filter(a => a.kind === 'hl').map(annToHl)
        try {
          eng = new FoliateEngine(hostRef.current, cb, { file: r.file, saved, lastLocation: params.cfi || rd?.cfi || null })
          info = await eng.open(typoRef.current)
          if (dead) { eng.destroy(); return }
          setSrc({ kind: 'foliate', fmt: r.fmt })
          setHls(saved)
          setBms(anns.filter(a => a.kind === 'bookmark').map(annToBm))
          // Opened at a given CFI (from the notes/book page): don't save that landing page as the reading
          // position — only once the user actually moves away from it.
          liveRef.current = { id, skip: params.cfi ? (eng.loc?.cfi || null) : null }
          if (params.cfi && saved.some(h => h.id === params.cfi)) { const e2 = eng; setTimeout(() => { if (!dead) e2.flash(params.cfi) }, 250) }
        } catch (e) {
          console.warn('foliate open', e); try { eng?.destroy() } catch {}
          eng = null; r.reason = t('无法解析 {fmt} 文件（{error}）', { fmt: r.fmt, error: errMsg(e) })
        }
      }
      if (!eng) {
        eng = new DemoEngine(hostRef.current, cb)
        info = await eng.open(typoRef.current)
        if (dead) { eng.destroy(); return }
        setSrc({ kind: 'demo', reason: r.reason })
        setHls(info.highlights || [])
      }
      engRef.current = eng
      setCaps(eng.caps || DEMO_CAPS)
      setMeta(m => ({ title: (eng.kind === 'demo' ? info.title : info.title || m.title) || m.title, author: (eng.kind === 'demo' ? info.author : m.author || info.author) || '' }))
      setToc(info.toc || [])
      setPhase('ready')
    })()
    return () => { dead = true; flushProgress(); flushPrefs(); liveRef.current = null; engRef.current = null; try { eng?.destroy() } catch {} }
  }, [id, params.fmt, params.cfi, cb])

  useEffect(() => { engRef.current?.setTypo(typo); queuePrefs(typo, scope) }, [typo, scope]) // eslint-disable-line react-hooks/exhaustive-deps

  // ---------- reader prefs (global or 仅本书) ----------
  function flushPrefs() {
    const p = prefsRef.current
    clearTimeout(p.t)
    const job = p.pending; p.pending = null
    if (!job) return
    const write = job.scope === 'book' && job.id != null
      ? readerPrefsSet(job.id, job.typo)
      : (job.id != null && job.dropBook ? readerPrefsSet(job.id, null) : Promise.resolve()).then(() => readerPrefsSet(null, job.typo))
    write.catch(e => { console.warn('readerPrefsSet', e); toast(t('排版设置保存失败：{error}', { error: errMsg(e) }), { icon: 'x' }) })
  }
  function queuePrefs(tp, sc, dropBook = false) {
    const p = prefsRef.current
    if (!p.loaded) return
    const key = JSON.stringify([tp, sc])
    if (key === p.last && !dropBook) return
    p.last = key
    p.pending = { id: p.id, typo: tp, scope: sc, dropBook: dropBook || !!p.pending?.dropBook }
    clearTimeout(p.t); p.t = setTimeout(flushPrefs, 300)
  }
  /** 应用到所有书 / 仅本书. Switching back to "all" drops the book's override and makes the current settings global. */
  const changeScope = sc => {
    if (sc === scope || (sc === 'book' && prefsRef.current.id == null)) return
    setScope(sc)
    if (sc === 'all') queuePrefs(typo, sc, true)
    toast(sc === 'book' ? t('排版仅应用到本书') : t('排版应用到所有书'), { icon: 'done' })
  }

  // ---------- persistence ----------
  function flushProgress() {
    clearTimeout(progT.current)
    const p = progRef.current; if (!p) return
    progRef.current = null
    saveProgress(p.id, p.cfi, p.fraction).catch(e => { console.warn('saveProgress', e); toast(t('阅读进度保存失败：{error}', { error: errMsg(e) }), { icon: 'x' }) })
  }
  const queueProgress = l => {
    const live = liveRef.current
    if (!live || !l.cfi) return
    if (live.skip) { if (live.skip === HOLD || l.cfi === live.skip) return; live.skip = null }
    progRef.current = { id: live.id, cfi: l.cfi, fraction: l.fraction || 0 }
    clearTimeout(progT.current); progT.current = setTimeout(flushProgress, 1000)
  }
  useEffect(() => {
    const h = () => flushProgress()
    addEventListener('pagehide', h); addEventListener('beforeunload', h)
    return () => { removeEventListener('pagehide', h); removeEventListener('beforeunload', h) }
  }, [])
  /** Run a store write; never lose an edit silently. */
  const persist = (fn, what) => {
    const live = liveRef.current; if (!live) return
    Promise.resolve().then(() => fn(live.id)).catch(e => {
      console.warn(what, e); toast(t('保存失败：{error}', { error: errMsg(e) }), { icon: 'x', ms: 6000 })
    })
  }

  // ---------- actions ----------
  const eng = () => engRef.current
  const exit = () => { if (get().back.length) goBack(); else nav('library', { filter: 'all' }) }
  const closePops = () => { setBar(null); setFn(null); setNoteFor(null) }

  const addHL = color => {
    const h = eng()?.highlight(color)
    if (!h) return null
    const created = Date.now()
    const hl = { ...h, note: '', fraction: loc.fraction ?? null, created, time: t('刚刚') }
    setHls(l => [...l, hl])
    persist(bid => annPut(bid, hlToAnn(hl)), 'annPut')
    setBar(null)
    return h.id
  }
  const pickColor = color => {
    if (bar?.mode === 'mark') {
      eng()?.recolor(bar.id, color)
      const old = hls.find(h => h.id === bar.id)
      setHls(l => l.map(h => h.id === bar.id ? { ...h, color } : h)); setBar(null)
      if (old) persist(bid => annPut(bid, hlToAnn({ ...old, color })), 'annPut')
    } else addHL(color)
  }
  const openNote = () => {
    const nid = bar?.mode === 'mark' ? bar.id : addHL('yellow')
    if (nid) setNoteFor({ id: nid, rect: bar.rect })
    setBar(null)
  }
  const saveNote = (nid, text) => {
    const old = hls.find(h => h.id === nid)
    setHls(l => l.map(h => h.id === nid ? { ...h, note: text } : h))
    eng()?.setNote(nid, !!text)
    setNoteFor(null)
    if (!old || (old.note || '') === text) return
    if (liveRef.current) persist(async bid => { await annPut(bid, hlToAnn({ ...old, note: text })); toast(text ? t('批注已保存') : t('批注已删除'), { icon: 'note' }) }, 'annPut')
    else if (text) toast(t('批注已添加（示例书不保存）'), { icon: 'note' })
  }
  const copyText = text => {
    const quote = `“${(text || '').trim()}”\n—— ${meta.author ? meta.author + '《' + meta.title + '》' : '《' + meta.title + '》'}`
    navigator.clipboard?.writeText(quote).catch(() => {})
    toast(t('已复制（附出处）'), { icon: 'copy' })
  }
  const onCopy = () => {
    const txt = bar?.mode === 'mark' ? hls.find(h => h.id === bar.id)?.text : bar?.text
    copyText(txt); eng()?.clearSelection(); setBar(null)
  }
  const delHL = hid => {
    eng()?.remove(hid); setHls(l => l.filter(h => h.id !== hid)); setBar(null)
    persist(bid => annDel(bid, hid), 'annDel')
    toast(t('已删除高亮'), { icon: 'trash' })
  }
  const explain = kind => {
    setSide({ kind, text: (bar?.text || '').trim() }); setNotesOpen(true); setBar(null)
  }
  // Bookmarks: foliate anchors at the start of the visible page (point CFI); the demo book (in memory only) uses the fraction.
  const bmHere = b => { const e = eng(); return e?.isHere ? e.isHere(b.cfi) : Math.abs((b.fraction || 0) - (loc.fraction || 0)) < 0.004 }
  const marked = phase === 'ready' && bms.some(bmHere)
  const delBm = b => {
    setBms(l => l.filter(x => x.id !== b.id))
    persist(bid => annDel(bid, b.id), 'annDel')
  }
  const goBm = b => { const e = eng(); if (!e) return; e.kind === 'foliate' ? e.goTo(b.cfi) : e.goToFraction(b.fraction) }
  const bookmark = () => {
    const e = eng(); if (!e || phase !== 'ready') return
    const here = bms.filter(bmHere)
    if (here.length) { here.forEach(delBm); toast(t('已移除书签'), { icon: 'want' }); return }
    const at = e.here ? e.here() : { cfi: 'demo:' + (loc.fraction || 0).toFixed(5), fraction: loc.fraction || 0 }
    if (!at) return
    const b = { id: 'bm:' + at.cfi, cfi: at.cfi, fraction: at.fraction ?? loc.fraction ?? 0, chapter: at.chapter || loc.chapterLabel || '', created: Date.now(), time: t('刚刚') }
    setBms(l => [...l.filter(x => x.id !== b.id), b])
    persist(bid => annPut(bid, bmToAnn(b)), 'annPut')
    toast(t('已添加书签 · {pct}%', { pct: Math.round(b.fraction * 100) }), { icon: 'want' })
  }

  // ---------- in-book search ----------
  const openSearch = () => {
    setTocOpen(true); setLeftTab('search')
    setTimeout(() => { searchIn.current?.focus(); searchIn.current?.select() }, 30)
  }
  const runSearch = async q => {
    const e = eng(); q = (q ?? sq).trim()
    setScur(-1)
    if (!e || !q) { e?.clearSearch?.(); setSres(null); setSprog(1); return [] }
    if (!caps.search || !e.search) { setSres([]); setSprog(1); return [] }
    setSres([]); setSprog(0)
    const res = await e.search(q, { onProgress: setSprog, onResults: setSres })
    if (res) { setSres(res); setSprog(1) }
    return res
  }
  const showResult = (i, list = sres) => {
    const r = list?.[i]; if (!r) return
    setScur(i); closePops()
    eng()?.showResult(r)
    if (innerWidth < 900) setTocOpen(false)
  }
  const stepResult = d => { if (sres?.length) showResult(((scur < 0 ? (d > 0 ? -1 : 0) : scur) + d + sres.length) % sres.length) }
  // Opened from full-text search (F-208): params.at = section (EPUB spine item / PDF page), params.find = the
  // matched text. Jump there and select the match in that section, without saving it as the reading position.
  const jumped = useRef('')
  useEffect(() => {
    if (phase !== 'ready' || params.at == null) return
    const e = eng(), live = liveRef.current, at = +params.at, k = id + '|' + at + '|' + (params.find || '')
    if (!e || e.kind !== 'foliate' || !live || jumped.current === k || !Number.isInteger(at)) return
    jumped.current = k
    live.skip = HOLD
    ;(async () => {
      try {
        await e.goTo(at)
        const q = String(params.find || '').trim()
        if (q && caps.search && e.search) {
          setSq(q); setTocOpen(true); setLeftTab('search'); setScur(-1); setSres([]); setSprog(0)
          const res = await e.search(q, { index: at, onResults: setSres })
          if (res) { setSres(res); setSprog(1); if (res.length) showResult(0, res) }
        }
      } catch (err) { console.warn('jump to hit', err) }
      // let the relocate settle, then treat the landing page like an opened-at-CFI page
      setTimeout(() => { if (liveRef.current === live && live.skip === HOLD) live.skip = e.loc?.cfi || null }, 400)
    })()
  }, [phase, id, params.at, params.find]) // eslint-disable-line react-hooks/exhaustive-deps

  const closeSearch = () => { eng()?.clearSearch?.(); setSres(null); setSq(''); setScur(-1); setSprog(1); setLeftTab('toc') }

  // ---------- table of contents: keep the current chapter in view ----------
  const tocList = useRef(null)
  useEffect(() => {
    if (!tocOpen || leftTab !== 'toc') return
    tocList.current?.querySelector('.rd-toc.cur')?.scrollIntoView({ block: 'nearest' })
  }, [tocOpen, leftTab, loc.tocIdx])

  const exportNotes = () => openOverlay('export', {
    scope: 'book', bookId: src?.kind === 'foliate' ? id : null, title: meta.title,
    notes: hls.map(h => ({ ...hlToAnn(h), created: h.created, authors: meta.author })),
  })

  // test hook for the `ui-reader` bench probe (bench mode only)
  if (['ui-reader', 'shot', 'csp-probe'].includes(window.__cfg?.mode)) window.__bsReader = {
    eng, addHL, saveNote, bookmark, exit, runSearch, showResult, openSearch, closeSearch, exportNotes,
    setTypo: p => setTypo(o => ({ ...o, ...p })), setScope: changeScope, flushPrefs, setTocOpen,
    get: () => ({ phase, src, hls, bms, loc, typo, scope, caps, toc, sres, sprog, scur, fn, tocOpen, leftTab, idle, wb, wbState: { ...wbState.current }, panels: { tocOpen, notesOpen, side: !!side, typoOpen, bar: !!bar, noteFor: !!noteFor, fn: !!fn } }),
    windowButtonsInfo,
  }

  // ---------- keyboard ----------
  const onKey = e => {
    if (get().overlay) return
    const tgt = e.target, tag = tgt?.tagName || ''
    if (/INPUT|TEXTAREA|SELECT/.test(tag) || tgt?.isContentEditable) return
    const mod = e.metaKey || e.ctrlKey, k = e.key
    wake()
    if (mod) {
      if (k.toLowerCase() === 'f') { e.preventDefault(); openSearch() }
      else if (k.toLowerCase() === 'd') { e.preventDefault(); bookmark() }
      return
    }
    if (e.altKey) return
    if (/^[1-5]$/.test(k) && eng()?.hasSelection()) { e.preventDefault(); addHL(HL_KEYS[+k - 1]); return }
    if (k === 'ArrowRight' || k === 'PageDown' || (k === ' ' && !e.shiftKey)) { e.preventDefault(); closePops(); k === 'ArrowRight' ? eng()?.right() : eng()?.next() }
    else if (k === 'ArrowLeft' || k === 'PageUp' || (k === ' ' && e.shiftKey)) { e.preventDefault(); closePops(); k === 'ArrowLeft' ? eng()?.left() : eng()?.prev() }
    else if (k === 't' || k === 'T') { if (tocOpen && leftTab !== 'toc') setLeftTab('toc'); else { setLeftTab('toc'); setTocOpen(v => !v) } }
    else if (k === 'n' || k === 'N') { setSide(null); setNotesOpen(v => !v) }
    else if (k === 'a' || k === 'A') setTypoOpen(v => !v)
    else if (k === 'Escape') {
      e.preventDefault()
      if (bar || noteFor || fn || typoOpen) { closePops(); setTypoOpen(false); eng()?.clearSelection() }
      else exit()
    }
  }

  // ---------- idle auto-hide ----------
  const idleT = useRef(0)
  const popsRef = useRef(false); popsRef.current = !!(bar || noteFor || typoOpen || fn)
  const wake = () => {
    setIdle(false); clearTimeout(idleT.current)
    idleT.current = setTimeout(() => { if (!popsRef.current) setIdle(true) }, 2500)
  }
  useEffect(() => {
    const k = e => cbRef.current.key(e)
    const w = () => cbRef.current.activity()
    addEventListener('keydown', k); addEventListener('mousemove', w); addEventListener('mousedown', w)
    w()
    return () => { removeEventListener('keydown', k); removeEventListener('mousemove', w); removeEventListener('mousedown', w); clearTimeout(idleT.current) }
  }, [])

  // ---------- macOS traffic lights (close/min/zoom) ----------
  // They float over the window (titleBarStyle Overlay): fade them with our own chrome while reading, never while a
  // panel/popover is open, and give them back on the way out. Native fullscreen hides them itself → hands off.
  const [wb, setWb] = useState(null)              // {hidden, fullscreen, center_y, right_x} | null (not macOS)
  const wbState = useRef({ calls: 0, err: null, visible: true })
  useEffect(() => {
    let alive = true
    const q = () => windowButtonsInfo().then(i => { if (alive) setWb(i || null) }).catch(() => {})
    q(); addEventListener('resize', q)
    return () => {
      alive = false; removeEventListener('resize', q)
      windowButtons(true).catch(e => console.warn('window_buttons', e))
    }
  }, [])
  const panelOpen = !!(tocOpen || notesOpen || side || typoOpen || bar || noteFor || fn)
  const hideButtons = idle && !panelOpen && !wb?.fullscreen
  useEffect(() => {
    if (wb?.fullscreen) return
    const st = wbState.current
    st.calls++; st.visible = !hideButtons
    windowButtons(!hideButtons).then(() => { st.err = null }, e => { st.err = String(e); console.warn('window_buttons', e) })
  }, [hideButtons, wb?.fullscreen])

  cbRef.current = {
    relocate: l => { setLoc(l); queueProgress(l) },
    select: ({ rect, text }) => { setFn(null); setBar({ mode: 'new', rect, text }) },
    mark: ({ id: mid, rect }) => setBar({ mode: 'mark', id: mid, rect }),
    pointerDown: () => { setBar(null); setFn(null); setTypoOpen(false); setNoteFor(null) },
    footnote: f => { setBar(null); setFn(f) },
    externalLink: href => {
      if (!href) return
      const ok = /^(https?:|mailto:)/i.test(href)
      toast(t('外部链接：{url}', { url: href }), {
        icon: 'export', ms: 8000,
        action: ok ? { label: t('在浏览器中打开'), run: () => openExternal(href).catch(e => toast(errMsg(e))) } : undefined,
      })
    },
    key: onKey,
    activity: wake,
  }

  const layout = caps.scrolled ? typo.layout : 'page'
  const cls = ['rd', idle && 'idle', tocOpen && 'toc-open', notesOpen && 'notes-open', layout === 'scroll' && 'scroll'].filter(Boolean).join(' ')
  const th = THEMES[typo.theme] || THEMES.paper
  const pct = Math.round((loc.fraction || 0) * 100)
  const isDemo = src?.kind === 'demo'
  const [hlKeysA, hlKeysB = ''] = t('选中后按 {keys} 直接高亮').split('{keys}')

  // keep the top bar clear of the traffic lights: left inset past the zoom button, bar tall enough to centre them
  const tl = wb && !wb.fullscreen ? { '--rd-tl-l': Math.max(78, Math.round(wb.right_x + 14)) + 'px', '--rd-top-h': Math.max(46, Math.round(wb.center_y * 2)) + 'px' } : null
  return <div className={cls + (tl ? ' tl' : '')} data-t={typo.theme} style={{ '--rbg': th.bg, '--rfg': th.fg, ...tl }}>
    <header className="rd-top" data-tauri-drag-region>
      <button className="rd-tbtn" title={t('返回（Esc）')} onClick={exit}><Icon name="back" />{t('书库')}</button>
      <button className={'rd-tbtn' + (tocOpen && leftTab === 'toc' ? ' on' : '')} title={t('目录（T）')} onClick={() => { if (tocOpen && leftTab !== 'toc') setLeftTab('toc'); else { setLeftTab('toc'); setTocOpen(v => !v) } }}><Icon name="toc" /></button>
      <div className="rd-ttl" data-tauri-drag-region>
        <b>{meta.title || t('阅读器')}</b>{loc.chapterLabel ? <> · <span>{loc.chapterLabel}</span></> : null}
        {isDemo && <span className="rd-badge" title={src.reason || ''}>{t('示例书')}</span>}
        {src?.kind === 'foliate' && src.fmt && <span className="rd-badge fmt">{src.fmt}</span>}
      </div>
      <button className={'rd-tbtn' + (tocOpen && leftTab === 'search' ? ' on' : '')} title={t('书内搜索（{key}）', { key: MOD + 'F' })} onClick={() => tocOpen && leftTab === 'search' ? setTocOpen(false) : openSearch()}><Icon name="search" /></button>
      <button className={'rd-tbtn' + (typoOpen ? ' on' : '')} title={t('排版（A）')} onMouseDown={e => e.stopPropagation()} onClick={() => setTypoOpen(v => !v)}><span className="rd-aa">Aa</span></button>
      <button className={'rd-tbtn' + (notesOpen ? ' on' : '')} title={t('笔记（N）')} onClick={() => { setSide(null); setNotesOpen(v => !v) }}><Icon name="note" /><span className="rd-num">{hls.length}</span></button>
      <button className={'rd-tbtn rd-bmbtn' + (marked ? ' on' : '')} title={marked ? t('移除书签（{key}）', { key: MOD + 'D' }) : t('书签（{key}）', { key: MOD + 'D' })} onClick={bookmark}><Icon name="want" /></button>
    </header>

    <aside className="rd-panel left">
      <div className="rd-phd rd-tabs">
        <button className={leftTab === 'toc' ? 'on' : ''} onClick={() => setLeftTab('toc')}>{t('目录')}</button>
        <button className={leftTab === 'search' ? 'on' : ''} onClick={openSearch}>{t('搜索')}</button>
        <span className="rd-sub">{leftTab === 'toc' ? (toc.length ? t('{n} 项', { n: toc.length }) : '')
          : sres?.length ? (scur >= 0 ? `${scur + 1} / ${sres.length}` : t('{n} 处', { n: sres.length })) : ''}</span>
      </div>
      {leftTab === 'toc' ? <div className="rd-list" ref={tocList}>
        {!toc.length && <p className="rd-empty">{phase === 'loading' ? t('正在加载…') : t('这本书没有目录')}</p>}
        {toc.map((it, i) => <div key={i} className={'rd-toc' + (i === loc.tocIdx ? ' cur' : '')} style={{ paddingLeft: 16 + it.depth * 14 }}
          onClick={() => { eng()?.goTo(it.target); if (innerWidth < 900) setTocOpen(false) }}>
          <span>{it.label}</span>{i === loc.tocIdx ? <span className="pg">{t('当前')}</span> : loc.tocFracs?.[i] != null && <span className="pg">{Math.round(loc.tocFracs[i] * 100)}%</span>}
        </div>)}
      </div> : <>
        <label className="rd-search"><Icon name="search" size={14} />
          <input ref={searchIn} placeholder={t('在书中搜索')} value={sq} disabled={!caps.search}
            onChange={e => setSq(e.target.value)}
            onKeyDown={e => {
              e.stopPropagation()
              if (e.key === 'Enter') { e.preventDefault(); if (sres?.length && sq.trim() && sprog >= 1 && e.target.dataset.q === sq.trim()) stepResult(e.shiftKey ? -1 : 1); else { e.target.dataset.q = sq.trim(); runSearch(sq) } }
              else if (e.key === 'Escape') { e.preventDefault(); if (sq) { setSq(''); runSearch('') } else { closeSearch(); setTocOpen(false) } }
            }} />
          {sq && <button className="rd-x" title={t('清除')} onClick={() => { setSq(''); runSearch(''); searchIn.current?.focus() }}><Icon name="x" size={12} /></button>}
        </label>
        {sprog < 1 && <div className="rd-sprog"><i style={{ width: Math.round(sprog * 100) + '%' }} /></div>}
        <div className="rd-list">
          {!caps.search && <p className="rd-empty">{caps.fixed ? t('PDF 和漫画是固定版式，暂不支持书内搜索') : t('示例书不支持书内搜索')}</p>}
          {caps.search && sres == null && <p className="rd-empty">{t('输入关键词后按 ↵ 搜索')}<br /><small>{t('↵ 下一处 · ⇧↵ 上一处')}</small></p>}
          {caps.search && sres?.length === 0 && sprog >= 1 && <p className="rd-empty">{t('没有找到“{q}”', { q: sq.trim() })}</p>}
          {sres?.map((r, i) => <div key={r.cfi + i}>
            {(i === 0 || sres[i - 1].label !== r.label) && r.label && <div className="rd-chap"><span>{r.label}</span></div>}
            <div className={'rd-sres' + (i === scur ? ' cur' : '')} onClick={() => showResult(i)}>
              {r.pre}<mark>{r.match}</mark>{r.post}
            </div>
          </div>)}
          {sres?.length >= 1000 && <p className="rd-empty"><small>{t('只显示前 1000 处')}</small></p>}
        </div>
      </>}
    </aside>

    <div className="rd-stage">
      <div className="rd-host" ref={hostRef} />
      {phase === 'loading' && <div className="rd-loading"><i className="spin" />{t('正在打开…')}</div>}
      {layout !== 'scroll' && <>
        <div className="rd-edge l" title={t('上一页')} onClick={() => { closePops(); eng()?.left() }} />
        <div className="rd-edge r" title={t('下一页')} onClick={() => { closePops(); eng()?.right() }} />
      </>}
    </div>

    <NotesPanel open={notesOpen} title={meta.title} hls={hls} cur={loc.chapterLabel} side={side} isDemo={isDemo}
      bms={bms} bmCur={bmHere} onBmGo={goBm} onBmDel={delBm}
      onClose={() => setNotesOpen(false)} onBack={() => setSide(null)}
      onReveal={h => { if (h.cfi !== '') eng()?.reveal(h.id) }} onDelete={h => delHL(h.id)}
      onEdit={(h, rect) => setNoteFor({ id: h.id, rect })} onExport={exportNotes} />

    <footer className="rd-bottom">
      <span className="lbl-l">{loc.left}</span>
      <div className="rd-track" onClick={e => { const r = e.currentTarget.getBoundingClientRect(); eng()?.goToFraction((e.clientX - r.left) / r.width) }}>
        <div className="rail" /><div className="fill" style={{ width: pct + '%' }} />
        {(loc.ticks || []).map((tk, i) => <div key={i} className="tick" style={{ left: (tk.f * 100) + '%' }} title={tk.label} />)}
        <div className="knob" style={{ left: pct + '%' }} />
      </div>
      <span className="lbl-r">{pct}%{loc.minutes ? ' · ' + tn('本章剩 {n} 分钟', loc.minutes) : ''}</span>
    </footer>

    {bar && <SelBar bar={bar} canMark={caps.highlights} hl={bar.mode === 'mark' ? hls.find(h => h.id === bar.id) : null}
      onColor={pickColor} onNote={openNote} onCopy={onCopy} onDelete={() => delHL(bar.id)}
      onDict={() => explain('dict')} onAI={() => explain('ai')} />}
    {noteFor && <NoteBox key={noteFor.id} at={noteFor.rect} isDemo={isDemo} initial={hls.find(h => h.id === noteFor.id)?.note || ''}
      onSave={v => saveNote(noteFor.id, v)} onCancel={() => setNoteFor(null)} />}
    {fn && <Footnote fn={fn} onClose={() => setFn(null)} onJump={fn.href && eng()?.followLink ? () => { setFn(null); eng().followLink(fn.href) } : null} />}
    {typoOpen && <TypoPanel typo={typo} caps={caps} scope={scope} canBook={src?.kind === 'foliate'} onScope={changeScope}
      set={p => setTypo(o => ({ ...o, ...p }))} onClose={() => setTypoOpen(false)} />}

    {help && phase === 'ready' && <div className="rd-help">
      <button className="x" onClick={() => { setHelp(false); lsSet('bs-reader-help-off', true) }}>×</button>
      {isDemo && <div className="why"><b>{t('正在显示示例书')}</b>{params.title ? t('：《{title}》', { title: params.title }) : ''}{src.reason ? t('，{reason}', { reason: src.reason }) : ''}{t('。')}</div>}
      <b>{t('试试：')}</b>{t('选中一段文字 → 点颜色高亮 / ✎ 批注 / ✦ 解释')}<br />
      {t('← → 或点击两侧翻页')} · <kbd>T</kbd> {t('目录')} · <kbd>N</kbd> {t('笔记')} · <kbd>A</kbd> {t('排版')}<br />
      {hlKeysA}<kbd>1</kbd>–<kbd>5</kbd>{hlKeysB} · {isDemo ? t('点击上标 [1] 看脚注') : t('点击注释标记看脚注')} · <kbd>{MOD}F</kbd> {t('搜索')}<br />
      {t('停止操作 2.5 秒后界面自动淡出')}
    </div>}
  </div>
}

// ---------- selection toolbar ----------
function SelBar({ bar, hl, canMark = true, onColor, onNote, onCopy, onDelete, onDict, onAI }) {
  const ref = useRef(null)
  const [pos, setPos] = useState({ left: -9999, top: -9999 })
  useLayoutEffect(() => {
    const el = ref.current; if (!el) return
    const r = bar.rect, w = el.offsetWidth, h = el.offsetHeight
    const x = Math.max(8, Math.min(innerWidth - w - 8, r.left + r.width / 2 - w / 2))
    let y = r.top - h - 10; if (y < 54) y = r.bottom + 10
    setPos({ left: x, top: Math.min(innerHeight - h - 8, y) })
  }, [bar])
  const mark = bar.mode === 'mark'
  return <div className="rd-selbar" ref={ref} style={pos} onMouseDown={e => { e.preventDefault(); e.stopPropagation() }}>
    {canMark && <>
      {HL_KEYS.map((k, i) => <button key={k} className={'dot' + (hl?.color === k ? ' cur' : '')} title={t('{name}（{n}）', { name: HL_NAMES[k], n: i + 1 })}
        style={{ background: HL[k] }} onClick={() => onColor(k)} />)}
      <span className="sep" />
      <button className="ab" onClick={onNote}>✎ {t('批注')}</button>
    </>}
    <button className="ab" onClick={onCopy}>⧉ {t('复制')}</button>
    {mark ? <button className="ab del" onClick={onDelete}>{t('删除')}</button>
      : <><button className="ab" onClick={onDict}>📖 {t('查词')}</button><button className="ab ai" onClick={onAI}>✦ {t('解释')}</button></>}
  </div>
}

// ---------- footnote popover ----------
function Footnote({ fn, onClose, onJump }) {
  const ref = useRef(null)
  const [pos, setPos] = useState({ left: -9999, top: -9999 })
  useLayoutEffect(() => {
    const el = ref.current; if (!el) return
    const r = fn.rect, w = el.offsetWidth, h = el.offsetHeight
    const left = Math.max(8, Math.min(innerWidth - w - 8, r.left))
    let top = r.bottom + 8; if (top + h > innerHeight - 8) top = Math.max(54, r.top - h - 8)
    setPos({ left, top })
  }, [fn])
  return <div className="rd-fn" ref={ref} style={pos} role="note" onMouseDown={e => e.stopPropagation()}>
    <div className="rd-fn-t">{fn.text}</div>
    <div className="rd-fn-a">
      {onJump && <button className="rd-obtn" onClick={onJump}>{t('跳到注释')}</button>}
      <button className="rd-obtn" onClick={onClose}>{t('关闭')}</button>
    </div>
  </div>
}

function NoteBox({ at, initial, isDemo, onSave, onCancel }) {
  const [v, setV] = useState(initial)
  const ta = useRef(null)
  useEffect(() => { ta.current?.focus() }, [])
  const left = Math.max(8, Math.min(innerWidth - 330, at?.left ?? 100)), top = Math.max(54, Math.min(innerHeight - 170, (at?.bottom ?? 100) + 10))
  return <div className="rd-notebox" style={{ left, top }} onMouseDown={e => e.stopPropagation()}>
    <textarea ref={ta} value={v} placeholder={t('写下你的想法…（⌘↵ 保存，支持 #标签）')} onChange={e => setV(e.target.value)}
      onKeyDown={e => {
        e.stopPropagation()
        if (e.key === 'Enter' && (e.metaKey || e.ctrlKey)) onSave(v.trim())
        if (e.key === 'Escape') onCancel()
      }} />
    <div className="row"><span>{isDemo ? t('示例书的笔记不会保存') : t('笔记保存在本机 Bookshelf 数据中')}</span><span><button className="rd-obtn" onClick={onCancel}>{t('取消')}</button> <button className="rd-pbtn" onClick={() => onSave(v.trim())}>{t('保存')}</button></span></div>
  </div>
}

// ---------- notes / AI side panel ----------
const SOURCES = ['all', 'reader', 'kindle', 'kobo']
function NotesPanel({ title, hls, bms, bmCur, cur, side, isDemo, onClose, onBack, onReveal, onDelete, onEdit, onBmGo, onBmDel, onExport }) {
  const [q, setQ] = useState('')
  const [off, setOff] = useState(() => new Set())
  const [srcF, setSrcF] = useState('all')         // 来源 filter: all | reader | kindle | kobo
  const srcLabel = { all: t('来源：全部'), reader: t('来源：阅读器'), kindle: t('来源：Kindle'), kobo: t('来源：Kobo') }
  const list = hls.filter(h => !off.has(h.color) && (srcF === 'all' || (h.source || 'reader') === srcF) && (!q || h.text.includes(q) || (h.note || '').includes(q)))
    .slice().sort((a, b) => (a.order ?? 0) - (b.order ?? 0))
  const groups = []
  for (const h of list) { const g = groups[groups.length - 1]; if (g && g.ch === h.chapter) g.items.push(h); else groups.push({ ch: h.chapter, items: [h] }) }
  return <aside className="rd-panel right">
    <div className="rd-phd"><h3>{side ? (side.kind === 'ai' ? '✦ ' + t('解释') : '📖 ' + t('查词')) : t('笔记 · {title}', { title })}</h3>
      <button className="rd-tbtn" onClick={onClose} title={t('关闭（N）')}><Icon name="x" /></button></div>
    {side ? <div className="rd-list">
      <div className="rd-ai">
        <div className="k">{side.kind === 'ai' ? '✦ ' + t('AI 解释（基于选中段落与书名，未发送全文）') : t('系统词典')}</div>
        “{side.text.slice(0, 80)}{side.text.length > 80 ? '…' : ''}”<br /><br />
        {side.kind === 'ai'
          ? (isDemo ? t('这里的“差一点就圆满”是全书反复出现的意象：一百零七级台阶象征一种不完美但持续的坚守，并呼应后文“灯一直亮着”的主题。') : t('这段文字的上下文解释会显示在这里。'))
          : t('〔词典释义会显示在这里：读音、词性、释义与例句。〕')}
        <div className="demo">{side.kind === 'ai' ? t('示例回答 · AI 解释功能开发中') : t('示例回答 · 查词功能开发中')}</div>
      </div>
      <div style={{ padding: '0 16px' }}><button className="rd-obtn" onClick={onBack}>← {t('返回笔记')}</button></div>
    </div> : <>
      <label className="rd-search"><Icon name="search" size={14} /><input placeholder={t('搜索笔记')} value={q} onChange={e => setQ(e.target.value)} onKeyDown={e => e.stopPropagation()} /></label>
      <div className="rd-filters">{t('颜色')}
        {HL_KEYS.map(k => <span key={k} className={'f' + (off.has(k) ? ' off' : '')} title={HL_NAMES[k]} style={{ background: HL[k] }}
          onClick={() => setOff(s => { const n = new Set(s); n.has(k) ? n.delete(k) : n.add(k); return n })} />)}
        <span className={'src' + (srcF !== 'all' ? ' on' : '')} title={t('按来源筛选')}
          onClick={() => setSrcF(s => SOURCES[(SOURCES.indexOf(s) + 1) % SOURCES.length])}>{srcLabel[srcF]} ▾</span>
      </div>
      <div className="rd-list">
        {!q && srcF === 'all' && bms.length > 0 && <div className="rd-bms">
          <div className="rd-chap"><span>{t('书签')} · {bms.length}</span></div>
          {bms.slice().sort((a, b) => (a.fraction || 0) - (b.fraction || 0)).map(b => <div key={b.id} className={'rd-bm' + (bmCur(b) ? ' cur' : '')} onClick={() => onBmGo(b)}>
            <Icon name="want" size={13} />
            <span className="l">{b.chapter || t('书签|item')}</span>
            <span className="p">{Math.round((b.fraction || 0) * 100)}%</span>
            <span className="acts"><button title={t('删除书签')} onClick={e => { e.stopPropagation(); onBmDel(b) }}><Icon name="trash" size={13} /></button></span>
          </div>)}
        </div>}
        {!list.length && <p className="rd-empty">{hls.length ? t('没有匹配的笔记') : <>{t('还没有笔记')}<br /><small>{t('选中正文即可高亮；插入 Kindle 会自动回收设备上的笔记')}</small></>}</p>}
        {groups.map((g, gi) => <div key={gi}>
          <div className="rd-chap"><span>{g.ch}</span>{cur && g.ch && (g.ch === cur || g.ch.replace(' · ', ' ') === cur) && <span className="cur">{t('当前')}</span>}</div>
          {g.items.map(h => <div key={h.id} className="rd-nitem" style={{ '--c': HL[h.color] || h.color }} onClick={() => onReveal(h)}>
            <div className="q">{h.text}</div>
            {h.note && <div className="n">✎ {h.note}</div>}
            <div className="m"><span>{h.time || ''}</span><span>{HL_NAMES[h.color] || ''}</span>
              <span className="acts">
                <button title={t('编辑批注')} onClick={e => { e.stopPropagation(); onEdit(h, e.currentTarget.getBoundingClientRect()) }}><Icon name="edit" size={13} /></button>
                <button title={t('删除')} onClick={e => { e.stopPropagation(); onDelete(h) }}><Icon name="trash" size={13} /></button>
              </span></div>
          </div>)}
        </div>)}
      </div>
    </>}
    <div className="rd-pft"><button className="rd-obtn" onClick={onExport} disabled={!hls.length} title={t('Markdown / JSON / HTML …')}>{t('导出笔记…')}</button>
      <span className={'sync' + (isDemo ? '' : ' ok')}><i />{isDemo ? t('示例书的笔记不会保存') : t('已保存在本机')}</span></div>
  </aside>
}

// ---------- Aa typography panel ----------
function TypoPanel({ typo, caps, scope, canBook, onScope, set, onClose }) {
  const Seg = ({ k, opts }) => <div className="rd-seg">{opts.map(([v, l]) =>
    <button key={v} className={typo[k] === v ? 'on' : ''} onClick={() => set({ [k]: v })}>{l}</button>)}</div>
  const mine = typo.mode !== 'pub'
  useEffect(() => {
    const h = e => { if (!e.target.closest?.('.rd-typo')) onClose() }
    const tm = setTimeout(() => addEventListener('mousedown', h), 0)
    return () => { clearTimeout(tm); removeEventListener('mousedown', h) }
  }, [onClose])
  const scopeLine = <div className="note">{t('应用到：')}
    <span className="rd-scope"><button className={scope !== 'book' ? 'on' : ''} onClick={() => onScope('all')}>{t('所有书')}</button>
      <button className={scope === 'book' ? 'on' : ''} disabled={!canBook} title={canBook ? '' : t('示例书不保存单独排版')} onClick={() => onScope('book')}>{t('仅本书')}</button></span></div>
  if (!caps.typography) return <div className="rd-typo" onKeyDown={e => e.stopPropagation()}>
    <div className="rd-themes">{Object.entries(THEMES).map(([k, th]) =>
      <button key={k} className={typo.theme === k ? 'on' : ''} style={{ background: th.bg, color: th.fg }} onClick={() => set({ theme: k })}>{th.label}</button>)}</div>
    <div className="r"><span>{t('缩放')}</span><Seg k="zoom" opts={[['fit-page', t('整页')], ['fit-width', t('适合宽度')]]} /></div>
    <div className="note">{t('固定版式（PDF / 漫画）：可调主题与缩放，字体与排版由原书决定。')}</div>
    {scopeLine}
  </div>
  return <div className="rd-typo" onKeyDown={e => e.stopPropagation()}>
    <Seg k="mode" opts={[['pub', t('出版社排版')], ['mine', t('我的排版')]]} />
    <div className="rd-themes">{Object.entries(THEMES).map(([k, th]) =>
      <button key={k} className={typo.theme === k ? 'on' : ''} style={{ background: th.bg, color: th.fg }} onClick={() => set({ theme: k })}>{th.label}</button>)}</div>
    <div className={'rd-typo-body' + (mine ? '' : ' dis')}>
      <div className="r"><span>{t('字体')}</span><select value={typo.font} onChange={e => set({ font: e.target.value })}>
        {Object.entries(FONTS).map(([k, f]) => <option key={k} value={k}>{f.label}</option>)}</select></div>
      <div className="r"><span>{t('字号')}</span><div className="rng">
        <button onClick={() => set({ fs: Math.max(12, typo.fs - 1) })}>A−</button>
        <input type="range" min="12" max="32" value={typo.fs} onChange={e => set({ fs: +e.target.value })} />
        <button onClick={() => set({ fs: Math.min(32, typo.fs + 1) })}>A+</button><b>{typo.fs}</b></div></div>
      <div className="r"><span>{t('行高')}</span><div className="rng"><input type="range" min="1.2" max="2.4" step="0.05" value={typo.lh} onChange={e => set({ lh: +e.target.value })} /><b>{(+typo.lh).toFixed(2)}</b></div></div>
      <div className="r"><span>{t('边距')}</span><div className="rng"><input type="range" min="24" max="160" value={typo.margin} onChange={e => set({ margin: +e.target.value })} /><b>{typo.margin < 56 ? t('窄') : typo.margin < 110 ? t('中') : t('宽')}</b></div></div>
      <div className="r"><span>{t('对齐')}</span><Seg k="align" opts={[['justify', t('两端')], ['left', t('左对齐')]]} /></div>
      <div className="r"><span>{t('段落')}</span><Seg k="para" opts={[['indent', t('首行缩进')], ['spaced', t('段间距')]]} /></div>
    </div>
    <div className="r"><span>{t('布局')}</span><Seg k="layout" opts={[['page', t('分页')], ['scroll', t('滚动')]]} /></div>
    <div className="note">{mine ? t('宽窗口自动双栏。') : t('使用出版社排版：尊重原书字体与样式，仅应用主题色与布局。')}</div>
    {scopeLine}
  </div>
}
