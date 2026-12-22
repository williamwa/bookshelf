// Notes export dialog (overlay 'export'). Preview is live; 复制 and 导出… (native save dialog) are real.
// props: {scope:'all'|'book', bookId?, bookKey? ('lib/book'), title?, all? (all libraries), notes?}
//   notes: items to export — Notes-page items (toNote shape), notesList() rows, or raw anns from the reader
//   (then bookId/title describe their book). Without `notes` the dialog loads notesList({all}).
import { useEffect, useMemo, useState } from 'react'
import { closeOverlay } from '../../store.js'
import { Icon, toast, wip } from '../../ui/kit.jsx'
import { notesList, saveTextFile, notesExport, isTauri } from '../../api.js'
import { toNote } from './Notes.jsx'
import { Check, Seg } from '../settings/controls.jsx'
import './notes.css'
import './export.css'
import { t, tn, fmtNum } from '../../i18n.js'
import { errMsg } from '../../errors.js'

const formats = () => [
  ['md', 'Markdown', '.md · Obsidian / Logseq'],
  ['json', 'JSON', t('结构化数据，便于脚本处理')],
  ['html', 'HTML', t('单页，可打印')],
  ['pdf', 'PDF', t('排版好的笔记本')],
  ['anki', 'Anki CSV', t('正面高亮 · 背面批注')],
  ['readwise', 'Readwise', t('Readwise CSV 格式')],
  ['notion', 'Notion', t('每本书一个页面')],
]
const COLOR_LABEL = { yellow: '🟨', green: '🟩', blue: '🟦', pink: '🟥', purple: '🟪' }
const colorNames = () => ({ yellow: t('黄'), green: t('绿'), blue: t('蓝'), pink: t('粉'), purple: t('紫') })
const csv = s => `"${String(s ?? '').replace(/"/g, '""')}"`
const d10 = iso => String(iso || '').slice(0, 10)
const EXT = { md: 'md', notion: 'md', html: 'html', anki: 'csv', readwise: 'csv', json: 'json' }
const fileName = s => String(s).replace(/[\\/:*?"<>|\n\r\t]+/g, ' ').trim().slice(0, 80) || 'notes'

/** Exported for the reader bench probe (JSON / Markdown export check). */
export function build(fmt, notes, o) {
  const byBook = new Map()
  for (const n of notes) { const k = n.bk ?? n.bookId; if (!byBook.has(k)) byBook.set(k, []); byBook.get(k).push(n) }
  const chapNo = n => n.pos ?? (parseInt(String(n.chapter).replace(/\D+/g, '')) || 0)
  if (fmt === 'json') {
    // One object per book; content options (notes/dates/tags/colors) are honoured, chapters always kept.
    const books = [...byBook.values()].map(items => ({
      title: items[0].bookTitle, author: items[0].author || null,
      highlights: items.slice().sort((a, b) => chapNo(a) - chapNo(b)).map(n => ({
        text: n.text, ...(o.notes ? { note: n.note || null } : {}), chapter: n.chapter || null, cfi: n.cfi || null,
        ...(o.colors ? { color: n.color } : {}), ...(o.dates ? { created: n.at } : {}), ...(o.tags ? { tags: n.tags || [] } : {}),
        source: n.source || 'reader',
      })),
    }))
    return JSON.stringify({ app: 'Bookshelf', version: 1, exported: new Date().toISOString(), count: notes.length, books }, null, 2) + '\n'
  }
  if (fmt === 'anki') return ['front,back,tags', ...notes.map(n => [csv(n.text), csv((o.notes && n.note ? n.note + '<br>' : '') + '— ' + (n.chapter ? t('{book}，{chapter}', { book: n.bookTitle, chapter: n.chapter }) : n.bookTitle)), csv(['bookshelf', ...(n.tags || [])].join(' '))].join(','))].join('\n')
  if (fmt === 'readwise') return ['Highlight,Title,Author,Note,Location,Date', ...notes.map(n => [csv(n.text), csv(n.bookTitle), csv(n.author), csv(o.notes ? n.note : ''), csv(n.chapter), csv(d10(n.at))].join(','))].join('\n')
  if (fmt === 'html') {
    const esc = s => String(s).replace(/[&<>]/g, c => ({ '&': '&amp;', '<': '&lt;', '>': '&gt;' })[c])
    const out = [`<!doctype html><meta charset="utf-8"><title>${esc(t('我的笔记'))}</title>`, '<style>blockquote{border-left:3px solid var(--c);padding-left:12px}</style>']
    for (const [, items] of byBook) {
      out.push(`<h1>${esc(items[0].bookTitle)}</h1>`); if (items[0].author) out.push(`<p><i>${esc(items[0].author)}</i></p>`)
      let ch = null
      for (const n of items.slice().sort((a, b) => chapNo(a) - chapNo(b))) {
        if (o.chapters && n.chapter !== ch) { ch = n.chapter; if (ch) out.push(`<h2>${esc(ch)}</h2>`) }
        out.push(`<blockquote${o.colors ? ` style="--c:${n.color}"` : ''}>${esc(n.text)}</blockquote>`)
        if (o.notes && n.note) out.push(`<p>✎ ${esc(n.note)}</p>`)
      }
    }
    return out.join('\n')
  }
  // md / pdf / notion all preview as Markdown
  const out = []
  if (fmt !== 'notion') out.push('# ' + t('我的笔记'), '', '> ' + t('导出自 Bookshelf · {n} 条高亮 · {books} 本书', { n: notes.length, books: byBook.size }), '')
  for (const [, items] of byBook) {
    const b = items[0]
    out.push(`${fmt === 'notion' ? '#' : '##'} ${b.bookTitle}`, ...(b.author ? [`*${b.author}*`] : []), '')
    let ch = null
    for (const n of o.chapters ? items.slice().sort((a, b) => chapNo(a) - chapNo(b)) : items) {
      if (o.chapters && n.chapter !== ch) { ch = n.chapter; if (ch) out.push(`${fmt === 'notion' ? '##' : '###'} ${ch}`, '') }
      out.push(`> ${o.colors ? COLOR_LABEL[n.color] + ' ' : ''}${n.text}`)
      if (o.notes && n.note) out.push('', `✎ ${n.note}`)
      const meta = [!o.chapters && n.chapter, o.dates && d10(n.at), o.tags && n.tags?.length && n.tags.map(tg => '#' + tg).join(' ')].filter(Boolean)
      if (meta.length) out.push('', `*${meta.join(' · ')}*`)
      out.push('')
    }
  }
  return out.join('\n').trimEnd() + '\n'
}

/** Any accepted note shape → toNote shape. */
function norm(n, bookId, title) {
  if (n.bk) return n
  return toNote({ bookId: bookId ?? null, title, ...n, lib: n.lib ?? 'active', book: n.book ?? String(n.bookId ?? bookId) })
}

export function ExportDialog({ scope = 'all', bookId, bookKey, title, all = false, notes: given }) {
  const [fmt, setFmt] = useState('md')
  const hasBook = bookKey != null || bookId != null
  const [range, setRange] = useState(scope === 'book' && hasBook ? 'book' : 'all')
  const [loaded, setLoaded] = useState(null)
  const [busy, setBusy] = useState(false)
  useEffect(() => {
    if (given) return
    let alive = true
    notesList({ all }).then(r => alive && setLoaded((r || []).filter(x => x.kind == null || x.kind === 'hl').map(toNote)))
      .catch(e => { console.warn('export notesList', e); if (alive) setLoaded([]) })
    return () => { alive = false }
  }, [given, all])
  const source = useMemo(() => given ? given.filter(n => n.kind == null || n.kind === 'hl').map(n => norm(n, bookId, title)) : loaded || [], [given, loaded, bookId, title])
  const inBook = n => bookKey != null ? n.bk === bookKey : n.bookId === bookId
  const [o, setO] = useState({ notes: true, chapters: true, colors: false, dates: true, tags: true, onlyNotes: false })
  const opt = k => v => setO(s => ({ ...s, [k]: v }))

  useEffect(() => {
    const onKey = e => { if (e.key === 'Escape') { e.preventDefault(); closeOverlay() } }
    addEventListener('keydown', onKey); return () => removeEventListener('keydown', onKey)
  }, [])

  const notes = useMemo(() => source.filter(n => (range !== 'book' || inBook(n)) && (!o.onlyNotes || n.note)), [source, range, bookId, bookKey, o.onlyNotes]) // eslint-disable-line react-hooks/exhaustive-deps
  // M3 F-306: in the app, Markdown / JSON come from bs_send::notes (stable `bookshelf.notes/1` schema with
  // bookshelf://open back-links); build() stays as the browser-preview / fallback renderer.
  const [rich, setRich] = useState(null)
  const backend = isTauri && (fmt === 'md' || fmt === 'json') && notes.length > 0 && notes.every(n => n.lib && n.lib !== 'active' && n.book && n.id)
  useEffect(() => {
    setRich(null)
    if (!backend) return
    let alive = true
    notesExport(fmt, notes.map(n => ({ lib: n.lib, book: n.book, id: n.id })), { notes: o.notes, chapters: o.chapters, colors: o.colors, dates: o.dates, title: t('我的笔记'), intro: t('导出自 Bookshelf · {n} 条高亮 · {books} 本书') })
      .then(s => alive && setRich({ fmt, notes, o, s }), e => console.warn('notes_export', e))
    return () => { alive = false }
  }, [backend, fmt, notes, o])
  const text = useMemo(() => rich && rich.fmt === fmt && rich.notes === notes && rich.o === o ? rich.s : build(fmt, notes, o), [rich, fmt, notes, o])
  const nBooks = new Set(notes.map(n => n.bookId)).size
  const FORMATS = formats()
  const F = FORMATS.find(f => f[0] === fmt)
  const csvFmt = fmt === 'anki' || fmt === 'readwise'
  const noLayout = csvFmt || fmt === 'json'

  const copy = async () => {
    try { await navigator.clipboard.writeText(text); toast(tn('已复制 {n} 条笔记（{fmt}）', notes.length, { fmt: F[1] }), { icon: 'copy' }) }
    catch { toast(t('复制失败：剪贴板不可用')) }
  }
  const ext = EXT[fmt]
  const defName = fileName(range === 'book' && title ? title : t('我的笔记')) + '.' + (ext || 'md')
  const save = async () => {
    if (!ext) return wip(t('导出为 {fmt}', { fmt: F[1] }))
    setBusy(true)
    try {
      const path = await saveTextFile(defName, text, ext)
      if (path) { toast(tn('已导出 {n} 条笔记：{path}', notes.length, { path }), { icon: 'export', ms: 6000 }); closeOverlay() }
    } catch (e) { console.warn('export save', e); toast(t('导出失败：{err}', { err: errMsg(e) })) }
    finally { setBusy(false) }
  }

  return <div className="overlay ex-ov" onMouseDown={e => { if (e.target === e.currentTarget) closeOverlay() }}>
    <div className="dialog ex" role="dialog" aria-label={t('导出笔记')}>
      <div className="ex-h">
        <h2>{t('导出笔记')}</h2>
        <span className="muted">{range === 'book' && title ? t('《{title}》', { title }) : all ? t('全部书库') : t('全部书籍')}</span>
        <button className="icon-btn" title={t('关闭 Esc')} onClick={closeOverlay}><Icon name="x" /></button>
      </div>
      <div className="ex-body">
        <div className="ex-opts">
          <h6>{t('格式')}</h6>
          <div className="ex-fmts">{FORMATS.map(([k, l, d]) =>
            <button key={k} className={'ex-fmt' + (fmt === k ? ' on' : '')} onClick={() => setFmt(k)}><b>{l}</b><small>{d}</small></button>)}</div>

          <h6>{t('范围')}</h6>
          <Seg value={range} onChange={setRange} options={hasBook ? [['all', t('全部书籍')], ['book', t('仅本书')]] : [['all', t('全部书籍')]]} />

          <h6>{t('内容')}</h6>
          <div className="ex-checks">
            <Check on={o.notes} onChange={opt('notes')}>{t('包含批注')}</Check>
            <Check on={o.onlyNotes} onChange={opt('onlyNotes')}>{t('只导出有批注的高亮')}</Check>
            <Check on={o.chapters} onChange={opt('chapters')} disabled={noLayout}>{t('按章节分组')}</Check>
            <Check on={o.colors} onChange={opt('colors')} disabled={csvFmt}>{t('标注高亮颜色')}</Check>
            <Check on={o.dates} onChange={opt('dates')} disabled={csvFmt}>{t('包含日期')}</Check>
            <Check on={o.tags} onChange={opt('tags')} disabled={csvFmt}>{t('包含标签')}</Check>
          </div>
          {o.colors && !csvFmt && <div className="ex-legend">{Object.entries(COLOR_LABEL).map(([k, v]) => <span key={k}>{v} {colorNames()[k]}</span>)}</div>}
          {(fmt === 'readwise' || fmt === 'notion') && <p className="ex-hint">{t('直接同步到 {service} 需要在 设置 › 笔记 中连接账户；此处生成可手动导入的文件。', { service: F[1] })}</p>}
        </div>

        <div className="ex-prev">
          <div className="ex-prev-h"><span>{t('预览 · {fmt}', { fmt: F[1] })}</span><span className="muted">{t('{n} 条 · {books} 本书 · {chars} 字符', { n: notes.length, books: nBooks, chars: fmtNum(text.length) })}</span></div>
          <pre className={csvFmt ? 'csv' : ''}>{!given && !loaded ? '…' : notes.length ? text : t('（没有可导出的笔记）')}</pre>
        </div>
      </div>
      <div className="ex-f">
        <span className="muted">{fmt === 'pdf' ? t('PDF 将按此结构排版为笔记本') : fmt === 'notion' ? t('每本书生成一个 Notion 页面') : t('文件名：{name}', { name: defName })}</span>
        <span className="sp" />
        <button className="btn" onClick={closeOverlay}>{t('取消')}</button>
        <button className="btn" onClick={copy} disabled={!notes.length}><Icon name="copy" />{t('复制')}</button>
        <button className="btn primary" disabled={!notes.length || busy} onClick={save}><Icon name="export" />{t('导出…')}</button>
      </div>
    </div>
  </div>
}
