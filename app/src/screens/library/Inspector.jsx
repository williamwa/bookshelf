// Library inspector (W1): single book details / batch edit (UI.md §5.3) / library summary.
import { useEffect, useMemo, useState } from 'react'
import { useStore, set, nav, openOverlay } from '../../store.js'
import { libWindow, readingMeta } from '../../api.js'
import { notes as mockNotes, HL_COLORS } from '../../mock.js'
import { Icon, toast, wip, MOD } from '../../ui/kit.jsx'
import { Cover, rowById, rememberRows, useDetails, useLibEpoch, Stars, STATUS_T, fmtSize, ago, year, sanitize, bookMenu, authorsText } from './parts.jsx'
import './library.css'

export function LibraryInspector() {
  const selection = useStore(s => s.selection)
  let body
  if (selection.length === 1) body = <Single id={selection[0]} key={selection[0]} />
  else if (selection.length > 1) body = <Multi ids={selection} />
  else body = <Summary />
  return <div className="lib-insp">{body}</div>
}

const searchFor = q => { set({ query: q }); nav('library', { filter: 'all' }) }

// ---------------------------------------------------------------- single
function Single({ id }) {
  const row = rowById.get(id)
  const d = useDetails([id]).get(id)
  const m = readingMeta(id)
  const [status, setStatus] = useState(m.status)
  const [more, setMore] = useState(false)
  const title = d?.title ?? row?.title ?? ''
  const authors = d?.authors?.length ? d.authors : row ? String(row.authors || '').split(/\s*&\s*/).filter(Boolean) : []
  const cover = row ? row.cover : !!d?.has_cover
  const v = row?.v ?? d?.v ?? 0
  const ref = { id, title }
  const comments = useMemo(() => sanitize(d?.comments), [d?.comments])
  const ids = d?.identifiers ? Object.entries(d.identifiers).filter(([, x]) => x) : []
  const bookNotes = m.notes ? mockNotes.slice(id % 30, id % 30 + 2) : []

  const mark = k => {
    const prev = status
    setStatus(k === status ? '' : k)
    toast(k === status ? '已清除阅读状态（示例）' : `已标为「${STATUS_T[k]}」（示例数据，M2 起保存）`, { icon: 'done', undo: () => setStatus(prev) })
  }
  const editTitle = e => {
    const nv = e.currentTarget.textContent.trim()
    if (nv && nv !== title) { e.currentTarget.textContent = title; wip('编辑书名（写回 Calibre）') }
  }
  if (!row && d === undefined) return <div className="insp-in"><div className="hero"><div className="lib-cv" style={{ width: 104, height: 156 }} />
    <div style={{ flex: 1 }}><div className="ph-line" style={{ width: '80%', height: 14 }} /><div className="ph-line" style={{ width: '50%' }} /></div></div></div>

  return <div className="insp-in">
    <div className="hero">
      <div className="cv" onDoubleClick={() => nav('reader', ref)} title="双击阅读">
        <Cover id={id} title={title} authors={authors.join(' & ')} cover={cover} v={v} w={104} eager />
      </div>
      <div style={{ minWidth: 0 }}>
        <h2 contentEditable suppressContentEditableWarning spellCheck={false} title="点击编辑书名" onBlur={editTitle}
          onKeyDown={e => { if (e.key === 'Enter') { e.preventDefault(); e.currentTarget.blur() } if (e.key === 'Escape') { e.currentTarget.textContent = title; e.currentTarget.blur() } }}>{title}</h2>
        <div>{authors.length ? authors.map((a, k) => <span key={a + k}>{k > 0 && <span className="muted"> & </span>}<span className="link" onClick={() => searchFor(a)}>{a}</span></span>)
          : <span className="muted">未知作者</span>} <span className="link">›</span></div>
        {d?.series && <div className="link sm" onClick={() => searchFor(d.series)}>{d.series} · 第 {d.series_index ?? '?'} 本 ›</div>}
        <div className="rate" title={`按 1–5 评分`}><Stars rating={d?.rating} size={14} onPick={() => wip('评分')} /></div>
      </div>
    </div>

    <div className="actions">
      <button className="btn primary" onClick={() => nav('reader', ref)}><Icon name="book" />{status === 'reading' && m.progress ? `继续阅读 ${m.progress}%` : '阅读'}</button>
      <button className="btn" onClick={() => wip('发送到 Kindle')}><Icon name="dev" />发送到 Kindle</button>
      <button className="btn" title="更多" onClick={e => { const b = e.currentTarget.getBoundingClientRect(); openOverlay('contextmenu', { x: b.left, y: b.bottom + 4, items: bookMenu(ref, 1) }) }}><Icon name="more" /></button>
    </div>
    <div className="stbtns" title="阅读状态（示例）">
      {Object.entries(STATUS_T).map(([k, t]) => <button key={k} className={status === k ? 'on' : ''} onClick={() => mark(k)}>{t}</button>)}
    </div>

    <div className="fields">
      <div className="field"><label>标签</label><div className="v">
        {(d?.tags || []).map(t => <span key={t} className="tag" onClick={() => searchFor(t)}>{t}</span>)}
        <span className="tag ai" title="AI 建议，点击采纳（开发中）" onClick={() => wip('AI 标签建议')}>✦ 建议</span>
        <span className="tag add" onClick={() => wip('编辑标签')}>+</span>
      </div></div>
      <div className="field"><label>出版</label><div className="v">{[d?.publisher, year(d?.pubdate)].filter(Boolean).join(' · ') || <span className="muted">—</span>}</div></div>
      {d?.languages?.length > 0 && <div className="field"><label>语言</label><div className="v">{d.languages.join(', ')}</div></div>}
      <div className="field"><label>格式</label><div className="v">
        {d?.formats?.length ? d.formats.map(f => <div key={f.fmt} className="frow"><span className="fmt">{f.fmt}</span><span className="muted">{fmtSize(f.size)}</span></div>)
          : <span className="muted">{d ? '无文件' : '…'}</span>}
      </div></div>
      {ids.length > 0 && <div className="field"><label>标识</label><div className="v">
        {ids.map(([k, x]) => <div key={k} className="ident"><span className="muted">{k.toUpperCase()}</span> <code>{x}</code></div>)}</div></div>}
      <div className="field"><label>设备</label><div className="v">{m.onDevice ? <>▣ Kindle Paperwhite ✓ <span className="muted">（示例）</span></> : <span className="muted">不在设备上</span>}</div></div>
      <div className="field"><label>添加</label><div className="v">{ago(d?.timestamp) || '—'}{d?.timestamp && <span className="muted"> · {String(d.timestamp).slice(0, 10)}</span>}</div></div>
      {d?.path && <div className="field"><label>位置</label><div className="v path" title={d.path}>{d.path}</div></div>}
    </div>

    {comments && <>
      <div className="sec-t">简介</div>
      <div className={'desc' + (more ? ' open' : '')} dangerouslySetInnerHTML={{ __html: comments }} />
      {comments.length > 360 && <span className="link sm" onClick={() => setMore(x => !x)}>{more ? '收起' : '展开'}</span>}
    </>}

    <div className="sec-t"><span>我的笔记 ({bookNotes.length ? m.notes : 0})</span>{bookNotes.length > 0 && <span className="link" onClick={() => nav('notes')}>全部 ›</span>}</div>
    {bookNotes.length ? bookNotes.map(n => <div key={n.id} className="note" style={{ borderColor: HL_COLORS[n.color] }}>{n.text}</div>)
      : <p className="muted sm">还没有笔记。在阅读器中选中文字即可高亮。</p>}
    <p className="muted xs">{d?.demo ? '示例数据（浏览器预览）' : 'Calibre 书库 · 只读'} · 阅读状态与笔记为示例</p>
  </div>
}

