import { useCallback, useEffect, useLayoutEffect, useReducer, useRef, useState } from 'react'
import { useVirtualizer } from '@tanstack/react-virtual'
import { invoke, convertFileSrc } from '@tauri-apps/api/core'
import { listen } from '@tauri-apps/api/event'
import { nextPaint, runScrollBench, runSearchBench, stats } from './bench.js'

const TILE_W = 140, GAP = 16, ROW_H = 210 + 38 + GAP
const PAGE = 240

// Per-tile "placeholder → real cover" latency, recorded while a bench runs.
export const coverLatency = { on: false, samples: [] }

// ?v= changes when the book changes: cover:// responses are cached immutable
const coverUrl = book => `${convertFileSrc(String(book.id), 'cover')}?v=${book.v}`

function Tile({ book, showCover }) {
  const mounted = useRef(performance.now())
  if (!book) {
    return <div className="tile"><div className="cover" /><div className="cap" /></div>
  }
  return (
    <div className="tile">
      <div className="cover">
        {book.cover && showCover && (
          <img
            className="cv"
            src={coverUrl(book)}
            decoding="async"
            alt=""
            onLoad={() => coverLatency.on && coverLatency.samples.push(performance.now() - mounted.current)}
          />
        )}
      </div>
      <div className="cap">{book.title}<br /><small>{book.authors}</small></div>
    </div>
  )
}

export function Wall({ cfg }) {
  const scrollRef = useRef(null)
  const [width, setWidth] = useState(window.innerWidth)
  const [query, setQuery] = useState('')
  const [sort] = useState('added')
  const [total, setTotal] = useState(0)
  const [version, bump] = useReducer(x => x + 1, 0)
  const pages = useRef(new Map())
  const inflight = useRef(new Set())
  const gen = useRef(0)
  const searchProbe = useRef(null) // {t0, q, resolve}
  const lastRust = useRef(0)
  const ipcAt = useRef({ sent: 0, back: 0 }) // bench: IPC timing of the last first-page fetch
  const dataQuery = useRef(null) // query whose first page is currently loaded
  // Search results paint first (titles + placeholders); covers are attached one
  // frame later. Loading/decoding ~30 new thumbnails in the same frame as the new
  // results cost +15–25ms (M0 measurement), pushing keystroke→paint past 30ms.
  const [coverQuery, setCoverQuery] = useState('')

  useEffect(() => {
    const on = () => setWidth(window.innerWidth)
    window.addEventListener('resize', on)
    return () => window.removeEventListener('resize', on)
  }, [])

  const cols = Math.max(1, Math.floor((width - GAP) / (TILE_W + GAP)))
  const rowCount = Math.ceil(total / cols)
  const v = useVirtualizer({ count: rowCount, getScrollElement: () => scrollRef.current, estimateSize: () => ROW_H, overscan: 3 })

  const loadPage = useCallback(async (p, g) => {
    const key = `${g}:${p}`
    if (inflight.current.has(key)) return
    inflight.current.add(key)
    const sent = performance.now()
    const r = await invoke('lib_window', { sort, query, offset: p * PAGE, limit: PAGE })
    if (g !== gen.current) return
    if (p === 0) ipcAt.current = { sent, back: performance.now() }
    lastRust.current = r.rust_ms
    pages.current.set(p, r.rows)
    if (p === 0) dataQuery.current = query
    setTotal(r.total)
    bump()
  }, [sort, query])

  // (sort, query) changed → new generation, fetch first page
  useEffect(() => {
    gen.current += 1
    pages.current = new Map()
    inflight.current = new Set()
    loadPage(0, gen.current)
    scrollRef.current?.scrollTo({ top: 0 })
  }, [sort, query, loadPage])

  // Calibre changed the library and the backend reloaded: refetch the pages we
  // hold, in place (old rows stay on screen until the new ones arrive).
  useEffect(() => {
    const un = listen('library-changed', () => {
      gen.current += 1
      inflight.current = new Set()
      const held = [...pages.current.keys()]
      for (const p of held.length ? held : [0]) loadPage(p, gen.current)
    })
    return () => { un.then(f => f()) }
  }, [loadPage])

  const items = v.getVirtualItems()
  // ensure pages for visible rows
  useEffect(() => {
    for (const it of items) {
      for (const idx of [it.index * cols, it.index * cols + cols - 1]) {
        const p = Math.floor(idx / PAGE)
        if (idx < total && !pages.current.has(p)) loadPage(p, gen.current)
      }
    }
  })

  const bookAt = idx => pages.current.get(Math.floor(idx / PAGE))?.[idx % PAGE]

  // search latency: keystroke → results committed → next frame painted
  useLayoutEffect(() => {
    const pr = searchProbe.current
    if (dataQuery.current === query && coverQuery !== query) nextPaint().then(() => setCoverQuery(query))
    if (pr && pr.q === query && dataQuery.current === query) {
      searchProbe.current = null
      const committed = performance.now()
      const ia = ipcAt.current
      nextPaint().then(painted => pr.resolve({
        ms: (painted ? performance.now() : committed) - pr.t0, painted, total, rust_ms: lastRust.current,
        // stage breakdown (ms since keystroke): IPC sent / IPC back / React commit
        ipc_sent: ia.sent - pr.t0, ipc_back: ia.back - pr.t0, commit: committed - pr.t0,
      }))
    }
  }, [version, query, total, coverQuery])

  // bench orchestration
  useEffect(() => {
    if (!cfg.mode || window.__benchStarted) return
    window.__benchStarted = true
    const typeChar = q => new Promise(resolve => {
      searchProbe.current = { q, t0: performance.now(), resolve }
      setQuery(q)
    })
    ;(async () => {
      const report = { bench: cfg.mode, ua: navigator.userAgent, dpr: devicePixelRatio, viewport: [innerWidth, innerHeight] }
      blog('bench start ' + cfg.mode)
      report.startup = await firstScreen(cfg)
      blog('first screen ' + JSON.stringify(report.startup))
      if (cfg.mode === 'scroll') {
        report.scroll = await runScrollBench(scrollRef.current, coverLatency, cfg.params ?? {})
      } else if (cfg.mode === 'search') {
        report.search = await runSearchBench(typeChar, cfg.params ?? {})
      } else if (cfg.mode === 'reload') {
        report.reload = await reloadProbe(cfg.params?.expect)
      }
      await invoke('bench_report', { report, exit: !(cfg.params?.stay) })
    })()
  }, [cfg])

  return (
    <>
      <div className="top">
        <input
          placeholder="搜索书名、作者、标签… / Search"
          value={query}
          onChange={e => {
            const q = e.target.value
            searchProbe.current = { q, t0: e.timeStamp || performance.now(), resolve: r => (window.__lastSearch = r) }
            setQuery(q)
          }}
        />
        <span className="meta">{total.toLocaleString()} books</span>
      </div>
      <div className="wall" ref={scrollRef}>
        <div style={{ height: v.getTotalSize(), position: 'relative' }}>
          {items.map(it => (
            <div key={it.key} className="row" style={{ top: it.start, height: ROW_H }}>
              {Array.from({ length: cols }, (_, c) => {
                const idx = it.index * cols + c
                if (idx >= total) return null
                const b = bookAt(idx)
                return <Tile key={idx} book={b} showCover={coverQuery === query} />
              })}
            </div>
          ))}
        </div>
      </div>
    </>
  )
}

