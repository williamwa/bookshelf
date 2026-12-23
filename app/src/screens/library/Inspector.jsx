// Library inspector (W1): single book details / batch edit (UI.md §5.3) / library summary.
import { useEffect, useMemo, useState } from 'react'
import { useStore, set, get, nav, openOverlay } from '../../store.js'
import { libWindow, readingMeta, readingGet, readingList, setReadingStatus, useReadingVersion, shelfUpdate, txtRules, txtResplit } from '../../api.js'
import { HL_COLORS } from '../../mock.js'
import { Icon, toast, wip, MOD } from '../../ui/kit.jsx'
import { Cover, rowById, rememberRows, useDetails, useLibEpoch, Stars, STATUS_T, fmtSize, ago, year, sanitize, bookMenu, authorsText } from './parts.jsx'
import { t, tn, fmtNum } from '../../i18n.js'
import { EditForm } from './EditForm.jsx'
import { BatchForm, AddTag, addTags, removeTags, setRating } from './BatchEdit.jsx'
import { readOnlyReason, startEdit, doneToast, fail, refreshHistory } from './edit.js'
import { openKindle } from '../send/send.js'
import { sendAt } from '../devices/devices.js'
import './library.css'
import { errMsg } from '../../errors.js'

export function LibraryInspector() {
  const selection = useStore(s => s.selection)
  const editing = useStore(s => s.editing)
  const editable = useStore(s => s.lib?.kind === 'bookshelf')
  const libId = useStore(s => s.lib?.id)
  useEffect(() => { refreshHistory() }, [libId])
  // leave edit mode when the selection moves away from the book being edited
  useEffect(() => {
    const e = get().editing
    if (e != null && !(e === 'batch' ? selection.length > 1 : selection.length === 1 && selection[0] === e)) set({ editing: null })
  }, [selection])
  let body
  if (selection.length === 1 && editable && editing === selection[0]) body = <EditForm id={selection[0]} key={'ed' + selection[0]} />
  else if (selection.length === 1) body = <Single id={selection[0]} key={selection[0]} />
  else if (selection.length > 1) body = <Multi ids={selection} />
  else body = <Summary />
  return <div className="lib-insp">{body}</div>
}

const searchFor = q => { set({ query: q }); nav('library', { filter: 'all' }) }

