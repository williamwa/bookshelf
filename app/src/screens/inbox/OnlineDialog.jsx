// Online metadata (F-204): look a book up on Open Library / Google Books (ISBN first, then title +
// author), compare side by side, pick fields (and the cover) to apply. Locked fields are never
// changed by online fetch or the cleanup rules. Only ISBN / title / author leave the computer.
import { useEffect, useState } from 'react'
import { closeOverlay, openOverlay } from '../../store.js'
import { Icon, toast } from '../../ui/kit.jsx'
import { onlineLookup, onlineCover, onlineApply, locksSet, shelfUndo, coverUrl } from '../../api.js'
import { t, tn } from '../../i18n.js'
import { FIELD, fmtVal, isEmpty, same } from './common.js'
import './inbox.css'
import { errMsg } from '../../errors.js'

const ROWS = ['title', 'authors', 'publisher', 'pubdate', 'languages', 'tags', 'identifiers', 'description']
const SRC = { openlibrary: 'Open Library', google: 'Google Books' }

const Lock = ({ on }) => <svg viewBox="0 0 16 16" width="14" height="14" fill="none" stroke="currentColor" strokeWidth="1.5">
  <rect x="3.5" y="7" width="9" height="6.5" rx="1.2" />{on ? <path d="M5.5 7V5a2.5 2.5 0 0 1 5 0v2" /> : <path d="M5.5 7V5a2.5 2.5 0 0 1 4.9-.7" />}</svg>

function errText([src, msg]) {
  const name = SRC[src] || src
  if (/429|quota|rate limited/i.test(msg)) return src === 'google'
    ? t('Google Books 的免费额度已用完。可在“设置 › 元数据”里填写自己的 API Key。')
    : t('{source} 请求太频繁，请稍后再试', { source: name })
  if (/403/.test(msg)) return t('{source} 拒绝了请求（请检查 API Key）', { source: name })
  return t('{source} 无法访问：{error}', { source: name, error: errMsg(msg) })
}

