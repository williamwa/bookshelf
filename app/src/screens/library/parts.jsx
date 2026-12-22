// Library screen shared bits (W1): detail cache, row registry, cover component, formatting helpers.
import { memo, useEffect, useState, useSyncExternalStore } from 'react'
import { bookDetail, coverUrl, onLibraryChanged, readingMeta, useReadingVersion } from '../../api.js'
import { hash } from '../../mock.js'
import { GenCover, Icon, wip, MOD, isMac } from '../../ui/kit.jsx'
import { nav, get, openOverlay } from '../../store.js'
import { canEdit, startEdit, trashBooks } from './edit.js'
import { listMenu, menuIds, removeFromList, shelfOfFilter } from './shelves.js'
import { sendToDevice } from '../devices/devices.js'
import { t, tn } from '../../i18n.js'
import { openKindle, openConvert } from '../send/send.js'

// ---- rows seen by the library view (id → {id,title,authors,cover,v}); lets the inspector paint instantly ----
export const rowById = new Map()
export function rememberRows(rows) { for (const r of rows || []) if (r && r.id != null) rowById.set(r.id, r) }

// ---- bookDetail cache (cleared when Calibre changes on disk) ----
const details = new Map() // id → {p, d}
let epoch = 0
const subs = new Set()
const emit = () => subs.forEach(f => f())
onLibraryChanged(() => { details.clear(); epoch++; emit() })

export function peekDetail(id) { return details.get(id)?.d }
export function getDetail(id) {
  let e = details.get(id)
  if (!e) {
    e = { d: undefined, p: null }
    e.p = bookDetail(id).then(d => { e.d = d || null; return e.d }, () => { e.d = null; return null })
    details.set(id, e)
    if (details.size > 3000) details.delete(details.keys().next().value)
  }
  return e.p
}
export function useLibEpoch() { return useSyncExternalStore(f => (subs.add(f), () => subs.delete(f)), () => epoch) }

/** Details for a (small) list of ids; re-renders as they arrive. Returns Map id→detail. */
export function useDetails(ids, max = 60) {
  const ep = useLibEpoch()
  const [, setTick] = useState(0)
  const key = ids.slice(0, max).join(',')
  useEffect(() => {
    let alive = true
    const want = ids.slice(0, max).filter(id => peekDetail(id) === undefined)
    if (want.length) Promise.all(want.map(getDetail)).then(() => alive && setTick(x => x + 1))
    return () => { alive = false }
  }, [key, ep]) // eslint-disable-line react-hooks/exhaustive-deps
  const m = new Map()
  for (const id of ids.slice(0, max)) { const d = peekDetail(id); if (d) m.set(id, d) }
  return m
}

// ---- formatting ----
export const SIZES = [92, 116, 140, 172, 214]
// Getters so labels re-translate on every read.
export const STATUS_T = { get want() { return t('想读') }, get reading() { return t('在读') }, get done() { return t('读完') } }
export const firstAuthor = a => (Array.isArray(a) ? a[0] : String(a || '').split(/\s*&\s*/)[0]) || ''
export const authorsText = a => Array.isArray(a) ? a.join(' & ') : String(a || '')
export function fmtSize(n) {
  if (!n && n !== 0) return ''
  if (n < 1024) return n + ' B'
  if (n < 1024 * 1024) return (n / 1024).toFixed(0) + ' KB'
  return (n / 1024 / 1024).toFixed(n < 10 * 1024 * 1024 ? 1 : 0) + ' MB'
}
export function ago(iso) {
  if (!iso) return ''
  const ms = Date.parse(iso); if (isNaN(ms)) return ''
  const d = Math.floor((Date.now() - ms) / 86400e3)
  if (d < 1) return t('今天')
  if (d < 10) return tn('{n} 天前', d)
  const dt = new Date(ms)
  return dt.getFullYear() + '-' + String(dt.getMonth() + 1).padStart(2, '0')
}
export const year = iso => { const y = String(iso || '').slice(0, 4); return /^\d{4}$/.test(y) && y !== '0101' && +y >= 1000 ? y : '' }
export function Stars({ rating = 0, size, onPick }) {
  const n = Math.max(0, Math.min(5, Math.round((rating || 0) / 2)))
  return <span className="lib-stars" style={size ? { fontSize: size } : null}>
    {[1, 2, 3, 4, 5].map(k => <span key={k} className={k <= n ? '' : 'o'} onClick={onPick ? e => { e.stopPropagation(); onPick(k) } : undefined}>★</span>)}
  </span>
}
export function Hl({ text, q }) {
  const s = String(text ?? '')
  const w = (q || '').trim().split(/\s+/)[0]
  if (!w) return s
  const i = s.toLowerCase().indexOf(w.toLowerCase())
  if (i < 0) return s
  return <>{s.slice(0, i)}<mark>{s.slice(i, i + w.length)}</mark>{s.slice(i + w.length)}</>
}
export const phColor = title => `hsl(${hash(String(title || '')) % 360} 22% 72%)`

