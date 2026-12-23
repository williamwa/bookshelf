// Inspector edit mode for one book (F-203, Bookshelf libraries only).
// Enter (in a one-line field) or ⌘S saves, Esc cancels; everything saved is one undo step.
import { useEffect, useRef, useState } from 'react'
import { shelfBook, shelfEdit, pickCoverImage, shelfCoverPreview } from '../../api.js'
import { Icon, toast, MOD } from '../../ui/kit.jsx'
import { Cover, rowById, Stars } from './parts.jsx'
import { fromBook, validate, diff } from './editModel.js'
import { stopEdit, doneToast, fail } from './edit.js'
import { t } from '../../i18n.js'
import './edit.css'
import { errMsg } from '../../errors.js'

/** Translated validation messages (codes from editModel.validate / validateBatch). */
export const errText = code => ({
  title_empty: t('书名不能为空'),
  index_nan: t('序号必须是数字'),
  date_bad: t('日期格式应为 年-月-日，例如 2020-05-01'),
  rating_bad: t('评分应为 0–5 星'),
  id_scheme: t('请填写标识类型（如 isbn）'),
  id_scheme_bad: t('标识类型只能包含字母、数字和 - _ . :'),
  id_dup: t('标识类型重复'),
  id_value: t('请填写标识的值'),
  isbn_bad: t('ISBN 应为 10 位或 13 位'),
}[code] || code)

/** Chips + text input. Enter / separator adds a chip; Backspace on empty removes the last one.
 *  Enter with an empty input bubbles up (so the form saves). */
export function ChipInput({ value, onChange, sep = /[,，、;；]/, placeholder, ariaLabel, chipClass = '' }) {
  const [txt, setTxt] = useState('')
  const add = s => {
    const parts = s.split(sep).map(x => x.trim()).filter(Boolean)
    if (!parts.length) return
    const have = new Set(value.map(x => x.toLowerCase()))
    onChange([...value, ...parts.filter(p => !have.has(p.toLowerCase()) && have.add(p.toLowerCase()))])
  }
  return <div className="ed-chips" onClick={e => e.currentTarget.querySelector('input')?.focus()}>
    {value.map((v, i) => <span key={v + i} className={'tag ' + chipClass}>{v}
      <span className="x" role="button" title={t('移除')} onClick={e => { e.stopPropagation(); onChange(value.filter((_, j) => j !== i)) }}>×</span></span>)}
    <input value={txt} placeholder={value.length ? '' : placeholder} aria-label={ariaLabel}
      onChange={e => { const v = e.target.value; if (sep.test(v)) { add(v); setTxt('') } else setTxt(v) }}
      onBlur={() => { if (txt.trim()) { add(txt); setTxt('') } }}
      onKeyDown={e => {
        if (e.key === 'Enter' && e.nativeEvent.isComposing) e.stopPropagation()
        else if (e.key === 'Enter' && txt.trim()) { e.preventDefault(); e.stopPropagation(); add(txt); setTxt('') }
        else if (e.key === 'Backspace' && !txt && value.length) onChange(value.slice(0, -1))
      }} />
  </div>
}