// ---------------------------------------------------------------- single
function Single({ id }) {
  const row = rowById.get(id)
  const d = useDetails([id]).get(id)
  const rv = useReadingVersion()
  const m = readingMeta(id)
  const status = m.status
  const [rd, setRd] = useState(null)   // readingGet(id)
  const [more, setMore] = useState(false)
  useEffect(() => {
    let alive = true
    readingGet(id).then(x => alive && setRd(x || null), () => alive && setRd(null))
    return () => { alive = false }
  }, [id, rv])
  const title = d?.title ?? row?.title ?? ''
  const authors = d?.authors?.length ? d.authors : row ? String(row.authors || '').split(/\s*&\s*/).filter(Boolean) : []
  const cover = row ? row.cover : !!d?.has_cover
  const v = row?.v ?? d?.v ?? 0
  const ref = { id, title }
  const comments = useMemo(() => sanitize(d?.comments), [d?.comments])
  const ids = d?.identifiers ? Object.entries(d.identifiers).filter(([, x]) => x) : []
  const hls = useMemo(() => (rd?.anns || []).filter(a => a.kind === 'hl').sort((x, y) => (x.pos ?? 0) - (y.pos ?? 0)), [rd])
  const nHl = rd ? rd.counts?.hl ?? hls.length : m.notes
  const hasTxt = !!d?.formats?.some(f => f.fmt === 'TXT')
  const [txr, setTxr] = useState(null)   // txtRules(id): chapter rules the TXT was split with
  useEffect(() => {
    if (!hasTxt) return setTxr(null)
    let alive = true
    txtRules(id).then(x => alive && setTxr(x || null), () => alive && setTxr(null))
    return () => { alive = false }
  }, [id, hasTxt, rv])
  const resplit = () => txtResplit(id).then(x => { setTxr(x); toast(t('已重新分章。阅读位置和高亮可能略有偏移。'), { icon: 'done' }) },
    e => toast(t('重新分章失败：{err}', { err: errMsg(e) })))

  const mark = k => {
    const prev = status || null, next = k === status ? null : k
    setReadingStatus(id, next).then(
      () => toast(next ? t('已标为「{status}」', { status: STATUS_T[k] }) : t('已清除阅读状态'), { icon: 'done', undo: () => setReadingStatus(id, prev) }),
      e => toast(t('保存失败：{err}', { err: errMsg(e) })))
  }
  const editable = useStore(s => s.lib?.kind === 'bookshelf')
  const rate = k => {
    if (!editable) return toast(readOnlyReason(), { ms: 6000 })
    const r = k * 2 === (d?.rating || 0) ? 0 : k * 2
    shelfUpdate(id, { rating: r }).then(grp => grp != null && doneToast(r ? t('已评为 {n} 星', { n: k }) : t('已清除评分'), grp), e => fail(e, t('评分')))
  }
  if (!row && d === undefined) return <div className="insp-in"><div className="hero"><div className="lib-cv" style={{ width: 104, height: 156 }} />
    <div style={{ flex: 1 }}><div className="ph-line" style={{ width: '80%', height: 14 }} /><div className="ph-line" style={{ width: '50%' }} /></div></div></div>

  return <div className="insp-in">
    <div className="hero">
      <div className="cv" onDoubleClick={() => nav('reader', ref)} title={t('双击阅读')}>
        <Cover id={id} title={title} authors={authors.join(' & ')} cover={cover} v={v} w={104} eager />
      </div>
      <div style={{ minWidth: 0 }}>
        <h2 title={editable ? t('双击编辑（F2）') : undefined} onDoubleClick={editable ? () => startEdit([id]) : undefined}>{title}</h2>
        <div>{authors.length ? authors.map((a, k) => <span key={a + k}>{k > 0 && <span className="muted"> & </span>}<span className="link" onClick={() => searchFor(a)}>{a}</span></span>)
          : <span className="muted">{t('未知作者')}</span>} <span className="link">›</span></div>
        {d?.series && <div className="link sm" onClick={() => searchFor(d.series)}>{t('{series} · 第 {n} 本', { series: d.series, n: d.series_index ?? '?' })} ›</div>}
        <div className="rate" title={t('按 1–5 评分')}><Stars rating={d?.rating} size={14} onPick={editable ? rate : undefined} /></div>
      </div>
    </div>

    <div className="actions">
      <button className="btn primary" onClick={() => nav('reader', ref)}><Icon name="book" />{m.progress > 0 && m.progress < 100 ? t('继续阅读 {pct}%', { pct: m.progress }) : t('阅读')}</button>
      {editable && <button className="btn" title={t('编辑元数据') + ' (F2)'} onClick={() => startEdit([id])}><Icon name="edit" />{t('编辑')}</button>}
      <button className="btn" onClick={e => sendAt(e.currentTarget, [id])}><Icon name="dev" />{t('发送到设备')}</button>
      <button className="btn" onClick={() => openKindle([id])}><Icon name="mail" />{t('发送到 Kindle')}</button>
      <button className="btn" title={t('更多')} onClick={e => { const b = e.currentTarget.getBoundingClientRect(); openOverlay('contextmenu', { x: b.left, y: b.bottom + 4, items: bookMenu(ref, 1) }) }}><Icon name="more" /></button>
    </div>
    <div className="stbtns" title={t('阅读状态 · 再次点击可清除')}>
      {Object.entries(STATUS_T).map(([k, label]) => <button key={k} className={status === k ? 'on' : ''} onClick={() => mark(k)}>{label}</button>)}
    </div>

    <div className="fields">
      <div className="field"><label>{t('标签')}</label><div className="v">
        {(d?.tags || []).map(tg => <span key={tg} className="tag" onClick={() => searchFor(tg)}>{tg}</span>)}
        <span className="tag ai" title={t('AI 建议，点击采纳（开发中）')} onClick={() => wip(t('AI 标签建议'))}>✦ {t('建议')}</span>
        {editable && <span className="tag add" title={t('编辑标签')} onClick={() => startEdit([id])}>+</span>}
      </div></div>
      <div className="field"><label>{t('出版')}</label><div className="v">{[d?.publisher, year(d?.pubdate)].filter(Boolean).join(' · ') || <span className="muted">—</span>}</div></div>
      {d?.languages?.length > 0 && <div className="field"><label>{t('语言')}</label><div className="v">{d.languages.join(', ')}</div></div>}
      <div className="field"><label>{t('格式')}</label><div className="v">
        {d?.formats?.length ? d.formats.map(f => <div key={f.fmt} className="frow"><span className="fmt">{f.fmt}</span><span className="muted">{fmtSize(f.size)}</span>
          {f.fmt === 'TXT' && txr?.stale && <span className="txt-old" title={t('按当前分章规则（第 {n} 版）重新切分这本书', { n: txr.current })}>{t('用旧版分章规则切分')} · <span className="link" onClick={resplit}>{t('重新分章')}</span></span>}</div>)
          : <span className="muted">{d ? t('无文件') : '…'}</span>}
      </div></div>
      {ids.length > 0 && <div className="field"><label>{t('标识')}</label><div className="v">
        {ids.map(([k, x]) => <div key={k} className="ident"><span className="muted">{k.toUpperCase()}</span> <code>{x}</code></div>)}</div></div>}
      {(m.progress > 0 || m.lastRead != null) && <div className="field"><label>{t('进度')}</label><div className="v">
        {m.progress > 0 && <><span className="pbar"><i style={{ width: m.progress + '%' }} /></span>{m.progress}%</>}
        {m.lastRead != null && <span className="muted">{m.progress > 0 ? ' · ' : ''}{m.lastRead === 0 ? t('今天读过') : tn('{n} 天前读过', m.lastRead)}</span>}
      </div></div>}
      <div className="field"><label>{t('设备')}</label><div className="v"><span className="muted">{t('不在设备上')}</span></div></div>
      <div className="field"><label>{t('添加|date')}</label><div className="v">{ago(d?.timestamp) || '—'}{d?.timestamp && <span className="muted"> · {String(d.timestamp).slice(0, 10)}</span>}</div></div>
      {d?.path && <div className="field"><label>{t('位置')}</label><div className="v path" title={d.path}>{d.path}</div></div>}
    </div>

    {comments && <>
      <div className="sec-t">{t('简介')}</div>
      <div className={'desc' + (more ? ' open' : '')} dangerouslySetInnerHTML={{ __html: comments }} />
      {comments.length > 360 && <span className="link sm" onClick={() => setMore(x => !x)}>{more ? t('收起') : t('展开')}</span>}
    </>}

    <div className="sec-t"><span>{t('我的笔记 ({n})', { n: nHl || 0 })}</span>{hls.length > 0 && <span className="link" onClick={() => nav('notes')}>{t('全部')} ›</span>}</div>
    {hls.length ? hls.slice(0, 3).map(a => <div key={a.id} className="note click" style={{ borderColor: HL_COLORS[a.color] || HL_COLORS.yellow }}
      title={t('在阅读器中打开')} onClick={() => nav('reader', { ...ref, cfi: a.cfi })}>{a.text}</div>)
      : <p className="muted sm">{rd || !nHl ? t('还没有笔记。在阅读器中选中文字即可高亮。') : '…'}</p>}
    {hls.length > 3 && <span className="link sm" onClick={() => nav('book', ref)}>{tn('还有 {n} 条', hls.length - 3)} ›</span>}
    {d?.demo ? <p className="muted xs">{t('示例数据（浏览器预览）')}</p>
      : editable ? <p className="muted xs">{t('Bookshelf 书库 · 按 F2 编辑元数据')}</p>
      : <p className="ed-ro" title={readOnlyReason()}>{readOnlyReason()}</p>}
  </div>
}