// Wait until the first screen of covers has painted; report timings.
// The harness writes a book into the library after 'ready-for-write'; wait for
// the backend's library-changed event and for that title to reach the wall.
function reloadProbe(expect) {
  return new Promise(resolve => {
    let tEvent = null
    const done = r => { mo.disconnect(); clearTimeout(to); resolve(r) }
    const check = () => {
      const first = document.querySelector('.tile .cap')?.firstChild?.textContent
      if (tEvent !== null && first === expect) done({ ok: true, first, event_to_dom_ms: performance.now() - tEvent, books: document.querySelector('.meta')?.textContent })
    }
    const mo = new MutationObserver(check)
    mo.observe(document.body, { subtree: true, childList: true, characterData: true })
    const to = setTimeout(() => done({ ok: false, first: document.querySelector('.tile .cap')?.firstChild?.textContent, got_event: tEvent !== null }), 20000)
    listen('library-changed', () => { tEvent = performance.now(); check() }).then(() => blog('ready-for-write'))
  })
}

// Event-driven (MutationObserver), not polled: hidden pages get timer throttling.
async function firstScreen(cfg) {
  const t = performance.now()
  const visible = () => [...document.querySelectorAll('img.cv')].filter(i => i.getBoundingClientRect().top < innerHeight)
  let imgs = visible()
  if (!imgs.length) {
    imgs = await new Promise(resolve => {
      const mo = new MutationObserver(() => {
        const v = visible()
        if (v.length) { mo.disconnect(); resolve(v) }
      })
      mo.observe(document.body, { childList: true, subtree: true })
    })
  }
  const domAt = performance.now()
  await Promise.all(imgs.map(i => i.decode().catch(() => null)))
  const decodedAt = Date.now()
  const decPerf = performance.now()
  const painted = await nextPaint()
  const now = painted ? Date.now() : decodedAt
  const c2 = await invoke('bench_config')
  return {
    covers_on_first_screen: imgs.length,
    visibility: document.visibilityState,
    painted,
    ms_since_harness_spawn: cfg.t0_ms ? now - cfg.t0_ms : null,
    ms_since_rust_main: now - cfg.main_ms,
    ms_since_navigation_start: performance.now(),
    lib_load_ms: c2.lib_load_ms,
    lib_ready_since_rust_main: (c2.lib_ready_at_ms < 0 ? null : c2.lib_ready_at_ms - cfg.main_ms),
    fast_ready_since_rust_main: (c2.fast_ready_at_ms < 0 ? null : c2.fast_ready_at_ms - cfg.main_ms),
    fast_windows: c2.fast_windows,
    pdfium_loaded: c2.pdfium_loaded,
    access: c2.access,
    js_until_tiles_in_dom_ms: domAt - t,
    js_until_decoded_ms: decPerf - t,
  }
}

export { stats }
