// Library-wide highlights & notes (UI.md §4.5, global counterpart of the reader panel). Demo data: mock.notes.
import { useState } from 'react'
import { nav, openOverlay } from '../../store.js'
import { Icon, toast } from '../../ui/kit.jsx'
import { notes as mockNotes, HL_COLORS, hash } from '../../mock.js'
import { Cover, Seg, ago } from '../settings/controls.jsx'
import { t, lang } from '../../i18n.js'
import './notes.css'

const colorNames = () => ({ yellow: t('黄'), green: t('绿'), blue: t('蓝'), pink: t('粉'), purple: t('紫') })
const sourceName = s => s === 'kindle' ? t('Kindle 回收') : t('阅读器')
const TAGS = ['金句', '待回顾', '论点', '人物']
/** Demo enrichment: tags + source ('kindle' | 'reader'), deterministic per note. Tags are demo user data (not UI strings). */
export const ALL_NOTES = mockNotes.map((n, i) => ({
  ...n,
  tags: hash(n.id) % 3 === 0 ? [TAGS[hash(n.id + 't') % TAGS.length]] : [],
  source: i % 4 === 0 ? 'kindle' : 'reader',
}))

// deletions/edits persist for the session (module-level), so navigating away and back keeps them
const removed = new Set()
const edited = new Map()
/** Current demo notes (after session deletes/edits) — used by ExportDialog. */
export function liveNotes() {
  return ALL_NOTES.filter(n => !removed.has(n.id)).map(n => edited.has(n.id) ? { ...n, note: edited.get(n.id) } : n)
}