// ---------------------------------------------------------------- multi (batch edit)
const MAXD = 50
const MAXSET = 200  // batch status goes one call per book (no batch API yet)
function Multi({ ids }) {
  const det = useDetails(ids, MAXD)
  const editable = useStore(s => s.lib?.kind === 'bookshelf')
  const editing = useStore(s => s.editing)
  const [open, setOpen] = useState(null)
  const bs = ids.slice(0, MAXD).map(id => det.get(id)).filter(Boolean)
  const n = ids.length, k = bs.length
  const dist = key => {
    const m = new Map()
    for (const b of bs) { const val = key(b); m.set(val, (m.get(val) || 0) + 1) }
    return [...m.entries()].sort((a, b) => b[1] - a[1])
  }
  const authors = dist(b => authorsText(b.authors)), series = dist(b => b.series || ''), ratings = dist(b => Math.round((b.rating || 0) / 2))
  const tagCount = new Map(); for (const b of bs) for (const tg of b.tags || []) tagCount.set(tg, (tagCount.get(tg) || 0) + 1)
  const fmtCount = new Map(); for (const b of bs) for (const f of b.formats || []) fmtCount.set(f.fmt, (fmtCount.get(f.fmt) || 0) + 1)
  const mv = (name, d, render) => d.length <= 1
    ? (d[0] ? render(d[0][0]) : <span className="muted">—</span>)
    : <><span className="multi link" onClick={() => setOpen(open === name ? null : name)}>{t('多个值（{n}）', { n: d.length })}{open === name ? '▴' : '▾'}</span>
      {open === name && <div className="distr">{d.slice(0, 8).map(([val, c]) => <div key={String(val)}><span>{val === '' ? t('（无）') : render(val)}</span><span className="muted">×{c}</span></div>)}</div>}</>
  const mark = st => {
    if (n > MAXSET) return toast(tn('一次最多为 {n} 本设置阅读状态', MAXSET))
    const prev = ids.map(id => [id, readingMeta(id).status || null])
    Promise.all(ids.map(id => setReadingStatus(id, st))).then(
      () => toast(tn('已将 {n} 本标为「{status}」', n, { status: STATUS_T[st] }), { icon: 'done', undo: () => Promise.all(prev.map(([id, s0]) => setReadingStatus(id, s0))) }),
      e => toast(t('保存失败：{err}', { err: errMsg(e) })))
  }

  return <div className="insp-in">
    <div className="sec-t" style={{ marginTop: 0 }}>{t('批量编辑')}</div>
    <h2>{tn('已选择 {n} 本', n)}</h2>
    <div className="stack">{ids.slice(0, 4).map((id, j) => {
      const r = rowById.get(id), d = det.get(id)
      return <div key={id} className="cv" style={{ left: j * 44, top: j * 4, transform: `rotate(${(j - 1.5) * 3}deg)`, zIndex: 10 - j }}>
        <Cover id={id} title={r?.title ?? d?.title ?? ''} authors={r?.authors ?? authorsText(d?.authors)} cover={r ? r.cover : !!d?.has_cover} v={r?.v ?? d?.v ?? 0} w={90} badges={false} eager /></div>
    })}</div>
    {k < Math.min(n, MAXD) && <p className="muted sm"><span className="spin" />{t('读取元数据 {k}/{n}…', { k, n: Math.min(n, MAXD) })}</p>}
    <div className="fields">
      <div className="field"><label>{t('作者')}</label><div className="v">{mv("a", authors, v => v || '—')}</div></div>
      <div className="field"><label>{t('丛书')}</label><div className="v">{mv("s", series, v => v || <span className="muted">—</span>)}
        {editable && <>{' '}<span className="link sm" onClick={() => { set({ editing: 'batch' }); setTimeout(() => document.getElementById('bt-series')?.focus(), 0) }}>{t('设置并自动编号')}</span></>}</div></div>
      <div className="field"><label>{t('标签')}</label><div className="v">
        {[...tagCount.entries()].sort((a, b) => b[1] - a[1]).map(([tg, c]) => <span key={tg} className={'tag' + (c < k ? ' part' : '')}
          title={c < k ? t('{c}/{k} 本有此标签，点击应用到全部', { c, k }) : t('全部 {k} 本都有', { k })} onClick={() => c < k && editable && addTags(ids, [tg])}>
          {tg}{c < k && <small>{c}/{k}</small>}{editable && <span className="x" title={t('从全部移除')} onClick={e => { e.stopPropagation(); removeTags(ids, [tg]) }}>×</span>}</span>)}
        {editable && <AddTag ids={ids} />}
      </div></div>
      <div className="field"><label>{t('评分')}</label><div className="v">{editable && ratings.length <= 1
        ? <span title={t('点击为全部设置评分')}><Stars rating={(ratings[0]?.[0] || 0) * 2} onPick={k => setRating(ids, k)} /></span>
        : <>{mv("r", ratings, v => <Stars rating={v * 2} />)}
          {editable && <div title={t('点击为全部设置评分')}><Stars rating={0} size={13} onPick={k => setRating(ids, k)} /></div>}</>}</div></div>
      <div className="field"><label>{t('格式')}</label><div className="v">{[...fmtCount.entries()].map(([f, c]) => <span key={f} className="fmtc"><span className="fmt">{f}</span><span className="muted">×{c}</span></span>)}</div></div>
      <div className="field"><label>{t('状态')}</label><div className="v"><div className="stbtns">{Object.entries(STATUS_T).map(([st, label]) => <button key={st} onClick={() => mark(st)}>{label}</button>)}</div></div></div>
    </div>
    <div className="actions wrap">
      <button className="btn" onClick={e => sendAt(e.currentTarget, ids)}><Icon name="dev" />{t('发送到设备')}</button>
      <button className="btn" onClick={() => openKindle(ids)}><Icon name="mail" />{t('发送到 Kindle')}</button>
      <button className="btn" onClick={() => wip(t('加入书单'))}><Icon name="list" />{t('加入书单')}</button>
      <button className="btn" onClick={() => openOverlay('palette')}>{t('更多命令')} <kbd>{MOD}K</kbd></button>
    </div>
    {editable ? <BatchForm ids={ids} focus={editing === 'batch'} /> : <p className="ed-ro">{readOnlyReason()}</p>}
    <p className="muted sm">{editable ? t('修改立即生效，可用 {key} 撤销。虚线标签表示只有部分书有。', { key: MOD + 'Z' }) : ''}{n > MAXD ? t('统计基于前 {n} 本。', { n: MAXD }) : ''}</p>
    <button className="btn ghost" onClick={() => set({ selection: [] })}>{t('取消选择')}</button>
  </div>
}

