// Reader screen (UI.md §4.4–4.6), ported from design/reader.html. Rendered full-window (no shell).
// Content: real file via foliate-js when bookfile:// serves it; otherwise the built-in demo book.
import { useEffect, useLayoutEffect, useMemo, useRef, useState } from 'react'
import { get, goBack, nav } from '../../store.js'
import { bookDetail, bookFileUrl } from '../../api.js'
import { Icon, toast, wip, MOD } from '../../ui/kit.jsx'
import { DemoEngine } from './demoEngine.js'
import { FoliateEngine } from './foliateEngine.js'
import { DEFAULT_TYPO, FONTS, HL, HL_KEYS, HL_NAMES, READABLE, THEMES } from './consts.js'
import { t } from '../../i18n.js'
import './reader.css'

const LS_TYPO = 'bs-reader-typo'
const lsGet = (k, d) => { try { const v = JSON.parse(localStorage.getItem(k)); return v ?? d } catch { return d } }
const lsSet = (k, v) => { try { localStorage.setItem(k, JSON.stringify(v)) } catch {} }

async function loadBookFile(id, want) {
  const d = await bookDetail(id).catch(() => null)
  const fmts = (d?.formats || []).map(f => String(f?.fmt || '').toUpperCase()).filter(Boolean)
  want = String(want || '').toUpperCase()
  const fmt = READABLE.includes(want) && fmts.includes(want) ? want : READABLE.find(f => fmts.includes(f))
  if (!fmt) return { detail: d, reason: fmts.length ? t('暂不支持在阅读器中打开 {formats}', { formats: fmts.join(' / ') }) : t('这本书没有可读的文件') }
  const url = bookFileUrl(id, fmt)
  if (!url || d?.demo) return { detail: d, reason: t('浏览器预览模式无法读取书库文件') }
  try {
    const res = await fetch(url)
    if (!res.ok) throw new Error(`HTTP ${res.status}`)
    const blob = await res.blob()
    if (!blob.size) throw new Error('empty')
    return { detail: d, fmt, file: new File([blob], `book.${fmt.toLowerCase()}`, { type: blob.type }) }
  } catch (e) {
    console.warn('bookfile', e)
    return { detail: d, reason: t('书库文件服务（bookfile://）暂不可用：{error}', { error: e?.message || e }) }
  }
}