export function Notes() {
  const [, force] = useState(0)
  const bump = () => force(x => x + 1)
  const [q, setQ] = useState('')
  const [colors, setColors] = useState(() => new Set(Object.keys(HL_COLORS)))
  const [type, setType] = useState('all') // all | note | hl
  const [book, setBook] = useState(null)
  const [tag, setTag] = useState(null)
  const [view, setView] = useState('book') // book | time
  const [editing, setEditing] = useState(null)

  const live = liveNotes()
  const books = (() => {
    const m = new Map()
    for (const n of live) { const b = m.get(n.bookId) || { id: n.bookId, title: n.bookTitle, author: n.author, n: 0 }; b.n++; m.set(n.bookId, b) }
    return [...m.values()]
  })()

  const ql = q.trim().toLowerCase()
  const list = live.filter(n => colors.has(n.color)
    && (type === 'all' || (type === 'note' ? !!n.note : !n.note))
    && (book == null || n.bookId === book) && (!tag || n.tags.includes(tag))
    && (!ql || (n.text + ' ' + n.note + ' ' + n.bookTitle + ' ' + n.author).toLowerCase().includes(ql)))

  const groups = (() => {
    const m = new Map()
    for (const n of list) {
      const k = view === 'book' ? n.bookId : n.at.slice(0, 7)
      if (!m.has(k)) m.set(k, { key: k, items: [], first: n })
      m.get(k).items.push(n)
    }
    const g = [...m.values()]
    if (view === 'time') g.sort((a, b) => b.key.localeCompare(a.key))
    g.forEach(x => x.items.sort((a, b) => view === 'time' ? b.at.localeCompare(a.at) : chapNo(a) - chapNo(b)))
    return g
  })()

  const del = n => {
    removed.add(n.id); bump()
    toast(t('已删除 {n} 条笔记', { n: 1 }), { icon: 'trash', undo: () => { removed.delete(n.id); bump() } })
  }
  const copy = async n => {
    const txt = `“${n.text}”${n.note ? `\n\n✎ ${n.note}` : ''}\n\n— ${n.bookTitle} · ${n.author} · ${n.chapter}`
    try { await navigator.clipboard.writeText(txt); toast(t('已复制到剪贴板'), { icon: 'copy' }) } catch { toast(t('复制失败：剪贴板不可用')) }
  }
  const saveEdit = (n, v) => { edited.set(n.id, v.trim()); setEditing(null); toast(v.trim() ? t('笔记已保存') : t('已移除批注'), { icon: 'note' }) }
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

      <h6>{t('颜色')}</h6>
      <div className="nt-colors">{Object.entries(HL_COLORS).map(([k, c]) =>
        <button key={k} className={'nt-dot' + (colors.has(k) ? '' : ' off')} style={{ '--c': c }} title={colorNames()[k]} onClick={() => toggleColor(k)} />)}
        {colors.size < 5 && <button className="nt-clear" onClick={() => setColors(new Set(Object.keys(HL_COLORS)))}>{t('全部')}</button>}
      </div>

      <h6>{t('类型')}</h6>
      <div className="nt-filt">
        {[['all', t('全部'), live.length], ['note', t('有批注'), live.filter(n => n.note).length], ['hl', t('仅高亮'), live.filter(n => !n.note).length]].map(([k, l, c]) =>
          <div key={k} className={'nt-f' + (type === k ? ' on' : '')} onClick={() => setType(k)}><span>{l}</span><em>{c}</em></div>)}
      </div>

      <h6>{t('标签')}</h6>
      <div className="nt-tags">{TAGS.map(tg => <button key={tg} className={'nt-tag' + (tag === tg ? ' on' : '')} onClick={() => setTag(tag === tg ? null : tg)}>#{tg}</button>)}</div>

      <h6>{t('书籍')} <span>{books.length}</span></h6>
      <div className="nt-filt">
        <div className={'nt-f' + (book == null ? ' on' : '')} onClick={() => setBook(null)}><Icon name="book" /><span>{t('全部书籍')}</span><em>{live.length}</em></div>
        {books.map(b => <div key={b.id} className={'nt-f' + (book === b.id ? ' on' : '')} onClick={() => setBook(book === b.id ? null : b.id)} title={`${b.title} — ${b.author}`}>
          <i className="sw" style={{ background: `hsl(${hash(b.title + b.author) % 360} 32% 46%)` }} /><span>{b.title}</span><em>{b.n}</em></div>)}
      </div>
    </aside>

    <section className="nt-main">
      <div className="nt-bar">
        <h1>{t('笔记')}</h1>
        <span className="nt-count">{t('{n} 条 · {books} 本书', { n: filtered ? `${list.length} / ${live.length}` : live.length, books: new Set(list.map(n => n.bookId)).size })}</span>
        {filtered && <button className="nt-reset" onClick={reset}>{t('清除筛选')}</button>}
        <span className="sp" />
        <Seg value={view} onChange={setView} options={[['book', t('按书')], ['time', t('时间线')]]} />
        <button className="btn" onClick={() => openOverlay('export', { scope: 'all' })}><Icon name="export" />{t('导出')}</button>
      </div>

      <div className="nt-list">
        {!live.length ? <EmptyNotes />
          : !list.length ? <div className="nt-none"><b>{t('没有符合条件的笔记')}</b><button className="btn" onClick={reset}>{t('清除筛选')}</button></div>
            : groups.map(g => <div key={g.key} className="nt-group">
              {view === 'book' ? <div className="nt-gh">
                <Cover row={{ id: g.first.bookId, title: g.first.bookTitle, authors: g.first.author, cover: false }} width={34} />
                <div className="tt"><b onClick={() => nav('book', { id: g.first.bookId, title: g.first.bookTitle })}>{g.first.bookTitle}</b><span>{g.first.author} · {t('{n} 条', { n: g.items.length })}</span></div>
                <button className="btn ghost" onClick={() => nav('reader', { id: g.first.bookId, title: g.first.bookTitle })}><Icon name="book" />{t('阅读')}</button>
                <button className="btn ghost" onClick={() => openOverlay('export', { scope: 'book', bookId: g.first.bookId, title: g.first.bookTitle })}><Icon name="export" />{t('导出')}</button>
              </div> : <div className="nt-gh time"><b>{monthLabel(g.key)}</b><span>{t('{n} 条', { n: g.items.length })}</span></div>}

              {g.items.map((n, i) => {
                const showChap = view === 'book' && (i === 0 || g.items[i - 1].chapter !== n.chapter)
                return <div key={n.id}>
                  {showChap && <div className="nt-chap">{n.chapter}</div>}
                  <article className="nt-item" style={{ '--c': HL_COLORS[n.color] || HL_COLORS.yellow }}>
                    <blockquote onDoubleClick={() => nav('reader', { id: n.bookId, title: n.bookTitle })}>{mark(n.text, ql)}</blockquote>
                    {editing === n.id ? <NoteEditor init={n.note} onSave={v => saveEdit(n, v)} onCancel={() => setEditing(null)} />
                      : n.note ? <div className="nt-note" onClick={() => setEditing(n.id)}><Icon name="edit" size={12} />{mark(n.note, ql)}</div> : null}
                    <div className="nt-meta">
                      {view === 'time' && <><b>{n.bookTitle}</b><span>·</span></>}
                      {view === 'time' && <><span>{n.chapter}</span><span>·</span></>}
                      <span>{ago(n.at)}</span><span>·</span><span>{sourceName(n.source)}</span>
                      {n.tags.map(tg => <span key={tg} className="nt-t">#{tg}</span>)}
                      <span className="acts">
                        <button title={t('复制')} onClick={() => copy(n)}><Icon name="copy" size={14} /></button>
                        {!n.note && editing !== n.id && <button title={t('添加批注')} onClick={() => setEditing(n.id)}><Icon name="edit" size={14} /></button>}
                        <button title={t('在阅读器中打开')} onClick={() => nav('reader', { id: n.bookId, title: n.bookTitle })}><Icon name="fwd" size={14} /></button>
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

const chapNo = n => parseInt(String(n.chapter).replace(/\D+/g, '')) || 0
/** 'YYYY-MM' → localized month heading. */
function monthLabel(key) {
  const [y, m] = String(key).split('-').map(Number)
  if (!y || !m) return key
  const loc = lang() === 'en' ? 'en-US' : lang() === 'zh-TW' ? 'zh-TW' : 'zh-CN'
  return new Date(y, m - 1, 1).toLocaleDateString(loc, { year: 'numeric', month: 'long' })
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

function EmptyNotes() {
  return <div className="nt-empty">
    <div className="ill"><p>人是为了<span style={{ background: HL_COLORS.yellow + '99' }}>活着本身而活着</span>，而不是为了活着之外的任何事物所活着。</p></div>
    <b>{t('还没有笔记')}</b>
    <span>{t('在阅读器中选中文字即可高亮；插入 Kindle 会自动回收你的笔记。')}</span>
  </div>
}
