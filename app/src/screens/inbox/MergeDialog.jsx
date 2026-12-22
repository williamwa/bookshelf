// Merge books (F-206): pick the book to keep and, per field, whose value wins (or combine lists).
// Formats are united (extra copies of the same format are kept as extra files); the other books go
// to the trash. The whole merge is one undoable action.
import { useEffect, useMemo, useState } from 'react'
import { closeOverlay, nav } from '../../store.js'
import { Icon, toast } from '../../ui/kit.jsx'
import { shelfBook, shelfMerge, shelfUndo, coverUrl } from '../../api.js'
import { t, tn } from '../../i18n.js'
import { GenCover } from '../../ui/kit.jsx'
import { FIELD, fmtVal, isEmpty } from './common.js'
import './inbox.css'
import { errMsg } from '../../errors.js'

const ROWS = ['title', 'authors', 'series', 'tags', 'languages', 'identifiers', 'publisher', 'pubdate', 'rating', 'description', 'cover']
const UNION = new Set(['authors', 'series', 'tags', 'languages', 'identifiers'])
const UNION_DEFAULT = new Set(['tags', 'identifiers'])

const val = (b, f) => {
  switch (f) {
    case 'authors': return b.authors.map(a => a[0])
    case 'series': return b.series
    case 'identifiers': return Object.fromEntries(b.identifiers)
    case 'cover': return b.has_cover
    default: return b[f]
  }
}

export function MergeDialog({ ids = [] }) {
  const [books, setBooks] = useState(null), [err, setErr] = useState(null), [busy, setBusy] = useState(false)
  const [keep, setKeep] = useState(null), [win, setWin] = useState({})
  useEffect(() => {
    Promise.all(ids.map(id => shelfBook(id))).then(bs => {
      bs = bs.filter(Boolean)
      setBooks(bs)
      // keep the book with the most formats (then the oldest)
      const k = [...bs].sort((a, b) => b.files.length - a.files.length || a.added_at - b.added_at)[0]
      setKeep(k?.id ?? null)
    }, setErr)
  }, [ids.join(',')]) // eslint-disable-line react-hooks/exhaustive-deps

  // default winner per field: the kept book, or the first book that has a value
  const winners = useMemo(() => {
    if (!books || keep == null) return {}
    const order = [books.find(b => b.id === keep), ...books.filter(b => b.id !== keep)]
    const w = {}
    for (const f of ROWS) {
      if (win[f] != null) { w[f] = win[f]; continue }
      if (UNION_DEFAULT.has(f)) { w[f] = 'union'; continue }
      const hit = order.find(b => f === 'cover' ? b.has_cover : !isEmpty(val(b, f)) && !(f === 'rating' && !b.rating))
      w[f] = (hit || order[0]).id
    }
    return w
  }, [books, keep, win])

  const F = FIELD()
  const go = async () => {
    setBusy(true)
    try {
      const others = books.map(b => b.id).filter(id => id !== keep)
      const r = await shelfMerge(keep, others, winners)
      closeOverlay()
      toast(tn('已合并 {n} 本书', books.length) + (r.files_added ? ' · ' + tn('新增 {n} 个文件', r.files_added) : ''), { icon: 'done', undo: () => shelfUndo(), ms: 8000 })
      nav('book', { id: keep, title: books.find(b => b.id === keep)?.title })
    } catch (e) { setErr(e); setBusy(false) }
  }

  const fileLine = b => b.files.map(f => f.format).join(' · ')
  return <div className="overlay" onMouseDown={e => { if (e.target === e.currentTarget) closeOverlay() }}>
    <div className="dialog ibx-dlg ibx-merge" role="dialog" aria-label={t('合并书籍')}>
      <header><b>{t('合并书籍')}</b><span className="muted">{books ? tn('{n} 本', books.length) : ''}</span><span className="sp" />
        <button className="icon-btn" title={t('关闭 (Esc)')} onClick={closeOverlay}><Icon name="x" /></button></header>
      {err && <div className="ibx-err">{errMsg(err)}</div>}
      {!books ? <div className="pad muted">{t('加载中…')}</div> : <div className="ibx-dlg-body">
        <table className="ibx-mt">
          <thead><tr><th />{books.map(b => <th key={b.id} className={b.id === keep ? 'keep' : ''}>
            <label className="keep-pick"><input type="radio" name="keep" checked={b.id === keep} onChange={() => setKeep(b.id)} />{b.id === keep ? t('保留这本') : t('并入')}</label>
            <div className="mcv">{b.has_cover ? <img src={coverUrl({ id: b.id, cover: true, v: b.modified_at })} alt="" /> : <GenCover title={b.title} author={b.authors[0]?.[0]} width={56} />}</div>
            <div className="muted sm">{fileLine(b) || t('无文件')}</div>
          </th>)}</tr></thead>
          <tbody>{ROWS.map(f => <tr key={f}>
            <th>{F[f]}{UNION.has(f) && <label className="union" title={t('合并所有书的值')}><input type="checkbox" checked={winners[f] === 'union'} onChange={e => setWin(w => ({ ...w, [f]: e.target.checked ? 'union' : keep }))} />{t('合并')}</label>}</th>
            {books.map(b => {
              const on = winners[f] === b.id || winners[f] === 'union'
              const v = val(b, f)
              return <td key={b.id} className={'cell' + (on ? ' on' : '') + (f === 'description' ? ' desc' : '')} dir="auto" onClick={() => setWin(w => ({ ...w, [f]: b.id }))}>
                {f === 'cover' ? (v ? t('有封面') : t('（空）')) : f === 'description' ? stripTags(v) || t('（空）') : fmtVal(v, f)}
              </td>
            })}
          </tr>)}</tbody>
        </table>
        <p className="muted sm ibx-note">{t('所有格式都会保留到“保留这本”里（同一格式的不同版本作为额外文件保留）；其余的书移到废纸篓。整个合并可以撤销。点单元格选择该字段用哪本的值。')}</p>
      </div>}
      <footer><span className="sp" /><button className="btn" onClick={closeOverlay}>{t('取消')}</button>
        <button className="btn primary" disabled={!books || books.length < 2 || busy} onClick={go}>{busy ? t('正在合并…') : t('合并')}</button></footer>
    </div>
  </div>
}

const stripTags = s => String(s || '').replace(/<[^>]*>/g, ' ').replace(/\s+/g, ' ').trim().slice(0, 240)
