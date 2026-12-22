// Library screen (W1): header bar, virtualized cover wall / list, selection, context menu, drag-drop, browse pages.
import { memo, useCallback, useEffect, useLayoutEffect, useMemo, useReducer, useRef, useState } from 'react'
import { useVirtualizer } from '@tanstack/react-virtual'
import { getCurrentWebview } from '@tauri-apps/api/webview'
import { useStore, set, get, nav, openOverlay } from '../../store.js'
import { libWindow, libWindowFiltered, onLibraryChanged, isTauri, coverUrl, useReadingVersion, pickImport } from '../../api.js'
import { parseQuery, removeClause, hasSyntax, highlightTerm } from './query.js'
import { books as mockBooks } from '../../mock.js'
import { useShelves, shelfOfFilter, shelfLabel, onShelvesChanged, bookDrag, shelvesReorder } from './shelves.js'
import { ContentSearch } from './ContentSearch.jsx'
import { Icon, wip, MOD } from '../../ui/kit.jsx'
import { Cover, rememberRows, SIZES, Hl, Stars, ago, getDetail, peekDetail, phColor, bookMenu, ReadingCell } from './parts.jsx'
import { t, tn, collate } from '../../i18n.js'
import { TrashView } from './TrashView.jsx'
import { trashBooks, startEdit, canEdit } from './edit.js'
import { setRating } from './BatchEdit.jsx'
import './library.css'
import { sendAt } from '../devices/devices.js'
import { Inbox } from '../inbox/Inbox.jsx'
import { errMsg } from '../../errors.js'

const PAGE = 240
const PAD = 20
const LIST_ROW = 32, THEAD = 30
const titles = () => ({ trash: t('废纸篓'), all: t('书库'), inbox: t('待整理'), reading: t('在读'), want: t('想读'), done: t('读完'), authors: t('作者|plural'), series: t('丛书'), tags: t('标签') })
const REAL_SORTS = new Set(['added', 'title', 'author', 'pubdate'])
const STATUS = new Set(['want', 'reading', 'done'])
const sorts = () => [['added', t('最近添加')], ['title', t('书名')], ['author', t('作者')], ['pubdate', t('出版日期')], ['rating', t('评分')], ['progress', t('阅读进度')]]

// scroll position survives library → book page → back (UI.md §8 #3)
let lastScroll = { key: '', top: 0 }
// last search status we put in the status bar (so unmount only clears our own message)
let searchStatus = null

export function LibraryView({ params }) {
  const filter = params?.filter || 'all'
  if (filter === 'authors' || filter === 'series' || filter === 'tags') return <Browse kind={filter} />
  if (filter === 'trash') return <TrashView />
  if (filter === 'inbox' && isTauri) return <Inbox />
  if (filter === 'content') return <ContentSearch q={params?.q} />
  return <Library filter={filter} />
}

// ---------------------------------------------------------------- data
function useDebounced(v, ms) {
  const [d, setD] = useState(v)
  useEffect(() => {
    if (!v) { setD(v); return }          // clearing the search is instant
    const tm = setTimeout(() => setD(v), ms)
    return () => clearTimeout(tm)
  }, [v, ms])
  return d
}

/** Paged window over lib_window. Old results stay on screen until the first page of a new (sort, query, status) arrives. */
function useLibrary(sort, query, status) {
  const [, bump] = useReducer(x => x + 1, 0)
  const s = useRef(null)
  if (!s.current) s.current = { pages: new Map(), total: null, gen: 0, inflight: new Set(), ready: false, swaps: 0, ms: 0, err: null, q: '' }

  const load = useCallback((p, gen) => {
    const st = s.current, k = gen + ':' + p
    if (st.inflight.has(k)) return
    st.inflight.add(k)
    const t0 = performance.now()
    libWindowFiltered({ sort, query, offset: p * PAGE, limit: PAGE, filter: status }).then(r => {
      if (gen !== st.gen) return
      const rows = Array.isArray(r?.rows) ? r.rows : []
      rememberRows(rows)
      if (!st.ready) { st.pages = new Map(); st.ready = true; st.swaps++; st.q = query; st.ms = performance.now() - t0 }
      st.pages.set(p, rows)
      st.total = Number(r?.total) || 0
      st.err = null
      bump()
    }, e => {
      st.inflight.delete(k)
      if (gen === st.gen) { st.err = errMsg(e); bump() }
    })
  }, [sort, query, status])

  useEffect(() => {
    const st = s.current
    st.gen++; st.ready = false; st.inflight = new Set()
    load(0, st.gen)
  }, [load])

  // Calibre changed on disk (or, under a status filter, reading data changed): refetch held pages in place
  const refetch = useCallback(() => {
    const st = s.current
    st.gen++; st.inflight = new Set()
    const held = [...st.pages.keys()]
    for (const p of held.length ? held : [0]) load(p, st.gen)
  }, [load])
  useEffect(() => onLibraryChanged(refetch), [refetch])
  useEffect(() => (String(status || '').startsWith('shelf:') ? onShelvesChanged(refetch) : undefined), [status, refetch])
  const rv = useReadingVersion(), rvSeen = useRef(rv)
  useEffect(() => {
    if (rvSeen.current === rv) return
    rvSeen.current = rv
    if (status) refetch()
  }, [rv, status, refetch])

  const st = s.current
  return {
    total: st.total, ready: st.ready, swaps: st.swaps, ms: st.ms, err: st.err, q: st.q, gen: st.gen,
    rowAt: i => st.pages.get(Math.floor(i / PAGE))?.[i % PAGE],
    ensure(i0, i1) {
      if (!st.ready || st.total == null) return
      const last = Math.min(i1, st.total - 1)
      for (let p = Math.floor(Math.max(0, i0) / PAGE); p <= Math.floor(last / PAGE); p++) if (!st.pages.has(p)) load(p, st.gen)
    },
    loadedRows(i0, i1) {
      const out = []
      for (let i = Math.max(0, i0); i <= i1; i++) { const r = st.pages.get(Math.floor(i / PAGE))?.[i % PAGE]; if (r) out.push(r) }
      return out
    },
    allLoaded() { const out = []; for (const p of [...st.pages.keys()].sort((a, b) => a - b)) out.push(...st.pages.get(p)); return out },
  }
}

