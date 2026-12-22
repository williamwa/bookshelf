// "发送到 Kindle" (overlay 'kindle', props {ids}): pick addresses, see per book which format goes
// (EPUB first) and what can't be sent (MOBI/AZW → convert hint, > 50 MB). Sending is a background
// job in the activity centre; per-book failures show up there.
import { useEffect, useState } from 'react'
import { closeOverlay, nav, get } from '../../store.js'
import { Icon, toast } from '../../ui/kit.jsx'
import { bookDetail, kindleConfigGet, kindleSend } from '../../api.js'
import { t, tn } from '../../i18n.js'
import { Check } from '../settings/controls.jsx'
import { watchJob, setPanel } from '../activity/activity.js'
import { readOnlyReason } from '../library/edit.js'
import { openConvert, fmtMB } from './send.js'
import './send.css'
import { errMsg } from '../../errors.js'

const PREFERRED = ['EPUB', 'PDF', 'DOCX', 'DOC', 'RTF', 'TXT', 'HTML', 'HTM', 'PNG', 'JPG', 'JPEG', 'GIF', 'BMP'] // = bs_send::kindle::PREFERRED
const OLD = ['MOBI', 'AZW', 'AZW3', 'AZW4', 'PRC']
const SHOW = 40

/** What would be sent for a book: {fmt, size} | {problem, old?} */
export function plan(b, max) {
  const fmts = b?.formats || []
  const f = PREFERRED.map(p => fmts.find(x => x.fmt === p)).find(Boolean)
  if (f) return f.size > max ? { problem: t('{size}，超过 50 MB 上限', { size: fmtMB(f.size) }), fmt: f.fmt } : f
  const old = fmts.find(x => OLD.includes(x.fmt))
  if (old) return { problem: t('亚马逊已不再接收 {fmt}，请先转换为 EPUB', { fmt: old.fmt }), old: true }
  return { problem: fmts.length ? t('没有 Kindle 接收的格式（{fmts}）', { fmts: fmts.map(x => x.fmt).join(', ') }) : t('没有文件') }
}

export function SendKindleDialog({ ids = [] }) {
  const [cfg, setCfg] = useState(null), [books, setBooks] = useState(null), [to, setTo] = useState([]), [busy, setBusy] = useState(false)
  useEffect(() => {
    kindleConfigGet().then(c => { setCfg(c); setTo(c.addresses) }, e => toast(errMsg(e), { icon: 'x' }))
    Promise.all(ids.map(id => bookDetail(id).catch(() => null))).then(setBooks)
  }, [ids.join(',')]) // eslint-disable-line react-hooks/exhaustive-deps
  useEffect(() => {
    const onKey = e => { if (e.key === 'Escape') { e.preventDefault(); closeOverlay() } }
    addEventListener('keydown', onKey); return () => removeEventListener('keydown', onKey)
  }, [])

  const max = cfg?.max_bytes || 50 * 1048576
  const rows = (books || []).map((b, i) => ({ id: ids[i], b, p: plan(b, max) }))
  const ok = rows.filter(r => r.b && !r.p.problem)
  const old = rows.filter(r => r.p.old)
  const ready = cfg && cfg.smtp && cfg.has_password
  const settings = () => { closeOverlay(); nav('settings', { tab: 'devices' }) }
  const convert = () => {
    if (get().lib?.kind !== 'bookshelf') return toast(readOnlyReason(), { ms: 6000 })
    closeOverlay(); openConvert(old.map(r => r.id))
  }
  const go = async () => {
    setBusy(true)
    try {
      const id = await kindleSend(ok.map(r => r.id), to)
      watchJob(id); closeOverlay()
      toast(tn('正在发送 {n} 本书到 Kindle…', ok.length), { icon: 'mail', action: { label: t('查看'), run: () => setPanel(true) } })
    } catch (e) { toast(errMsg(e), { icon: 'x', ms: 6000 }); setBusy(false) }
  }

  return <div className="overlay" onMouseDown={e => { if (e.target === e.currentTarget) closeOverlay() }}>
    <div className="dialog snd-dlg" role="dialog" aria-label={t('发送到 Kindle')}>
      <header><b>{t('发送到 Kindle')}</b><span className="muted">{tn('{n} 本', ids.length)}</span><span className="sp" />
        <button className="icon-btn" title={t('关闭 (Esc)')} onClick={closeOverlay}><Icon name="x" /></button></header>
      {!cfg || !books ? <div className="pad muted">{t('加载中…')}</div> : <div className="snd-body">
        {!ready ? <div className="snd-setup">
          <p>{!cfg.smtp ? t('还没有设置发件邮箱。Send to Kindle 通过你自己的邮箱把书发到 Kindle 邮箱。') : t('还没有保存发件邮箱的密码。')}</p>
          <button className="btn primary" onClick={settings}><Icon name="gear" />{t('前往 设置 › 设备')}</button>
        </div> : <>
          <div className="snd-sec">{t('发送到')}</div>
          {cfg.addresses.length ? cfg.addresses.map(a => <div key={a} className="snd-to">
            <Check on={to.includes(a)} onChange={v => setTo(x => v ? [...x, a] : x.filter(y => y !== a))}>{a}</Check></div>)
            : <p className="muted">{t('还没有 Kindle 邮箱。')} <a href="#" onClick={e => { e.preventDefault(); settings() }}>{t('添加 Send to Kindle 邮箱…')}</a></p>}
          <p className="muted sm">{t('发件地址 {from} 需要在亚马逊的“已认可的发件人电子邮箱列表”中。', { from: cfg.smtp.from || cfg.smtp.username })}</p>
        </>}
        <div className="snd-sec">{t('书籍')}<span className="muted sm">{tn('{n} 本可发送', ok.length)}</span></div>
        <div className="snd-books">
          {rows.slice(0, SHOW).map(r => <div key={r.id} className={'snd-book' + (r.p.problem ? ' bad' : '')}>
            <span className="ell">{r.b?.title || '#' + r.id}</span><span className="sp" />
            {r.p.problem ? <span className="snd-why ell" title={r.p.problem}>{r.p.problem}</span> : <span className="muted sm">{r.p.fmt} · {fmtMB(r.p.size)}</span>}
          </div>)}
          {rows.length > SHOW && <div className="snd-book muted">{tn('还有 {n} 本', rows.length - SHOW)}</div>}
        </div>
        {old.length > 0 && <div className="snd-hint"><Icon name="sync" />
          <span>{tn('{n} 本只有 MOBI/AZW 格式。亚马逊从 2022 年起不再接收这些格式，可以先转换为 EPUB。', old.length)}</span>
          <button className="btn sm" onClick={convert}>{t('转换为 EPUB…')}</button></div>}
      </div>}
      <footer><span className="muted sm">{t('通过你自己的邮箱发送，不经过 Bookshelf 的服务器')}</span><span className="sp" />
        <button className="btn" onClick={closeOverlay}>{t('取消')}</button>
        <button className="btn primary" disabled={!ready || !to.length || !ok.length || busy} onClick={go}><Icon name="mail" />
          {busy ? t('正在开始…') : tn('发送 {n} 本', ok.length)}</button></footer>
    </div>
  </div>
}