export function Reader({ params = {} }) {
  const id = params.id
  const hostRef = useRef(null), engRef = useRef(null)
  const [typo, setTypo] = useState(() => ({ ...DEFAULT_TYPO, ...lsGet(LS_TYPO, {}) }))
  const typoRef = useRef(typo); typoRef.current = typo
  const [phase, setPhase] = useState('loading')
  const [src, setSrc] = useState(null)            // {kind:'foliate'|'demo', fmt?, reason?}
  const [meta, setMeta] = useState({ title: params.title || '', author: '' })
  const [toc, setToc] = useState([])
  const [loc, setLoc] = useState({ fraction: 0, chapterLabel: '', left: '', minutes: null, ticks: [], tocIdx: -1, tocFracs: null })
  const [hls, setHls] = useState([])
  const [tocOpen, setTocOpen] = useState(false)
  const [notesOpen, setNotesOpen] = useState(false)
  const [side, setSide] = useState(null)          // {kind:'ai'|'dict', text} shown instead of notes list
  const [typoOpen, setTypoOpen] = useState(false)
  const [bar, setBar] = useState(null)            // {mode:'new'|'mark', rect, id?, text?}
  const [noteFor, setNoteFor] = useState(null)    // {id, rect}
  const [fn, setFn] = useState(null)              // footnote popover {rect, text}
  const [idle, setIdle] = useState(false)
  const [help, setHelp] = useState(() => !lsGet('bs-reader-help-off', false))

  // ---------- engine callbacks (always call latest closures) ----------
  const cbRef = useRef({})
  const cb = useMemo(() => Object.fromEntries(['relocate', 'select', 'mark', 'pointerDown', 'footnote', 'key', 'activity']
    .map(k => [k, (...a) => cbRef.current[k]?.(...a)])), [])

  // ---------- open book ----------
  useEffect(() => {
    let dead = false, eng = null
    setPhase('loading'); setHls([]); setBar(null); setNoteFor(null); setSide(null)
    ;(async () => {
      let r = { reason: t('没有指定书籍') }
      if (id != null) r = await loadBookFile(id, params.fmt).catch(e => ({ reason: String(e) }))
      if (dead) return
      if (r.detail) setMeta(m => ({ title: r.detail.title || m.title, author: (r.detail.authors || []).join(' & ') }))
      let info = null
      if (r.file) {
        try {
          eng = new FoliateEngine(hostRef.current, cb, { file: r.file, saved: lsGet(`bs-rd-hl-${id}`, []), lastLocation: lsGet(`bs-rd-pos-${id}`, null) })
          info = await eng.open(typoRef.current)
          if (dead) { eng.destroy(); return }
          setSrc({ kind: 'foliate', fmt: r.fmt })
          setHls(lsGet(`bs-rd-hl-${id}`, []).filter(h => h?.id))
        } catch (e) {
          console.warn('foliate open', e); try { eng?.destroy() } catch {}
          eng = null; r.reason = t('无法解析 {fmt} 文件（{error}）', { fmt: r.fmt, error: e?.message || e })
        }
      }
      if (!eng) {
        eng = new DemoEngine(hostRef.current, cb)
        info = await eng.open(typoRef.current)
        if (dead) { eng.destroy(); return }
        setSrc({ kind: 'demo', reason: r.reason })
        setHls(info.highlights || [])
      }
      engRef.current = eng
      setMeta(m => ({ title: (eng.kind === 'demo' ? info.title : info.title || m.title) || m.title, author: (eng.kind === 'demo' ? info.author : m.author || info.author) || '' }))
      setToc(info.toc || [])
      setPhase('ready')
    })()
    return () => { dead = true; engRef.current = null; try { eng?.destroy() } catch {} }
  }, [id, params.fmt, cb])

  useEffect(() => { lsSet(LS_TYPO, typo); engRef.current?.setTypo(typo) }, [typo])
  useEffect(() => { if (src?.kind === 'foliate' && id != null) lsSet(`bs-rd-hl-${id}`, hls) }, [hls, src, id])
  useEffect(() => { if (src?.kind === 'foliate' && id != null && loc.cfi) lsSet(`bs-rd-pos-${id}`, loc.cfi) }, [loc.cfi, src, id])

  // ---------- actions ----------
  const eng = () => engRef.current
  const exit = () => { if (get().back.length) goBack(); else nav('library', { filter: 'all' }) }
  const closePops = () => { setBar(null); setFn(null); setNoteFor(null) }

  const addHL = color => {
    const h = eng()?.highlight(color)
    if (!h) return null
    setHls(l => [...l, { ...h, note: '', time: t('刚刚') }])
    setBar(null)
    return h.id
  }
  const pickColor = color => {
    if (bar?.mode === 'mark') {
      eng()?.recolor(bar.id, color)
      setHls(l => l.map(h => h.id === bar.id ? { ...h, color } : h)); setBar(null)
    } else addHL(color)
  }
  const openNote = () => {
    const nid = bar?.mode === 'mark' ? bar.id : addHL('yellow')
    if (nid) setNoteFor({ id: nid, rect: bar.rect })
    setBar(null)
  }
  const saveNote = (nid, text) => {
    setHls(l => l.map(h => h.id === nid ? { ...h, note: text } : h))
    eng()?.setNote(nid, !!text)
    setNoteFor(null)
    if (text) toast(t('批注已保存（本机暂存，M2 写入书库）'), { icon: 'note' })
  }
  const copyText = text => {
    const quote = `“${(text || '').trim()}”\n—— ${meta.author ? meta.author + '《' + meta.title + '》' : '《' + meta.title + '》'}`
    navigator.clipboard?.writeText(quote).catch(() => {})
    toast(t('已复制（附出处）'), { icon: 'copy' })
  }
  const onCopy = () => {
    const txt = bar?.mode === 'mark' ? hls.find(h => h.id === bar.id)?.text : bar?.text
    copyText(txt); eng()?.clearSelection(); setBar(null)
  }
  const delHL = hid => {
    eng()?.remove(hid); setHls(l => l.filter(h => h.id !== hid)); setBar(null)
    toast(t('已删除高亮'), { icon: 'trash' })
  }
  const explain = kind => {
    setSide({ kind, text: (bar?.text || '').trim() }); setNotesOpen(true); setBar(null)
  }
  const bookmark = () => toast(t('已添加书签 · {pct}%（演示，M2 保存）', { pct: Math.round(loc.fraction * 100) }), { icon: 'want' })

  // ---------- keyboard ----------
  const onKey = e => {
    if (get().overlay) return
    const tgt = e.target, tag = tgt?.tagName || ''
    if (/INPUT|TEXTAREA|SELECT/.test(tag) || tgt?.isContentEditable) return
    const mod = e.metaKey || e.ctrlKey, k = e.key
    wake()
    if (mod) {
      if (k.toLowerCase() === 'f') { e.preventDefault(); wip(t('书内搜索')) }
      else if (k.toLowerCase() === 'd') { e.preventDefault(); bookmark() }
      return
    }
    if (e.altKey) return
    if (/^[1-5]$/.test(k) && eng()?.hasSelection()) { e.preventDefault(); addHL(HL_KEYS[+k - 1]); return }
    if (k === 'ArrowRight' || k === 'PageDown' || (k === ' ' && !e.shiftKey)) { e.preventDefault(); closePops(); k === 'ArrowRight' ? eng()?.right() : eng()?.next() }
    else if (k === 'ArrowLeft' || k === 'PageUp' || (k === ' ' && e.shiftKey)) { e.preventDefault(); closePops(); k === 'ArrowLeft' ? eng()?.left() : eng()?.prev() }
    else if (k === 't' || k === 'T') setTocOpen(v => !v)
    else if (k === 'n' || k === 'N') { setSide(null); setNotesOpen(v => !v) }
    else if (k === 'a' || k === 'A') setTypoOpen(v => !v)
    else if (k === 'Escape') {
      e.preventDefault()
      if (bar || noteFor || fn || typoOpen) { closePops(); setTypoOpen(false); eng()?.clearSelection() }
      else exit()
    }
  }

  // ---------- idle auto-hide ----------
  const idleT = useRef(0)
  const popsRef = useRef(false); popsRef.current = !!(bar || noteFor || typoOpen || fn)
  const wake = () => {
    setIdle(false); clearTimeout(idleT.current)
    idleT.current = setTimeout(() => { if (!popsRef.current) setIdle(true) }, 2500)
  }
  useEffect(() => {
    const k = e => cbRef.current.key(e)
    const w = () => cbRef.current.activity()
    addEventListener('keydown', k); addEventListener('mousemove', w); addEventListener('mousedown', w)
    w()
    return () => { removeEventListener('keydown', k); removeEventListener('mousemove', w); removeEventListener('mousedown', w); clearTimeout(idleT.current) }
  }, [])

  cbRef.current = {
    relocate: l => setLoc(l),
    select: ({ rect, text }) => { setFn(null); setBar({ mode: 'new', rect, text }) },
    mark: ({ id: mid, rect }) => setBar({ mode: 'mark', id: mid, rect }),
    pointerDown: () => { setBar(null); setFn(null); setTypoOpen(false); setNoteFor(null) },
    footnote: f => setFn(f),
    key: onKey,
    activity: wake,
  }

  const cls = ['rd', idle && 'idle', tocOpen && 'toc-open', notesOpen && 'notes-open', typo.layout === 'scroll' && 'scroll'].filter(Boolean).join(' ')
  const th = THEMES[typo.theme] || THEMES.paper
  const pct = Math.round((loc.fraction || 0) * 100)
  const isDemo = src?.kind === 'demo'
  const [hlKeysA, hlKeysB = ''] = t('选中后按 {keys} 直接高亮').split('{keys}')

  return <div className={cls} data-t={typo.theme} style={{ '--rbg': th.bg, '--rfg': th.fg }}>
    <header className="rd-top" data-tauri-drag-region>
      <button className="rd-tbtn" title={t('返回（Esc）')} onClick={exit}><Icon name="back" />{t('书库')}</button>
      <button className={'rd-tbtn' + (tocOpen ? ' on' : '')} title={t('目录（T）')} onClick={() => setTocOpen(v => !v)}><Icon name="toc" /></button>
      <div className="rd-ttl" data-tauri-drag-region>
        <b>{meta.title || t('阅读器')}</b>{loc.chapterLabel ? <> · <span>{loc.chapterLabel}</span></> : null}
        {isDemo && <span className="rd-badge" title={src.reason || ''}>{t('示例书')}</span>}
        {src?.kind === 'foliate' && src.fmt && <span className="rd-badge fmt">{src.fmt}</span>}
      </div>
      <button className="rd-tbtn" title={t('书内搜索（{key}）', { key: MOD + 'F' })} onClick={() => wip(t('书内搜索'))}><Icon name="search" /></button>
      <button className={'rd-tbtn' + (typoOpen ? ' on' : '')} title={t('排版（A）')} onMouseDown={e => e.stopPropagation()} onClick={() => setTypoOpen(v => !v)}><span className="rd-aa">Aa</span></button>
      <button className={'rd-tbtn' + (notesOpen ? ' on' : '')} title={t('笔记（N）')} onClick={() => { setSide(null); setNotesOpen(v => !v) }}><Icon name="note" /><span className="rd-num">{hls.length}</span></button>
      <button className="rd-tbtn" title={t('书签（{key}）', { key: MOD + 'D' })} onClick={bookmark}><Icon name="want" /></button>
    </header>

    <aside className="rd-panel left">
      <div className="rd-phd"><h3>{t('目录')}</h3><span className="rd-sub">{toc.length ? t('{n} 项', { n: toc.length }) : ''}</span></div>
      <div className="rd-list">
        {!toc.length && <p className="rd-empty">{phase === 'loading' ? t('正在加载…') : t('这本书没有目录')}</p>}
        {toc.map((it, i) => <div key={i} className={'rd-toc' + (i === loc.tocIdx ? ' cur' : '')} style={{ paddingLeft: 16 + it.depth * 14 }}
          onClick={() => { eng()?.goTo(it.target); if (innerWidth < 900) setTocOpen(false) }}>
          <span>{it.label}</span>{loc.tocFracs?.[i] != null && <span className="pg">{Math.round(loc.tocFracs[i] * 100)}%</span>}
        </div>)}
      </div>
    </aside>

    <div className="rd-stage">
      <div className="rd-host" ref={hostRef} />
      {phase === 'loading' && <div className="rd-loading"><i className="spin" />{t('正在打开…')}</div>}
      {typo.layout !== 'scroll' && <>
        <div className="rd-edge l" title={t('上一页')} onClick={() => { closePops(); eng()?.left() }} />
        <div className="rd-edge r" title={t('下一页')} onClick={() => { closePops(); eng()?.right() }} />
      </>}
    </div>

    <NotesPanel open={notesOpen} title={meta.title} hls={hls} cur={loc.chapterLabel} side={side} isDemo={isDemo}
      onClose={() => setNotesOpen(false)} onBack={() => setSide(null)}
      onReveal={h => eng()?.reveal(h.id)} onDelete={h => delHL(h.id)}
      onEdit={(h, rect) => setNoteFor({ id: h.id, rect })} author={meta.author} />

    <footer className="rd-bottom">
      <span className="lbl-l">{loc.left}</span>
      <div className="rd-track" onClick={e => { const r = e.currentTarget.getBoundingClientRect(); eng()?.goToFraction((e.clientX - r.left) / r.width) }}>
        <div className="rail" /><div className="fill" style={{ width: pct + '%' }} />
        {(loc.ticks || []).map((tk, i) => <div key={i} className="tick" style={{ left: (tk.f * 100) + '%' }} title={tk.label} />)}
        <div className="knob" style={{ left: pct + '%' }} />
      </div>
      <span className="lbl-r">{pct}%{loc.minutes ? ' · ' + t('本章剩 {n} 分钟', { n: loc.minutes }) : ''}</span>
    </footer>

    {bar && <SelBar bar={bar} hl={bar.mode === 'mark' ? hls.find(h => h.id === bar.id) : null}
      onColor={pickColor} onNote={openNote} onCopy={onCopy} onDelete={() => delHL(bar.id)}
      onDict={() => explain('dict')} onAI={() => explain('ai')} />}
    {noteFor && <NoteBox key={noteFor.id} at={noteFor.rect} initial={hls.find(h => h.id === noteFor.id)?.note || ''}
      onSave={v => saveNote(noteFor.id, v)} onCancel={() => setNoteFor(null)} />}
    {fn && <div className="rd-fn" style={{ left: Math.max(8, Math.min(innerWidth - 380, fn.rect.left)), top: fn.rect.bottom + 8 }}>{fn.text}</div>}
    {typoOpen && <TypoPanel typo={typo} set={p => setTypo(o => ({ ...o, ...p }))} onClose={() => setTypoOpen(false)} />}

    {help && phase === 'ready' && <div className="rd-help">
      <button className="x" onClick={() => { setHelp(false); lsSet('bs-reader-help-off', true) }}>×</button>
      {isDemo && <div className="why"><b>{t('正在显示示例书')}</b>{params.title ? t('：《{title}》', { title: params.title }) : ''}{src.reason ? t('，{reason}', { reason: src.reason }) : ''}{t('。')}</div>}
      <b>{t('试试：')}</b>{t('选中一段文字 → 点颜色高亮 / ✎ 批注 / ✦ 解释')}<br />
      {t('← → 或点击两侧翻页')} · <kbd>T</kbd> {t('目录')} · <kbd>N</kbd> {t('笔记')} · <kbd>A</kbd> {t('排版')}<br />
      {hlKeysA}<kbd>1</kbd>–<kbd>5</kbd>{hlKeysB}{isDemo ? <> · {t('点击上标 [1] 看脚注')}</> : null}<br />
      {t('停止操作 2.5 秒后界面自动淡出')}
    </div>}
  </div>
}