// ---------------------------------------------------------------- nothing selected: library summary
function Summary() {
  const libTotal = useStore(s => s.libTotal)
  const ep = useLibEpoch()
  const [recent, setRecent] = useState(null)
  const [ownTotal, setOwnTotal] = useState(null)
  const [stc, setStc] = useState(null)   // {want, reading, done} from the reading store
  const rv = useReadingVersion()
  const total = libTotal ?? ownTotal
  useEffect(() => {
    let alive = true
    readingList().then(list => {
      const c = { want: 0, reading: 0, done: 0 }
      for (const x of list || []) if (x.id != null && c[x.status] != null) c[x.status]++
      if (alive) setStc(c)
    }, () => alive && setStc(null))
    return () => { alive = false }
  }, [ep, rv])
  useEffect(() => {
    let alive = true
    libWindow({ sort: 'added', query: '', offset: 0, limit: 6 }).then(r => { if (alive) { rememberRows(r?.rows); setRecent(r?.rows || []); if (typeof r?.total === 'number') setOwnTotal(r.total) } }, () => alive && setRecent([]))
    return () => { alive = false }
  }, [ep])
  const tot = total || 0
  const cnt = k => stc ? fmtNum(stc[k]) : '…'
  return <div className="insp-in">
    <div className="sec-t" style={{ marginTop: 0 }}>{t('书库概览')}</div>
    <div className="lib-big">{total == null ? '…' : fmtNum(tot)}<span> {t('本书')}</span></div>
    <div className="lib-stats">
      <div onClick={() => nav('library', { filter: 'reading' })}><b>{cnt('reading')}</b><span>{t('在读')}</span></div>
      <div onClick={() => nav('library', { filter: 'want' })}><b>{cnt('want')}</b><span>{t('想读')}</span></div>
      <div onClick={() => nav('library', { filter: 'done' })}><b>{cnt('done')}</b><span>{t('读完')}</span></div>
    </div>
    {recent?.length > 0 && <>
      <div className="sec-t">{t('最近添加')}</div>
      <div className="lib-recent">{recent.map(r => <div key={r.id} title={r.title} onClick={() => set({ selection: [r.id] })}>
        <Cover id={r.id} title={r.title} authors={r.authors} cover={r.cover} v={r.v} w={78} eager /></div>)}</div>
    </>}
    <div className="sec-t">{t('小技巧')}</div>
    <ul className="lib-tips">
      <li><kbd>↑</kbd><kbd>↓</kbd><kbd>←</kbd><kbd>→</kbd> {t('移动，')}<kbd>↵</kbd> {t('书籍页，')}<kbd>{t('空格')}</kbd> {t('阅读')}</li>
      <li><kbd>{MOD.replace('+', '')}</kbd>/<kbd>⇧</kbd> {t('点击多选 → 批量编辑')}</li>
      <li>{t('在书库中直接打字即可搜索')}</li>
      <li><kbd>{MOD}K</kbd> {t('命令面板，')}<kbd>{MOD}1</kbd>/<kbd>{MOD}2</kbd> {t('切换视图')}</li>
      <li>{t('把文件拖进窗口即可导入')}</li>
    </ul>
  </div>
}
