// Library-wide highlights & notes (UI.md §4.5, global counterpart of the reader panel).
// Data: notesList() (Bookshelf's reading-data store), current library or all libraries.
import { useEffect, useState } from 'react'
import { nav, openOverlay, useStore } from '../../store.js'
import { Icon, toast } from '../../ui/kit.jsx'
import { HL_COLORS, hash } from '../../mock.js'
import { notesList, annPut, annDel, useReadingVersion, onLibraryChanged } from '../../api.js'
import { Cover, Seg, ago } from '../settings/controls.jsx'
import { t, tn, fmtDate } from '../../i18n.js'
import './notes.css'
import { errMsg } from '../../errors.js'

const colorNames = () => ({ yellow: t('黄'), green: t('绿'), blue: t('蓝'), pink: t('粉'), purple: t('紫') })
const sourceName = s => s === 'kindle' ? t('Kindle 回收') : s === 'kobo' ? t('Kobo 回收') : t('阅读器')
const ANN_KEYS = ['id', 'kind', 'cfi', 'color', 'text', 'note', 'chapter', 'pos', 'fraction', 'extra', 'created']
const pad2 = x => String(x).padStart(2, '0')

/** notesList() row → the shape the notes UI / export use:
 *  {id, bookId (active-library id | null), bk ('lib/book', unique across libraries), lib, libName, book, cfi,
 *   bookTitle, author, chapter, color, text, note, pos, at (ISO), month ('YYYY-MM' local), tags, source, ann (raw fields for annPut)} */
export function toNote(r) {
  const ms = r.created || r.updated || 0, d = new Date(ms)
  const extra = r.extra && typeof r.extra === 'object' ? r.extra : null
  return {
    id: r.id, bookId: r.bookId ?? null, bk: `${r.lib}/${r.book}`, lib: r.lib, libName: r.lib_name || '', book: r.book, cfi: r.cfi,
    bookTitle: r.title || t('未命名'), author: r.authors || '', chapter: chapLabel(r.chapter), color: r.color || 'yellow',
    text: r.text || '', note: r.note || '', pos: r.pos ?? 0, at: d.toISOString(), month: `${d.getFullYear()}-${pad2(d.getMonth() + 1)}`,
    tags: Array.isArray(extra?.tags) ? extra.tags : [], source: extra?.source === 'kindle' || extra?.source === 'kobo' ? extra.source : 'reader',
    ann: Object.fromEntries(ANN_KEYS.map(k => [k, r[k] ?? null])),
  }
}

/** Open a note's book in the reader at the highlight, or explain that it lives in another library. */
export function openNote(n) {
  if (n.bookId != null) nav('reader', { id: n.bookId, title: n.bookTitle, cfi: n.cfi })
  else toast(t('《{title}》在另一个书库「{lib}」中，请先切换到该书库', { title: n.bookTitle, lib: n.libName || '?' }), { icon: 'book' })
}
const openBook = n => n.bookId != null ? nav('book', { id: n.bookId, title: n.bookTitle }) : openNote(n)

// last loaded list per scope (module-level): navigating away and back renders instantly, then refetches
const cache = { false: null, true: null }
let lastAll = false

