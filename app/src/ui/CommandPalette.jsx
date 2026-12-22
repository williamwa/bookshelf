// ⌘K command palette / global search (UI.md §4.9). Owned by W4.
// Prefixes: ">" commands only · "#" tags · "@" authors. Plain text → books (real libWindow), authors, notes, full text, commands.
import { useEffect, useMemo, useRef, useState, Fragment } from 'react'
import { useStore, get, set, nav, closeOverlay } from '../store.js'
import { libWindow, coverUrl, readingMeta, notesList, useReadingVersion } from '../api.js'
import { HL_COLORS, genCover, hash } from '../mock.js'
import { availableCommands } from '../commands.js'
import { listMenu } from '../screens/library/shelves.js'
import { Icon, toast, wip, MOD } from './kit.jsx'
import { t, tn } from '../i18n.js'
import { openKindle, openConvert } from '../screens/send/send.js'
import { sendToDevice } from '../screens/devices/devices.js'
import './palette.css'

const RECENT_KEY = 'bs-palette-recent'
const DEMO_TAGS = [
  ['小说', 1820], ['科幻', 642], ['历史', 911], ['哲学', 388], ['经济', 274], ['心理', 309], ['传记', 455], ['诗歌', 160],
  ['非虚构', 1203], ['Fantasy', 512], ['Programming', 237], ['Design', 98], ['古典', 140], ['随笔', 221], ['Sci-Fi', 377], ['Classic', 260],
]

function loadRecent() {
  try { const r = JSON.parse(localStorage.getItem(RECENT_KEY) || '[]'); return Array.isArray(r) ? r.filter(x => x && x.id != null) : [] } catch { return [] }
}
function pushRecent(b) {
  try {
    const r = loadRecent().filter(x => x.id !== b.id)
    r.unshift({ id: b.id, title: b.title, authors: b.authors, cover: b.cover, v: b.v })
    localStorage.setItem(RECENT_KEY, JSON.stringify(r.slice(0, 6)))
  } catch {}
}
function parse(raw) {
  const c = raw.charAt(0)
  const mode = c === '>' ? 'cmd' : c === '#' ? 'tag' : c === '@' ? 'author' : 'all'
  return { mode, text: (mode === 'all' ? raw : raw.slice(1)).trim() }
}
function Hi({ text, q }) {
  const s = String(text ?? '')
  if (!q) return s
  const i = s.toLowerCase().indexOf(q.toLowerCase())
  if (i < 0) return s
  return <>{s.slice(0, i)}<mark>{s.slice(i, i + q.length)}</mark>{s.slice(i + q.length)}</>
}
function Mini({ b }) {
  const [bad, setBad] = useState(false)
  const url = !bad && coverUrl(b || {})
  if (url) return <img className="mini" src={url} alt="" loading="lazy" onError={() => setBad(true)} />
  const g = genCover(b?.title || '', b?.authors || '')
  return <span className="mini" style={{ background: g.bg }} />
}
const avatarBg = name => `hsl(${hash(name) % 360} 30% 48%)`
const splitAuthors = a => String(a || '').split(/\s*&\s*/).filter(Boolean)
const goLibraryQuery = q => { nav('library', { filter: 'all' }); set({ query: q }) }
function bookSub(b) {
  let m = null
  try { m = readingMeta(b.id) } catch {}
  const st = m?.status === 'reading' ? ` · ${m.progress}%` : m?.status === 'done' ? ' · ' + t('读完') : m?.status === 'want' ? ' · ' + t('想读') : ''
  return (b.authors || t('佚名')) + st
}

// Highlights of the active library for note search: loaded lazily when the palette opens, cached until
// reading data changes (useReadingVersion also bumps after a library switch).
const noteCache = { ver: -1, items: [] }
function useNotesIndex() {
  const ver = useReadingVersion()
  const [items, setItems] = useState(noteCache.items)
  useEffect(() => {
    if (noteCache.ver === ver) { setItems(noteCache.items); return }
    let alive = true
    notesList().then(rows => {
      const list = (rows || []).filter(r => r.kind == null || r.kind === 'hl')
        .map(r => ({ id: r.id, text: r.text || '', note: r.note || '', color: r.color, chapter: r.chapter || '', bookTitle: r.title || '' }))
      noteCache.ver = ver; noteCache.items = list
      if (alive) setItems(list)
    }, e => console.warn('palette notes', e))
    return () => { alive = false }
  }, [ver])
  return items
}