// ---------------------------------------------------------------- multi (batch edit)
const MAXD = 50
function Multi({ ids }) {
  const det = useDetails(ids, MAXD)
  const [open, setOpen] = useState(null)
  const bs = ids.slice(0, MAXD).map(id => det.get(id)).filter(Boolean)
  const n = ids.length, k = bs.length
  const dist = key => {
    const m = new Map()
    for (const b of bs) { const val = key(b); m.set(val, (m.get(val) || 0) + 1) }
    return [...m.entries()].sort((a, b) => b[1] - a[1])
  }
  const authors = dist(b => authorsText(b.authors)), series = dist(b => b.series || ''), ratings = dist(b => Math.round((b.rating || 0) / 2))
  const tagCount = new Map(); for (const b of bs) for (const t of b.tags || []) tagCount.set(t, (tagCount.get(t) || 0) + 1)
  const fmtCount = new Map(); for (const b of bs) for (const f of b.formats || []) fmtCount.set(f.fmt, (fmtCount.get(f.fmt) || 0) + 1)
  const mv = (name, d, render) => d.length <= 1
    ? (d[0] ? render(d[0][0]) : <span className="muted">—</span>)
    : <><span className="multi link" onClick={() => setOpen(open === name ? null : name)}>多个值（{d.length}）{open === name ? '▴' : '▾'}</span>
      {open === name && <div className="distr">{d.slice(0, 8).map(([val, c]) => <div key={String(val)}><span>{val === '' ? '（无）' : render(val)}</span><span className="muted">×{c}</span></div>)}</div>}</>
  const mark = st => toast(`已将 ${n} 本标为「${STATUS_T[st]}」（示例数据，M2 起保存）`, { icon: 'done', undo: () => {} })

  return <div className="insp-in">
    <div className="sec-t" style={{ marginTop: 0 }}>批量编辑</div>
    <h2>已选择 {n.toLocaleString()} 本</h2>
    <div className="stack">{ids.slice(0, 4).map((id, j) => {
      const r = rowById.get(id), d = det.get(id)
      return <div key={id} className="cv" style={{ left: j * 44, top: j * 4, transform: `rotate(${(j - 1.5) * 3}deg)`, zIndex: 10 - j }}>
        <Cover id={id} title={r?.title ?? d?.title ?? ''} authors={r?.authors ?? authorsText(d?.authors)} cover={r ? r.cover : !!d?.has_cover} v={r?.v ?? d?.v ?? 0} w={90} badges={false} eager /></div>
    })}</div>
    {k < Math.min(n, MAXD) && <p className="muted sm"><span className="spin" />读取元数据 {k}/{Math.min(n, MAXD)}…</p>}
    <div className="fields">
      <div className="field"><label>作者</label><div className="v">{mv("a", authors, v => v || '—')}</div></div>
      <div className="field"><label>丛书</label><div className="v">{mv("s", series, v => v || <span className="muted">—</span>)}
        {' '}<span className="link sm" onClick={() => wip('设置丛书并自动编号')}>设置并自动编号</span></div></div>
      <div className="field"><label>标签</label><div className="v">
        {[...tagCount.entries()].sort((a, b) => b[1] - a[1]).map(([t, c]) => <span key={t} className={'tag' + (c < k ? ' part' : '')}
          title={c < k ? `${c}/${k} 本有此标签，点击应用到全部` : `全部 ${k} 本都有`} onClick={() => c < k && wip('标签应用到全部')}>
          {t}{c < k && <small>{c}/{k}</small>}<span className="x" onClick={e => { e.stopPropagation(); wip('从全部移除标签') }}>×</span></span>)}
        <span className="tag add" onClick={() => wip('添加标签到全部')}>+ 添加到全部</span>
      </div></div>
      <div className="field"><label>评分</label><div className="v">{mv("r", ratings, v => <Stars rating={v * 2} />)}</div></div>
      <div className="field"><label>格式</label><div className="v">{[...fmtCount.entries()].map(([f, c]) => <span key={f} className="fmtc"><span className="fmt">{f}</span><span className="muted">×{c}</span></span>)}</div></div>
      <div className="field"><label>状态</label><div className="v"><div className="stbtns">{Object.entries(STATUS_T).map(([st, t]) => <button key={st} onClick={() => mark(st)}>{t}</button>)}</div></div></div>
    </div>
    <div className="actions wrap">
      <button className="btn" onClick={() => wip('发送到设备')}><Icon name="dev" />发送到设备</button>
      <button className="btn" onClick={() => wip('加入书单')}><Icon name="list" />加入书单</button>
      <button className="btn" onClick={() => openOverlay('palette')}>更多命令 <kbd>{MOD}K</kbd></button>
    </div>
    <p className="muted sm">修改立即生效，可用 {MOD}Z 撤销。虚线标签表示只有部分书有。{n > MAXD ? `统计基于前 ${MAXD} 本。` : ''}</p>
    <button className="btn ghost" onClick={() => set({ selection: [] })}>取消选择</button>
  </div>
}