// ---------- selection toolbar ----------
function SelBar({ bar, hl, onColor, onNote, onCopy, onDelete, onDict, onAI }) {
  const ref = useRef(null)
  const [pos, setPos] = useState({ left: -9999, top: -9999 })
  useLayoutEffect(() => {
    const el = ref.current; if (!el) return
    const r = bar.rect, w = el.offsetWidth, h = el.offsetHeight
    const x = Math.max(8, Math.min(innerWidth - w - 8, r.left + r.width / 2 - w / 2))
    let y = r.top - h - 10; if (y < 54) y = r.bottom + 10
    setPos({ left: x, top: Math.min(innerHeight - h - 8, y) })
  }, [bar])
  const mark = bar.mode === 'mark'
  return <div className="rd-selbar" ref={ref} style={pos} onMouseDown={e => { e.preventDefault(); e.stopPropagation() }}>
    {HL_KEYS.map((k, i) => <button key={k} className={'dot' + (hl?.color === k ? ' cur' : '')} title={t('{name}（{n}）', { name: HL_NAMES[k], n: i + 1 })}
      style={{ background: HL[k] }} onClick={() => onColor(k)} />)}
    <span className="sep" />
    <button className="ab" onClick={onNote}>✎ {t('批注')}</button>
    <button className="ab" onClick={onCopy}>⧉ {t('复制')}</button>
    {mark ? <button className="ab del" onClick={onDelete}>{t('删除')}</button>
      : <><button className="ab" onClick={onDict}>📖 {t('查词')}</button><button className="ab ai" onClick={onAI}>✦ {t('解释')}</button></>}
  </div>
}

