// Shared UI kit. Owned by foundation; workers may ADD icons to ICONS (append only).
import { useEffect, useState } from 'react'
import { genCover } from '../mock.js'
import { t } from '../i18n.js'

// 16×16 stroke icons, same style as design/*.html
export const ICONS = {
  pulse: '<path d="M1.5 8.5h3l2-5 3 9 2-4h3"/>',
  home: '<path d="M2.5 7 8 2.5 13.5 7v6a.5.5 0 0 1-.5.5H3a.5.5 0 0 1-.5-.5Z"/>',
  lib: '<path d="M3 2.5v11M6 2.5v11M9.5 3l3 10"/>',
  inbox: '<path d="M2.5 9h3l1 2h3l1-2h3M3.5 3.5h9l1 5.5v4H2.5V9Z"/>',
  note: '<path d="M3 13.5h10M10.5 2.5l2 2-7 7H3.5v-2Z"/>',
  read: '<circle cx="8" cy="8" r="5.5"/><path d="M8 2.5V8l3.5 2"/>',
  want: '<path d="M4 2.5h8v11l-4-3-4 3Z"/>',
  done: '<path d="m3 8.5 3 3 7-7"/>',
  user: '<circle cx="8" cy="5.5" r="2.5"/><path d="M3 13.5a5 5 0 0 1 10 0"/>',
  series: '<rect x="2.5" y="3" width="3" height="10"/><rect x="6.5" y="3" width="3" height="10"/><path d="m11 3.5 2.5.6-2 9.4"/>',
  tag: '<path d="M2.5 2.5h5l6 6-5 5-6-6Z"/><circle cx="5.5" cy="5.5" r=".8"/>',
  list: '<path d="M5.5 4h8M5.5 8h8M5.5 12h8M2.5 4h.5M2.5 8h.5M2.5 12h.5"/>',
  grid: '<rect x="2.5" y="2.5" width="4" height="4"/><rect x="9.5" y="2.5" width="4" height="4"/><rect x="2.5" y="9.5" width="4" height="4"/><rect x="9.5" y="9.5" width="4" height="4"/>',
  smart: '<path d="M8 2v3M8 11v3M2 8h3M11 8h3M4 4l2 2M10 10l2 2M12 4l-2 2M6 10l-2 2"/>',
  dev: '<rect x="4" y="1.5" width="8" height="13" rx="1.5"/><path d="M7 12.5h2"/>',
  mail: '<rect x="2" y="3.5" width="12" height="9" rx="1"/><path d="m2.5 4 5.5 4.5L13.5 4"/>',
  gear: '<circle cx="8" cy="8" r="2"/><path d="M8 1.5v2M8 12.5v2M1.5 8h2M12.5 8h2M3.4 3.4l1.4 1.4M11.2 11.2l1.4 1.4M12.6 3.4l-1.4 1.4M4.8 11.2l-1.4 1.4"/>',
  search: '<circle cx="7" cy="7" r="4.5"/><path d="m10.5 10.5 3 3"/>',
  side: '<rect x="1.5" y="2.5" width="13" height="11" rx="2"/><path d="M5.5 2.5v11"/>',
  insp: '<rect x="1.5" y="2.5" width="13" height="11" rx="2"/><path d="M10.5 2.5v11"/>',
  back: '<path d="m10 3-5 5 5 5"/>', fwd: '<path d="m6 3 5 5-5 5"/>',
  plus: '<path d="M8 3v10M3 8h10"/>', x: '<path d="m4 4 8 8M12 4l-8 8"/>',
  sun: '<circle cx="8" cy="8" r="3"/><path d="M8 1.5v1.5M8 13v1.5M1.5 8H3M13 8h1.5M3.4 3.4l1 1M11.6 11.6l1 1M12.6 3.4l-1 1M4.4 11.6l-1 1"/>',
  moon: '<path d="M13 9.5A5.5 5.5 0 1 1 6.5 3a4.5 4.5 0 0 0 6.5 6.5Z"/>',
  more: '<circle cx="3.5" cy="8" r=".8"/><circle cx="8" cy="8" r=".8"/><circle cx="12.5" cy="8" r=".8"/>',
  import: '<path d="M8 2.5v8M4.5 7 8 10.5 11.5 7M2.5 13.5h11"/>',
  export: '<path d="M8 10.5v-8M4.5 6 8 2.5 11.5 6M2.5 13.5h11"/>',
  star: '<path d="m8 2 1.8 3.8 4.2.5-3.1 2.9.8 4.1L8 11.3l-3.7 2 .8-4.1L2 6.3l4.2-.5Z"/>',
  book: '<path d="M2.5 3.5c2-1 4-1 5.5.5 1.5-1.5 3.5-1.5 5.5-.5v9c-2-1-4-1-5.5.5-1.5-1.5-3.5-1.5-5.5-.5Z"/><path d="M8 4v9"/>',
  toc: '<path d="M2.5 4h11M2.5 8h11M2.5 12h7"/>',
  sparkle: '<path d="M8 2 9.3 6.7 14 8l-4.7 1.3L8 14l-1.3-4.7L2 8l4.7-1.3Z"/>',
  copy: '<rect x="5" y="5" width="8.5" height="8.5" rx="1.5"/><path d="M3 10.5V3.5A1 1 0 0 1 4 2.5h6.5"/>',
  trash: '<path d="M3 4.5h10M6.5 4.5v-2h3v2M4.5 4.5l.5 9h6l.5-9"/>',
  edit: '<path d="M10.5 2.5l3 3-8 8h-3v-3Z"/>',
  sync: '<path d="M13 6A5 5 0 0 0 3.5 4.5M3 10a5 5 0 0 0 9.5 1.5"/><path d="M13 2.5V6H9.5M3 13.5V10h3.5"/>',
  folder: '<path d="M2 4.5a1 1 0 0 1 1-1h3.5l1.5 1.5h5a1 1 0 0 1 1 1v6.5a1 1 0 0 1-1 1H3a1 1 0 0 1-1-1Z"/>',
  keyboard: '<rect x="1.5" y="4" width="13" height="8" rx="1.5"/><path d="M4 7h.5M6.5 7H7M9 7h.5M11.5 7h.5M5 9.5h6"/>',
}
// directional icons: mirrored when the UI is right-to-left (base.css [dir=rtl] .rtl-flip)
const FLIP = new Set(['back', 'fwd', 'side', 'insp', 'list', 'toc'])
export function Icon({ name, size = 16, style, className = '' }) {
  return <svg className={'i ' + (FLIP.has(name) ? 'rtl-flip ' : '') + className} viewBox="0 0 16 16" width={size} height={size} style={style}
    dangerouslySetInnerHTML={{ __html: ICONS[name] || ICONS.more }} />
}