export function Notes() {
  const ver = useReadingVersion()
  const qParam = useStore(s => s.route.params?.q)
  const [all, setAll] = useState(lastAll)
  const [live, setLive] = useState(() => cache[lastAll])
  const [err, setErr] = useState(null)
  const [libTick, setLibTick] = useState(0)
  const [q, setQ] = useState(qParam || '')
  const [colors, setColors] = useState(() => new Set(Object.keys(HL_COLORS)))
  const [type, setType] = useState('all') // all | note | hl
  const [book, setBook] = useState(null) // bk key
  const [tag, setTag] = useState(null)
  const [view, setView] = useState('book') // book | time
  const [editing, setEditing] = useState(null)

  useEffect(() => { if (qParam) setQ(qParam) }, [qParam])
  useEffect(() => onLibraryChanged(() => setLibTick(x => x + 1)), [])
  useEffect(() => {
    let alive = true
    lastAll = all
    notesList({ all }).then(rows => {
      if (!alive) return
      const list = (rows || []).filter(r => r.kind == null || r.kind === 'hl').map(toNote)
      cache[all] = list; setLive(list); setErr(null)
    }).catch(e => { console.warn('notesList', e); if (alive) setErr(errMsg(e)) })
    return () => { alive = false }
  }, [all, ver, libTick])

  const switchScope = v => { if (v === all) return; setBook(null); setLive(cache[v]); setAll(v) }
  const items = live || []
  const books = (() => {
    const m = new Map()
    for (const n of items) { const b = m.get(n.bk) || { id: n.bk, title: n.bookTitle, author: n.author, n: 0 }; b.n++; m.set(n.bk, b) }
    return [...m.values()]
  })()
  const TAGS = [...new Set(items.flatMap(n => n.tags))]

  const ql = q.trim().toLowerCase()
  const list = items.filter(n => colors.has(n.color)
    && (type === 'all' || (type === 'note' ? !!n.note : !n.note))
    && (book == null || n.bk === book) && (!tag || n.tags.includes(tag))
    && (!ql || (n.text + ' ' + n.note + ' ' + n.bookTitle + ' ' + n.author).toLowerCase().includes(ql)))

  const groups = (() => {
    const m = new Map()
    for (const n of list) {
      const k = view === 'book' ? n.bk : n.month
      if (!m.has(k)) m.set(k, { key: k, items: [], first: n })
      m.get(k).items.push(n)
    }
    const g = [...m.values()]
    if (view === 'time') g.sort((a, b) => b.key.localeCompare(a.key))
    g.forEach(x => x.items.sort((a, b) => view === 'time' ? b.at.localeCompare(a.at) : (a.pos - b.pos) || chapNo(a) - chapNo(b)))
    return g
  })()

  const target = n => ({ lib: n.lib, book: n.book })
  const fail = e => { console.warn('notes', e); toast(t('操作失败：{err}', { err: errMsg(e) })) }
  // optimistic local update; the store bumps useReadingVersion afterwards and the list refetches
  const patch = (id, f) => setLive(l => l && l.flatMap(x => x.id === id ? f(x) : [x]))
  const del = n => {
    patch(n.id, () => [])
    annDel(target(n), n.id).then(() => toast(tn('已删除 {n} 条笔记', 1), {
      icon: 'trash', undo: () => annPut(target(n), n.ann).catch(fail),
    }), e => { fail(e); setLive(l => l && [...l, n]) })
  }
  const copy = async n => {
    const txt = `“${n.text}”${n.note ? `\n\n✎ ${n.note}` : ''}\n\n— ${[n.bookTitle, n.author, n.chapter].filter(Boolean).join(' · ')}`
    try { await navigator.clipboard.writeText(txt); toast(t('已复制到剪贴板'), { icon: 'copy' }) } catch { toast(t('复制失败：剪贴板不可用')) }
  }
  const saveEdit = (n, v) => {
    const note = v.trim(); setEditing(null)
    if (note === n.note) return
    patch(n.id, x => [{ ...x, note, ann: { ...x.ann, note } }])
    annPut(target(n), { ...n.ann, note }).then(() => toast(note ? t('笔记已保存') : t('已移除批注'), { icon: 'note' }), fail)
  }
  const toggleColor = c => setColors(s => {
    const x = new Set(s)
    if (x.size === Object.keys(HL_COLORS).length) return new Set([c]) // first click isolates a colour
    x.has(c) ? x.delete(c) : x.add(c); return x.size ? x : new Set(Object.keys(HL_COLORS))
  })
  const filtered = q || type !== 'all' || book != null || tag || colors.size < 5
  const reset = () => { setQ(''); setType('all'); setBook(null); setTag(null); setColors(new Set(Object.keys(HL_COLORS))) }

  return <div className="nt">
    <aside className="nt-side">
      <div className="nt-search"><Icon name="search" />
        <input placeholder={t('搜索高亮与笔记')} value={q} onChange={e => setQ(e.target.value)} onKeyDown={e => e.key === 'Escape' && setQ('')} />
        {q && <button onClick={() => setQ('')}><Icon name="x" size={12} /></button>}
      </div>
      <div className="nt-scope"><Seg small value={all} onChange={switchScope} options={[[false, t('当前书库')], [true, t('全部书库')]]} /></div>

      <h6>{t('颜色')}</h6>
      <div className="nt-colors">{Object.entries(HL_COLORS).map(([k, c]) =>
        <button key={k} className={'nt-dot' + (colors.has(k) ? '' : ' off')} style={{ '--c': c }} title={colorNames()[k]} onClick={() => toggleColor(k)} />)}
        {colors.size < 5 && <button className="nt-clear" onClick={() => setColors(new Set(Object.keys(HL_COLORS)))}>{t('全部')}</button>}
      </div>

      <h6>{t('类型')}</h6>
      <div className="nt-filt">
        {[['all', t('全部'), items.length], ['note', t('有批注'), items.filter(n => n.note).length], ['hl', t('仅高亮'), items.filter(n => !n.note).length]].map(([k, l, c]) =>
          <div key={k} className={'nt-f' + (type === k ? ' on' : '')} onClick={() => setType(k)}><span>{l}</span><em>{c}</em></div>)}
      </div>

      {TAGS.length > 0 && <><h6>{t('标签')}</h6>
      <div className="nt-tags">{TAGS.map(tg => <button key={tg} className={'nt-tag' + (tag === tg ? ' on' : '')} onClick={() => setTag(tag === tg ? null : tg)}>#{tg}</button>)}</div></>}

      <h6>{t('书籍')} <span>{books.length}</span></h6>
      <div className="nt-filt">
        <div className={'nt-f' + (book == null ? ' on' : '')} onClick={() => setBook(null)}><Icon name="book" /><span>{t('全部书籍')}</span><em>{items.length}</em></div>
        {books.map(b => <div key={b.id} className={'nt-f' + (book === b.id ? ' on' : '')} onClick={() => setBook(book === b.id ? null : b.id)} title={b.author ? `${b.title} — ${b.author}` : b.title}>
          <i className="sw" style={{ background: `hsl(${hash(b.title + b.author) % 360} 32% 46%)` }} /><span>{b.title}</span><em>{b.n}</em></div>)}
      </div>
    </aside>

    <section className="nt-main">
      <div className="nt-bar">
        <h1>{t('笔记')}</h1>
        <span className="nt-count">{t('{n} 条 · {books} 本书', { n: filtered ? `${list.length} / ${items.length}` : items.length, books: new Set(list.map(n => n.bk)).size })}</span>
        {filtered && <button className="nt-reset" onClick={reset}>{t('清除筛选')}</button>}
        <span className="sp" />
        <Seg value={view} onChange={setView} options={[['book', t('按书')], ['time', t('时间线')]]} />
        <button className="btn" disabled={!items.length} onClick={() => openOverlay('export', { scope: 'all', all, notes: items })}><Icon name="export" />{t('导出')}</button>
      </div>

      <div className="nt-list">
        {live == null ? (err ? <div className="nt-none"><b>{t('笔记暂时无法读取')}</b><span>{err}</span></div> : null)
          : !items.length ? <EmptyNotes all={all} />
          : !list.length ? <div className="nt-none"><b>{t('没有符合条件的笔记')}</b><button className="btn" onClick={reset}>{t('清除筛选')}</button></div>
            : groups.map(g => <div key={g.key} className="nt-group">
              {view === 'book' ? <div className="nt-gh">
                <Cover row={{ id: g.first.bookId, title: g.first.bookTitle, authors: g.first.author, cover: false }} width={34} />
                <div className="tt"><b onClick={() => openBook(g.first)}>{g.first.bookTitle}</b>
                  <span>{[g.first.author, g.first.bookId == null && g.first.libName, tn('{n} 条', g.items.length)].filter(Boolean).join(' · ')}</span></div>
                <button className="btn ghost" onClick={() => g.first.bookId != null ? nav('reader', { id: g.first.bookId, title: g.first.bookTitle }) : openNote(g.first)}><Icon name="book" />{t('阅读')}</button>
                <button className="btn ghost" onClick={() => openOverlay('export', { scope: 'book', bookKey: g.key, bookId: g.first.bookId, title: g.first.bookTitle, all, notes: items })}><Icon name="export" />{t('导出')}</button>
              </div> : <div className="nt-gh time"><b>{monthLabel(g.key)}</b><span>{tn('{n} 条', g.items.length)}</span></div>}

              {g.items.map((n, i) => {
                const showChap = view === 'book' && !!n.chapter && (i === 0 || g.items[i - 1].chapter !== n.chapter)
                return <div key={n.id}>
                  {showChap && <div className="nt-chap">{n.chapter}</div>}
                  <article className="nt-item" style={{ '--c': HL_COLORS[n.color] || HL_COLORS.yellow }}>
                    <blockquote onDoubleClick={() => openNote(n)}>{mark(n.text, ql)}</blockquote>
                    {editing === n.id ? <NoteEditor init={n.note} onSave={v => saveEdit(n, v)} onCancel={() => setEditing(null)} />
                      : n.note ? <div className="nt-note" onClick={() => setEditing(n.id)}><Icon name="edit" size={12} />{mark(n.note, ql)}</div> : null}
                    <div className="nt-meta">
                      {view === 'time' && <><b>{n.bookTitle}</b><span>·</span></>}
                      {view === 'time' && n.bookId == null && n.libName && <><span>{n.libName}</span><span>·</span></>}
                      {view === 'time' && n.chapter && <><span>{n.chapter}</span><span>·</span></>}
                      <span>{ago(n.at)}</span><span>·</span><span>{sourceName(n.source)}</span>
                      {n.tags.map(tg => <span key={tg} className="nt-t">#{tg}</span>)}
                      <span className="acts">
                        <button title={t('复制')} onClick={() => copy(n)}><Icon name="copy" size={14} /></button>
                        {!n.note && editing !== n.id && <button title={t('添加批注')} onClick={() => setEditing(n.id)}><Icon name="edit" size={14} /></button>}
                        <button title={t('在阅读器中打开')} onClick={() => openNote(n)}><Icon name="fwd" size={14} /></button>
                        <button title={t('删除')} className="del" onClick={() => del(n)}><Icon name="trash" size={14} /></button>
                      </span>
                    </div>
                  </article>
                </div>
              })}
            </div>)}
      </div>
    </section>
  </div>
}

// first number in the label ("第 3 章 · 1984" → 3, not 31984); only a tie-break after the position
const chapNo = n => +(/\d+/.exec(n.chapter)?.[0] ?? 0)
/** Display form of a stored chapter label: TOC labels can carry line breaks / runs of spaces, and the reader's
 *  no-TOC fallback was stored as the Chinese "第 N 节" — show that in the UI language. */
export function chapLabel(c) {
  const s = String(c || '').replace(/\s+/g, ' ').trim()
  const m = /^第 (\d+) 节$/.exec(s)
  return m ? t('第 {n} 节', { n: m[1] }) : s
}
/** 'YYYY-MM' → localized month heading. */
function monthLabel(key) {
  const [y, m] = String(key).split('-').map(Number)
  if (!y || !m) return key
  return fmtDate(new Date(y, m - 1, 1), { year: 'numeric', month: 'long' })
}

function mark(text, q) {
  if (!q || !text) return text
  const lo = text.toLowerCase(), out = []; let i = 0, j
  while ((j = lo.indexOf(q, i)) >= 0) { out.push(text.slice(i, j), <mark key={j}>{text.slice(j, j + q.length)}</mark>); i = j + q.length }
  out.push(text.slice(i)); return out
}

function NoteEditor({ init, onSave, onCancel }) {
  const [v, setV] = useState(init || '')
  return <div className="nt-edit">
    <textarea autoFocus value={v} placeholder={t('写下你的想法…')} onChange={e => setV(e.target.value)}
      onKeyDown={e => { if (e.key === 'Escape') { e.stopPropagation(); onCancel() } if (e.key === 'Enter' && (e.metaKey || e.ctrlKey)) onSave(v) }} />
    <div className="row"><span>{t('⌘↵ 保存 · Esc 取消')}</span><span className="sp" /><button className="btn ghost" onClick={onCancel}>{t('取消')}</button><button className="btn primary" onClick={() => onSave(v)}>{t('保存')}</button></div>
  </div>
}

function EmptyNotes({ all }) {
  return <div className="nt-empty">
    <div className="ill"><p>人是为了<span style={{ background: HL_COLORS.yellow + '99' }}>活着本身而活着</span>，而不是为了活着之外的任何事物所活着。</p></div>
    <b>{all ? t('还没有笔记') : t('这个书库还没有笔记')}</b>
    <span>{t('在阅读器中选中文字即可高亮；插入 Kindle 会自动回收你的笔记。')}</span>
  </div>
}
