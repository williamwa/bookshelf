// Home (UI.md §8 #5: shown by default). Real: 继续阅读 / 最近添加 covers from libWindow. Demo: stats, notes, inbox.
import { useEffect, useState } from 'react'
import { libWindow, readingMeta } from '../../api.js'
import { nav, useStore, openOverlay, set, get } from '../../store.js'
import { Icon } from '../../ui/kit.jsx'
import { notes as mockNotes, shelves, smartShelves, HL_COLORS } from '../../mock.js'
import { Cover, ago } from '../settings/controls.jsx'
import './home.css'

const DAYS = ['一', '二', '三', '四', '五', '六', '日']
const WEEK = [42, 18, 0, 36, 55, 21, 14] // demo pages per day, Mon..Sun
const greet = () => { const h = new Date().getHours(); return h < 5 ? '夜深了' : h < 11 ? '早上好' : h < 13 ? '中午好' : h < 18 ? '下午好' : '晚上好' }

export function Home() {
  const [rows, setRows] = useState(null)
  const [err, setErr] = useState(false)
  const total = useStore(s => s.libTotal)

  useEffect(() => {
    let alive = true
    libWindow({ sort: 'added', offset: 0, limit: 200 })
      .then(r => {
        if (!alive) return
        setRows(Array.isArray(r?.rows) ? r.rows : [])
        if (get().libTotal == null && typeof r?.total === 'number') set({ libTotal: r.total })
      })
      .catch(e => { console.warn('home libWindow', e); if (alive) { setRows([]); setErr(true) } })
    return () => { alive = false }
  }, [])

  const reading = (rows || []).map(r => ({ ...r, m: readingMeta(r.id) || {} }))
    .filter(r => r.m.status === 'reading').sort((a, b) => (a.m.lastRead ?? 99) - (b.m.lastRead ?? 99)).slice(0, 6)
  const recent = (rows || []).slice(0, 20)
  const today = new Date()
  const dateStr = `${today.getMonth() + 1} 月 ${today.getDate()} 日 · 星期${DAYS[(today.getDay() + 6) % 7]}`

  return <div className="hm">
    <header className="hm-hero">
      <div>
        <h1>{greet()}</h1>
        <p>{dateStr}{total != null && <> · 书库 {total.toLocaleString()} 本</>}{rows && <> · 在读 {reading.length} 本</>}</p>
      </div>
      <div className="hm-quick">
        <button className="btn" onClick={() => openOverlay('import')}><Icon name="import" />导入书籍</button>
        <button className="btn" onClick={() => openOverlay('palette')}><Icon name="search" />搜索一切</button>
      </div>
    </header>

    <Section title="继续阅读" more={reading.length ? ['全部在读', () => nav('library', { filter: 'reading' })] : null}>
      {!rows ? <div className="hm-cont">{[0, 1, 2].map(i => <div key={i} className="hm-cc ph"><div className="ph-cv" /><div className="ph-tx"><i /><i /><i /></div></div>)}</div>
        : reading.length ? <div className="hm-cont">{reading.map((b, i) => <ContinueCard key={b.id} b={b} big={i === 0} />)}</div>
          : <EmptyReading recent={recent.slice(0, 3)} err={err} />}
    </Section>

    <Section title="最近添加" more={['查看全部', () => nav('library', { filter: 'all' })]}>
      <div className="hm-shelf">
        {!rows ? Array.from({ length: 8 }, (_, i) => <div key={i} className="hm-bk ph"><div className="ph-cv" /><i /><i /></div>)
          : recent.length ? recent.map(r => <div key={r.id} className="hm-bk" title={`${r.title} — ${r.authors || ''}`}
            onClick={() => nav('book', { id: r.id, title: r.title })}>
            <Cover row={r} width={104} />
            <div className="t">{r.title}</div><div className="a">{r.authors || '佚名'}</div>
          </div>)
            : <div className="hm-empty">书库还是空的 · <a onClick={() => openOverlay('import')}>导入书籍</a></div>}
      </div>
    </Section>

    <div className="hm-grid">
      <Stats />
      <RecentNotes />
      <Shelves />
      <Inbox />
    </div>
  </div>
}

function Section({ title, more, children }) {
  return <section className="hm-sec">
    <div className="hm-sec-h"><h2>{title}</h2>{more && <button className="hm-more" onClick={more[1]}>{more[0]} ›</button>}</div>
    {children}
  </section>
}