// ---- toasts ----
let push = null
export function toast(msg, opts = {}) { push?.({ id: Math.random(), msg, ...opts }) }
/** Feature not built yet: show "「xx」开发中". Use as onClick={() => wip('批量编辑')} */
export function wip(feature) { toast(t('「{feature}」开发中', { feature }), { icon: 'smart' }) }
export function Toaster() {
  const [list, setList] = useState([])
  useEffect(() => {
    push = it => { setList(l => [...l.slice(-3), it]); setTimeout(() => setList(l => l.filter(x => x !== it)), it.ms || 3500) }
    return () => { push = null }
  }, [])
  return <div className="toasts">{list.map(it =>
    <div className="toast" key={it.id}>{it.icon && <Icon name={it.icon} />}<span>{it.msg}</span>
      {it.action && <button onClick={() => { it.action.run(); setList(l => l.filter(x => x !== it)) }}>{it.action.label}</button>}
      {it.undo && <button onClick={() => { it.undo(); setList(l => l.filter(x => x !== it)) }}>{t('撤销')}</button>}</div>)}</div>
}

/** Generated cover for books without one: colour block + serif title (UI.md §8). */
export function GenCover({ title, author, width = 140, className = '' }) {
  const g = genCover(title, author)
  return <div className={'gencover style' + g.style + ' ' + className} style={{ background: g.bg, width, height: Math.round(width * 1.5), '--cw': width + 'px' }}>
    <div className="t">{title}</div>{g.style === 0 && <div className="rule" />}<div className="a">{author}</div>
  </div>
}

export function Kbd({ children }) { return <kbd>{children}</kbd> }
export const isMac = /Mac/.test(navigator.platform)
export const MOD = isMac ? '⌘' : 'Ctrl+'
