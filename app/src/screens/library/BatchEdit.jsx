// Batch edit for a multi-selection (F-203, UI.md §5.3), Bookshelf libraries only.
// Each apply is one shelf_batch call = one undo step, all-or-nothing on the Rust side.
import { useEffect, useRef, useState } from 'react'
import { shelfBatch } from '../../api.js'
import { toast } from '../../ui/kit.jsx'
import { Stars } from './parts.jsx'
import { emptyBatch, batchPayload, validateBatch } from './editModel.js'
import { doneToast, fail } from './edit.js'
import { ChipInput, errText } from './EditForm.jsx'
import { useStore, set } from '../../store.js'
import { t, tn } from '../../i18n.js'
import './edit.css'

/** Run one batch (payload as editModel.batchPayload) and toast with Undo. Resolves true on success. */
export async function applyBatch(ids, payload, what) {
  if (!payload) return false
  try {
    const grp = await shelfBatch(ids, payload)
    if (grp == null) toast(t('没有修改'))
    else doneToast(tn('已修改 {n} 本书：{what}', ids.length, { what }), grp)
    return true
  } catch (e) { fail(e, t('批量编辑')); return false }
}
export const addTags = (ids, tags) => applyBatch(ids, { set: {}, add_tags: tags, remove_tags: [] }, t('添加标签 {tags}', { tags: tags.join('、') }))
export const removeTags = (ids, tags) => applyBatch(ids, { set: {}, add_tags: [], remove_tags: tags }, t('移除标签 {tags}', { tags: tags.join('、') }))
export const setRating = (ids, stars) => applyBatch(ids, { set: { rating: stars * 2 } }, stars ? t('评分 {n} 星', { n: stars }) : t('清除评分'))

/** Inline "+ add tag to all" control. */
export function AddTag({ ids }) {
  const [open, setOpen] = useState(false)
  const [tags, setTags] = useState([])
  if (!open) return <span className="tag add" onClick={() => setOpen(true)}>+ {t('添加到全部')}</span>
  const go = async () => { if (tags.length && await addTags(ids, tags)) { setTags([]); setOpen(false) } }
  return <div className="ed-inline" onKeyDown={e => { if (e.key === 'Enter' && !e.nativeEvent.isComposing) { e.preventDefault(); go() } if (e.key === 'Escape') { e.stopPropagation(); setOpen(false) } }}>
    <ChipInput value={tags} onChange={setTags} placeholder={t('标签，用逗号分隔')} ariaLabel={t('添加标签')} />
    <button className="btn" disabled={!tags.length} onClick={go}>{t('添加')}</button>
  </div>
}

/** Fields form: author, publisher, language, rating, series with auto-numbering. Blank = unchanged. */
export function BatchForm({ ids, focus }) {
  const [b, setB] = useState(emptyBatch)
  const [busy, setBusy] = useState(false)
  const [tried, setTried] = useState(false)
  const root = useRef(null)
  const editing = useStore(s => s.editing)
  useEffect(() => { if (focus && editing === 'batch') { root.current?.scrollIntoView({ block: 'nearest' }); root.current?.querySelector('input')?.focus() } }, [focus, editing])
  const up = (k, v) => setB(x => ({ ...x, [k]: v }))
  const inp = k => ({ value: b[k], onChange: e => up(k, e.target.value) })
  const errs = validateBatch(b)
  const payload = batchPayload({ ...b, addTags: [], removeTags: [] })
  const n = ids.length
  const apply = async () => {
    setTried(true)
    if (Object.keys(errs).length || !payload || busy) return
    setBusy(true)
    const what = [payload.set.authors && t('作者'), payload.set.publisher && t('出版社'), payload.set.languages && t('语言'), payload.set.rating != null && t('评分'), payload.series && t('丛书')].filter(Boolean).join('、')
    if (await applyBatch(ids, payload, what)) { setB(emptyBatch()); setTried(false); set({ editing: null }) }
    setBusy(false)
  }
  const first = +b.seriesStart || 1
  return <div className="ed-batch" ref={root} onKeyDown={e => {
    if (e.nativeEvent.isComposing) return
    if ((e.key === 'Enter' && e.target.tagName === 'INPUT') || ((e.metaKey || e.ctrlKey) && e.key.toLowerCase() === 's')) { e.preventDefault(); apply() }
    if (e.key === 'Escape') { e.stopPropagation(); setB(emptyBatch()); set({ editing: null }) }
  }}>
    <div className="sec-t">{tn('批量设置（{n} 本）', n)}</div>
    <div className="ed-grid">
      <label htmlFor="bt-au">{t('作者')}</label>
      <input id="bt-au" className="ed-in" {...inp('authors')} placeholder={t('不修改')} title={t('多位作者用 & 分隔')} />
      <label htmlFor="bt-pub">{t('出版社')}</label>
      <input id="bt-pub" className="ed-in" {...inp('publisher')} placeholder={t('不修改')} />
      <label htmlFor="bt-lang">{t('语言')}</label>
      <input id="bt-lang" className="ed-in" {...inp('languages')} placeholder={t('不修改')} title={t('语言代码，用逗号分隔')} />
      <label>{t('评分')}</label>
      <div className="ed-rate">{b.rating == null ? <span className="muted xs">{t('不修改')}</span> : null}
        <Stars rating={(b.rating || 0) * 2} size={15} onPick={k => up('rating', k)} />
        {b.rating != null && <span className="link xs" onClick={() => up('rating', b.rating ? 0 : null)}>{b.rating ? t('设为无评分') : t('不修改')}</span>}</div>
      <label htmlFor="bt-series">{t('丛书')}</label>
      <div>
        <div className="ed-row">
          <input id="bt-series" className="ed-in" {...inp('series')} placeholder={t('不修改')} />
          <span className="muted">{t('从')}</span>
          <input className={'ed-in ed-num' + (tried && errs.seriesStart ? ' bad' : '')} {...inp('seriesStart')} inputMode="decimal" aria-label={t('起始序号')} />
        </div>
        {tried && errs.seriesStart && <div className="ed-msg">{errText(errs.seriesStart)}</div>}
        {b.series.trim() && !errs.seriesStart && <div className="muted xs">{t('按选择顺序自动编号：#{a}、#{b} … #{z}', { a: first, b: first + 1, z: first + n - 1 })}</div>}
      </div>
    </div>
    <div className="actions">
      <button className="btn primary" disabled={!payload || busy} onClick={apply}>{busy && <span className="spin" />}{tn('应用到 {n} 本', n)}</button>
      {payload && <button className="btn" onClick={() => setB(emptyBatch())}>{t('重置')}</button>}
    </div>
  </div>
}
