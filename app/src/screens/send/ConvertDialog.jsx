// "转换格式…" (overlay 'convert', props {ids, target?}): convert with the user's own Calibre
// ebook-convert (KEPUB is built in). Runs as a background job; the result is added as another
// format of the same book (undoable). Calibre / folder libraries are read-only → disabled with the reason.
import { useEffect, useRef, useState } from 'react'
import { closeOverlay, get } from '../../store.js'
import { Icon, toast } from '../../ui/kit.jsx'
import { bookDetail, convertInfo, convertStart, openExternal, isNotShelf } from '../../api.js'
import { t, tn } from '../../i18n.js'
import { watchJob, setPanel } from '../activity/activity.js'
import { readOnlyReason } from '../library/edit.js'
import { CALIBRE_URL } from './send.js'
import './send.css'
import { errMsg } from '../../errors.js'

// same order as bs_send::convert::SOURCES
const SOURCES = ['EPUB', 'KEPUB', 'AZW3', 'MOBI', 'AZW', 'DOCX', 'FB2', 'HTMLZ', 'RTF', 'ODT', 'HTML', 'HTM', 'PDF', 'TXT', 'CBZ']
const SHOW = 40
const note = () => ({ MOBI: t('旧版 Kindle 格式'), AZW3: t('Kindle 格式，USB 传输'), KEPUB: t('Kobo 增强 EPUB，无需 Calibre'), PDF: t('排版固定，适合打印'), TXT: t('纯文本'), DOCX: 'Word', EPUB: t('通用格式，推荐') })

export function sourceFor(fmts, target) {
  if (target === 'KEPUB') return fmts.includes('EPUB') ? 'EPUB' : null
  return SOURCES.find(s => fmts.includes(s) && s !== target) || null
}

export function ConvertDialog({ ids = [], target: initial = 'EPUB' }) {
  const [info, setInfo] = useState(null), [books, setBooks] = useState(null), [target, setTarget] = useState(initial), [busy, setBusy] = useState(false)
  useEffect(() => {
    convertInfo().then(setInfo, e => toast(errMsg(e), { icon: 'x' }))
    Promise.all(ids.map(id => bookDetail(id).catch(() => null))).then(setBooks)
  }, [ids.join(',')]) // eslint-disable-line react-hooks/exhaustive-deps
  useEffect(() => {
    const onKey = e => { if (e.key === 'Escape') { e.preventDefault(); closeOverlay() } }
    addEventListener('keydown', onKey); return () => removeEventListener('keydown', onKey)
  }, [])

  // default to the first target at least one selected book can actually be converted to (not one they all already have)
  const picked = useRef(false)
  useEffect(() => {
    if (picked.current || !info || !books) return
    picked.current = true
    const can = f => books.some(b => { const fm = (b?.formats || []).map(x => x.fmt); return b && !fm.includes(f) && sourceFor(fm, f) })
    if (!can(target)) { const f = info.targets.find(can); if (f) setTarget(f) }
  }, [info, books]) // eslint-disable-line react-hooks/exhaustive-deps

  const readOnly = get().lib?.kind !== 'bookshelf'
  const builtin = info?.builtin?.includes(target)
  const missing = info && !info.exe && !builtin
  const rows = (books || []).map((b, i) => {
    const fmts = (b?.formats || []).map(f => f.fmt)
    const src = sourceFor(fmts, target)
    const why = !b ? t('找不到这本书') : fmts.includes(target) ? t('已有 {fmt} 格式', { fmt: target }) : !src ? (target === 'KEPUB' ? t('需要 EPUB 格式') : t('没有可转换的格式')) : null
    return { id: ids[i], b, src, why }
  })
  const ok = rows.filter(r => !r.why)
  const go = async () => {
    setBusy(true)
    try {
      const id = await convertStart(ok.map(r => r.id), target)
      watchJob(id); closeOverlay()
      toast(tn('正在把 {n} 本书转换为 {fmt}…', ok.length, { fmt: target }), { icon: 'sync', action: { label: t('查看'), run: () => setPanel(true) } })
    } catch (e) {
      setBusy(false)
      if (isNotShelf(e)) return toast(readOnlyReason(), { ms: 6000 })
      toast(errMsg(e), { icon: 'x', ms: 6000 })
    }
  }

  return <div className="overlay" onMouseDown={e => { if (e.target === e.currentTarget) closeOverlay() }}>
    <div className="dialog snd-dlg" role="dialog" aria-label={t('转换格式')}>
      <header><b>{t('转换格式')}</b><span className="muted">{tn('{n} 本', ids.length)}</span><span className="sp" />
        <button className="icon-btn" title={t('关闭 (Esc)')} onClick={closeOverlay}><Icon name="x" /></button></header>
      {!info || !books ? <div className="pad muted">{t('加载中…')}</div> : <div className="snd-body">
        {readOnly && <div className="snd-hint warn"><Icon name="lib" /><span>{readOnlyReason()} {t('转换结果需要保存到 Bookshelf 书库。')}</span></div>}
        <div className="snd-sec">{t('转换为')}</div>
        <div className="snd-targets" role="radiogroup">
          {info.targets.map(f => <button key={f} type="button" role="radio" aria-checked={f === target} className={'snd-target' + (f === target ? ' on' : '')} onClick={() => setTarget(f)}>
            <b>{f}</b><small>{note()[f] || ''}</small></button>)}
        </div>
        {missing ? <div className="snd-hint warn"><Icon name="sync" />
          <span>{t('转换 {fmt} 需要 Calibre 的 ebook-convert，但没有找到。Bookshelf 不附带 Calibre；安装 Calibre（免费）后重新打开这个对话框即可。', { fmt: target })}</span>
          <button className="btn sm" onClick={() => openExternal(CALIBRE_URL)}>{t('下载 Calibre')}</button></div>
          : !builtin && <p className="muted sm">{t('使用 {v}', { v: info.version || info.exe })}</p>}
        <div className="snd-sec">{t('书籍')}<span className="muted sm">{tn('{n} 本可转换', ok.length)}</span></div>
        <div className="snd-books">
          {rows.slice(0, SHOW).map(r => <div key={r.id} className={'snd-book' + (r.why ? ' bad' : '')}>
            <span className="ell">{r.b?.title || '#' + r.id}</span><span className="sp" />
            {r.why ? <span className="snd-why ell">{r.why}</span> : <span className="muted sm">{r.src} → {target}</span>}
          </div>)}
          {rows.length > SHOW && <div className="snd-book muted">{tn('还有 {n} 本', rows.length - SHOW)}</div>}
        </div>
        <p className="muted sm">{t('原文件不变，转换结果作为同一本书的新格式加入书库，可以撤销。')}</p>
      </div>}
      <footer><span className="sp" /><button className="btn" onClick={closeOverlay}>{t('取消')}</button>
        <button className="btn primary" disabled={readOnly || missing || !ok.length || busy} onClick={go}><Icon name="sync" />
          {busy ? t('正在开始…') : tn('转换 {n} 本', ok.length)}</button></footer>
    </div>
  </div>
}
