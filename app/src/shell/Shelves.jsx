// Sidebar section for shelves (F-207) + the "全文搜索" entry (F-208), and the shelf editor dialog
// (overlay 'shelf'). Manual lists are drop targets for dragged books (data-shelf-drop, see bookDrag).
import { useEffect, useRef, useState } from 'react'
import { nav, openOverlay, closeOverlay } from '../store.js'
import { Icon, toast } from '../ui/kit.jsx'
import { isTauri } from '../api.js'
import './shelves.css'
import { t, fmtNum } from '../i18n.js'
import { useShelves, refreshShelves, shelfLabel, shelvesError, shelvesPreview, shelvesCreate, shelvesUpdate, shelvesDelete, shelvesOrder, getShelves, useFtsProgress } from '../screens/library/shelves.js'
import { errMsg } from '../errors.js'

export function ShelvesSection({ route }) {
  const list = useShelves()
  const prog = useFtsProgress()
  useEffect(() => { refreshShelves() }, [])
  const cur = route.name === 'library' ? route.params.filter : null
  const manual = list.filter(s => s.kind === 'manual'), smart = list.filter(s => s.kind === 'smart')
  const err = shelvesError()
  const Row = ({ s }) =>
    <div className={'nav' + (cur === 'shelf:' + s.id ? ' on' : '')} title={s.error ? t('查询有误：{error}', { error: errMsg(s.error) }) : s.query || undefined}
      data-shelf-drop={s.kind === 'manual' ? s.id : undefined}
      onClick={() => nav('library', { filter: 'shelf:' + s.id })}
      onContextMenu={e => { e.preventDefault(); shelfMenu(s, e) }}>
      <Icon name={s.kind === 'manual' ? 'list' : 'smart'} /><span dir="auto" style={{ overflow: 'hidden', textOverflow: 'ellipsis' }}>{shelfLabel(s)}</span>
      {s.error ? <span className="n" style={{ color: 'var(--danger, #c0392b)' }}>!</span> : s.count != null && <span className="n">{fmtNum(s.count)}</span>}
    </div>
  const Head = ({ label, kind }) =>
    <h6>{label}<button className="side-add" title={kind === 'manual' ? t('新建书单') : t('新建智能书架')}
      onClick={() => openOverlay('shelf', { kind })}><Icon name="plus" size={12} /></button></h6>
  return <>
    <Head label={t('书单')} kind="manual" />
    {manual.map(s => <Row key={s.id} s={s} />)}
    {isTauri && !manual.length && !err && <div className="side-hint">{t('点 + 新建书单，再把书拖到书单上')}</div>}
    <Head label={t('智能书架')} kind="smart" />
    {smart.map(s => <Row key={s.id} s={s} />)}
    {err && <div className="side-hint" title={errMsg(err)}>{t('书架不可用')}</div>}
    <div className={'nav' + (cur === 'content' ? ' on' : '')} onClick={() => nav('library', { filter: 'content' })}>
      <Icon name="search" /><span>{t('全文搜索')}</span>
      {prog && <span className="n" title={t('正在建立全文索引')}>{prog.total ? Math.floor(prog.done * 100 / prog.total) + '%' : '…'}</span>}
    </div>
  </>
}

function shelfMenu(s, e) {
  const all = getShelves().filter(x => x.kind === s.kind), i = all.findIndex(x => x.id === s.id)
  const move = d => {
    const ids = getShelves().map(x => x.id), a = ids.indexOf(s.id), b = ids.indexOf(all[i + d].id)
    ;[ids[a], ids[b]] = [ids[b], ids[a]]
    shelvesOrder(ids).catch(err => toast(errMsg(err), { icon: 'x' }))
  }
  openOverlay('contextmenu', {
    x: e.clientX, y: e.clientY, items: [
      { header: shelfLabel(s) },
      { label: t('打开'), icon: s.kind === 'manual' ? 'list' : 'smart', run: () => nav('library', { filter: 'shelf:' + s.id }) },
      { label: s.kind === 'smart' ? t('编辑…') : t('重命名…'), icon: 'edit', run: () => openOverlay('shelf', { shelf: s }) },
      { label: t('上移'), disabled: i <= 0, run: () => move(-1) },
      { label: t('下移'), disabled: i < 0 || i >= all.length - 1, run: () => move(1) },
      { sep: true },
      { label: s.kind === 'manual' ? t('删除书单') : t('删除智能书架'), icon: 'trash', danger: true, run: () => del(s) },
    ],
  })
}

async function del(s) {
  if (!confirm(t('删除「{name}」？书籍本身不会被删除。', { name: shelfLabel(s) }))) return
  try { await shelvesDelete(s.id); toast(t('已删除「{name}」', { name: shelfLabel(s) }), { icon: 'trash' }) }
  catch (e) { toast(t('删除失败：{error}', { error: errMsg(e) }), { icon: 'x' }) }
}