export function CommandPalette({ prefix = '' }) {
  const allNotes = useNotesIndex()
  const selection = useStore(s => s.selection)
  const [raw, setRaw] = useState(prefix || '')
  const [on, setOn] = useState(0)
  const [res, setRes] = useState({ key: null, rows: [], total: 0 })
  const [loading, setLoading] = useState(false)
  const [actBook, setActBook] = useState(null) // Tab on a book → its action list
  const inputRef = useRef(null), listRef = useRef(null)
  const { mode, text } = parse(raw)
  const selN = Array.isArray(selection) ? selection.length : 0

  useEffect(() => { const i = inputRef.current; if (i) { i.focus(); const n = i.value.length; i.setSelectionRange(n, n) } }, [])

  // Debounced real library search (books for plain text, authors for "@").
  const searchKey = actBook ? null : mode === 'all' && text ? 'b:' + text : mode === 'author' ? 'a:' + text : null
  useEffect(() => {
    if (!searchKey) { setLoading(false); return }
    let dead = false
    setLoading(true)
    const timer = setTimeout(async () => {
      try {
        const r = await libWindow({ query: text, offset: 0, limit: mode === 'author' ? 200 : 8 })
        if (!dead) setRes({ key: searchKey, rows: Array.isArray(r?.rows) ? r.rows : [], total: r?.total ?? 0 })
      } catch (e) {
        console.warn('palette search', e)
        if (!dead) setRes({ key: searchKey, rows: [], total: 0 })
      } finally { if (!dead) setLoading(false) }
    }, text ? 110 : 0)
    return () => { dead = true; clearTimeout(timer) }
  }, [searchKey]) // eslint-disable-line react-hooks/exhaustive-deps

  const rows = res.key === searchKey ? res.rows : []
  const stale = !!searchKey && res.key !== searchKey

  const items = useMemo(() => {
    const out = []
    const add = (group, it) => out.push({ group, ...it })
    const cmdItem = c => ({
      key: 'c:' + c.id, icon: c.icon || 'more', title: c.title, q: text, kbd: c.keys,
      run: () => c.run(),
    })
    const bookItem = b => ({
      key: 'b:' + b.id, visual: <Mini b={b} />, title: b.title, q: text, sub: bookSub(b), hint: t('↵ 打开 · ⇥ 操作'),
      book: b,
      run: () => { pushRecent(b); nav('book', { id: b.id, title: b.title }) },
      alt: () => { pushRecent(b); nav('reader', { id: b.id, title: b.title }) },
    })
    const st = get()

    // ---- Tab: actions for one book ----
    if (actBook) {
      const b = actBook, q = text.toLowerCase()
      const acts = [
        { icon: 'book', title: t('阅读'), kbd: MOD + '↵', run: () => nav('reader', { id: b.id, title: b.title }) },
        { icon: 'insp', title: t('打开书籍页'), kbd: '↵', run: () => nav('book', { id: b.id, title: b.title }) },
        { icon: 'dev', title: t('发送到设备'), kbd: MOD + '⇧D', run: () => sendToDevice([b.id]) },
        { icon: 'mail', title: t('发送到 Kindle…'), run: () => openKindle([b.id]) },
        { icon: 'edit', title: t('编辑元数据'), run: () => wip(t('编辑元数据')) },
        { icon: 'list', title: t('加入书单…'), run: () => listMenu([b.id]) },
        { icon: 'sync', title: t('转换格式…'), run: () => openConvert([b.id]) },
        { icon: 'folder', title: t('在访达中显示'), run: () => wip(t('在访达中显示')) },
        { icon: 'copy', title: t('复制书名'), run: () => { navigator.clipboard?.writeText(b.title).then(() => toast(t('已复制书名')), () => toast(t('复制失败'))) } },
        { icon: 'user', title: t('查看作者：{name}', { name: splitAuthors(b.authors)[0] || t('佚名') }), run: () => goLibraryQuery(splitAuthors(b.authors)[0] || '') },
      ]
      acts.filter(a => !q || a.title.toLowerCase().includes(q)).forEach((a, i) => add(t('操作'), { key: 'act' + i, q: text, ...a }))
      return out
    }

    // ---- ">" commands only ----
    if (mode === 'cmd') {
      const cs = availableCommands(st).filter(c => !text || (c.title + ' ' + c.group + ' ' + c.id).toLowerCase().includes(text.toLowerCase()))
      cs.forEach(c => add(c.group, cmdItem(c)))
      return out
    }

    // ---- "#" tags (demo list) ----
    if (mode === 'tag') {
      DEMO_TAGS.filter(([tag]) => !text || tag.toLowerCase().includes(text.toLowerCase())).forEach(([tag, n]) =>
        add(t('标签'), { key: 't:' + tag, visual: <span className="tg">#</span>, title: tag, q: text, sub: tn('{n} 本', n), run: () => goLibraryQuery(tag) }))
      return out
    }

    // ---- "@" authors (real search, grouped by author) ----
    if (mode === 'author') {
      const m = new Map()
      for (const r of rows) for (const a of splitAuthors(r.authors)) {
        if (text && !a.toLowerCase().includes(text.toLowerCase())) continue
        m.set(a, (m.get(a) || 0) + 1)
      }
      ;[...m].sort((a, b) => b[1] - a[1]).slice(0, 30).forEach(([a, n]) =>
        add(text ? t('作者') : t('作者 · 最近添加的书'), {
          key: 'a:' + a, visual: <span className="av" style={{ background: avatarBg(a) }}>{a.slice(0, 1)}</span>,
          title: a, q: text, sub: t('{n} 本', { n: n + (rows.length >= 200 ? '+' : '') }), run: () => goLibraryQuery(a),
        }))
      return out
    }

    // ---- empty: recent + suggested commands ----
    if (!text) {
      loadRecent().forEach(b => add(t('最近'), bookItem(b)))
      const cs = availableCommands(st)
      const bookCmds = cs.filter(c => c.id.startsWith('book.'))
      const pick = selN ? bookCmds.slice(0, 6) : []
      const general = ['go.home', 'go.library', 'go.notes', 'lib.import', 'view.wall', 'view.list', 'help.shortcuts', 'go.settings']
        .map(id => cs.find(c => c.id === id)).filter(Boolean)
      pick.forEach(c => add(selN > 1 ? tn('命令 · 作用于 {n} 本', selN) : t('命令 · 作用于所选'), cmdItem(c)))
      general.forEach(c => add(t('建议'), cmdItem(c)))
      return out
    }

    // ---- plain text: books, authors, notes, full text, commands ----
    const tl = text.toLowerCase()
    rows.slice(0, 6).forEach(b => add(t('书'), bookItem(b)))
    const authors = new Map()
    for (const r of rows) for (const a of splitAuthors(r.authors)) if (a.toLowerCase().includes(tl)) authors.set(a, (authors.get(a) || 0) + 1)
    ;[...authors].slice(0, 3).forEach(([a]) =>
      add(t('作者 / 丛书'), { key: 'a:' + a, visual: <span className="av" style={{ background: avatarBg(a) }}>{a.slice(0, 1)}</span>, title: a, q: text, sub: t('作者'), run: () => goLibraryQuery(a) }))
    DEMO_TAGS.filter(([tag]) => tag.toLowerCase().includes(tl)).slice(0, 2).forEach(([tag, n]) =>
      add(t('作者 / 丛书'), { key: 't:' + tag, visual: <span className="tg">#</span>, title: tag, q: text, sub: tn('标签 · {n} 本', n), run: () => goLibraryQuery(tag) }))
    const seen = new Set()
    const ns = allNotes.filter(n => {
      const hit = (n.text + ' ' + n.note + ' ' + n.bookTitle).toLowerCase().includes(tl)
      if (!hit || seen.has(n.text + n.bookTitle)) return false
      seen.add(n.text + n.bookTitle); return true
    })
    ns.slice(0, 3).forEach(n => add(t('笔记'), {
      key: 'n:' + n.id, cls: 'quote', visual: <span className="hl" style={{ background: HL_COLORS[n.color] || HL_COLORS.yellow }} />,
      title: `“${n.text}”`, q: text, sub: [n.bookTitle, n.chapter].filter(Boolean).join(' · '), run: () => nav('notes', { q: text }),
    }))
    add(t('全文'), { key: 'fts', icon: 'toc', title: t('在所有书的正文中搜索 “{q}”', { q: text }), sub: t('↵ 展开'), run: () => wip(t('全文搜索')) })
    if (text.length > 8) add(t('全文'), { key: 'ai', cls: 'ai', icon: 'sparkle', title: t('用 AI 理解这句话'), run: () => wip(t('AI 理解查询')) })
    availableCommands(st).filter(c => (c.title + ' ' + c.group).toLowerCase().includes(tl)).slice(0, 5)
      .forEach(c => add(selN > 1 ? tn('命令 · 作用于 {n} 本', selN) : t('命令'), cmdItem(c)))
    return out
  }, [mode, text, rows, actBook, selN, allNotes])

  const idx = Math.max(0, Math.min(on, items.length - 1))
  useEffect(() => { setOn(0) }, [raw, actBook])
  useEffect(() => { listRef.current?.querySelector('.it.on')?.scrollIntoView({ block: 'nearest' }) }, [idx, items])

  function choose(it, alt) {
    if (!it) return
    closeOverlay()
    try { (alt && it.alt ? it.alt : it.run)() } catch (e) { console.warn('palette run', e) }
  }
  function onKey(e) {
    const k = e.key
    if (k === 'ArrowDown' || (k === 'n' && e.ctrlKey)) { e.preventDefault(); e.stopPropagation(); setOn(Math.min(items.length - 1, idx + 1)) }
    else if (k === 'ArrowUp' || (k === 'p' && e.ctrlKey)) { e.preventDefault(); e.stopPropagation(); setOn(Math.max(0, idx - 1)) }
    else if (k === 'Enter') {
      e.preventDefault(); e.stopPropagation()
      if (e.isComposing) return
      choose(items[idx], e.metaKey || e.ctrlKey)
    }
    else if (k === 'Tab') {
      e.preventDefault(); e.stopPropagation()
      const it = items[idx]
      if (!actBook && it?.book) { setActBook(it.book); setRaw('') }
      else if (actBook && e.shiftKey) { setActBook(null) }
    }
    else if (k === 'Escape') {
      e.preventDefault(); e.stopPropagation()
      if (actBook) { setActBook(null); return }
      closeOverlay()
    }
    else if (k === 'Backspace' && !raw && actBook) { e.preventDefault(); setActBook(null) }
  }

  const modeLabel = actBook ? null : { cmd: t('命令'), tag: t('标签'), author: t('作者') }[mode]
  const placeholder = actBook ? t('筛选操作…') : mode === 'cmd' ? t('输入命令…') : mode === 'tag' ? t('搜索标签…') : mode === 'author' ? t('搜索作者…')
    : t('搜索书、作者、笔记，或输入 > 执行命令')
  const showSkel = stale && loading && !items.some(i => i.book) && (mode === 'all' || mode === 'author')

  let lastGroup = null
  return <div className="overlay pal-ov" onMouseDown={e => { if (e.target === e.currentTarget) closeOverlay() }}>
    <div className="palette" role="dialog" aria-label={t('命令面板')}>
      <div className="in">
        <Icon name={actBook ? 'book' : mode === 'cmd' ? 'fwd' : mode === 'tag' ? 'tag' : mode === 'author' ? 'user' : 'search'} />
        {modeLabel && <span className="mode">{modeLabel}</span>}
        <input ref={inputRef} value={raw} placeholder={placeholder} spellCheck={false} autoComplete="off"
          onChange={e => setRaw(e.target.value)} onKeyDown={onKey}
          role="combobox" aria-expanded="true" aria-controls="pal-res" aria-activedescendant={items[idx] ? 'pal-' + idx : undefined} />
        {loading && <span className="spin" />}
        {selN > 1 && !actBook && <span className="ctx">{tn('作用于 {n} 本', selN)}</span>}
      </div>
      <div className="res" ref={listRef} id="pal-res" role="listbox">
        {actBook && <div className="back"><Icon name="back" size={14} /><span>{t('操作')}</span><b>《{actBook.title}》</b></div>}
        {showSkel && <><div className="grp">{t('书')}</div><div className="skel" /><div className="skel" /><div className="skel" /></>}
        {items.map((it, i) => {
          const head = it.group !== lastGroup && !actBook ? <div className="grp">{it.group}</div> : null
          lastGroup = it.group
          return <Fragment key={it.key + i}>
            {head}
            <div id={'pal-' + i} role="option" aria-selected={i === idx} className={'it' + (i === idx ? ' on' : '') + (it.cls ? ' ' + it.cls : '')}
              onMouseMove={() => { if (i !== idx) setOn(i) }} onMouseDown={e => e.preventDefault()}
              onClick={e => choose(it, e.metaKey || e.ctrlKey)}>
              {it.visual || <Icon name={it.icon || 'more'} />}
              <span className="ttl"><Hi text={it.title} q={it.q} /></span>
              {(it.sub || it.kbd || it.hint) && <span className="sub">
                {it.hint && <span className="hint">{it.hint}</span>}
                {it.sub && <span>{it.sub}</span>}
                {it.kbd && <kbd>{it.kbd}</kbd>}
              </span>}
            </div>
          </Fragment>
        })}
        {!items.length && !showSkel && !loading && <div className="empty">
          {text ? <><b>{t('没有找到 “{q}”', { q: text })}</b>{t('试试作者名、拼音首字母，或输入 > 搜索命令')}</> : mode === 'author' ? <b>{t('书库里还没有作者')}</b> : <b>{t('没有可用的项')}</b>}
        </div>}
      </div>
      <div className="foot">
        <span><kbd>↑</kbd><kbd>↓</kbd>{t('选择')}</span>
        <span><kbd>↵</kbd>{t('打开')}</span>
        {!actBook && (mode === 'all') && <span><kbd>{MOD}↵</kbd>{t('阅读')}</span>}
        {!actBook && mode === 'all' && <span><kbd>⇥</kbd>{t('操作…')}</span>}
        {actBook && <span><kbd>⌫</kbd>{t('返回')}</span>}
        <span className="sp" />
        {!actBook && mode === 'all' && !text && <span><kbd>&gt;</kbd>{t('命令')} <kbd>#</kbd>{t('标签')} <kbd>@</kbd>{t('作者')}</span>}
        <span><kbd>esc</kbd>{t('关闭')}</span>
      </div>
    </div>
  </div>
}