export function OnlineDialog({ id }) {
  const [data, setData] = useState(null), [err, setErr] = useState(null), [busy, setBusy] = useState(true)
  const [q, setQ] = useState(null), [pick, setPick] = useState(0)
  const [on, setOn] = useState({}), [locks, setLocks] = useState([])
  const [covers, setCovers] = useState({}), [useCover, setUseCover] = useState(false)

  const search = query => {
    setBusy(true); setErr(null)
    onlineLookup(id, query).then(r => { setData(r); setQ(q => q || { isbn: r.query.isbn || '', title: r.query.title || '', author: r.query.authors?.[0] || '' }); setLocks(r.locks); setPick(0) }, setErr).finally(() => setBusy(false))
  }
  useEffect(() => { search(null) }, [id]) // eslint-disable-line react-hooks/exhaustive-deps

  const cand = data?.candidates?.[pick]
  // default selection: fill what is empty; keep what the user already has
  useEffect(() => {
    if (!cand) return
    const o = {}
    for (const f of ROWS) if (cand.fields[f] !== undefined) o[f] = isEmpty(data.current[f]) && !same(data.current[f], cand.fields[f])
    setOn(o)
    setUseCover(!!cand.cover_url && !data.current.has_cover)
    if (cand.cover_url && covers[cand.cover_url] === undefined) {
      setCovers(c => ({ ...c, [cand.cover_url]: null }))
      onlineCover(cand.cover_url).then(u => setCovers(c => ({ ...c, [cand.cover_url]: u })), () => setCovers(c => ({ ...c, [cand.cover_url]: false })))
    }
  }, [cand]) // eslint-disable-line react-hooks/exhaustive-deps

  const toggleLock = async f => { try { setLocks(await locksSet(id, f, !locks.includes(f))) } catch (e) { toast(errMsg(e), { icon: 'x' }) } }
  const apply = async () => {
    const fields = {}
    for (const f of ROWS) if (on[f] && !locks.includes(f) && cand.fields[f] !== undefined) fields[f] = cand.fields[f]
    const cover = useCover && !locks.includes('cover') && covers[cand.cover_url] ? cand.cover_url : null
    if (!Object.keys(fields).length && !cover) { closeOverlay(); return }
    setBusy(true)
    try {
      const r = await onlineApply(id, fields, cover)
      closeOverlay()
      if (r?.grp != null) toast(tn('已更新 {n} 项', Object.keys(fields).length + (cover ? 1 : 0)) + (r.skipped.length ? ' · ' + t('锁定的字段未改动') : ''), { icon: 'done', undo: () => shelfUndo(), ms: 6000 })
      else toast(t('没有变化'))
    } catch (e) { setErr(e); setBusy(false) }
  }

  const F = FIELD()
  const cur = data?.current || {}
  const nOn = ROWS.filter(f => on[f] && !locks.includes(f)).length + (useCover && covers[cand?.cover_url] ? 1 : 0)
  const cv = cand?.cover_url ? covers[cand.cover_url] : undefined
  return <div className="overlay" onMouseDown={e => { if (e.target === e.currentTarget) closeOverlay() }}>
    <div className="dialog ibx-dlg ibx-online" role="dialog" aria-label={t('联网补全元数据')}>
      <header><b>{t('联网补全元数据')}</b><span className="muted ell" dir="auto">{cur.title}</span><span className="sp" />
        <button className="icon-btn" title={t('关闭 (Esc)')} onClick={closeOverlay}><Icon name="x" /></button></header>
      {q && <form className="ibx-q" onSubmit={e => { e.preventDefault(); search({ isbn: q.isbn.trim() || null, title: q.title.trim() || null, authors: q.author.trim() ? [q.author.trim()] : [] }) }}>
        <input className="ctl-input mono" style={{ width: 150 }} placeholder="ISBN" value={q.isbn} onChange={e => setQ({ ...q, isbn: e.target.value })} />
        <input className="ctl-input" style={{ flex: 2 }} placeholder={t('书名')} value={q.title} onChange={e => setQ({ ...q, title: e.target.value })} dir="auto" />
        <input className="ctl-input" style={{ flex: 1 }} placeholder={t('作者')} value={q.author} onChange={e => setQ({ ...q, author: e.target.value })} dir="auto" />
        <button className="btn" disabled={busy}><Icon name="search" />{t('搜索')}</button>
      </form>}
      <p className="ibx-privacy muted sm">{t('只向 Open Library 和 Google Books 发送 ISBN、书名和作者，不发送任何个人信息。')}</p>
      {err && <div className="ibx-err">{errMsg(err)}</div>}
      {data?.errors?.map((x, i) => <div key={i} className="ibx-warn">{errText(x)}</div>)}
      <div className="ibx-dlg-body ibx-on">
        <div className="ibx-cands">
          {busy && !data && <div className="pad muted">{t('正在查询…')}</div>}
          {data && !data.candidates.length && !busy && <div className="pad muted">{t('没有找到匹配的书。可以修改上面的搜索条件再试。')}</div>}
          {data?.candidates.map((c, i) => <div key={i} className={'cand' + (i === pick ? ' on' : '')} onClick={() => setPick(i)}>
            <b dir="auto">{c.title}</b>
            <span className="muted sm" dir="auto">{c.authors.join(' & ')}{c.pubdate ? ' · ' + c.pubdate.slice(0, 4) : ''}</span>
            <span className="tags"><i>{SRC[c.source] || c.source}</i>{c.matched_by === 'isbn' && <i className="isbn">ISBN</i>}<i>{Math.round(c.score * 100)}%</i></span>
          </div>)}
        </div>
        {cand && <div className="ibx-diff">
          <table><thead><tr><th /><th>{t('字段')}</th><th>{t('当前')}</th><th>{SRC[cand.source]}</th><th title={t('锁定后联网补全和清理规则都不会修改这个字段')}><Lock on /></th></tr></thead>
            <tbody>
              <tr className={locks.includes('cover') ? 'locked' : ''}>
                <td><input type="checkbox" disabled={!cv || locks.includes('cover')} checked={!!(useCover && cv) && !locks.includes('cover')} onChange={e => setUseCover(e.target.checked)} /></td>
                <td>{F.cover}</td>
                <td>{cur.has_cover ? <img className="pcv" src={coverUrl({ id, cover: true, v: Math.floor(Date.now() / 1000) })} alt="" /> : <span className="muted">{t('（空）')}</span>}</td>
                <td>{!cand.cover_url ? <span className="muted">{t('（无）')}</span> : cv === null ? <span className="muted">{t('加载中…')}</span> : cv ? <img className="pcv" src={cv} alt="" /> : <span className="muted">{t('（无）')}</span>}</td>
                <td><button className={'icon-btn lk' + (locks.includes('cover') ? ' on' : '')} title={locks.includes('cover') ? t('解锁') : t('锁定')} onClick={() => toggleLock('cover')}><Lock on={locks.includes('cover')} /></button></td>
              </tr>
              {ROWS.filter(f => cand.fields[f] !== undefined).map(f => {
                const lk = locks.includes(f), eq = same(cur[f], cand.fields[f])
                return <tr key={f} className={(lk ? 'locked' : '') + (eq ? ' eq' : '')}>
                  <td><input type="checkbox" disabled={lk || eq} checked={!!on[f] && !lk && !eq} onChange={e => setOn(o => ({ ...o, [f]: e.target.checked }))} /></td>
                  <td>{F[f]}</td>
                  <td dir="auto" className={f === 'description' ? 'desc' : ''}>{fmtVal(cur[f], f)}</td>
                  <td dir="auto" className={f === 'description' ? 'desc' : ''}>{fmtVal(cand.fields[f], f)}</td>
                  <td><button className={'icon-btn lk' + (lk ? ' on' : '')} title={lk ? t('解锁') : t('锁定')} onClick={() => toggleLock(f)}><Lock on={lk} /></button></td>
                </tr>
              })}
            </tbody></table>
        </div>}
      </div>
      <footer>
        <span className="muted sm">{t('应用后可以撤销。')}</span><span className="sp" />
        <button className="btn" onClick={closeOverlay}>{t('取消')}</button>
        <button className="btn primary" disabled={busy || !cand || !nOn} onClick={apply}>{nOn ? tn('应用 {n} 项', nOn) : t('应用')}</button>
      </footer>
    </div>
  </div>
}

/** Context-menu / inspector entry point. */
export const openOnline = id => openOverlay('online', { id })
