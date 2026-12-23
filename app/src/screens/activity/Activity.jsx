// F-210 activity centre: toolbar button (running-job count) + panel listing every background job
// with state, progress, time, expandable errors and cancel / retry / open-report actions.
import { useEffect, useRef, useState } from 'react'
import { openOverlay } from '../../store.js'
import { Icon, toast } from '../../ui/kit.jsx'
import { t, tn, fmtNum, fmtDate, uiLocale } from '../../i18n.js'
import { useJobs, useRunning, usePanel, setPanel, initActivity, kindLabel, kindIcon, stateLabel, canRetry, cancelJob, retryJob, jobErrors, clearJobs } from './activity.js'
import './activity.css'
import { errMsg } from '../../errors.js'

export function ActivityButton() {
  const n = useRunning(), open = usePanel()
  useEffect(() => { initActivity() }, [])
  return <span className="act-anchor">
    <button className={'icon-btn act-btn' + (open ? ' on' : '') + (n ? ' busy' : '')} aria-expanded={open}
      title={n ? tn('活动 · {n} 个任务进行中', n) : t('活动')} onClick={() => setPanel(v => !v)}>
      <Icon name="pulse" />{n > 0 && <i className="act-badge">{fmtNum(n)}</i>}
    </button>
    {open && <ActivityPanel />}
  </span>
}

export function ActivityPanel() {
  const jobs = useJobs()
  const ref = useRef(null)
  useEffect(() => {
    const down = e => { if (!e.target.closest?.('.act-anchor')) setPanel(false) }
    const key = e => { if (e.key === 'Escape') { setPanel(false); e.stopPropagation() } }
    addEventListener('mousedown', down); addEventListener('keydown', key, true)
    return () => { removeEventListener('mousedown', down); removeEventListener('keydown', key, true) }
  }, [])
  const finished = jobs.filter(j => j.state !== 'running').length
  return <div className="act-panel" ref={ref} role="dialog" aria-label={t('活动')}>
    <header><b>{t('活动')}</b><span className="sp" />
      {finished > 0 && <button className="btn ghost sm" onClick={() => clearJobs().catch(e => toast(errMsg(e), { icon: 'x' }))}>{t('清除已结束')}</button>}
    </header>
    <div className="act-list">
      {jobs.length ? jobs.map(j => <JobRow key={j.id} j={j} />)
        : <div className="act-empty"><Icon name="pulse" size={22} /><span>{t('没有后台任务')}</span><small>{t('导入、迁移、全文索引和联网补全会显示在这里')}</small></div>}
    </div>
  </div>
}

