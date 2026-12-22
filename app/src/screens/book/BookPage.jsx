// Book page (UI.md §4.3). Rendered inside the shell's main area. params: {id, title}
import { useEffect, useMemo, useState } from 'react'
import { nav, goBack, get, set } from '../../store.js'
import { bookDetail, coverUrl, readingMeta, isTauri } from '../../api.js'
import { books as mockBooks, notes as mockNotes, HL_COLORS } from '../../mock.js'
import { Icon, GenCover, toast, wip } from '../../ui/kit.jsx'
import { t } from '../../i18n.js'
import './book.css'

const langName = l => ({ zho: t('中文'), chi: t('中文'), zh: t('中文'), eng: 'English', en: 'English', jpn: '日本語', ja: '日本語', fra: 'Français', deu: 'Deutsch', spa: 'Español', rus: 'Русский', kor: '한국어' })[l]
const statuses = () => [['want', t('想读')], ['reading', t('在读')], ['done', t('读完')]]

function fmtSize(n) {
  if (!n && n !== 0) return '—'
  if (n < 1024) return n + ' B'
  if (n < 1024 * 1024) return (n / 1024).toFixed(0) + ' KB'
  return (n / 1024 / 1024).toFixed(n < 10 * 1024 * 1024 ? 1 : 0) + ' MB'
}
function fmtDate(s, withDay = true) {
  if (!s) return ''
  const d = new Date(s); if (isNaN(d) || d.getFullYear() < 102) return ''
  const p = n => String(n).padStart(2, '0')
  return withDay ? `${d.getFullYear()}-${p(d.getMonth() + 1)}-${p(d.getDate())}` : `${d.getFullYear()}-${p(d.getMonth() + 1)}`
}

/** Sanitize Calibre's comments HTML: drop scripts/embeds/styles, on* handlers, javascript: URLs. */
function sanitize(html) {
  if (!html || typeof html !== 'string') return ''
  try {
    const doc = new DOMParser().parseFromString(`<div>${html}</div>`, 'text/html')
    doc.querySelectorAll('script,style,iframe,object,embed,link,meta,form,input,button,textarea,select,frame,frameset,base,svg,math').forEach(n => n.remove())
    doc.querySelectorAll('*').forEach(el => {
      for (const a of [...el.attributes]) {
        const n = a.name.toLowerCase(), v = (a.value || '').trim().toLowerCase()
        if (n.startsWith('on') || n === 'style' || n === 'class' || n === 'id' || n === 'srcset') el.removeAttribute(a.name)
        else if ((n === 'href' || n === 'src' || n === 'xlink:href' || n === 'action') && /^(javascript|vbscript|data):/.test(v.replace(/\s/g, ''))) el.removeAttribute(a.name)
      }
      if (el.tagName === 'A') { el.setAttribute('target', '_blank'); el.setAttribute('rel', 'noopener noreferrer') }
      if (el.tagName === 'IMG') el.remove()
    })
    return doc.body.firstChild?.innerHTML || ''
  } catch { return '' }
}

