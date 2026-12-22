// "全文搜索" (F-208): search inside book text with a per-library content index (bs-search::content).
// Index status / build (background, cancellable, incremental) / delete; results = books with snippet hits.
// Clicking a hit opens the reader at that section (EPUB spine item / PDF page) and selects the match.
import { useEffect, useRef, useState } from 'react'
import { nav, useStore } from '../../store.js'
import { Icon, toast } from '../../ui/kit.jsx'
import { isTauri } from '../../api.js'
import { Cover, rememberRows } from './parts.jsx'
import '../../shell/shelves.css'
import { t, tn, fmtNum } from '../../i18n.js'
import { ftsStatus, ftsBuild, ftsCancel, ftsDelete, ftsSearch, onFtsProgress, useFtsProgress, setFtsRunning } from './shelves.js'
import { errMsg } from '../../errors.js'

const PAGE = 20
const mb = b => (b / 1048576).toFixed(b < 10 << 20 ? 1 : 0) + ' MB'

export function ContentSearch({ q: q0 }) {
  const storeQ = useStore(s => s.query)
  const [q, setQ] = useState(q0 ?? storeQ ?? '')
  const [st, setSt] = useState(null)        // fts_status
  const [res, setRes] = useState(null)      // {books, total_books, total_chunks, ms, missing}
  const [busy, setBusy] = useState(false)
  const [err, setErr] = useState(null)
  const prog = useFtsProgress()
  const gen = useRef(0)

  const status = () => ftsStatus().then(s => { setSt(s); if (s.running) setFtsRunning(s.running); return s }, e => setErr(errMsg(e)))
  useEffect(() => { status() }, [])
  useEffect(() => onFtsProgress(p => {
    if (!p.finished) return
    status()
    if (p.error) toast(t('全文索引失败：{error}', { error: errMsg(p.error) }), { icon: 'x', ms: 6000 })
    else if (p.result) toast(p.result.cancelled ? t('已停止索引（已完成的部分已保存）') : tn('全文索引已更新：新增 {n} 本', p.result.added), { icon: 'search' })
    if (q.trim()) search(q, 0)
  }), [q]) // eslint-disable-line react-hooks/exhaustive-deps

  const search = async (text, offset = 0) => {
    const g = ++gen.current
    text = text.trim()
    if (!text) { setRes(null); return }
    setBusy(true); setErr(null)
    try {
      const r = await ftsSearch(text, offset, PAGE)
      if (g !== gen.current) return
      rememberRows(r.books)
      setRes(prev => offset && prev ? { ...r, books: [...prev.books, ...r.books] } : r)
    } catch (e) { if (g === gen.current) setErr(errMsg(e)) }
    finally { if (g === gen.current) setBusy(false) }
  }
  // search as you type (debounced); the first query runs at once
  const first = useRef(true)
  useEffect(() => {
    if (!isTauri) return
    const h = setTimeout(() => search(q, 0), first.current ? 0 : 250)
    first.current = false
    return () => clearTimeout(h)
  }, [q]) // eslint-disable-line react-hooks/exhaustive-deps

  const build = async () => { setFtsRunning({ done: 0, total: 0 }); try { await ftsBuild() } catch (e) { setFtsRunning(null); toast(errMsg(e), { icon: 'x' }) } }
  const cancel = () => ftsCancel().catch(e => toast(errMsg(e), { icon: 'x' }))
  const del = async () => {
    if (!confirm(t('删除这个书库的全文索引？之后需要重新建立才能搜索正文。'))) return
    try { await ftsDelete(); setRes(null); status(); toast(t('全文索引已删除'), { icon: 'trash' }) } catch (e) { toast(errMsg(e), { icon: 'x' }) }
  }
  const open = (b, h) => {
    const find = h ? (h.snippet.find(s => s.hl)?.t || '') : ''
    nav('reader', { id: b.id, title: b.title, ...(b.fmt ? { fmt: b.fmt } : {}), ...(h && (b.fmt === 'EPUB' || b.fmt === 'KEPUB' || b.fmt === 'PDF') ? { at: h.sec, find } : {}) })
  }

  const s = st?.stats, running = prog || st?.running
  return <div className="lib fts">
    <div className="bar">
      <h1>{t('全文搜索')}</h1>
      <label className="fts-q"><Icon name="search" />
        <input autoFocus value={q} onChange={e => setQ(e.target.value)} placeholder={t('在书的正文中搜索…')} spellCheck={false} dir="auto"
          onKeyDown={e => { if (e.key === 'Enter') search(q, 0); if (e.key === 'Escape') setQ('') }} /></label>
      <span className="spacer" />
      {res && !res.missing && <span className="count">{tn('{n} 本', res.total_books)} · {fmtNum(Math.round(res.ms))} ms</span>}
    </div>
    <div className="lib-notice fts-st">
      <Icon name="toc" size={13} />
      {!isTauri ? <span>{t('全文搜索仅在桌面应用中可用')}</span>
        : running ? <>
          <span>{running.total ? t('正在建立索引：{done} / {total} 本', { done: fmtNum(running.done), total: fmtNum(running.total) }) : t('正在准备索引…')}</span>
          <progress max={running.total || 1} value={running.done || 0} />
          <button className="btn ghost" onClick={cancel}>{t('停止')}</button>
        </>
        : st && !st.exists ? <>
          <span>{t('还没有全文索引。建立后可以搜索书中的文字（EPUB、TXT、HTML、FB2、PDF）。')}</span>
          <button className="btn primary" onClick={build}>{t('建立全文索引')}</button>
        </>
        : s ? <>
          <span title={st.dir}>{t('已索引 {n} / {total} 本 · {size}', { n: fmtNum(s.ok), total: fmtNum(st.books), size: mb(s.bytes) })}
            {s.failed ? ' · ' + tn('{n} 本无法读取', s.failed) : ''}{s.empty ? ' · ' + tn('{n} 本没有文字', s.empty) : ''}</span>
          <button className="btn ghost" onClick={build} title={t('只处理新增或改动过的书')}>{t('更新索引')}</button>
          <button className="btn ghost" onClick={del}>{t('删除索引')}</button>
        </>
        : <span>{err || t('加载中…')}</span>}
    </div>
    <div className="viewport fts-list">
      {err && st && <div className="lib-empty"><b>{t('搜索失败')}</b><p className="muted">{err}</p></div>}
      {!err && res?.missing && <div className="lib-empty"><div className="ic"><Icon name="toc" size={30} /></div><b>{t('需要先建立全文索引')}</b></div>}
      {!err && res && !res.missing && !res.books.length && <div className="lib-empty"><div className="ic"><Icon name="search" size={30} /></div>
        <b>{t('正文中没有找到「{q}」', { q: q.trim() })}</b>{running && <p className="muted">{t('索引还在建立中，结果可能不完整')}</p>}</div>}
      {res?.books?.map(b => <div key={b.id + ':' + b.score} className="fts-book">
        <div className="cv" onClick={() => nav('book', { id: b.id, title: b.title })}><Cover id={b.id} title={b.title} authors={b.authors} cover={b.cover} v={b.v} w={54} badges={false} /></div>
        <div className="bd">
          <div className="hd"><b dir="auto" onClick={() => nav('book', { id: b.id, title: b.title })}>{b.title}</b>
            <span className="muted" dir="auto">{b.authors}</span>{b.fmt && <span className="fmt">{b.fmt}</span>}
            <span className="muted n">{tn('{n} 处匹配', b.chunks)}</span></div>
          {b.hits.map((h, i) => <div key={i} className="hit" title={t('在阅读器中打开')} onClick={() => open(b, h)}>
            <span className="sec">{b.fmt === 'PDF' ? t('第 {n} 页', { n: h.sec + 1 }) : t('第 {n} 节', { n: h.sec + 1 })}</span>
            <span className="tx" dir="auto">{h.snippet.map((g, j) => g.hl ? <mark key={j}>{g.t}</mark> : <span key={j}>{g.t}</span>)}</span>
          </div>)}
        </div>
      </div>)}
      {res && !res.missing && res.books.length < res.total_books &&
        <div className="fts-more"><button className="btn" disabled={busy} onClick={() => search(q, res.books.length)}>{busy ? t('加载中…') : t('显示更多')}</button></div>}
    </div>
  </div>
}
