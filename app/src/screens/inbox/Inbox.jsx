// 待整理 Inbox (F-205): suggestions from the cleanup rules (F-213), possible duplicates (F-206),
// broken files and books with too little metadata. Nothing is applied until the user accepts;
// accepted edits are undoable, rejections are remembered.
import { useCallback, useEffect, useMemo, useState } from 'react'
import { nav, openOverlay } from '../../store.js'
import { Icon, toast } from '../../ui/kit.jsx'
import { inboxList, inboxAccept, inboxAcceptRule, inboxReject, inboxScan, onInboxChanged, onLibraryChanged, shelfUndo, isNotShelf } from '../../api.js'
import { t, tn } from '../../i18n.js'
import { FIELD, RULE, DUP_WHY, BROKEN_WHY, fmtVal } from './common.js'
import './inbox.css'
import { errMsg } from '../../errors.js'

const SECTIONS = () => [['metadata', t('元数据建议'), 'edit'], ['duplicate', t('可能重复'), 'list'], ['broken', t('文件问题'), 'x'], ['weak', t('信息不足'), 'smart']]
const RULE_ORDER = ['filename', 'whitespace', 'author_order', 'casing', 'language', 'online']

export function Inbox() {
  const [list, setList] = useState(null), [err, setErr] = useState(null), [busy, setBusy] = useState(false)
  const [open, setOpen] = useState({})
  const load = useCallback(() => inboxList().then(l => { setList(l); setErr(null) }, setErr), [])
  useEffect(() => { load(); const a = onInboxChanged(load), b = onLibraryChanged(load); return () => { a(); b() } }, [load])

  const run = async (p, done) => {
    setBusy(true)
    try { const r = await p; done?.(r) } catch (e) { toast(errMsg(e), { icon: 'x', ms: 6000 }) } finally { setBusy(false); load() }
  }
  const reported = r => {
    if (!r) return
    const extra = r.locked + r.stale ? ' · ' + t('{n} 项已变化或被锁定，已跳过', { n: r.locked + r.stale }) : ''
    if (r.applied) toast(tn('已应用 {n} 项修改', r.applied) + extra, { icon: 'done', undo: r.grp != null ? () => shelfUndo() : undefined, ms: 6000 })
    else toast(t('没有可应用的修改') + extra)
  }
  const accept = ids => run(inboxAccept(ids), reported)
  const acceptRule = rule => run(inboxAcceptRule(rule), reported)
  const reject = ids => run(inboxReject({ ids }))
  const rejectRule = rule => run(inboxReject({ rule }), n => toast(tn('已忽略 {n} 条建议', n)))
  const rescan = () => run(inboxScan(), n => toast(tn('检查完成：{n} 条建议', n), { icon: 'done' }))

  const groups = useMemo(() => {
    const g = { metadata: new Map(), duplicate: [], broken: [], weak: [] }
    for (const s of list || []) {
      if (s.kind === 'metadata') { if (!g.metadata.has(s.rule)) g.metadata.set(s.rule, []); g.metadata.get(s.rule).push(s) }
      else (g[s.kind] || g.broken).push(s)
    }
    g.metadata = new Map([...g.metadata].sort((a, b) => RULE_ORDER.indexOf(a[0]) - RULE_ORDER.indexOf(b[0])))
    return g
  }, [list])

  if (err) return <div className="ibx"><div className="ibx-empty">{isNotShelf(err) ? <>
    <Icon name="inbox" size={28} /><b>{t('待整理只适用于 Bookshelf 书库')}</b><p className="muted">{t('Calibre 书库和普通文件夹是只读的；新建或切换到 Bookshelf 书库后，这里会列出需要整理的书。')}</p>
  </> : errMsg(err)}</div></div>
  if (!list) return <div className="ibx"><div className="ibx-empty muted">{t('加载中…')}</div></div>

  const sections = SECTIONS()
  const count = k => k === 'metadata' ? [...groups.metadata.values()].reduce((n, l) => n + l.length, 0) : groups[k].length
  const isOpen = k => open[k] ?? true
  return <div className="ibx">
    <header className="ibx-hd">
      <h2>{t('待整理')}</h2>
      <span className="muted">{list.length ? tn('{n} 条建议', list.length) : ''}</span>
      <span className="sp" />
      <span className="muted sm">{t('规则只给建议，不会自动修改；接受的修改可撤销。')}</span>
      <button className="btn" disabled={busy} onClick={rescan}><Icon name="sync" />{t('重新检查')}</button>
    </header>
    {!list.length && <div className="ibx-empty"><Icon name="done" size={28} /><b>{t('都整理好了')}</b><p className="muted">{t('新导入的书会自动检查；也可以随时“重新检查”整个书库。')}</p></div>}
    <div className="ibx-body">
      {sections.filter(([k]) => count(k)).map(([k, label, icon]) => <section key={k}>
        <div className="ibx-sec" onClick={() => setOpen(o => ({ ...o, [k]: !isOpen(k) }))}>
          <span className={'chev' + (isOpen(k) ? ' on' : '')}>›</span><Icon name={icon} /><b>{label}</b><span className="n">{count(k)}</span>
        </div>
        {isOpen(k) && (k === 'metadata'
          ? [...groups.metadata].map(([rule, items]) => <RuleGroup key={rule} rule={rule} items={items} busy={busy} onAccept={accept} onReject={reject} onAcceptAll={acceptRule} onRejectAll={rejectRule} />)
          : groups[k].map(s => <Other key={s.id} s={s} busy={busy} onReject={reject} />))}
      </section>)}
    </div>
  </div>
}

