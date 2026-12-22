// Home (UI.md §8 #5: shown by default). Real: 继续阅读 (readingList), 最近添加 (libWindow), 最近笔记 (notesList),
// reading stats (userdata read_log / finished), lists + smart shelves, inbox count, activity link.
import { useEffect, useState } from 'react'
import { libWindow, readingList, notesList, useReadingVersion, onLibraryChanged, readingStats, inboxCount, onInboxChanged, isTauri } from '../../api.js'
import { nav, useStore, openOverlay, set, get } from '../../store.js'
import { Icon } from '../../ui/kit.jsx'
import { t, tn, uiLocale, fmtNum } from '../../i18n.js'
import { HL_COLORS } from '../../mock.js'
import { useShelves, shelfLabel, refreshShelves } from '../library/shelves.js'
import { useRunning, setPanel } from '../activity/activity.js'
import { toNote, openNote } from '../notes/Notes.jsx'
import { Cover, ago } from '../settings/controls.jsx'
import './home.css'

const locale = uiLocale
// the last 7 local days (6 days ago … today) as weekday names in the UI language
const lastDays = style => Array.from({ length: 7 }, (_, i) => new Date(Date.now() - (6 - i) * 864e5).toLocaleDateString(locale(), { weekday: style }))
const DAY = 86400e3
const daysAgo = ms => ms ? Math.max(0, Math.floor((Date.now() - ms) / DAY)) : null
/** Re-run `load` when reading data changes or the library changes; returns its result (null while loading). */
function useReadingData(load) {
  const ver = useReadingVersion()
  const [tick, setTick] = useState(0)
  const [data, setData] = useState(null)
  useEffect(() => onLibraryChanged(() => setTick(x => x + 1)), [])
  useEffect(() => {
    let alive = true
    load().then(r => alive && setData(r || []), e => { console.warn('home reading data', e); if (alive) setData([]) })
    return () => { alive = false }
  }, [ver, tick]) // eslint-disable-line react-hooks/exhaustive-deps
  return data
}
const greet = () => { const h = new Date().getHours(); return h < 5 ? t('夜深了') : h < 11 ? t('早上好') : h < 13 ? t('中午好') : h < 18 ? t('下午好') : t('晚上好') }

export function Home() {
  const [rows, setRows] = useState(null)
  const [err, setErr] = useState(false)
  const total = useStore(s => s.libTotal)
  const rl = useReadingData(readingList)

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

  // readingList is most-recent first; covers come from the library row when it is in the loaded window
  const byId = new Map((rows || []).map(r => [r.id, r]))
  const reading = (rl || []).filter(x => x.status === 'reading' && x.id != null).slice(0, 6).map(x => ({
    ...(byId.get(x.id) || { id: x.id, title: x.title, authors: x.authors, cover: false }),
    m: { progress: x.fraction != null ? Math.round(x.fraction * 100) : 0, lastRead: daysAgo(Math.max(x.opened || 0, x.updated || 0)) },
  }))
  const recent = (rows || []).slice(0, 20)
  const today = new Date()
  const dateStr = today.toLocaleDateString(locale(), { month: 'long', day: 'numeric', weekday: 'long' })

  return <div className="hm">
    <header className="hm-hero">
      <div>
        <h1>{greet()}</h1>
        <p>{dateStr}{total != null && <> · {tn('书库 {n} 本', total)}</>}{rl && reading.length > 0 && <> · {tn('在读 {n} 本', reading.length)}</>}</p>
      </div>
      <div className="hm-quick">
        <button className="btn" onClick={() => openOverlay('import')}><Icon name="import" />{t('导入书籍')}</button>
        <button className="btn" onClick={() => openOverlay('palette')}><Icon name="search" />{t('搜索一切')}</button>
        <ActivityLink />
      </div>
    </header>

    <Section title={t('继续阅读')} more={reading.length ? [t('全部在读'), () => nav('library', { filter: 'reading' })] : null}>
      {!rows || !rl ? <div className="hm-cont">{[0, 1, 2].map(i => <div key={i} className="hm-cc ph"><div className="ph-cv" /><div className="ph-tx"><i /><i /><i /></div></div>)}</div>
        : reading.length ? <div className="hm-cont">{reading.map((b, i) => <ContinueCard key={b.id} b={b} big={i === 0} />)}</div>
          : <EmptyReading recent={recent.slice(0, 3)} err={err} />}
    </Section>

    <Section title={t('最近添加')} more={[t('查看全部'), () => nav('library', { filter: 'all' })]}>
      <div className="hm-shelf">
        {!rows ? Array.from({ length: 8 }, (_, i) => <div key={i} className="hm-bk ph"><div className="ph-cv" /><i /><i /></div>)
          : recent.length ? recent.map(r => <div key={r.id} className="hm-bk" title={`${r.title} — ${r.authors || ''}`}
            onClick={() => nav('book', { id: r.id, title: r.title })}>
            <Cover row={r} width={104} />
            <div className="t">{r.title}</div><div className="a">{r.authors || t('佚名')}</div>
          </div>)
            : <div className="hm-empty">{t('书库还是空的')} · <a onClick={() => openOverlay('import')}>{t('导入书籍')}</a></div>}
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
  const open = () => nav('reader', { id: b.id, title: b.title })
  return <div className={'hm-cc' + (big ? ' big' : '')} onClick={open}>
    <Cover row={b} width={big ? 84 : 64} progress={p} />
    <div className="body">
      <div className="t" title={b.title}>{b.title}</div>
      <div className="a">{b.authors || t('佚名')}</div>
      <div className="sp" />
      <div className="prog"><span className="ctl-bar"><i style={{ width: p + '%' }} /></span><b>{p}%</b></div>
      <div className="meta">{b.m.lastRead === 0 ? t('今天读过') : b.m.lastRead != null ? tn('{n} 天前读过', b.m.lastRead) : ''}</div>
      {big && <button className="btn primary" onClick={e => { e.stopPropagation(); open() }}>▶ {t('继续阅读')}</button>}
    </div>
  </div>
}