function NoteBox({ at, initial, onSave, onCancel }) {
  const [v, setV] = useState(initial)
  const ta = useRef(null)
  useEffect(() => { ta.current?.focus() }, [])
  const left = Math.max(8, Math.min(innerWidth - 330, at?.left ?? 100)), top = Math.max(54, Math.min(innerHeight - 170, (at?.bottom ?? 100) + 10))
  return <div className="rd-notebox" style={{ left, top }} onMouseDown={e => e.stopPropagation()}>
    <textarea ref={ta} value={v} placeholder={t('写下你的想法…（⌘↵ 保存，支持 #标签）')} onChange={e => setV(e.target.value)}
      onKeyDown={e => {
        e.stopPropagation()
        if (e.key === 'Enter' && (e.metaKey || e.ctrlKey)) onSave(v.trim())
        if (e.key === 'Escape') onCancel()
      }} />
    <div className="row"><span>{t('笔记将在 M2 保存到书库')}</span><span><button className="rd-obtn" onClick={onCancel}>{t('取消')}</button> <button className="rd-pbtn" onClick={() => onSave(v.trim())}>{t('保存')}</button></span></div>
  </div>
}

// ---------- notes / AI side panel ----------
function NotesPanel({ open, title, author, hls, cur, side, isDemo, onClose, onBack, onReveal, onDelete, onEdit }) {
  const [q, setQ] = useState('')
  const [off, setOff] = useState(() => new Set())
  const list = hls.filter(h => !off.has(h.color) && (!q || h.text.includes(q) || (h.note || '').includes(q)))
    .slice().sort((a, b) => (a.order ?? 0) - (b.order ?? 0))
  const groups = []
  for (const h of list) { const g = groups[groups.length - 1]; if (g && g.ch === h.chapter) g.items.push(h); else groups.push({ ch: h.chapter, items: [h] }) }
  const exportMd = () => {
    const md = `# ${title}${author ? ' — ' + author : ''}\n\n` + list.map(h => `> ${h.text}\n${h.note ? '\n' + h.note + '\n' : ''}`).join('\n')
    navigator.clipboard?.writeText(md).catch(() => {})
    toast(t('Markdown 已复制到剪贴板'), { icon: 'export' })
  }
  return <aside className="rd-panel right">
    <div className="rd-phd"><h3>{side ? (side.kind === 'ai' ? '✦ ' + t('解释') : '📖 ' + t('查词')) : t('笔记 · {title}', { title })}</h3>
      <button className="rd-tbtn" onClick={onClose} title={t('关闭（N）')}><Icon name="x" /></button></div>
    {side ? <div className="rd-list">
      <div className="rd-ai">
        <div className="k">{side.kind === 'ai' ? '✦ ' + t('AI 解释（基于选中段落与书名，未发送全文）') : t('系统词典')}</div>
        “{side.text.slice(0, 80)}{side.text.length > 80 ? '…' : ''}”<br /><br />
        {side.kind === 'ai'
          ? (isDemo ? t('这里的“差一点就圆满”是全书反复出现的意象：一百零七级台阶象征一种不完美但持续的坚守，并呼应后文“灯一直亮着”的主题。') : t('这段文字的上下文解释会显示在这里。'))
          : t('〔词典释义会显示在这里：读音、词性、释义与例句。〕')}
        <div className="demo">{side.kind === 'ai' ? t('示例回答 · AI 解释功能开发中') : t('示例回答 · 查词功能开发中')}</div>
      </div>
      <div style={{ padding: '0 16px' }}><button className="rd-obtn" onClick={onBack}>← {t('返回笔记')}</button></div>
    </div> : <>
      <label className="rd-search"><Icon name="search" size={14} /><input placeholder={t('搜索笔记')} value={q} onChange={e => setQ(e.target.value)} onKeyDown={e => e.stopPropagation()} /></label>
      <div className="rd-filters">{t('颜色')}
        {HL_KEYS.map(k => <span key={k} className={'f' + (off.has(k) ? ' off' : '')} title={HL_NAMES[k]} style={{ background: HL[k] }}
          onClick={() => setOff(s => { const n = new Set(s); n.has(k) ? n.delete(k) : n.add(k); return n })} />)}
        <span className="src" onClick={() => wip(t('按来源筛选'))}>{t('来源：全部')} ▾</span>
      </div>
      <div className="rd-list">
        {!list.length && <p className="rd-empty">{hls.length ? t('没有匹配的笔记') : <>{t('还没有笔记')}<br /><small>{t('选中正文即可高亮；插入 Kindle 会自动回收设备上的笔记')}</small></>}</p>}
        {groups.map((g, gi) => <div key={gi}>
          <div className="rd-chap"><span>{g.ch}</span>{cur && g.ch && (g.ch === cur || g.ch.replace(' · ', ' ') === cur) && <span className="cur">{t('当前')}</span>}</div>
          {g.items.map(h => <div key={h.id} className="rd-nitem" style={{ '--c': HL[h.color] || h.color }} onClick={() => onReveal(h)}>
            <div className="q">{h.text}</div>
            {h.note && <div className="n">✎ {h.note}</div>}
            <div className="m"><span>{h.time || ''}</span><span>{HL_NAMES[h.color] || ''}</span>
              <span className="acts">
                <button title={t('编辑批注')} onClick={e => { e.stopPropagation(); onEdit(h, e.currentTarget.getBoundingClientRect()) }}><Icon name="edit" size={13} /></button>
                <button title={t('删除')} onClick={e => { e.stopPropagation(); onDelete(h) }}><Icon name="trash" size={13} /></button>
              </span></div>
          </div>)}
        </div>)}
      </div>
    </>}
    <div className="rd-pft"><button className="rd-obtn" onClick={exportMd} disabled={!hls.length}>{t('导出 Markdown')}</button>
      <span className="sync"><i />{t('笔记将在 M2 保存到书库')}</span></div>
  </aside>
}