// ---------------------------------------------------------------- main view
function Library({ filter }) {
  const view = useStore(s => s.view), lvl = useStore(s => s.coverSize), gsort = useStore(s => s.sort)
  const query = useStore(s => s.query), selection = useStore(s => s.selection)
  const dq = useDebounced(query.trim(), 80)
  useShelves()
  const shelf = shelfOfFilter(filter), isList = shelf?.kind === 'manual'
  // manual lists default to their own order ('list'); the choice is per view, the global sort is untouched
  const [listSort, setListSort] = useState('list')
  const sort = isList ? listSort : gsort
  const lib = useLibrary(sort, dq, STATUS.has(filter) || /^shelf:/.test(filter) ? filter : null)
  const vpRef = useRef(null), hintRef = useRef(null)
  const [width, setWidth] = useState(0)
  const [focus, setFocus] = useState(-1)
  const anchor = useRef(0)
  const selSet = useMemo(() => new Set(selection), [selection])
  const isWall = view !== 'list'

  // ---- layout ----
  useLayoutEffect(() => {
    const el = vpRef.current; if (!el) return
    setWidth(el.clientWidth)
    const ro = new ResizeObserver(() => setWidth(el.clientWidth))
    ro.observe(el)
    return () => ro.disconnect()
  }, [])
  const cw = SIZES[Math.max(0, Math.min(4, lvl | 0))] || 140
  const W = Math.max(0, width - PAD * 2)
  const cols = Math.max(1, Math.floor((W + 18) / (cw + 18)))
  const gap = cols > 1 ? Math.min(40, Math.max(18, (W - cols * cw) / (cols - 1))) : 0
  const rowH = Math.round(cw * 1.5) + 52 + 16
  const total = lib.total ?? 0
  const count = isWall ? Math.ceil(total / cols) : total

  const v = useVirtualizer({
    count, getScrollElement: () => vpRef.current,
    estimateSize: () => (isWall ? rowH : LIST_ROW),
    overscan: isWall ? 2 : 12,
    paddingStart: isWall ? PAD : 0, paddingEnd: isWall ? PAD : 0,
    scrollMargin: isWall ? 0 : THEAD,
  })
  useEffect(() => { v.measure() }, [isWall, rowH, cols]) // eslint-disable-line react-hooks/exhaustive-deps
  const items = v.getVirtualItems()
  const first = items.length ? (isWall ? items[0].index * cols : items[0].index) : 0
  const last = items.length ? (isWall ? (items[items.length - 1].index + 1) * cols - 1 : items[items.length - 1].index) : -1
  useEffect(() => { lib.ensure(first, last) })

  // ---- status bar + libTotal ----
  useEffect(() => {
    if (!lib.ready) return
    if (!lib.q) set({ libTotal: lib.total, status: '' })
    else set({ status: searchStatus = t('搜索「{q}」· {n} 本 · {ms} ms', { q: lib.q, n: lib.total.toLocaleString(), ms: lib.ms.toFixed(0) }) })
  }, [lib.ready, lib.swaps, lib.total, lib.q, lib.ms])
  useEffect(() => () => { if (searchStatus && get().status === searchStatus) set({ status: '' }) }, [])

  // ---- scroll: reset on new results, restore after coming back ----
  const scrollKey = filter + '|' + sort + '|' + dq + '|' + view
  const restored = useRef(false)
  useLayoutEffect(() => {
    if (!lib.ready || !vpRef.current) return
    if (!restored.current) { restored.current = true; if (lastScroll.key === scrollKey) { vpRef.current.scrollTop = lastScroll.top; return } }
    vpRef.current.scrollTop = 0
  }, [lib.swaps]) // eslint-disable-line react-hooks/exhaustive-deps
  const keyRef = useRef(scrollKey); keyRef.current = scrollKey
  useEffect(() => () => { if (vpRef.current) lastScroll = { key: keyRef.current, top: vpRef.current.scrollTop } }, [])

  // focus the grid so arrows work right away (unless the user is typing in the search box)
  useEffect(() => {
    const a = document.activeElement
    if (!a || a === document.body) vpRef.current?.focus({ preventScroll: true })
  }, [])

  // ---- list view: idle-load details (series/tags/rating/formats/added) for visible rows only ----
  const [, detTick] = useReducer(x => x + 1, 0)
  useEffect(() => {
    if (isWall || last < 0) return
    const tm = setTimeout(() => {
      const ids = lib.loadedRows(first, last).map(r => r.id).filter(id => peekDetail(id) === undefined)
      if (ids.length) Promise.all(ids.map(getDetail)).then(detTick)
    }, 150)
    return () => clearTimeout(tm)
  }, [isWall, first, last, lib.swaps, lib.gen]) // eslint-disable-line react-hooks/exhaustive-deps

  // ---- selection ----
  const setSel = ids => set({ selection: ids })
  const scrollTo = i => { if (i >= 0) v.scrollToIndex(isWall ? Math.floor(i / cols) : i, { align: 'auto' }) }
  const pick = (i, e) => {
    const r = lib.rowAt(i); if (!r) return
    if (e && (e.metaKey || e.ctrlKey)) {
      setSel(selSet.has(r.id) ? selection.filter(x => x !== r.id) : [...selection, r.id]); anchor.current = i
    } else if (e && e.shiftKey) {
      const a = Math.min(anchor.current, i), z = Math.max(anchor.current, i)
      const ids = lib.loadedRows(a, z).map(x => x.id)
      setSel([...new Set([...(e.metaKey || e.ctrlKey ? selection : []), ...ids])])
    } else { setSel([r.id]); anchor.current = i }
    setFocus(i)
  }
  const openBook = (i, reader) => { const r = lib.rowAt(i); if (r) nav(reader ? 'reader' : 'book', { id: r.id, title: r.title }) }

  const onClick = e => {
    const n = e.target.closest('[data-i]')
    if (!n) { if (e.target === e.currentTarget || e.target.classList.contains('lib-sp')) setSel([]); return }
    const i = +n.dataset.i
    const act = e.target.closest('[data-act]')?.dataset.act
    if (act) {
      e.stopPropagation()
      const r = lib.rowAt(i); if (!r) return
      if (act === 'read') openBook(i, true)
      else if (act === 'send') sendAt(e.target.closest('[data-act]'), selSet.has(r.id) ? selection : [r.id])
      else if (act === 'more') { if (!selSet.has(r.id)) pick(i); const b = e.target.closest('[data-act]').getBoundingClientRect(); openOverlay('contextmenu', { x: b.left, y: b.bottom + 4, items: bookMenu(r, selSet.has(r.id) ? selection.length : 1) }) }
      return
    }
    pick(i, e)
  }
  const onDouble = e => { const n = e.target.closest('[data-i]'); if (n && !e.target.closest('[data-act]')) openBook(+n.dataset.i, true) }
  const onContext = e => {
    const n = e.target.closest('[data-i]'); if (!n) return
    e.preventDefault()
    const i = +n.dataset.i, r = lib.rowAt(i); if (!r) return
    let k = selection.length
    if (!selSet.has(r.id)) { setSel([r.id]); anchor.current = i; setFocus(i); k = 1 }
    openOverlay('contextmenu', { x: e.clientX, y: e.clientY, items: bookMenu(r, k) })
  }

  // drag books onto a sidebar list; inside a manual list (in list order, no search) also reorder
  const onDown = e => {
    const n = e.target.closest('[data-i]'); if (!n || e.target.closest('[data-act]')) return
    const r = lib.rowAt(+n.dataset.i); if (!r) return
    const canReorder = isList && sort === 'list' && !dq
    bookDrag(e, {
      ids: () => (get().selection.includes(r.id) ? get().selection : [r.id]),
      label: r.title,
      onDropRow: canReorder ? async (j, books) => {
        const target = lib.rowAt(j); if (!target || books.includes(target.id)) return
        try {
          const all = (await libWindowFiltered({ sort: 'list', query: '', offset: 0, limit: 1e6, filter })).rows.map(x => x.id)
          const rest = all.filter(id => !books.includes(id)), at = rest.indexOf(target.id)
          const moved = all.indexOf(books[0]) < all.indexOf(target.id) ? at + 1 : at   // dropping downwards lands after the target
          rest.splice(at < 0 ? rest.length : moved, 0, ...books)
          await shelvesReorder(shelf.id, rest)
        } catch (err) { console.warn('reorder', err) }
      } : undefined,
    })
  }

  const onKey = e => {
    if (e.target !== vpRef.current) return
    const mod = e.metaKey || e.ctrlKey
    const step = { ArrowRight: 1, ArrowLeft: -1, ArrowDown: isWall ? cols : 1, ArrowUp: isWall ? -cols : -1 }[e.key]
    if (step && !mod) {
      e.preventDefault()
      if (!total) return
      const cur = focus < 0 ? 0 : focus
      const ni = focus < 0 ? 0 : Math.max(0, Math.min(total - 1, cur + step))
      const r = lib.rowAt(ni)
      if (e.shiftKey && r) {
        const a = Math.min(anchor.current, ni), z = Math.max(anchor.current, ni)
        setSel(lib.loadedRows(a, z).map(x => x.id))
      } else if (r) { setSel([r.id]); anchor.current = ni }
      setFocus(ni); scrollTo(ni)
      return
    }
    const fi = focus
    if (e.key === 'Enter' && fi >= 0) { e.preventDefault(); openBook(fi, mod) }
    else if (e.key === ' ' && fi >= 0) { e.preventDefault(); openBook(fi, true) }
    else if (e.key === 'Escape' && !get().overlay && selection.length) { setSel([]) }
    else if (mod && e.key.toLowerCase() === 'a') { e.preventDefault(); setSel(lib.allLoaded().map(r => r.id)) }
    else if ((/^[1-5]$/.test(e.key) || (e.key === '0' && canEdit())) && !mod && !e.altKey && selection.length) { if (canEdit()) setRating(selection, +e.key); else wip(t('评分')) }
    else if ((e.key === 'Backspace' || e.key === 'Delete') && selection.length) { e.preventDefault(); trashBooks(selection) }
    else if (e.key === 'F2' && selection.length) { e.preventDefault(); startEdit(selection) }
    else if (e.key.length === 1 && !mod && !e.altKey && e.key !== ' ') {
      document.querySelector('.titlebar .search input')?.focus() // typing in the library = search (UI.md §8 #4)
    }
  }

  // ⌘− / ⌘= cover size (window-wide while the library is shown)
  useEffect(() => {
    const k = e => {
      if (!(e.metaKey || e.ctrlKey) || e.altKey) return
      if (e.key === '=' || e.key === '+') { e.preventDefault(); set(s => ({ coverSize: Math.min(4, s.coverSize + 1) })) }
      else if (e.key === '-') { e.preventDefault(); set(s => ({ coverSize: Math.max(0, s.coverSize - 1) })) }
    }
    addEventListener('keydown', k)
    return () => removeEventListener('keydown', k)
  }, [])

  // keep focus index sane after new results
  useEffect(() => { setFocus(-1) }, [lib.swaps])

  // ---- scroll position hint (UI.md §6.1) ----
  const hideT = useRef(0), lastTop = useRef(0)
  const onScroll = () => {
    const el = vpRef.current, h = hintRef.current; if (!el || !h || total < 200) return
    const dy = Math.abs(el.scrollTop - lastTop.current); lastTop.current = el.scrollTop
    if (dy < 300 && !h.classList.contains('show')) return     // only on fast scroll / scrollbar drag
    const frac = el.scrollTop / Math.max(1, el.scrollHeight - el.clientHeight)
    const idx = Math.min(total - 1, Math.floor(frac * total))
    const r = lib.rowAt(idx)
    const lbl = sort === 'title' && r ? String(r.title || '').slice(0, 1).toUpperCase()
      : sort === 'author' && r ? String(r.authors || '').slice(0, 1).toUpperCase() : ''
    h.textContent = (lbl ? lbl + ' · ' : '') + `${(idx + 1).toLocaleString()} / ${total.toLocaleString()}`
    h.style.top = (el.offsetTop + 8 + frac * (el.clientHeight - 40)) + 'px'
    h.classList.add('show')
    clearTimeout(hideT.current); hideT.current = setTimeout(() => h.classList.remove('show'), 600)
  }

  // ---- header ----
  const TITLES = titles()
  const title = TITLES[filter] || (shelf && shelfLabel(shelf)) || t('书库')
  const notice = filterNotice(filter, shelf)
  const SORTS = isList ? [['list', t('书单顺序')], ...sorts()] : sorts()
  const setSort = val => { if (isList && (val === 'list' || REAL_SORTS.has(val))) setListSort(val); else if (REAL_SORTS.has(val)) set({ sort: val }); else wip(t('按{field}排序', { field: SORTS.find(x => x[0] === val)?.[1] || val })) }
  const q = lib.q, hl = highlightTerm(q)
  const clauses = parseQuery(query)

  let body
  if (lib.err && !lib.ready) body = <Empty icon="lib" title={t('书库加载失败')} sub={lib.err} />
  else if (lib.ready && total === 0 && q) body = <SearchEmpty q={q} />
  else if (lib.ready && total === 0 && /^shelf:/.test(filter)) body = <Empty icon={isList ? 'list' : 'smart'} title={isList ? t('书单是空的') : t('没有符合条件的书')}
    sub={isList ? t('把书拖到侧栏的书单上，或在右键菜单中选择“加入书单…”') : shelf?.query} />
  else if (lib.ready && total === 0) body = <LibraryEmpty />

  return <div className="lib">
    <div className="bar">
      <h1>{title}</h1>
      {filter !== 'all' && <span className="chip">{shelf ? (shelf.kind === 'smart' ? t('智能书架：{name}', { name: shelfLabel(shelf) }) : t('书单：{name}', { name: shelfLabel(shelf) })) : /^shelf:/.test(filter) ? t('书架') : t('状态：{name}', { name: title })}
        <button className="x" title={t('清除')} onClick={() => nav('library', { filter: 'all' })}>×</button></span>}
      {query && !hasSyntax(clauses) && <span className="chip">{t('包含 “{q}”', { q: query })} <button className="x" title={t('清除搜索')} onClick={() => set({ query: '' })}>×</button></span>}
      {hasSyntax(clauses) && clauses.map(c => <span key={c.start} className="chip">{clauseLabel(c)}
        <button className="x" title={t('移除此条件')} onClick={() => set({ query: removeClause(query, c) })}>×</button></span>)}
      <button className="chip add" title={t('字段语法：author: title: tag: series: publisher: isbn: rating:>=4，"短语"，-排除')}
        onClick={e => { const b = e.currentTarget.getBoundingClientRect(); openOverlay('contextmenu', { x: b.left, y: b.bottom + 4, items: filterMenu(query) }) }}>+ {t('筛选')}</button>
      <span className="spacer" />
      <span className="count">{lib.total == null ? '…' : tn('{n} 本', total)}</span>
      <label className="size" title={t('封面大小 {keys}', { keys: `${MOD}− / ${MOD}=` })} style={{ visibility: isWall ? 'visible' : 'hidden' }}>
        <svg className="i" viewBox="0 0 16 16" style={{ width: 11 }}><rect x="3" y="2" width="10" height="12" rx="1" /></svg>
        <input type="range" min="0" max="4" step="1" value={lvl} onChange={e => set({ coverSize: +e.target.value })} />
        <svg className="i" viewBox="0 0 16 16"><rect x="2" y="1" width="12" height="14" rx="1" /></svg>
      </label>
      <span className="seg">
        <button className={isWall ? 'on' : ''} title={t('封面墙 {key}', { key: `${MOD}1` })} onClick={() => set({ view: 'wall' })}><Icon name="grid" size={13} />{t('封面')}</button>
        <button className={!isWall ? 'on' : ''} title={t('列表 {key}', { key: `${MOD}2` })} onClick={() => set({ view: 'list' })}><Icon name="list" size={13} />{t('列表')}</button>
      </span>
      <span className="seg"><select value={sort} onChange={e => setSort(e.target.value)} title={t('排序')}>
        {SORTS.map(([k, label]) => <option key={k} value={k}>{label}</option>)}
      </select></span>
    </div>
    {notice && <div className="lib-notice"><Icon name="smart" size={13} /><span>{notice}</span></div>}
    <div className={'viewport' + (isWall ? '' : ' listvp')} ref={vpRef} tabIndex={0} onKeyDown={onKey} onScroll={onScroll}
      onClick={body ? undefined : onClick} onDoubleClick={body ? undefined : onDouble} onContextMenu={body ? undefined : onContext} onPointerDown={body || !isTauri ? undefined : onDown}>
      {body}
      {!body && !isWall && <ListHead sort={sort} setSort={setSort} />}
      {!body && <div className="lib-sp" style={{ height: v.getTotalSize() }}>
        {isWall ? items.flatMap(it => {
          const out = []
          for (let c = 0; c < cols; c++) {
            const i = it.index * cols + c
            if (i >= total) break
            const r = lib.rowAt(i)
            out.push(<Card key={i} row={r} i={i} x={PAD + c * (cw + gap)} y={it.start} w={cw}
              sel={!!r && selSet.has(r.id)} focus={i === focus} q={hl} />)
          }
          return out
        }) : items.map(it => {
          const r = lib.rowAt(it.index)
          return <Row key={it.index} row={r} i={it.index} y={it.start - THEAD} sel={!!r && selSet.has(r.id)} focus={it.index === focus}
            q={hl} d={r ? peekDetail(r.id) : undefined} />
        })}
      </div>}
    </div>
    <div className="scroll-hint" ref={hintRef} />
    <DropZone />
  </div>
}

