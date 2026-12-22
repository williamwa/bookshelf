// Notes export dialog (overlay 'export'). props: {scope:'all'|'book', bookId?, title?}. Preview is live; 复制 is real.
import { useEffect, useMemo, useState } from 'react'
import { closeOverlay } from '../../store.js'
import { Icon, toast, wip } from '../../ui/kit.jsx'
import { liveNotes } from './Notes.jsx'
import { Check, Seg } from '../settings/controls.jsx'
import './notes.css'
import './export.css'
import { t } from '../../i18n.js'

const formats = () => [
  ['md', 'Markdown', '.md · Obsidian / Logseq'],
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

function build(fmt, notes, o) {
  const byBook = new Map()
  for (const n of notes) { if (!byBook.has(n.bookId)) byBook.set(n.bookId, []); byBook.get(n.bookId).push(n) }
  const chapNo = n => parseInt(String(n.chapter).replace(/\D+/g, '')) || 0
  if (fmt === 'anki') return ['front,back,tags', ...notes.map(n => [csv(n.text), csv((o.notes && n.note ? n.note + '<br>' : '') + '— ' + t('{book}，{chapter}', { book: n.bookTitle, chapter: n.chapter })), csv(['bookshelf', ...(n.tags || [])].join(' '))].join(','))].join('\n')
  if (fmt === 'readwise') return ['Highlight,Title,Author,Note,Location,Date', ...notes.map(n => [csv(n.text), csv(n.bookTitle), csv(n.author), csv(o.notes ? n.note : ''), csv(n.chapter), csv(d10(n.at))].join(','))].join('\n')
  if (fmt === 'html') {
    const esc = s => String(s).replace(/[&<>]/g, c => ({ '&': '&amp;', '<': '&lt;', '>': '&gt;' })[c])
    const out = [`<!doctype html><meta charset="utf-8"><title>${esc(t('我的笔记'))}</title>`, '<style>blockquote{border-left:3px solid var(--c);padding-left:12px}</style>']
    for (const [, items] of byBook) {
      out.push(`<h1>${esc(items[0].bookTitle)}</h1>`, `<p><i>${esc(items[0].author)}</i></p>`)
      let ch = null
      for (const n of items.slice().sort((a, b) => chapNo(a) - chapNo(b))) {
        if (o.chapters && n.chapter !== ch) { ch = n.chapter; out.push(`<h2>${esc(ch)}</h2>`) }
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
    out.push(`${fmt === 'notion' ? '#' : '##'} ${b.bookTitle}`, `*${b.author}*`, '')
    let ch = null
    for (const n of o.chapters ? items.slice().sort((a, b) => chapNo(a) - chapNo(b)) : items) {
      if (o.chapters && n.chapter !== ch) { ch = n.chapter; out.push(`${fmt === 'notion' ? '##' : '###'} ${ch}`, '') }
      out.push(`> ${o.colors ? COLOR_LABEL[n.color] + ' ' : ''}${n.text}`)
      if (o.notes && n.note) out.push('', `✎ ${n.note}`)
      const meta = [!o.chapters && n.chapter, o.dates && d10(n.at), o.tags && n.tags?.length && n.tags.map(tg => '#' + tg).join(' ')].filter(Boolean)
      if (meta.length) out.push('', `*${meta.join(' · ')}*`)
      out.push('')
    }
  }
  return out.join('\n').trimEnd() + '\n'
}

export function ExportDialog({ scope = 'all', bookId, title }) {
  const [fmt, setFmt] = useState('md')
  const [range, setRange] = useState(scope === 'book' && bookId != null ? 'book' : 'all')
  const [o, setO] = useState({ notes: true, chapters: true, colors: false, dates: true, tags: true, onlyNotes: false })
  const opt = k => v => setO(s => ({ ...s, [k]: v }))

  useEffect(() => {
    const onKey = e => { if (e.key === 'Escape') { e.preventDefault(); closeOverlay() } }
    addEventListener('keydown', onKey); return () => removeEventListener('keydown', onKey)
  }, [])

  const notes = useMemo(() => liveNotes().filter(n => (range !== 'book' || n.bookId === bookId) && (!o.onlyNotes || n.note)), [range, bookId, o.onlyNotes])
  const text = useMemo(() => build(fmt, notes, o), [fmt, notes, o])
  const nBooks = new Set(notes.map(n => n.bookId)).size
  const FORMATS = formats()
  const F = FORMATS.find(f => f[0] === fmt)
  const csvFmt = fmt === 'anki' || fmt === 'readwise'

  const copy = async () => {
    try { await navigator.clipboard.writeText(text); toast(t('已复制 {n} 条笔记（{fmt}）', { n: notes.length, fmt: F[1] }), { icon: 'copy' }) }
    catch { toast(t('复制失败：剪贴板不可用')) }
  }

  return <div className="overlay ex-ov" onMouseDown={e => { if (e.target === e.currentTarget) closeOverlay() }}>
    <div className="dialog ex" role="dialog" aria-label={t('导出笔记')}>
      <div className="ex-h">
        <h2>{t('导出笔记')}</h2>
        <span className="muted">{scope === 'book' && title ? t('《{title}》', { title }) : t('全部书籍')}</span>
        <button className="icon-btn" title={t('关闭 Esc')} onClick={closeOverlay}><Icon name="x" /></button>
      </div>
      <div className="ex-body">
        <div className="ex-opts">
          <h6>{t('格式')}</h6>
          <div className="ex-fmts">{FORMATS.map(([k, l, d]) =>
            <button key={k} className={'ex-fmt' + (fmt === k ? ' on' : '')} onClick={() => setFmt(k)}><b>{l}</b><small>{d}</small></button>)}</div>

          <h6>{t('范围')}</h6>
          <Seg value={range} onChange={setRange} options={bookId != null ? [['all', t('全部书籍')], ['book', t('仅本书')]] : [['all', t('全部书籍')]]} />

          <h6>{t('内容')}</h6>
          <div className="ex-checks">
            <Check on={o.notes} onChange={opt('notes')}>{t('包含批注')}</Check>
            <Check on={o.onlyNotes} onChange={opt('onlyNotes')}>{t('只导出有批注的高亮')}</Check>
            <Check on={o.chapters} onChange={opt('chapters')} disabled={csvFmt}>{t('按章节分组')}</Check>
            <Check on={o.colors} onChange={opt('colors')} disabled={csvFmt}>{t('标注高亮颜色')}</Check>
            <Check on={o.dates} onChange={opt('dates')} disabled={csvFmt}>{t('包含日期')}</Check>
            <Check on={o.tags} onChange={opt('tags')} disabled={csvFmt}>{t('包含标签')}</Check>
          </div>
          {o.colors && !csvFmt && <div className="ex-legend">{Object.entries(COLOR_LABEL).map(([k, v]) => <span key={k}>{v} {colorNames()[k]}</span>)}</div>}
          {(fmt === 'readwise' || fmt === 'notion') && <p className="ex-hint">{t('直接同步到 {service} 需要在 设置 › 笔记 中连接账户；此处生成可手动导入的文件。', { service: F[1] })}</p>}
        </div>

        <div className="ex-prev">
          <div className="ex-prev-h"><span>{t('预览 · {fmt}', { fmt: F[1] })}</span><span className="muted">{t('{n} 条 · {books} 本书 · {chars} 字符', { n: notes.length, books: nBooks, chars: text.length.toLocaleString() })}</span></div>
          <pre className={csvFmt ? 'csv' : ''}>{notes.length ? text : t('（没有可导出的笔记）')}</pre>
        </div>
      </div>
      <div className="ex-f">
        <span className="muted">{fmt === 'pdf' ? t('PDF 将按此结构排版为笔记本') : fmt === 'notion' ? t('每本书生成一个 Notion 页面') : t('文件名：{name}', { name: t('我的笔记') + '.' + ({ md: 'md', html: 'html', anki: 'csv', readwise: 'csv' }[fmt] || 'md') })}</span>
        <span className="sp" />
        <button className="btn" onClick={closeOverlay}>{t('取消')}</button>
        <button className="btn" onClick={copy} disabled={!notes.length}><Icon name="copy" />{t('复制')}</button>
        <button className="btn primary" disabled={!notes.length} onClick={() => wip(t('导出为 {fmt}', { fmt: F[1] }))}><Icon name="export" />{t('导出…')}</button>
      </div>
    </div>
  </div>
}