// ---------- Aa typography panel ----------
function TypoPanel({ typo, set, onClose }) {
  const Seg = ({ k, opts }) => <div className="rd-seg">{opts.map(([v, l]) =>
    <button key={v} className={typo[k] === v ? 'on' : ''} onClick={() => set({ [k]: v })}>{l}</button>)}</div>
  const mine = typo.mode !== 'pub'
  useEffect(() => {
    const h = e => { if (!e.target.closest?.('.rd-typo')) onClose() }
    const tm = setTimeout(() => addEventListener('mousedown', h), 0)
    return () => { clearTimeout(tm); removeEventListener('mousedown', h) }
  }, [onClose])
  return <div className="rd-typo" onKeyDown={e => e.stopPropagation()}>
    <Seg k="mode" opts={[['pub', t('出版社排版')], ['mine', t('我的排版')]]} />
    <div className="rd-themes">{Object.entries(THEMES).map(([k, th]) =>
      <button key={k} className={typo.theme === k ? 'on' : ''} style={{ background: th.bg, color: th.fg }} onClick={() => set({ theme: k })}>{th.label}</button>)}</div>
    <div className={'rd-typo-body' + (mine ? '' : ' dis')}>
      <div className="r"><span>{t('字体')}</span><select value={typo.font} onChange={e => set({ font: e.target.value })}>
        {Object.entries(FONTS).map(([k, f]) => <option key={k} value={k}>{f.label}</option>)}</select></div>
      <div className="r"><span>{t('字号')}</span><div className="rng">
        <button onClick={() => set({ fs: Math.max(12, typo.fs - 1) })}>A−</button>
        <input type="range" min="12" max="32" value={typo.fs} onChange={e => set({ fs: +e.target.value })} />
        <button onClick={() => set({ fs: Math.min(32, typo.fs + 1) })}>A+</button><b>{typo.fs}</b></div></div>
      <div className="r"><span>{t('行高')}</span><div className="rng"><input type="range" min="1.2" max="2.4" step="0.05" value={typo.lh} onChange={e => set({ lh: +e.target.value })} /><b>{(+typo.lh).toFixed(2)}</b></div></div>
      <div className="r"><span>{t('边距')}</span><div className="rng"><input type="range" min="24" max="160" value={typo.margin} onChange={e => set({ margin: +e.target.value })} /><b>{typo.margin < 56 ? t('窄') : typo.margin < 110 ? t('中') : t('宽')}</b></div></div>
      <div className="r"><span>{t('对齐')}</span><Seg k="align" opts={[['justify', t('两端')], ['left', t('左对齐')]]} /></div>
      <div className="r"><span>{t('段落')}</span><Seg k="para" opts={[['indent', t('首行缩进')], ['spaced', t('段间距')]]} /></div>
    </div>
    <div className="r"><span>{t('布局')}</span><Seg k="layout" opts={[['page', t('分页')], ['scroll', t('滚动')]]} /></div>
    <div className="note">{mine ? t('宽窗口自动双栏。') : t('使用出版社排版：尊重原书字体与样式，仅应用主题色与布局。')}{t('设置应用到所有书')} · <a onClick={() => wip(t('仅本书排版'))}>{t('仅本书')}</a></div>
  </div>
}