function filterNotice(filter, shelf) {
  if (filter === 'all') return null
  if (filter === 'inbox') return t('「待整理」需要导入流程与元数据检查（M3），当前显示全部书籍')
  if (STATUS.has(filter)) return null   // reading status filters run in lib_window
  if (shelf?.error) return t('查询有误：{error}', { error: errMsg(shelf.error) })
  if (shelf?.kind === 'smart') return shelf.query
  return null
}

// ---------------------------------------------------------------- query chips + filter menu (F-105)
const fieldNames = () => ({ title: t('书名'), author: t('作者'), tag: t('标签'), series: t('丛书'), publisher: t('出版社'), isbn: 'ISBN', rating: t('评分'), format: t('格式') })
function clauseLabel(c) {
  const v = c.phrase ? `“${c.value}”` : c.value
  const body = c.field ? t('{field}：{v}', { field: fieldNames()[c.field], v: (c.exact ? '= ' : '') + v }) : t('包含 “{q}”', { q: c.value })
  return c.neg ? t('排除 {v}', { v: body }) : body
}
/** Insert a field prefix into the search box and focus it (the cursor lands after the prefix). */
function addField(query, prefix) {
  const q = (query.trim() ? query.trim() + ' ' : '') + prefix
  set({ query: q })
  setTimeout(() => {
    const el = document.querySelector('.titlebar .search input')
    if (el) { el.focus(); el.setSelectionRange(q.length, q.length) }
  }, 0)
}
function filterMenu(query) {
  const F = fieldNames()
  return [
    ...['author', 'title', 'tag', 'series', 'publisher', 'isbn', 'format'].map(f => ({ label: F[f], kbd: f + ':', run: () => addField(query, f + ':') })),
    { label: t('评分 ≥ 4 星'), kbd: 'rating:>=4', run: () => addField(query, 'rating:>=4 ') },
    { sep: true },
    { label: t('排除…'), kbd: '-', run: () => addField(query, '-') },
    { label: t('短语…'), kbd: '""', run: () => addField(query, '"') },
  ]
}