function EmptyReading({ recent, err }) {
  return <div className="hm-cc-empty">
    <div className="msg"><b>{t('还没有在读的书')}</b><span>{err ? t('书库暂时无法读取。') : t('从最近添加的书里挑一本开始吧：')}</span></div>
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
  const raw = useReadingData(readingStats), st = raw && !Array.isArray(raw) ? raw : null
  const week = st?.week || [0, 0, 0, 0, 0, 0, 0]
  const max = Math.max(...week, 1), sum = week.reduce((a, b) => a + b, 0)
  const short = lastDays('short'), narrow = lastDays('narrow')
  const fmtMin = m => m < 60 ? t('{n} 分钟', { n: m }) : t('{h} 小时 {m} 分', { h: Math.floor(m / 60), m: m % 60 })
  return <Card icon="read" title={t('读书统计')} className="stats">
    <div className="hm-kpis">
      <div><b>{st ? fmtNum(st.streak) : '–'}</b><span>{t('连续阅读天数')}</span></div>
      <div><b>{st ? fmtNum(Math.round(sum)) : '–'}</b><span>{t('本周阅读分钟')}</span></div>
      <div><b>{st ? fmtNum(st.finished_year) : '–'}</b><span>{t('今年读完')}</span></div>
    </div>
    <div className="hm-chart" role="img" aria-label={t('最近 7 天每日阅读分钟：{list}', { list: week.join(', ') })}>
      {week.map((v, i) => <div key={i} className={'col' + (i === 6 ? ' today' : '')} title={t('{day} · {n}', { day: short[i], n: fmtMin(v) })}>
        <span className="v">{v || ''}</span>
        <div className="bar" style={{ height: `${Math.max(v / max * 100, v ? 6 : 2)}%` }} />
        <span className="d">{narrow[i]}</span>
      </div>)}
    </div>
    <div className="hm-goal"><span>{st ? t('今年已读 {t} · 共读完 {n} 本', { t: fmtMin(st.minutes_year), n: fmtNum(st.finished_total) }) : '\u00a0'}</span></div>
  </Card>
}

function RecentNotes() {
  const rows = useReadingData(() => notesList())
  const list = (rows || []).filter(r => r.kind == null || r.kind === 'hl').slice(0, 4).map(toNote)
  return <Card icon="note" title={t('最近笔记')} action={list.length ? <button className="hm-more" onClick={() => nav('notes')}>{t('全部')} ›</button> : null}>
    {!rows ? null : list.length ? <div className="hm-notes">{list.map(n => <div key={n.bk + n.id} className="hm-note" style={{ '--c': HL_COLORS[n.color] || HL_COLORS.yellow }}
      onClick={() => openNote(n)} title={t('在阅读器中打开')}>
      <div className="q">{n.text}</div>
      <div className="m">{[n.bookTitle, n.chapter, ago(n.at)].filter(Boolean).join(' · ')}</div>
    </div>)}</div>
      : <div className="hm-empty sm">{t('还没有笔记 · 在阅读器中选中文字即可高亮')}</div>}
  </Card>
}

function Shelves() {
  const list = useShelves()
  useEffect(() => { refreshShelves() }, [])
  return <Card icon="list" title={t('书单')}>
    <div className="hm-shelves">
      {list.slice(0, 8).map(s => <button key={s.id} className="hm-sh" onClick={() => nav('library', { filter: 'shelf:' + s.id })}>
        <Icon name={s.kind === 'manual' ? 'list' : 'smart'} /><span dir="auto">{shelfLabel(s)}</span>{s.count != null && <em>{fmtNum(s.count)}</em>}</button>)}
      <button className="hm-sh add" onClick={() => openOverlay('shelf', { kind: 'manual' })}><Icon name="plus" /><span>{t('新建书单…')}</span></button>
    </div>
  </Card>
}

function useInbox() {
  const lib = useStore(s => s.lib)
  const [n, setN] = useState(isTauri ? null : 12)
  useEffect(() => {
    if (!isTauri) return
    const load = () => inboxCount().then(setN, () => setN(0))
    load()
    const a = onInboxChanged(x => setN(x)), b = onLibraryChanged(load)
    return () => { a(); b() }
  }, [lib?.id])
  return n
}

function Inbox() {
  const n = useInbox()
  const go = () => nav('library', { filter: 'inbox' })
  return <Card icon="inbox" title={t('待整理')} className="inbox" action={n ? <span className="ctl-pill acc">{fmtNum(n)}</span> : null}>
    <p className="hm-inbox-lead">{n == null ? '\u00a0' : n ? tn('有 {n} 本书需要你看一眼：缺少封面、元数据不完整或可能重复。', n) : t('没有需要整理的书。')}</p>
    {n > 0 && <button className="btn primary" onClick={go}>{t('开始整理')}</button>}
  </Card>
}

function ActivityLink() {
  const n = useRunning()
  return <button className="btn" onClick={() => setPanel(true)}><Icon name="pulse" />{n ? tn('{n} 个任务进行中', n) : t('活动')}</button>
}