function BookLink({ id, title }) {
  if (id == null) return <b className="ibx-book">{t('（未导入）')}</b>
  return <b className="ibx-book link" dir="auto" title={t('打开书籍页')} onClick={() => nav('book', { id, title })}>{title || t('未命名')}</b>
}

function RuleGroup({ rule, items, busy, onAccept, onReject, onAcceptAll, onRejectAll }) {
  const F = FIELD()
  let prev = null
  return <div className="ibx-rule">
    <div className="ibx-rule-hd">
      <b>{RULE()[rule] || rule}</b><span className="n">{items.length}</span><span className="sp" />
      <button className="btn sm" disabled={busy} onClick={() => onAcceptAll(rule)}>{t('全部接受')}</button>
      <button className="btn sm ghost" disabled={busy} onClick={() => onRejectAll(rule)}>{t('全部忽略')}</button>
    </div>
    {items.map(s => {
      const first = s.book_id !== prev; prev = s.book_id
      return <div key={s.id} className={'ibx-row' + (first ? ' first' : '')}>
        <span className="bk">{first && <BookLink id={s.book_id} title={s.title} />}</span>
        <span className="fld">{F[s.field] || s.field}</span>
        <span className="diff" dir="auto"><del>{fmtVal(s.old, s.field)}</del><span className="arr">→</span><ins>{fmtVal(s.new, s.field)}</ins></span>
        <span className="conf" title={t('可信度')}>{Math.round(s.confidence * 100)}%</span>
        <button className="icon-btn ok" title={t('接受')} disabled={busy} onClick={() => onAccept([s.id])}><Icon name="done" /></button>
        <button className="icon-btn no" title={t('忽略（不再提示）')} disabled={busy} onClick={() => onReject([s.id])}><Icon name="x" /></button>
      </div>
    })}
  </div>
}

function Other({ s, busy, onReject }) {
  let desc, acts = null
  if (s.kind === 'duplicate') {
    desc = <><BookLink id={s.book_id} title={s.title} /><span className="arr">⇄</span><BookLink id={s.other_book} title={s.other_title} /><span className="muted">· {DUP_WHY()[s.note] || s.note}</span></>
    acts = <>
      <button className="btn sm primary" disabled={busy} onClick={() => openOverlay('merge', { ids: [s.book_id, s.other_book] })}>{t('合并…')}</button>
      <button className="btn sm ghost" disabled={busy} onClick={() => onReject([s.id])}>{t('不是重复')}</button>
    </>
  } else if (s.kind === 'weak') {
    const why = String(s.note || '').split(',').map(w => w === 'title' ? t('书名像文件名') : w === 'authors' ? t('缺少作者') : w).join('、')
    desc = <><BookLink id={s.book_id} title={s.title} /><span className="muted">· {why}</span></>
    acts = <>
      <button className="btn sm primary" disabled={busy} onClick={() => openOverlay('online', { id: s.book_id })}><Icon name="search" />{t('联网补全…')}</button>
      <button className="btn sm ghost" disabled={busy} onClick={() => onReject([s.id])}>{t('忽略')}</button>
    </>
  } else if (s.rule === 'import') {
    const srcs = Array.isArray(s.old) ? s.old : []
    desc = <><b className="ibx-book">{t('导入失败')}</b><span className="muted ell" title={srcs.join('\n')}>{srcs.map(p => String(p).split(/[\\/]/).pop()).join('、')}</span>{s.note && <span className="muted">· {s.note}</span>}</>
    acts = <button className="btn sm ghost" disabled={busy} onClick={() => onReject([s.id])}>{t('知道了')}</button>
  } else {
    const [fmt, why] = String(s.note || '').split(':')
    desc = <><BookLink id={s.book_id} title={s.title} /><span className="muted ell">· {fmt} {typeof s.old === 'string' ? s.old : ''} — {BROKEN_WHY()[why] || why}</span></>
    acts = <button className="btn sm ghost" disabled={busy} onClick={() => onReject([s.id])}>{t('忽略')}</button>
  }
  return <div className="ibx-row other"><span className="desc">{desc}</span><span className="acts">{acts}</span></div>
}