// ---------------------------------------------------------------- wall card
const Card = memo(function Card({ row, i, x, y, w, sel, focus, q }) {
  const style = { transform: `translate(${x}px,${y}px)`, width: w }
  if (!row) return <div className="card ph" data-i={i} style={style}>
    <div className="lib-cv" style={{ width: w, height: Math.round(w * 1.5) }} />
    <div className="meta"><div className="ph-line" style={{ width: '80%' }} /><div className="ph-line" style={{ width: '50%' }} /></div>
  </div>
  return <div className={'card' + (sel ? ' sel' : '') + (focus ? ' focus' : '')} data-i={i} style={style}>
    <div className="cwrap">
      <Cover id={row.id} title={row.title} authors={row.authors} cover={row.cover} v={row.v} w={w} />
      {w >= 116 && <div className="hov">
        <button data-act="read" title={t('阅读（空格）')}><Icon name="book" size={13} /></button>
        <button data-act="send" title={t('发送到设备')}><Icon name="dev" size={13} /></button>
        <button data-act="more" title={t('更多')}><Icon name="more" size={13} /></button>
      </div>}
    </div>
    <div className="meta">
      <div className="t" dir="auto" title={row.title}><Hl text={row.title} q={q} /></div>
      <div className="a" dir="auto"><Hl text={row.authors} q={q} /></div>
    </div>
  </div>
})

