// Context menu overlay. Owned by W4.
// Usage: openOverlay('contextmenu', {x: e.clientX, y: e.clientY, items: [{label, icon?, kbd?, run, danger?, disabled?} | {sep:true} | {header:'…'}]})
import { useEffect, useLayoutEffect, useRef, useState } from 'react'
import { closeOverlay } from '../store.js'
import { Icon } from './kit.jsx'
import { t } from '../i18n.js'
import './palette.css'

const usable = it => it && !it.sep && !it.header && !it.disabled

export function ContextMenu({ x = 0, y = 0, items = [] }) {
  const list = Array.isArray(items) ? items.filter(Boolean) : []
  const ref = useRef(null)
  const [pos, setPos] = useState({ left: x, top: y, ready: false })
  const [on, setOnState] = useState(-1)
  const onRef = useRef(-1), openedAt = useRef(performance.now())
  const setOn = v => { const n = typeof v === 'function' ? v(onRef.current) : v; onRef.current = n; setOnState(n) }

  // clamp to viewport (flip left/up when it would overflow)
  useLayoutEffect(() => {
    const el = ref.current; if (!el) return
    const r = el.getBoundingClientRect(), W = innerWidth, H = innerHeight, m = 8
    let left = x, top = y
    if (left + r.width > W - m) left = Math.max(m, x - r.width)
    if (top + r.height > H - m) top = Math.max(m, Math.min(y - r.height, H - m - r.height))
    setPos({ left: Math.max(m, left), top: Math.max(m, top), ready: true })
    el.focus({ preventScroll: true })
  }, [x, y])

  useEffect(() => {
    const onBlur = () => closeOverlay()
    const onResize = () => closeOverlay()
    addEventListener('blur', onBlur); addEventListener('resize', onResize)
    // capture-phase keyboard so screen-level handlers (library arrows/Enter) don't also fire
    const onKey = e => {
      const k = e.key
      if (k === 'Escape') { e.preventDefault(); e.stopPropagation(); closeOverlay(); return }
      if (k === 'ArrowDown' || k === 'ArrowUp' || k === 'Home' || k === 'End') {
        e.preventDefault(); e.stopPropagation()
        setOn(cur => {
          const n = list.length; if (!n) return -1
          if (k === 'Home' || k === 'End') {
            const order = [...list.keys()]; if (k === 'End') order.reverse()
            return order.find(i => usable(list[i])) ?? -1
          }
          const d = k === 'ArrowDown' ? 1 : -1
          let i = cur < 0 ? (d > 0 ? -1 : n) : cur
          for (let s = 0; s < n; s++) { i = (i + d + n) % n; if (usable(list[i])) return i }
          return cur
        })
        return
      }
      if (k === 'Enter' || k === ' ') {
        e.preventDefault(); e.stopPropagation()
        if (onRef.current >= 0) activate(list[onRef.current])
        return
      }
      if (k === 'Tab') { e.preventDefault(); e.stopPropagation(); return }
      // type-ahead: first letter of a label
      if (k.length === 1 && !e.metaKey && !e.ctrlKey && !e.altKey) {
        const i = list.findIndex(it => usable(it) && String(it.label || '').toLowerCase().startsWith(k.toLowerCase()))
        if (i >= 0) { e.preventDefault(); e.stopPropagation(); setOn(i) }
      }
    }
    addEventListener('keydown', onKey, true)
    return () => { removeEventListener('blur', onBlur); removeEventListener('resize', onResize); removeEventListener('keydown', onKey, true) }
  }, [items]) // eslint-disable-line react-hooks/exhaustive-deps

  function activate(it) {
    if (!usable(it)) return
    closeOverlay()
    try { it.run?.() } catch (e) { console.warn('context menu', e) }
  }

  return <>
    <div className="ctxm-catch" onMouseDown={e => { e.preventDefault(); closeOverlay() }}
      onContextMenu={e => { e.preventDefault(); closeOverlay() }} onWheel={() => closeOverlay()} />
    <div ref={ref} className="ctxm" role="menu" tabIndex={-1}
      style={{ left: pos.left, top: pos.top, visibility: pos.ready ? 'visible' : 'hidden' }}
      onContextMenu={e => e.preventDefault()} onMouseLeave={() => setOn(-1)}>
      {list.map((it, i) => {
        if (it.sep) return <div key={i} className="sep" role="separator" />
        if (it.header) return <div key={i} className="hdr">{it.header}</div>
        const cls = 'mi' + (i === on ? ' on' : '') + (it.danger ? ' danger' : '') + (it.disabled ? ' dis' : '')
        return <div key={i} className={cls} role="menuitem" aria-disabled={!!it.disabled}
          onMouseEnter={() => setOn(usable(it) ? i : -1)}
          onClick={() => activate(it)}
          onMouseUp={e => { if (e.button === 2 && performance.now() - openedAt.current > 300) activate(it) }}>
          {it.icon ? <Icon name={it.icon} /> : <span style={{ width: 15, flex: 'none' }} />}
          <span className="lbl">{it.label}</span>
          {it.kbd && <span className="kb">{it.kbd}</span>}
        </div>
      })}
      {!list.length && <div className="mi dis"><span className="lbl">{t('无可用操作')}</span></div>}
    </div>
  </>
}