function JobRow({ j }) {
  const [open, setOpen] = useState(false), [errs, setErrs] = useState(null), [busy, setBusy] = useState(false)
  const now = useNow(j.state === 'running')
  const run = j.state === 'running'
  const pct = j.total ? Math.min(100, (j.done / j.total) * 100) : 0
  const hasDetail = j.errors?.length > 0 || j.failed > 0 || j.error
  useEffect(() => {
    if (!open || !(j.failed > 0) || j.ext == null) return
    let dead = false
    jobErrors(j.id).then(v => { if (!dead) setErrs(v) }).catch(() => {})
    return () => { dead = true }
  }, [open, j.id, j.failed, j.ext])
  const act = f => async () => { setBusy(true); try { await f() } catch (e) { toast(errMsg(e), { icon: 'x', ms: 6000 }) } finally { setBusy(false) } }
  const list = errs || j.errors || []
  return <div className={'act-job ' + j.state}>
    <div className="act-ic"><Icon name={kindIcon(j.kind)} /></div>
    <div className="act-body">
      <div className="act-t">
        <b>{kindLabel(j.kind)}</b>
        <span className={'act-st ' + j.state}>{stateLabel(j.state)}{j.state === 'done' && j.failed > 0 ? ' · ' + tn('{n} 项失败', j.failed) : ''}</span>
      </div>
      <div className="act-sub">
        {j.lib_name && <span className="ell">{j.lib_name}</span>}
        <span>{run ? t('已用 {d}', { d: dur(now - j.started) }) : when(j.ended || j.started) + (j.ended ? ' · ' + dur(j.ended - j.started) : '')}</span>
      </div>
      {run && <div className="act-prog">
        <div className="act-bar"><i style={{ width: (j.total ? pct : 8) + '%' }} className={j.total ? '' : 'indet'} /></div>
        <small>{j.total ? `${fmtNum(j.done)} / ${fmtNum(j.total)}` : t('准备中…')}{j.current ? ' · ' : ''}<span className="ell">{j.current}</span></small>
      </div>}
      {!run && <Summary j={j} />}
      {open && <div className="act-errs">
        {j.error && <div className="act-err main">{errMsg(j.error)}</div>}
        {list.map((x, i) => <div key={i} className="act-err">{errMsg(x)}</div>)}
        {j.failed > list.length && <div className="act-err more">{tn('另有 {n} 项', j.failed - list.length)}</div>}
      </div>}
      <div className="act-acts">
        {run && j.cancellable && <button className="btn sm" disabled={busy} onClick={act(() => cancelJob(j.id))}>{j.kind === 'migrate' ? t('暂停') : t('取消')}</button>}
        {canRetry(j) && <button className="btn sm" disabled={busy} onClick={act(() => retryJob(j.id))}><Icon name="sync" size={12} />{j.state === 'interrupted' || j.state === 'cancelled' ? t('继续') : j.failed > 0 ? t('重试失败项') : t('重试')}</button>}
        {j.kind === 'migrate' && !run && j.ext != null && <button className="btn sm" onClick={() => { setPanel(false); openOverlay('migrate', { report: j.ext }) }}>{t('打开报告')}</button>}
        {!run && hasDetail && <button className="btn ghost sm" aria-expanded={open} onClick={() => setOpen(v => !v)}>{open ? t('收起') : t('查看错误')}</button>}
      </div>
    </div>
  </div>
}

function Summary({ j }) {
  const s = j.summary
  if (!s) return null
  let text = null
  if (j.kind === 'import' || j.kind === 'migrate') text = t('新增 {a} · 重复 {d} · 失败 {f}', { a: fmtNum(s.imported ?? 0), d: fmtNum(s.duplicates ?? 0), f: fmtNum(s.failed ?? 0) })
  else if (j.kind === 'fts') text = t('新增 {a} · 移除 {r} · 未变 {u}', { a: fmtNum(s.added ?? 0), r: fmtNum(s.removed ?? 0), u: fmtNum(s.unchanged ?? 0) })
  else if (j.kind === 'inbox-scan') text = tn('{n} 本需要整理', s.flagged ?? 0)
  else if (j.kind === 'online-lookup') text = (s.book ? s.book + ' · ' : '') + tn('{n} 个结果', s.candidates ?? 0)
  else if (j.kind === 'autofetch') text = tn('{n} 条建议待确认', s.suggested ?? 0)
  else if (j.kind === 'kindle-send') text = tn('已发送 {n} 封邮件', s.sent ?? 0) + (s.to?.length ? ' · ' + s.to.join(', ') : '')
  else if (j.kind === 'restore') text = t('已恢复 {n} 本 · 跳过 {m}', { n: fmtNum((s.books ?? 0) + (s.trashed ?? 0)), m: fmtNum(s.skipped?.length ?? 0) })
  else if (j.kind === 'convert') text = tn('已转换 {n} 本为 {fmt}', s.converted ?? 0, { fmt: s.format || '' })
  return text && <div className="act-sum ell">{text}</div>
}

function useNow(on) {
  const [n, setN] = useState(Date.now())
  useEffect(() => { if (!on) return; const i = setInterval(() => setN(Date.now()), 1000); return () => clearInterval(i) }, [on])
  return n
}

function dur(ms) {
  const s = Math.max(0, Math.round(ms / 1000))
  if (s < 60) return t('{s} 秒', { s })
  if (s < 3600) return t('{m} 分 {s} 秒', { m: Math.floor(s / 60), s: s % 60 })
  return t('{h} 小时 {m} 分', { h: Math.floor(s / 3600), m: Math.floor(s % 3600 / 60) })
}

function when(ms) {
  const d = new Date(ms), today = new Date()
  const time = d.toLocaleTimeString(uiLocale(), { hour: '2-digit', minute: '2-digit' })
  return d.toDateString() === today.toDateString() ? time : fmtDate(d, { month: 'short', day: 'numeric' }) + ' ' + time
}