// ---------------------------------------------------------------- nothing selected: library summary
function Summary() {
  const libTotal = useStore(s => s.libTotal)
  const ep = useLibEpoch()
  const [recent, setRecent] = useState(null)
  const [ownTotal, setOwnTotal] = useState(null)
  const total = libTotal ?? ownTotal
  useEffect(() => {
    let alive = true
    libWindow({ sort: 'added', query: '', offset: 0, limit: 6 }).then(r => { if (alive) { rememberRows(r?.rows); setRecent(r?.rows || []); if (typeof r?.total === 'number') setOwnTotal(r.total) } }, () => alive && setRecent([]))
    return () => { alive = false }
  }, [ep])
  const t = total || 0
  const est = f => Math.round(t * f).toLocaleString()
  return <div className="insp-in">
    <div className="sec-t" style={{ marginTop: 0 }}>书库概览</div>
    <div className="lib-big">{total == null ? '…' : t.toLocaleString()}<span> 本书</span></div>
    <div className="lib-stats" title="示例数据（阅读状态在 M2 接入）">
      <div onClick={() => nav('library', { filter: 'reading' })}><b>{est(0.04)}</b><span>在读</span></div>
      <div onClick={() => nav('library', { filter: 'want' })}><b>{est(0.10)}</b><span>想读</span></div>
      <div onClick={() => nav('library', { filter: 'done' })}><b>{est(0.26)}</b><span>读完</span></div>
    </div>
    <p className="muted xs">阅读统计为示例</p>
    {recent?.length > 0 && <>
      <div className="sec-t">最近添加</div>
      <div className="lib-recent">{recent.map(r => <div key={r.id} title={r.title} onClick={() => set({ selection: [r.id] })}>
        <Cover id={r.id} title={r.title} authors={r.authors} cover={r.cover} v={r.v} w={78} eager /></div>)}</div>
    </>}
    <div className="sec-t">小技巧</div>
    <ul className="lib-tips">
      <li><kbd>↑</kbd><kbd>↓</kbd><kbd>←</kbd><kbd>→</kbd> 移动，<kbd>↵</kbd> 书籍页，<kbd>空格</kbd> 阅读</li>
      <li><kbd>{MOD.replace('+', '')}</kbd>/<kbd>⇧</kbd> 点击多选 → 批量编辑</li>
      <li>在书库中直接打字即可搜索</li>
      <li><kbd>{MOD}K</kbd> 命令面板，<kbd>{MOD}1</kbd>/<kbd>{MOD}2</kbd> 切换视图</li>
      <li>把文件拖进窗口即可导入</li>
    </ul>
  </div>
}