export function EditForm({ id }) {
  const [orig, setOrig] = useState(null)       // form state as loaded
  const [f, setF] = useState(null)             // edited form state
  const [cover, setCover] = useState(null)     // picked image path
  const [preview, setPreview] = useState(null) // data: URL of the picked image
  const [err, setErr] = useState(null)         // load / save error
  const [busy, setBusy] = useState(false)
  const [tried, setTried] = useState(false)    // show validation only after the first save attempt
  const root = useRef(null)
  useEffect(() => {
    let alive = true
    shelfBook(id).then(b => { if (!alive) return; if (!b) { setErr(t('读取失败')); return } const o = fromBook(b); setOrig(o); setF(structuredClone(o)) },
      e => alive && setErr(errMsg(e)))
    return () => { alive = false }
  }, [id])
  useEffect(() => { if (f) root.current?.querySelector('input')?.focus() }, [!!f]) // eslint-disable-line react-hooks/exhaustive-deps

  if (err && !f) return <div className="insp-in ed"><p className="ed-err">{err}</p><button className="btn" onClick={stopEdit}>{t('返回')}</button></div>
  if (!f) return <div className="insp-in ed"><p className="muted sm"><span className="spin" />{t('正在读取…')}</p></div>

  const errs = validate(f)
  const changes = diff(orig, f)
  const dirty = Object.keys(changes).length > 0 || !!cover
  const up = (k, v) => setF(x => ({ ...x, [k]: v }))
  const inp = k => ({ value: f[k], onChange: e => up(k, e.target.value) })
  const bad = k => tried && errs[k] ? ' bad' : ''
  const msg = k => tried && errs[k] && <div className="ed-msg">{errText(errs[k])}</div>

  const save = async () => {
    if (busy) return
    setTried(true)
    if (Object.keys(errs).length) { root.current?.querySelector('.bad')?.focus(); return }
    if (!dirty) { stopEdit(); return }
    setBusy(true); setErr(null)
    try {
      const grp = await shelfEdit(id, changes, cover)
      stopEdit()
      if (grp == null) toast(t('没有修改'))
      else doneToast(t('已保存「{title}」', { title: f.title.trim() }), grp)
    } catch (e) { setErr(errMsg(e)); fail(e, t('保存')) } finally { setBusy(false) }
  }
  const onKey = e => {
    if (e.nativeEvent.isComposing) return   // IME: Enter / Esc belong to the candidate window
    const mod = e.metaKey || e.ctrlKey
    if (e.key === 'Escape') { e.preventDefault(); e.stopPropagation(); stopEdit() }
    else if (mod && e.key.toLowerCase() === 's') { e.preventDefault(); e.stopPropagation(); save() }
    else if (e.key === 'Enter' && (mod || e.target.tagName === 'INPUT')) { e.preventDefault(); save() }
  }
  const pick = async () => {
    try {
      const p = await pickCoverImage()
      if (!p) return
      setPreview(await shelfCoverPreview(p))   // throws for an image the library can't use
      setCover(p)
    } catch (e) { toast(errMsg(e)) }
  }
  const row = rowById.get(id)

  return <form className="insp-in ed" ref={root} onKeyDown={onKey} onSubmit={e => { e.preventDefault(); save() }} noValidate>
    <div className="sec-t" style={{ marginTop: 0 }}>{t('编辑元数据')}</div>
    <div className="hero">
      <div className="cv">{cover && preview ? <img className="ed-preview" src={preview} alt={t('新封面预览')} title={t('新封面预览')} />
        : <Cover id={id} title={f.title} authors={f.authors.join(' & ')} cover={row ? row.cover : true} v={row?.v ?? 0} w={72} badges={false} eager />}</div>
      <div className="ed-cover">
        <button type="button" className="btn" onClick={pick}><Icon name="import" />{t('更换封面…')}</button>
        {cover ? <div className="sm">{t('新封面：{name}', { name: cover.split(/[\\/]/).pop() })} <span className="link" onClick={() => { setCover(null); setPreview(null) }}>{t('撤回')}</span></div>
          : <div className="muted xs">{t('JPEG、PNG、GIF 或 WebP，保存后生效')}</div>}
      </div>
    </div>
    {err && <p className="ed-err">{err}</p>}

    <div className="ed-grid">
      <label htmlFor="ed-title">{t('书名')}</label>
      <div><input id="ed-title" className={'ed-in' + bad('title')} {...inp('title')} />{msg('title')}</div>
      <label htmlFor="ed-tsort">{t('排序名')}</label>
      <input id="ed-tsort" className="ed-in" {...inp('title_sort')} placeholder={t('自动')} title={t('留空则按书名自动生成')} />

      <label>{t('作者')}</label>
      <ChipInput value={f.authors} onChange={v => up('authors', v)} sep={/[&＆]/} placeholder={t('输入作者后按回车')} ariaLabel={t('作者')} />
      <label htmlFor="ed-asort">{t('作者排序')}</label>
      <input id="ed-asort" className="ed-in" {...inp('author_sort')} placeholder={t('自动')} title={t('改了作者且此处未改时，自动生成')} />

      <label htmlFor="ed-series">{t('丛书')}</label>
      <div className="ed-row">
        <input id="ed-series" className="ed-in" {...inp('series')} placeholder={t('无')} />
        <span className="muted">#</span>
        <input className={'ed-in ed-num' + bad('series_index')} {...inp('series_index')} inputMode="decimal" placeholder="1" aria-label={t('丛书序号')} disabled={!f.series.trim()} />
      </div>
      {msg('series_index') && <><span />{msg('series_index')}</>}

      <label>{t('标签')}</label>
      <ChipInput value={f.tags} onChange={v => up('tags', v)} placeholder={t('用逗号分隔')} ariaLabel={t('标签')} />

      <label htmlFor="ed-pub">{t('出版社')}</label>
      <input id="ed-pub" className="ed-in" {...inp('publisher')} />
      <label htmlFor="ed-date">{t('出版日期')}</label>
      <div><input id="ed-date" className={'ed-in' + bad('pubdate')} {...inp('pubdate')} placeholder="2020-05-01" />{msg('pubdate')}</div>
      <label htmlFor="ed-lang">{t('语言')}</label>
      <input id="ed-lang" className="ed-in" {...inp('languages')} placeholder="zh, en" title={t('语言代码，用逗号分隔')} />

      <label>{t('评分')}</label>
      <div className="ed-rate"><Stars rating={f.rating * 2} size={15} onPick={k => up('rating', k === f.rating ? 0 : k)} />
        {f.rating > 0 && <span className="link xs" onClick={() => up('rating', 0)}>{t('清除')}</span>}</div>

      <label>{t('标识')}</label>
      <div className="ed-ids">
        {f.identifiers.map((x, i) => <div key={i}>
          <div className="ed-row">
            <input className={'ed-in ed-scheme' + bad('id' + i)} value={x.scheme} placeholder="isbn" aria-label={t('标识类型')}
              onChange={e => up('identifiers', f.identifiers.map((y, j) => j === i ? { ...y, scheme: e.target.value } : y))} />
            <input className={'ed-in' + bad('id' + i)} value={x.value} aria-label={t('标识值')}
              onChange={e => up('identifiers', f.identifiers.map((y, j) => j === i ? { ...y, value: e.target.value } : y))} />
            <button type="button" className="btn ghost ed-del" title={t('移除')} onClick={() => up('identifiers', f.identifiers.filter((_, j) => j !== i))}>×</button>
          </div>
          {msg('id' + i)}
        </div>)}
        <span className="link xs" onClick={() => up('identifiers', [...f.identifiers, { scheme: f.identifiers.some(x => x.scheme === 'isbn') ? '' : 'isbn', value: '' }])}>+ {t('添加标识')}</span>
      </div>
    </div>

    <label className="ed-lbl" htmlFor="ed-desc">{t('简介')}{!f.descPlain && <span className="muted xs"> · {t('HTML')}</span>}</label>
    <textarea id="ed-desc" className="ed-in ed-desc" rows={7} {...inp('description')} />

    <div className="actions">
      <button type="submit" className="btn primary" disabled={busy}>{busy ? <span className="spin" /> : null}{t('保存')} <kbd>{MOD}S</kbd></button>
      <button type="button" className="btn" onClick={stopEdit}>{t('取消')} <kbd>Esc</kbd></button>
    </div>
    <p className="muted xs">{dirty ? t('保存后可用 {key} 撤销。不会重命名文件；需要时在设置里「整理文件名」。', { key: MOD + 'Z' }) : t('没有修改')}</p>
  </form>
}