/** Migrated smart shelf: the Calibre original and what the conversion dropped or approximated. */
function CalibreNote({ c, query, onReset }) {
  const from = c.kind === 'virtual_library' ? t('从 Calibre 虚拟书库「{name}」转换', { name: c.name }) : t('从 Calibre 保存的搜索「{name}」转换', { name: c.name })
  return <div className="shelf-cal">
    <div>{from}{query.trim() !== c.converted && <> · <button className="link" onClick={onReset}>{t('恢复转换结果')}</button></>}</div>
    <code title={t('Calibre 原始查询')}>{c.query}</code>
    {c.unsupported.length > 0 && <div className="warn">{t('以下部分不支持，已忽略（书架可能比 Calibre 多出一些书）：')}
      <ul>{c.unsupported.map(x => <li key={x}>{errMsg(x)}</li>)}</ul></div>}
    {c.approx.length > 0 && <div>{t('以下部分为近似转换：')}
      <ul>{c.approx.map(x => <li key={x}>{errMsg(x)}</li>)}</ul></div>}
  </div>
}

/** Overlay 'shelf': create (props.kind) or edit (props.shelf) a list / smart shelf. Smart: live count preview. */
export function ShelfEditor({ shelf, kind: kind0, query: q0, then }) {
  const kind = shelf?.kind || kind0 || 'manual'
  const [name, setName] = useState(shelf ? shelfLabel(shelf) : '')
  const [query, setQuery] = useState(shelf?.query ?? q0 ?? '')
  const [pv, setPv] = useState(null)
  const [busy, setBusy] = useState(false)
  const nameRef = useRef(null)
  useEffect(() => { nameRef.current?.focus(); nameRef.current?.select() }, [])
  useEffect(() => {
    if (kind !== 'smart' || !isTauri) return
    let live = true
    const h = setTimeout(() => shelvesPreview(query).then(r => live && setPv(r), e => live && setPv({ count: null, error: errMsg(e) })), 200)
    return () => { live = false; clearTimeout(h) }
  }, [kind, query])
  const ok = name.trim() && (kind === 'manual' || query.trim()) && !(pv?.error) && !busy
  const save = async () => {
    if (!ok) return
    setBusy(true)
    try {
      if (shelf) {
        await shelvesUpdate(shelf.id, { name: name.trim() === shelfLabel(shelf) ? null : name.trim(), query: kind === 'smart' ? query.trim() : null })
        closeOverlay()
      } else {
        const r = await shelvesCreate(name.trim(), kind, kind === 'smart' ? query.trim() : null)
        closeOverlay()
        await refreshShelves()
        const s = getShelves().find(x => x.id === (r?.id ?? r))
        if (then && s) then(s)
        else if (s) nav('library', { filter: 'shelf:' + s.id })
      }
    } catch (e) { toast(errMsg(e), { icon: 'x' }); setBusy(false) }
  }
  const onKey = e => { if (e.key === 'Enter' && !e.shiftKey) { e.preventDefault(); save() } }
  return <div className="overlay" onMouseDown={e => { if (e.target === e.currentTarget) closeOverlay() }}>
    <div className="dialog shelf-ed" role="dialog" aria-label={t('书架')}>
      <h3>{shelf ? (kind === 'smart' ? t('编辑智能书架') : t('重命名书单')) : (kind === 'smart' ? t('新建智能书架') : t('新建书单'))}</h3>
      <label><span>{t('名称')}</span>
        <input ref={nameRef} value={name} onChange={e => setName(e.target.value)} onKeyDown={onKey} placeholder={kind === 'smart' ? t('例如：五星科幻') : t('例如：2026 想读')} dir="auto" /></label>
      {kind === 'smart' && <>
        <label><span>{t('查询')}</span>
          <textarea rows={3} value={query} onChange={e => setQuery(e.target.value)} onKeyDown={onKey} spellCheck={false}
            placeholder={'tag:科幻 AND rating:>=4 AND NOT status:done'} /></label>
        <div className={'shelf-pv' + (pv?.error ? ' err' : '')}>
          {!isTauri ? t('预览仅在桌面应用中可用') : pv == null ? t('计算中…') : pv.error ? t('查询有误：{error}', { error: errMsg(pv.error) }) : t('匹配 {n} 本书', { n: fmtNum(pv.count) })}
        </div>
        {shelf?.calibre && <CalibreNote c={shelf.calibre} query={query} onReset={() => setQuery(shelf.calibre.converted)} />}
        <details className="shelf-help"><summary>{t('查询语法')}</summary>
          <code>title: author: tag: series: publisher: format:epub lang:zh</code>
          <code>rating:&gt;=4 · rating:3..5 · pubdate:1990..2000 · added:&lt;30d · added:2024-03</code>
          <code>status:reading|want|done|unread · cover:false · isbn:false · series:true</code>
          <code>A B · A AND B · A OR B · NOT A · -A · (A OR B) -C · "exact phrase"</code>
          <code>#{t('自定义字段')}:{t('值')} · #pages:&gt;300 · #read:true</code>
        </details>
      </>}
      <div className="row">
        <span className="sp" />
        <button className="btn ghost" onClick={closeOverlay}>{t('取消')}</button>
        <button className="btn primary" disabled={!ok} onClick={save}>{shelf ? t('保存') : t('创建')}</button>
      </div>
    </div>
  </div>
}