// ---------------------------------------------------------------- list view
const listCols = () => [
  ['', null], [t('书名'), 'title'], [t('作者'), 'author'], [t('丛书'), 'series'], [t('标签'), 'tags'], [t('评分'), 'rating'],
  [t('进度'), 'progress'], [t('格式'), 'formats'], [t('添加|date'), 'added'],
]
function ListHead({ sort, setSort }) {
  return <div className="thead cols" onClick={e => e.stopPropagation()}>
    {listCols().map(([label, k], n) => <div key={n} className={k ? 'sortable' + (sort === k ? ' on' : '') : ''}
      onClick={k ? () => (REAL_SORTS.has(k) ? set({ sort: k }) : wip(t('按{field}排序', { field: label }))) : undefined}>
      {label}{sort === k && <span className="arr">{k === 'added' || k === 'pubdate' ? '▼' : '▲'}</span>}</div>)}
  </div>
}

const Row = memo(function Row({ row, i, y, sel, focus, q, d }) {
  const style = { transform: `translateY(${y}px)` }
  if (!row) return <div className="row cols ph" data-i={i} style={style}>
    <div><span className="mini" style={{ background: 'var(--line)' }} /></div>
    <div><div className="ph-line" style={{ width: '60%' }} /></div><div><div className="ph-line" style={{ width: '50%' }} /></div><div /><div /><div /><div /><div /><div />
  </div>
  const url = coverUrl(row)
  const wait = d === undefined ? <span className="ph-line" style={{ width: 36, display: 'inline-block' }} /> : null
  return <div className={'row cols' + (sel ? ' sel' : '') + (focus ? ' focus' : '')} data-i={i} style={style}>
    <div>{url ? <img className="mini" src={url} alt="" loading="lazy" decoding="async" draggable={false} />
      : <span className="mini" style={{ background: phColor(row.title) }} />}</div>
    <div className="tt" dir="auto" title={row.title}><Hl text={row.title} q={q} /></div>
    <div dir="auto"><Hl text={row.authors} q={q} /></div>
    <div className="muted" dir="auto">{wait || (d?.series ? `${d.series} #${fmtIdx(d.series_index)}` : '—')}</div>
    <div className="muted" dir="auto">{wait || (d?.tags?.length ? d.tags.join(', ') : '—')}</div>
    <div>{wait || <Stars rating={d?.rating} />}</div>
    <div><ReadingCell id={row.id} /></div>
    <div>{wait || (d?.formats || []).map(f => <span key={f.fmt} className="fmt">{f.fmt}</span>)}</div>
    <div className="muted">{wait || ago(d?.timestamp)}</div>
  </div>
})
const fmtIdx = n => (n == null ? '' : Number.isInteger(+n) ? String(+n) : String(n))