export function BookPage({ params = {} }) {
  const id = params.id
  const [d, setD] = useState(null)
  const [err, setErr] = useState(null)
  const [tab, setTab] = useState('notes')
  const [status, setStatus] = useState(null)
  const [imgOk, setImgOk] = useState(true)

  useEffect(() => {
    let dead = false
    setD(null); setErr(null); setImgOk(true)
    if (id == null) { setErr(t('没有指定书籍')); return }
    bookDetail(id).then(x => { if (!dead) x ? setD(x) : setErr(t('找不到这本书')) }).catch(e => { if (!dead) setErr(String(e)) })
    return () => { dead = true }
  }, [id])

  const rm = useMemo(() => { try { return readingMeta(Number(id) || 0) || {} } catch { return {} } }, [id])
  const st = status ?? rm.status ?? ''

  if (err) return <div className="bp"><div className="bp-empty"><p>{err}</p><button className="btn" onClick={goBack}>{t('返回')}</button></div></div>
  if (!d) return <div className="bp"><BookSkeleton title={params.title} /></div>

  const title = d.title || params.title || t('未命名')
  const authors = Array.isArray(d.authors) ? d.authors.filter(Boolean) : d.authors ? [String(d.authors)] : []
  const author = authors.join(' & ')
  const cover = d.has_cover && imgOk ? coverUrl({ id: d.id ?? id, cover: true, v: d.v ?? 0 }) : null
  const rating = Math.max(0, Math.min(5, Math.round((Number(d.rating) || 0) / 2)))
  const tags = Array.isArray(d.tags) ? d.tags : []
  const formats = (Array.isArray(d.formats) ? d.formats : []).filter(f => f && f.fmt)
  const desc = sanitize(d.comments)
  const progress = Number(rm.progress) || 0
  const read = () => nav('reader', { id: d.id ?? id, title })
  const words = formats.length ? Math.round((formats[0].size || 0) / 1024 / 4.5) : 0  // rough demo estimate

  const meta = [
    [t('作者'), author || t('未知作者')],
    d.series && [t('丛书'), t('{series} · 第 {n} 本', { series: d.series, n: fmtNum(d.series_index) })],
    d.publisher && [t('出版社'), d.publisher],
    fmtDate(d.pubdate, false) && [t('出版'), fmtDate(d.pubdate, false)],
    d.languages?.length && [t('语言'), d.languages.map(l => langName(l) || l).join(t('、'))],
    ...Object.entries(d.identifiers || {}).map(([k, v]) => [k.toUpperCase(), String(v)]),
    words > 0 && [t('字数'), t('约 {words} 万字 · {hours} 小时（估算）', { words, hours: Math.max(1, Math.round(words / 3.5)) })],
    fmtDate(d.timestamp) && [t('添加|date'), fmtDate(d.timestamp)],
    fmtDate(d.last_modified) && [t('修改'), fmtDate(d.last_modified)],
    d.path && [t('路径'), d.path],
  ].filter(Boolean)

  const myNotes = mockNotes.filter(n => n.bookId === Number(id))
  const shownNotes = (myNotes.length ? myNotes : mockNotes.slice(0, 4))
  const noteCount = rm.notes || shownNotes.length

  return <div className="bp">
    <div className="bp-bar">
      <button className="btn ghost" onClick={() => get().back.length ? goBack() : nav('library', { filter: 'all' })}><Icon name="back" />{t('返回')}</button>
      <span className="sp" />
      {d.demo && <span className="bp-pill" title={t('浏览器预览模式，数据来自 mock')}>{t('示例数据')}</span>}
      <button className="icon-btn" title={t('更多')} onClick={() => wip(t('更多操作'))}><Icon name="more" /></button>
    </div>

    <section className="bp-hero">
      <div className="bp-cover">
        {cover ? <img src={cover} alt="" onError={() => setImgOk(false)} /> : <GenCover title={title} author={authors[0] || ''} width={200} />}
      </div>
      <div className="bp-info">
        <h1>{title}</h1>
        <div className="bp-by">
          {authors.length ? authors.map((a, i) => <span key={i}><a className="bp-link" onClick={() => { set({ query: a }); nav('library', { filter: 'all' }) }}>{a}</a>{i < authors.length - 1 ? ' & ' : ''}</span>) : <span className="muted">{t('未知作者')}</span>}
          {d.series && <a className="bp-link bp-series" onClick={() => { set({ query: d.series }); nav('library', { filter: 'all' }) }}>
            <Icon name="series" size={14} />{t('{series} · 第 {n} 本', { series: d.series, n: fmtNum(d.series_index) })} ›</a>}
        </div>
        <div className="bp-rate">
          <span className="stars" title={`${rating} / 5`} onClick={() => wip(t('评分'))}>{[1, 2, 3, 4, 5].map(i => <span key={i} className={i <= rating ? 'on' : ''}>★</span>)}</span>
          {tags.map(tag => <span key={tag} className="bp-tag" onClick={() => { set({ query: tag }); nav('library', { filter: 'all' }) }}>{tag}</span>)}
          <span className="bp-tag add" onClick={() => wip(t('添加标签'))}>+</span>
        </div>
        <div className="bp-actions">
          <button className="btn primary big" onClick={read}>
            <Icon name="book" />{progress > 0 && progress < 100 ? t('继续阅读 · {p}%', { p: progress }) : progress >= 100 ? t('重新阅读') : t('阅读')}
          </button>
          <button className="btn big" onClick={() => wip(t('发送到设备'))}><Icon name="dev" />{t('发送到设备')} ▾</button>
          <button className="btn big" onClick={() => wip(t('格式转换'))}><Icon name="sync" />{t('转换')}</button>
          <button className="btn big" onClick={() => wip(t('编辑元数据'))}><Icon name="edit" />{t('编辑')}</button>
        </div>
        <div className="bp-status">
          <div className="bp-seg">{statuses().map(([k, l]) => <button key={k} className={st === k ? 'on' : ''}
            onClick={() => { setStatus(st === k ? '' : k); toast(t('已标为「{status}」（演示，M2 保存）', { status: l }), { icon: 'done' }) }}>{l}</button>)}</div>
          {progress > 0 && <div className="bp-prog" title={`${progress}%`}><div style={{ width: progress + '%' }} /></div>}
          {progress > 0 && <span className="muted">{progress}%{rm.lastRead != null ? ' · ' + (rm.lastRead === 0 ? t('今天读过') : t('{n} 天前读过', { n: rm.lastRead })) : ''}</span>}
          {rm.onDevice && <span className="muted">· ▣ {t('在 Kindle 上')}</span>}
        </div>
      </div>
    </section>

    <section className="bp-sec">
      <h3>{t('简介')}</h3>
      {desc ? <div className="bp-desc" dangerouslySetInnerHTML={{ __html: desc }} /> : <p className="muted">{t('暂无简介')} · <a className="bp-link" onClick={() => wip(t('编辑简介'))}>{t('添加简介')}</a></p>}
    </section>

    <div className="bp-cols">
      <section className="bp-card">
        <h3>{t('详细信息')}</h3>
        <dl className="bp-meta">{meta.map(([k, v], i) => <div key={i}><dt>{k}</dt><dd title={String(v)}>{v}</dd></div>)}</dl>
        <a className="bp-link small" onClick={() => wip(t('添加字段'))}>+ {t('添加字段')}</a>
      </section>
      <section className="bp-card">
        <h3>{t('我的阅读')} <span className="demo-tag">{t('演示')}</span></h3>
        <div className="bp-stats">
          <div><b>{progress}%</b><span>{t('进度')}</span></div>
          <div><b>{noteCount}</b><span>{t('高亮与笔记')}</span></div>
          <div><b>{rm.status === 'reading' || rm.status === 'done' ? `${1 + (Number(id) % 9)}h` : '—'}</b><span>{t('已读时长')}</span></div>
        </div>
        {shownNotes.slice(0, 3).map(n => <div key={n.id} className="bp-note" style={{ '--c': HL_COLORS[n.color] || HL_COLORS.yellow }}>{n.text}</div>)}
        <div className="bp-card-ft"><a className="bp-link" onClick={() => setTab('notes')}>{t('查看全部 {n} 条', { n: noteCount })} ›</a><span className="muted">{t('笔记将在 M2 保存到书库')}</span></div>
      </section>
    </div>

    <section className="bp-sec">
      <h3>{t('文件')}</h3>
      {!formats.length && <p className="muted">{t('这本书没有文件')}</p>}
      {formats.map(f => <div className="bp-file" key={f.fmt}>
        <span className="fmt">{String(f.fmt).toUpperCase()}</span>
        <span className="size">{fmtSize(f.size)}</span>
        <span className="muted">{t('原始文件')}</span>
        <span className="sp" />
        <button className="btn ghost" onClick={() => nav('reader', { id: d.id ?? id, title, fmt: f.fmt })}>{t('阅读')}</button>
        <button className="btn ghost" onClick={() => wip(t('打开文件夹'))}><Icon name="folder" />{t('打开文件夹')}</button>
        <button className="btn ghost" onClick={() => wip(t('用其他应用打开'))}>{t('用其他应用打开')}</button>
      </div>)}
    </section>

    <section className="bp-sec">
      <div className="bp-tabs">
        {[['notes', t('笔记 ({n})', { n: shownNotes.length })], ['series', t('同丛书')], ['author', t('同作者')]].map(([k, l]) =>
          <button key={k} className={tab === k ? 'on' : ''} onClick={() => setTab(k)}>{l}</button>)}
      </div>
      {tab === 'notes' && <NotesList list={shownNotes} demo={!myNotes.length} />}
      {tab === 'series' && <Related list={relatedBooks(d, 'series')} empty={d.series ? t('丛书中没有其他书') : t('这本书不属于任何丛书')} cur={d.id ?? id} />}
      {tab === 'author' && <Related list={relatedBooks(d, 'author')} empty={t('没有同作者的其他书')} cur={d.id ?? id} />}
    </section>
  </div>
}

