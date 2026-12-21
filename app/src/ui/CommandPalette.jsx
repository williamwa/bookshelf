// ⌘K command palette / global search (UI.md §4.9). Owned by W4.
// Prefixes: ">" commands only · "#" tags · "@" authors. Plain text → books (real libWindow), authors, notes, full text, commands.
import { useEffect, useMemo, useRef, useState, Fragment } from 'react'
import { useStore, get, set, nav, closeOverlay } from '../store.js'
import { libWindow, coverUrl, readingMeta } from '../api.js'
import { notes as mockNotes, HL_COLORS, genCover, hash } from '../mock.js'
import { availableCommands } from '../commands.js'
import { Icon, toast, wip, MOD } from './kit.jsx'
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
  const st = m?.status === 'reading' ? ` · ${m.progress}%` : m?.status === 'done' ? ' · 读完' : m?.status === 'want' ? ' · 想读' : ''
  return (b.authors || '佚名') + st
}

export function CommandPalette({ prefix = '' }) {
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
    const t = setTimeout(async () => {
      try {
        const r = await libWindow({ query: text, offset: 0, limit: mode === 'author' ? 200 : 8 })
        if (!dead) setRes({ key: searchKey, rows: Array.isArray(r?.rows) ? r.rows : [], total: r?.total ?? 0 })
      } catch (e) {
        console.warn('palette search', e)
        if (!dead) setRes({ key: searchKey, rows: [], total: 0 })
      } finally { if (!dead) setLoading(false) }
    }, text ? 110 : 0)
    return () => { dead = true; clearTimeout(t) }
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
      key: 'b:' + b.id, visual: <Mini b={b} />, title: b.title, q: text, sub: bookSub(b), hint: '↵ 打开 · ⇥ 操作',
      book: b,
      run: () => { pushRecent(b); nav('book', { id: b.id, title: b.title }) },
      alt: () => { pushRecent(b); nav('reader', { id: b.id, title: b.title }) },
    })
    const st = get()

    // ---- Tab: actions for one book ----
    if (actBook) {
      const b = actBook, q = text.toLowerCase()
      const acts = [
        { icon: 'book', title: '阅读', kbd: MOD + '↵', run: () => nav('reader', { id: b.id, title: b.title }) },
        { icon: 'insp', title: '打开书籍页', kbd: '↵', run: () => nav('book', { id: b.id, title: b.title }) },
        { icon: 'dev', title: '发送到 Kindle Paperwhite', run: () => toast(`已加入发送队列：《${b.title}》（演示）`, { icon: 'dev' }) },
        { icon: 'edit', title: '编辑元数据', run: () => wip('编辑元数据') },
        { icon: 'list', title: '加入书单…', run: () => wip('加入书单') },
        { icon: 'sync', title: '转换格式…', run: () => wip('格式转换') },
        { icon: 'folder', title: '在访达中显示', run: () => wip('在访达中显示') },
        { icon: 'copy', title: '复制书名', run: () => { navigator.clipboard?.writeText(b.title).then(() => toast('已复制书名'), () => toast('复制失败')) } },
        { icon: 'user', title: `查看作者：${splitAuthors(b.authors)[0] || '佚名'}`, run: () => goLibraryQuery(splitAuthors(b.authors)[0] || '') },
      ]
      acts.filter(a => !q || a.title.toLowerCase().includes(q)).forEach((a, i) => add('操作', { key: 'act' + i, q: text, ...a }))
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
      DEMO_TAGS.filter(([t]) => !text || t.toLowerCase().includes(text.toLowerCase())).forEach(([t, n]) =>
        add('标签', { key: 't:' + t, visual: <span className="tg">#</span>, title: t, q: text, sub: `${n.toLocaleString()} 本`, run: () => goLibraryQuery(t) }))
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
        add(text ? '作者' : '作者 · 最近添加的书', {
          key: 'a:' + a, visual: <span className="av" style={{ background: avatarBg(a) }}>{a.slice(0, 1)}</span>,
          title: a, q: text, sub: `${n}${rows.length >= 200 ? '+' : ''} 本`, run: () => goLibraryQuery(a),
        }))
      return out
    }

    // ---- empty: recent + suggested commands ----
    if (!text) {
      loadRecent().forEach(b => add('最近', bookItem(b)))
      const cs = availableCommands(st)
      const bookCmds = cs.filter(c => c.group === '书籍')
      const pick = selN ? bookCmds.slice(0, 6) : []
      const general = ['go.home', 'go.library', 'go.notes', 'lib.import', 'view.wall', 'view.list', 'help.shortcuts', 'go.settings']
        .map(id => cs.find(c => c.id === id)).filter(Boolean)
      pick.forEach(c => add(selN > 1 ? `命令 · 作用于 ${selN} 本` : '命令 · 作用于所选', cmdItem(c)))
      general.forEach(c => add('建议', cmdItem(c)))
      return out
    }

    // ---- plain text: books, authors, notes, full text, commands ----
    const tl = text.toLowerCase()
    rows.slice(0, 6).forEach(b => add('书', bookItem(b)))
    const authors = new Map()
    for (const r of rows) for (const a of splitAuthors(r.authors)) if (a.toLowerCase().includes(tl)) authors.set(a, (authors.get(a) || 0) + 1)
    ;[...authors].slice(0, 3).forEach(([a]) =>
      add('作者 / 丛书', { key: 'a:' + a, visual: <span className="av" style={{ background: avatarBg(a) }}>{a.slice(0, 1)}</span>, title: a, q: text, sub: '作者', run: () => goLibraryQuery(a) }))
    DEMO_TAGS.filter(([t]) => t.toLowerCase().includes(tl)).slice(0, 2).forEach(([t, n]) =>
      add('作者 / 丛书', { key: 't:' + t, visual: <span className="tg">#</span>, title: t, q: text, sub: `标签 · ${n} 本`, run: () => goLibraryQuery(t) }))
    const seen = new Set()
    const ns = (mockNotes || []).filter(n => {
      const hit = (n.text + ' ' + n.note + ' ' + n.bookTitle).toLowerCase().includes(tl)
      if (!hit || seen.has(n.text + n.bookTitle)) return false
      seen.add(n.text + n.bookTitle); return true
    })
    ns.slice(0, 3).forEach(n => add('笔记', {
      key: 'n:' + n.id, cls: 'quote', visual: <span className="hl" style={{ background: HL_COLORS[n.color] || HL_COLORS.yellow }} />,
      title: `“${n.text}”`, q: text, sub: `${n.bookTitle} · ${n.chapter}`, run: () => nav('notes', { q: text }),
    }))
    add('全文', { key: 'fts', icon: 'toc', title: `在所有书的正文中搜索 “${text}”`, sub: '↵ 展开', run: () => wip('全文搜索') })
    if (text.length > 8) add('全文', { key: 'ai', cls: 'ai', icon: 'sparkle', title: '用 AI 理解这句话', run: () => wip('AI 理解查询') })
    availableCommands(st).filter(c => (c.title + ' ' + c.group).toLowerCase().includes(tl)).slice(0, 5)
      .forEach(c => add(selN > 1 ? `命令 · 作用于 ${selN} 本` : '命令', cmdItem(c)))
    return out
  }, [mode, text, rows, actBook, selN])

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

  const modeLabel = actBook ? null : { cmd: '命令', tag: '标签', author: '作者' }[mode]
  const placeholder = actBook ? '筛选操作…' : mode === 'cmd' ? '输入命令…' : mode === 'tag' ? '搜索标签…' : mode === 'author' ? '搜索作者…'
    : '搜索书、作者、笔记，或输入 > 执行命令'
  const showSkel = stale && loading && !items.some(i => i.book) && (mode === 'all' || mode === 'author')

  let lastGroup = null
  return <div className="overlay pal-ov" onMouseDown={e => { if (e.target === e.currentTarget) closeOverlay() }}>
    <div className="palette" role="dialog" aria-label="命令面板">
      <div className="in">
        <Icon name={actBook ? 'book' : mode === 'cmd' ? 'fwd' : mode === 'tag' ? 'tag' : mode === 'author' ? 'user' : 'search'} />
        {modeLabel && <span className="mode">{modeLabel}</span>}
        <input ref={inputRef} value={raw} placeholder={placeholder} spellCheck={false} autoComplete="off"
          onChange={e => setRaw(e.target.value)} onKeyDown={onKey}
          role="combobox" aria-expanded="true" aria-controls="pal-res" aria-activedescendant={items[idx] ? 'pal-' + idx : undefined} />
        {loading && <span className="spin" />}
        {selN > 1 && !actBook && <span className="ctx">作用于 {selN} 本</span>}
      </div>
      <div className="res" ref={listRef} id="pal-res" role="listbox">
        {actBook && <div className="back"><Icon name="back" size={14} /><span>操作</span><b>《{actBook.title}》</b></div>}
        {showSkel && <><div className="grp">书</div><div className="skel" /><div className="skel" /><div className="skel" /></>}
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
          {text ? <><b>没有找到 “{text}”</b>试试作者名、拼音首字母，或输入 &gt; 搜索命令</> : mode === 'author' ? <b>书库里还没有作者</b> : <b>没有可用的项</b>}
        </div>}
      </div>
      <div className="foot">
        <span><kbd>↑</kbd><kbd>↓</kbd>选择</span>
        <span><kbd>↵</kbd>打开</span>
        {!actBook && (mode === 'all') && <span><kbd>{MOD}↵</kbd>阅读</span>}
        {!actBook && mode === 'all' && <span><kbd>⇥</kbd>操作…</span>}
        {actBook && <span><kbd>⌫</kbd>返回</span>}
        <span className="sp" />
        {!actBook && mode === 'all' && !text && <span><kbd>&gt;</kbd>命令 <kbd>#</kbd>标签 <kbd>@</kbd>作者</span>}
        <span><kbd>esc</kbd>关闭</span>
      </div>
    </div>
  </div>
}