// ---------------------------------------------------------------- empty states (UI.md §5.6, §5.2)
function Empty({ icon, title, sub, children }) {
  return <div className="lib-empty"><div className="ic"><Icon name={icon} size={30} /></div>
    <b>{title}</b>{sub && <p className="muted">{sub}</p>}{children && <div className="acts">{children}</div>}</div>
}
function SearchEmpty({ q }) {
  return <Empty icon="search" title={t('没有找到「{q}」', { q })} sub={t('试试更短的关键词、作者名，或在正文中搜索')}>
    <button className="btn" onClick={() => nav('library', { filter: 'content', q })}><Icon name="toc" />{t('在全文中搜索')}</button>
    <button className="btn" onClick={() => set({ query: '' })}><Icon name="x" />{t('清除搜索')}</button>
    <button className="btn" onClick={() => wip(t('用 AI 理解'))}><Icon name="sparkle" />{t('用 AI 理解')}</button>
  </Empty>
}
function LibraryEmpty() {
  return <div className="lib-empty big">
    <b className="serif">{t('把书拖到这里')}</b>
    <div className="acts">
      <button className="btn primary" onClick={() => openOverlay('import')}><Icon name="import" />{t('选择文件')}</button>
      <button className="btn" onClick={() => isTauri ? pickImport(true).then(r => r?.length && openOverlay('import', { files: r })) : openOverlay('import')}><Icon name="folder" />{t('选择文件夹')}</button>
      <button className="btn" onClick={() => nav('onboarding')}><Icon name="sync" />{t('从 Calibre 迁移')}</button>
    </div>
    <p className="muted">{t('支持 EPUB、PDF、MOBI、AZW3、TXT、CBZ…')}</p>
  </div>
}