const fmtNum = n => { const x = Number(n); return Number.isFinite(x) ? (Number.isInteger(x) ? x : x.toFixed(1)) : '?' }

function relatedBooks(d, kind) {
  // Demo: uses mock library (real queries arrive with search/filter API).
  const a0 = (d.authors || [])[0]
  let list = kind === 'series'
    ? (d.series ? mockBooks.filter(b => b.series === d.series) : [])
    : mockBooks.filter(b => a0 && b.authors.includes(a0))
  if (!list.length && (kind === 'author' || d.series)) list = mockBooks.slice(0, 3)
  if (kind === 'series') list = list.slice().sort((x, y) => (x.series_index || 0) - (y.series_index || 0))
  return list.slice(0, 12)
}

function Related({ list, empty, cur }) {
  if (!list.length) return <p className="muted bp-pad">{empty}</p>
  return <div className="bp-related">
    {list.map(b => {
      const rm = readingMeta(b.id) || {}
      return <div key={b.id} className={'bp-rb' + (b.id === cur ? ' cur' : '')} title={b.title}
        onClick={() => isTauri ? wip(t('同丛书 / 同作者（真实数据）')) : nav('book', { id: b.id, title: b.title })}>
        <GenCover title={b.title} author={b.authors[0]} width={96} />
        <div className="t">{b.title}</div>
        <div className="s">{b.series_index ? t('第 {n} 本', { n: b.series_index }) + ' · ' : ''}{rm.status === 'done' ? '✓ ' + t('读完') : rm.status === 'reading' ? `◔ ${rm.progress}%` : rm.status === 'want' ? t('想读') : ''}</div>
      </div>
    })}
    {isTauri && <p className="muted bp-pad small">{t('示例数据 · 真实的同丛书 / 同作者列表随搜索接口提供')}</p>}
  </div>
}

function NotesList({ list, demo }) {
  return <div className="bp-notes">
    {demo && <p className="muted small">{t('示例笔记 · 阅读器中的高亮将在 M2 保存到书库后显示在这里')}</p>}
    {list.map(n => <div key={n.id} className="bp-nitem" style={{ '--c': HL_COLORS[n.color] || HL_COLORS.yellow }}>
      <div className="q">{n.text}</div>
      {n.note && <div className="n">✎ {n.note}</div>}
      <div className="m">{n.chapter} · {fmtDate(n.at)}</div>
    </div>)}
  </div>
}

function BookSkeleton({ title }) {
  return <div className="bp-hero bp-skel">
    <div className="bp-cover"><div className="sk" style={{ width: 200, height: 300 }} /></div>
    <div className="bp-info"><h1>{title || <span className="sk" style={{ width: 240, height: 28, display: 'inline-block' }} />}</h1>
      <div className="sk" style={{ width: 160, height: 14, marginTop: 10 }} /><div className="sk" style={{ width: 300, height: 30, marginTop: 24 }} /></div>
  </div>
}