function ContinueCard({ b, big }) {
  const p = b.m.progress || 0
  const left = Math.max(0.2, ((100 - p) / 100) * (3 + (b.id % 7))).toFixed(1)
  const open = () => nav('reader', { id: b.id, title: b.title })
  return <div className={'hm-cc' + (big ? ' big' : '')} onClick={open}>
    <Cover row={b} width={big ? 84 : 64} progress={p} />
    <div className="body">
      <div className="t" title={b.title}>{b.title}</div>
      <div className="a">{b.authors || '佚名'}</div>
      <div className="sp" />
      <div className="prog"><span className="ctl-bar"><i style={{ width: p + '%' }} /></span><b>{p}%</b></div>
      <div className="meta">{b.m.lastRead === 0 ? '今天读过' : b.m.lastRead != null ? `${b.m.lastRead} 天前读过` : ''} · 剩余约 {left} 小时</div>
      {big && <button className="btn primary" onClick={e => { e.stopPropagation(); open() }}>▶ 继续阅读</button>}
    </div>
  </div>
}

function EmptyReading({ recent, err }) {
  return <div className="hm-cc-empty">
    <div className="msg"><b>还没有在读的书</b><span>{err ? '书库暂时无法读取。' : '从最近添加的书里挑一本开始吧：'}</span></div>
    <div className="sugg">{recent.map(r => <div key={r.id} className="hm-sg" onClick={() => nav('book', { id: r.id, title: r.title })}>
      <Cover row={r} width={46} /><div><div className="t">{r.title}</div><div className="a">{r.authors}</div></div></div>)}</div>
  </div>
}

function Card({ icon, title, action, children, className = '' }) {
  return <div className={'hm-card ' + className}>
    <div className="hm-card-h"><Icon name={icon} /><h3>{title}</h3>{action}</div>
    {children}
  </div>
}

function Stats() {
  const max = Math.max(...WEEK), sum = WEEK.reduce((a, b) => a + b, 0)
  const todayIdx = (new Date().getDay() + 6) % 7
  return <Card icon="read" title="读书统计" className="stats" action={<span className="hm-demo">示例数据</span>}>
    <div className="hm-kpis">
      <div><b>12</b><span>连续阅读天数</span></div>
      <div><b>{sum}</b><span>本周页数</span></div>
      <div><b>23</b><span>今年读完</span></div>
    </div>
    <div className="hm-chart" role="img" aria-label={`本周每日阅读页数：${WEEK.join('、')}`}>
      {WEEK.map((v, i) => <div key={i} className={'col' + (i === todayIdx ? ' today' : '')} title={`周${DAYS[i]} · ${v} 页`}>
        <span className="v">{v || ''}</span>
        <div className="bar" style={{ height: `${Math.max(v / max * 100, v ? 6 : 2)}%` }} />
        <span className="d">{DAYS[i]}</span>
      </div>)}
    </div>
    <div className="hm-goal"><span>年度目标 23 / 30 本</span><span className="ctl-bar"><i style={{ width: '76%' }} /></span></div>
  </Card>
}

function RecentNotes() {
  const list = mockNotes.slice(0, 4)
  return <Card icon="note" title="最近笔记" action={<button className="hm-more" onClick={() => nav('notes')}>全部 ›</button>}>
    {list.length ? <div className="hm-notes">{list.map(n => <div key={n.id} className="hm-note" style={{ '--c': HL_COLORS[n.color] || HL_COLORS.yellow }}
      onClick={() => nav('reader', { id: n.bookId, title: n.bookTitle })} title="在阅读器中打开">
      <div className="q">{n.text}</div>
      <div className="m">{n.bookTitle} · {n.chapter} · {ago(n.at)}</div>
    </div>)}</div>
      : <div className="hm-empty sm">在阅读器中选中文字即可高亮</div>}
  </Card>
}

function Shelves() {
  return <Card icon="list" title="书单">
    <div className="hm-shelves">
      {shelves.map(s => <button key={s.id} className="hm-sh" onClick={() => nav('library', { filter: s.id })}>
        <Icon name="list" /><span>{s.name}</span><em>{s.n}</em></button>)}
      {smartShelves.map(s => <button key={s.id} className="hm-sh" onClick={() => nav('library', { filter: s.id })}>
        <Icon name="smart" /><span>{s.name}</span><em className="rule">{s.rule}</em></button>)}
      <button className="hm-sh add" onClick={() => nav('library', { filter: 'all' })}><Icon name="plus" /><span>新建书单…</span></button>
    </div>
  </Card>
}

function Inbox() {
  const items = [['缺少封面', 3, 'folder'], ['元数据不完整', 5, 'tag'], ['可能重复', 4, 'copy']]
  return <Card icon="inbox" title="待整理" className="inbox" action={<span className="ctl-pill acc">12</span>}>
    <p className="hm-inbox-lead">最近导入的书里有 12 本需要你看一眼。</p>
    <div className="hm-inbox">{items.map(([k, n, ic]) => <div key={k} onClick={() => nav('library', { filter: 'inbox' })}>
      <Icon name={ic} /><span>{k}</span><b>{n}</b></div>)}</div>
    <button className="btn primary" onClick={() => nav('library', { filter: 'inbox' })}>开始整理</button>
  </Card>
}