// ---------------------------------------------------------------- drag & drop (UI.md §5.1)
function DropZone() {
  const [n, setN] = useState(-1) // -1 hidden, else number of files (0 = unknown)
  useEffect(() => {
    if (isTauri) {
      // Tauri intercepts OS file drops; DOM drop events don't carry files there.
      let un = null, dead = false
      try {
        getCurrentWebview().onDragDropEvent(ev => {
          const p = ev.payload || {}
          if (p.type === 'enter') setN(p.paths?.length || 0)
          else if (p.type === 'leave') setN(-1)
          else if (p.type === 'drop') {
            setN(-1)
            if (p.paths?.length) openOverlay('import', { files: p.paths }) // full paths: the importer reads them
          }
        }).then(f => { if (dead) f(); else un = f }, () => {})
      } catch { /* webview API unavailable */ }
      return () => { dead = true; un?.() }
    }
    let depth = 0
    const hasFiles = e => [...(e.dataTransfer?.types || [])].includes('Files')
    const enter = e => { if (!hasFiles(e)) return; e.preventDefault(); depth++; setN(e.dataTransfer.items?.length || 0) }
    const over = e => { if (hasFiles(e)) e.preventDefault() }
    const leave = e => { if (!hasFiles(e)) return; if (--depth <= 0) { depth = 0; setN(-1) } }
    const drop = e => {
      if (!hasFiles(e)) return
      e.preventDefault(); depth = 0; setN(-1)
      const names = [...(e.dataTransfer.files || [])].map(f => f.name)
      if (names.length) openOverlay('import', { files: names })
    }
    document.addEventListener('dragenter', enter); document.addEventListener('dragover', over)
    document.addEventListener('dragleave', leave); document.addEventListener('drop', drop)
    return () => {
      document.removeEventListener('dragenter', enter); document.removeEventListener('dragover', over)
      document.removeEventListener('dragleave', leave); document.removeEventListener('drop', drop)
    }
  }, [])
  return <div className={'dropzone' + (n >= 0 ? ' show' : '')}>
    <Icon name="import" style={{ width: 36, height: 36, color: 'var(--accent)' }} />
    <b>{n > 0 ? tn('松手导入 {n} 个文件', n) : t('松手导入')}</b>
    <span className="muted">{t('支持 EPUB · PDF · MOBI · AZW3 · TXT · CBZ · ZIP 压缩包')}</span>
  </div>
}