/** Minimal HTML sanitizer for Calibre comments (strip scripts, handlers, js: urls). */
export function sanitize(html) {
  if (!html) return ''
  try {
    const doc = new DOMParser().parseFromString(String(html), 'text/html')
    doc.querySelectorAll('script,style,iframe,object,embed,link,meta,form,input,button,textarea,select').forEach(n => n.remove())
    doc.body.querySelectorAll('*').forEach(n => {
      for (const a of [...n.attributes]) {
        const k = a.name.toLowerCase(), v = a.value.trim().toLowerCase()
        if (k.startsWith('on') || k === 'style' || ((k === 'href' || k === 'src' || k === 'xlink:href') && !/^(https?:|#|mailto:)/.test(v))) n.removeAttribute(a.name)
      }
      if (n.tagName === 'A') { n.setAttribute('target', '_blank'); n.setAttribute('rel', 'noreferrer') }
    })
    return doc.body.innerHTML
  } catch { return '' }
}

// ---- cover with status badge + progress (prototype .cover/.badge-st/.prog) ----
export const Cover = memo(function Cover({ id, title, authors, cover, v, w, badges = true, eager = false }) {
  const url = coverUrl({ id, cover, v })
  const [bad, setBad] = useState(null)
  const h = Math.round(w * 1.5)
  return <div className="lib-cv" style={{ width: w, height: h, background: phColor(title) }}>
    {url && bad !== url
      ? <img key={url} src={url} alt="" loading={eager ? 'eager' : 'lazy'} decoding="async" draggable={false}
          onLoad={e => e.currentTarget.classList.add('ld')} onError={() => setBad(url)} />
      : <GenCover title={title || t('未命名')} author={firstAuthor(authors)} width={w} />}
    {badges && <ReadingBadge id={id} />}
  </div>
})

/** Status badge + progress strip. Subscribes to the reading store on its own, so a status/progress
 *  change re-renders only these tiny nodes, not the (memoized) covers of the virtualized wall. */
function ReadingBadge({ id }) {
  useReadingVersion()
  const m = readingMeta(id)
  if (m.status === 'reading') return <>
    <span className="badge-st" title={t('在读 {pct}%', { pct: m.progress })}>
      <svg viewBox="0 0 16 16"><circle cx="8" cy="8" r="6" fill="none" stroke="rgba(255,255,255,.35)" strokeWidth="2.4" />
        <circle cx="8" cy="8" r="6" fill="none" stroke="#fff" strokeWidth="2.4" strokeDasharray={`${(m.progress / 100 * 37.7).toFixed(1)} 40`} transform="rotate(-90 8 8)" /></svg></span>
    <div className="prog"><i style={{ width: m.progress + '%' }} /></div>
  </>
  if (m.status === 'done') return <span className="badge-st" title={t('读完')}><Icon name="done" style={{ strokeWidth: 2.2 }} /></span>
  return null
}

/** Progress / status cell for list rows (own subscription, same reason as ReadingBadge). */
export function ReadingCell({ id }) {
  useReadingVersion()
  const m = readingMeta(id)
  if (m.status === 'done') return <span className="muted">✓ {t('读完')}</span>
  if (m.progress) return <><span className="pbar"><i style={{ width: m.progress + '%' }} /></span>{m.progress}%</>
  if (m.status === 'want') return <span className="muted">{t('想读')}</span>
  if (m.status === 'reading') return <span className="muted">{t('在读')}</span>
  return null
}

/** Context-menu items for a book (W4 ContextMenu contract: {label, icon?, kbd?, run} | {sep:true}). */
const curList = () => { const r = get().route, s = r.name === 'library' && shelfOfFilter(r.params.filter); return s?.kind === 'manual' ? s : null }
export function bookMenu(row, n = 1) {
  const multi = n > 1
  const own = canEdit()
  const ids = () => { const sel = get().selection; return multi && sel.includes(row.id) ? sel : [row.id] }
  return [
    { label: multi ? tn('打开（共选中 {n} 本）', n) : t('打开'), icon: 'book', kbd: '↵', run: () => nav('book', { id: row.id, title: row.title }) },
    { label: t('阅读'), icon: 'read', kbd: 'Space', run: () => nav('reader', { id: row.id, title: row.title }) },
    { sep: true },
    { label: multi ? tn('发送 {n} 本到设备', n) : t('发送到设备'), icon: 'dev', kbd: MOD + '⇧D', run: () => sendToDevice(ids()) },
    { label: multi ? tn('发送 {n} 本到 Kindle…', n) : t('发送到 Kindle…'), icon: 'mail', run: () => openKindle(ids()) },
    { label: multi ? tn('批量编辑 {n} 本', n) : t('编辑元数据'), icon: 'edit', kbd: 'F2', run: () => startEdit(ids()) },
    ...(get().lib?.kind === 'bookshelf' ? [ // M2 slice 5: online metadata (F-204), merge (F-206)
      multi ? { label: tn('合并 {n} 本…', n), icon: 'list', run: () => openOverlay('merge', { ids: get().selection.slice(0, 10) }) }
        : { label: t('联网补全元数据…'), icon: 'search', run: () => openOverlay('online', { id: row.id }) },
    ] : []),
    { label: multi ? tn('转换 {n} 本的格式…', n) : t('转换格式…'), icon: 'sync', run: () => openConvert(ids()) },
    { label: t('加入书单…'), icon: 'list', kbd: MOD + 'L', run: () => listMenu(menuIds(row)) },
    ...(curList() ? [{ label: multi ? tn('从书单移除 {n} 本', n) : t('从书单移除'), icon: 'x', run: () => removeFromList(curList(), menuIds(row)) }] : []),
    { sep: true },
    { label: isMac ? t('在 Finder 中显示') : t('在文件夹中显示'), icon: 'folder', run: () => wip(isMac ? t('在 Finder 中显示') : t('在文件夹中显示')) },
    { sep: true },
    { label: multi ? tn('移到废纸篓（{n} 本）', n) : t('移到废纸篓'), icon: 'trash', kbd: '⌫', danger: true, disabled: !own, run: () => trashBooks(ids()) },
  ]
}
