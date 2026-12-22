// W3 shared form controls + cover, used by Settings / Devices / Notes / Home. Classes prefixed `ctl-`.
import { useState, useSyncExternalStore } from 'react'
import { coverUrl } from '../../api.js'
import { GenCover } from '../../ui/kit.jsx'
import { t } from '../../i18n.js'
import './controls.css'

export function Toggle({ on, onChange, disabled, title }) {
  return <button type="button" role="switch" aria-checked={!!on} title={title} disabled={disabled}
    className={'ctl-toggle' + (on ? ' on' : '')} onClick={() => onChange?.(!on)} />
}

/** options: [[value, label], ...] */
export function Seg({ value, options, onChange, small }) {
  return <span className={'ctl-seg' + (small ? ' sm' : '')} role="radiogroup">
    {options.map(([v, label]) => <button type="button" key={String(v)} role="radio" aria-checked={v === value}
      className={v === value ? 'on' : ''} onClick={() => onChange?.(v)}>{label}</button>)}
  </span>
}

export function Select({ value, options, onChange, style }) {
  return <select className="ctl-select" value={value} style={style} onChange={e => onChange?.(e.target.value)}>
    {options.map(o => Array.isArray(o) ? <option key={o[0]} value={o[0]}>{o[1]}</option> : <option key={o} value={o}>{o}</option>)}
  </select>
}

export function Check({ on, onChange, children, disabled }) {
  return <label className={'ctl-check' + (on ? ' on' : '') + (disabled ? ' dis' : '')}>
    <input type="checkbox" checked={!!on} disabled={disabled} onChange={e => onChange?.(e.target.checked)} />
    <span className="box"><svg viewBox="0 0 16 16"><path d="m3.5 8.5 3 3 6-7" /></svg></span>
    <span>{children}</span>
  </label>
}

/** Settings-style row: label (+hint) on the left, control on the right. */
export function Row({ label, hint, children, top }) {
  return <div className={'ctl-row' + (top ? ' top' : '')}>
    <div className="lb"><div>{label}</div>{hint && <small>{hint}</small>}</div>
    <div className="ct">{children}</div>
  </div>
}

export function Pill({ kind = 'ok', children }) { return <span className={'ctl-pill ' + kind}>{children}</span> }

/** Real cover (thumbnail protocol) with generated-cover fallback. row: {id,title,authors,cover,v} */
export function Cover({ row, width = 110, progress, className = '' }) {
  const [bad, setBad] = useState(false)
  const url = !bad && row ? coverUrl(row) : null
  const title = row?.title || t('未命名'), author = Array.isArray(row?.authors) ? row.authors.join(' & ') : (row?.authors || '')
  return <div className={'ctl-cover ' + className} style={{ width, height: Math.round(width * 1.5) }}>
    {url ? <img src={url} alt="" loading="lazy" draggable={false} onError={() => setBad(true)} />
      : <GenCover title={title} author={author} width={width} />}
    {progress > 0 && progress < 100 && <div className="pg"><i style={{ width: progress + '%' }} /></div>}
  </div>
}

// ---- session-local prefs for visual-only settings (survive tab switches / remounts) ----
const local = {}
const subs = new Set()
export function useLocal(key, init) {
  const v = useSyncExternalStore(f => (subs.add(f), () => subs.delete(f)), () => local[key])
  const setV = nv => { local[key] = typeof nv === 'function' ? nv(local[key] ?? init) : nv; subs.forEach(f => f()) }
  return [v === undefined ? init : v, setV]
}

export function ago(iso) {
  const ms = Date.parse(iso); if (!ms) return ''
  const d = Math.floor((Date.now() - ms) / 86400e3)
  if (d <= 0) return t('今天'); if (d === 1) return t('昨天'); if (d < 7) return t('{n} 天前', { n: d })
  const dt = new Date(ms); return `${dt.getUTCMonth() + 1}-${String(dt.getUTCDate()).padStart(2, '0')}`
}