// ---------------------------------------------------------------- browse: authors / series / tags (UI.md §4.1 groups)
function groupMock(kind) {
  const m = new Map()
  for (const b of mockBooks) {
    const keys = kind === 'series' ? (b.series ? [b.series] : []) : (b.tags || [])
    for (const k of keys) {
      let g = m.get(k); if (!g) m.set(k, g = { name: k, n: 0, rows: [] })
      g.n++; if (g.rows.length < 3) g.rows.push({ id: b.id, title: b.title, authors: b.authors.join(' & '), cover: false, v: 0 })
    }
  }
  return [...m.values()]
}
function groupRows(rows) {
  const m = new Map()
  const unknown = t('未知作者')
  for (const r of rows) for (const a of String(r.authors || unknown).split(/\s*&\s*/)) {
    const k = a || unknown
    let g = m.get(k); if (!g) m.set(k, g = { name: k, n: 0, rows: [] })
    g.n++; if (g.rows.length < 3) g.rows.push(r)
  }
  return [...m.values()]
}

function Browse({ kind }) {
  const [groups, setGroups] = useState(null)
  const [err, setErr] = useState(null)
  const [order, setOrder] = useState('n')
  const [fq, setFq] = useState('')
  const [limit, setLimit] = useState(150)
  const ep = useLibEpochLocal()
  useEffect(() => {
    let alive = true
    if (kind === 'authors') {
      libWindow({ sort: 'author', query: '', offset: 0, limit: 200000 })
        .then(r => { if (alive) { const rows = r?.rows || []; setGroups(groupRows(rows)); set({ libTotal: Number(r?.total) || rows.length }) } },
          e => alive && setErr(errMsg(e)))
    } else setGroups(groupMock(kind))
    return () => { alive = false }
  }, [kind, ep])
  const list = useMemo(() => {
    if (!groups) return []
    const f = fq.trim().toLowerCase()
    const l = f ? groups.filter(g => g.name.toLowerCase().includes(f)) : groups.slice()
    l.sort(order === 'n' ? (a, b) => b.n - a.n || collate(a.name, b.name) : (a, b) => collate(a.name, b.name))
    return l
  }, [groups, fq, order])
  const TITLES = titles()
  const n = list.length.toLocaleString()
  const countLabel = kind === 'authors' ? tn('{n} 位作者', n) : kind === 'series' ? tn('{n} 套丛书', n) : tn('{n} 个标签', n)
  const go = name => {
    const f = { authors: 'author', series: 'series', tags: 'tag' }[kind]
    set({ query: name.includes('"') ? name : `${f}:="${name}"` }); nav('library', { filter: 'all' })
  }
  return <div className="lib">
    <div className="bar">
      <h1>{TITLES[kind]}</h1>
      <label className="lib-filter"><Icon name="search" size={13} /><input placeholder={t('筛选{name}…', { name: TITLES[kind] })} value={fq} onChange={e => { setFq(e.target.value); setLimit(150) }} /></label>
      <span className="spacer" />
      <span className="count">{groups ? countLabel : '…'}</span>
      <span className="seg">
        <button className={order === 'n' ? 'on' : ''} onClick={() => setOrder('n')}>{t('按数量')}</button>
        <button className={order === 'name' ? 'on' : ''} onClick={() => setOrder('name')}>{t('按名称')}</button>
      </span>
    </div>
    {kind !== 'authors' && <div className="lib-notice"><Icon name="smart" size={13} />
      <span>{t('{name}浏览需要后端返回{name}字段（lib_window 尚未提供），当前为示例数据', { name: TITLES[kind] })}</span></div>}
    <div className="viewport">
      {err ? <Empty icon="user" title={t('加载失败')} sub={err} />
        : !groups ? <div className="lib-groups">{Array.from({ length: 12 }, (_, k) => <div key={k} className="grp ph"><div className="stk" /><div className="ph-line" style={{ width: '60%' }} /></div>)}</div>
          : !list.length ? <Empty icon={kind === 'authors' ? 'user' : kind === 'series' ? 'series' : 'tag'} title={t('没有匹配的{name}', { name: TITLES[kind] })} />
            : <div className="lib-groups">
              {list.slice(0, limit).map(g => <div key={g.name} className="grp" onClick={() => go(g.name)} title={t('在书库中查看「{name}」', { name: g.name })}>
                <div className="stk">{g.rows.slice(0, 3).map((r, k) => <div key={r.id} className="s" style={{ left: k * 26, zIndex: 3 - k, transform: `rotate(${(k - 1) * 4}deg)` }}>
                  <Cover id={r.id} title={r.title} authors={r.authors} cover={r.cover} v={r.v} w={56} badges={false} /></div>)}</div>
                <div className="nm">{kind === 'tags' && <Icon name="tag" size={12} />}{g.name}</div>
                <div className="muted">{tn('{n} 本', g.n)}</div>
              </div>)}
              {list.length > limit && <div className="more"><button className="btn" onClick={() => setLimit(l => l + 300)}>{t('显示更多（还有 {n}）', { n: (list.length - limit).toLocaleString() })}</button></div>}
            </div>}
    </div>
  </div>
}
function useLibEpochLocal() {
  const [ep, setEp] = useState(0)
  useEffect(() => onLibraryChanged(() => setEp(x => x + 1)), [])
  return ep
}
