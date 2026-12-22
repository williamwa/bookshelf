// Import preview (W1, UI.md §4.7): parsed metadata, duplicates/conflicts, TXT chapter-split preview.
// Import itself is not built yet → wip('导入'). The analysis below is a filename heuristic + duplicate check
// against books the library view has loaded; TXT preview runs the real split rules on a sample text.
import { useMemo, useRef, useState } from 'react'
import { closeOverlay } from '../../store.js'
import { shelves, hash } from '../../mock.js'
import { Icon, wip, toast } from '../../ui/kit.jsx'
import { rowById } from './parts.jsx'
import { t } from '../../i18n.js'
import './library.css'

const SUPPORTED = new Set(['EPUB', 'PDF', 'MOBI', 'AZW3', 'AZW', 'TXT', 'CBZ', 'CBR', 'FB2', 'DOCX', 'ZIP', 'KEPUB', 'DJVU', 'RTF', 'HTML', 'HTM'])
const DEMO_FILES = [
  '斗破苍穹.txt', 'Dune.azw', '未命名(3).epub', '散文集.pdf', '三体.mobi', '三体.mobi',
  '刘慈欣 - 球状闪电.epub', 'Ted Chiang - Exhalation.epub', '置身事内.epub', '万历十五年 - 黄仁宇.azw3',
  'The Pragmatic Programmer.pdf', '乡土中国.epub', 'notes.docx',
]
const GROUPS = () => [
  ['issue', t('需要处理'), 'smart'], ['merge', t('合并到已有'), 'copy'], ['dup', t('重复·跳过'), 'x'], ['new', t('新书'), 'plus'],
]
const norm = s => String(s || '').toLowerCase().replace(/[\s\p{P}]/gu, '')

function analyze(names) {
  const known = new Map()
  for (const r of rowById.values()) known.set(norm(r.title), r)
  const seen = new Set()
  return names.map((name, k) => {
    const m = /^(.*?)(?:\.([^.]+))?$/.exec(String(name)); const base = m[1] || String(name); const ext = (m[2] || '').toUpperCase()
    let title = base.replace(/\s*[([（【](z-lib\.org|zlibrary|epub|pdf|\d+)[)\]）】]\s*$/i, '').trim(), author = ''
    const parts = title.split(/\s+-\s+/)
    if (parts.length === 2) {
      // "作者 - 书名" when the first part is short and looks like a name; else Calibre's default "书名 - 作者"
      const looksName = s => /^[\p{Script=Han}·]{2,4}$/u.test(s) || /^[A-Z][a-z]+(\s[A-Z]\.?)?(\s[A-Z][a-z]+)+$/.test(s)
      if (looksName(parts[0]) && !looksName(parts[1])) [author, title] = parts; else [title, author] = parts
    }
    const it = { key: k, name: String(name), ext, title, author, size: 200000 + hash(name) % 6000000 }
    const n = norm(title)
    if (!SUPPORTED.has(ext)) Object.assign(it, { st: 'issue', msg: ext ? t('不支持的格式 .{ext}', { ext: ext.toLowerCase() }) : t('无法识别的文件'), act: 'skip' })
    else if (ext === 'TXT') Object.assign(it, { st: 'issue', msg: t('编码 GBK，识别到 {n} 章', { n: (800 + hash(name) % 1600).toLocaleString() }), act: 'txt' })
    else if (ext === 'AZW' && hash(name) % 2 === 0) Object.assign(it, { st: 'issue', msg: t('受 DRM 保护，无法打开'), act: 'drm' })
    else if (/^(未命名|untitled|unknown|新建)/i.test(title)) Object.assign(it, { st: 'issue', msg: t('无法识别书名'), act: 'suggest', sug: ['置身事内', '兰小欢'] })
    else if (ext === 'PDF' && hash(name) % 3 === 0) Object.assign(it, { st: 'issue', msg: t('扫描版，无文本层（不能全文搜索）'), act: 'import' })
    else if (seen.has(n + ext)) Object.assign(it, { st: 'dup', msg: t('与本次导入的另一个文件相同') })
    else if (known.has(n)) Object.assign(it, { st: 'merge', msg: t('已有《{title}》，新增 {fmt} 格式', { title: known.get(n).title, fmt: ext }), target: known.get(n) })
    else Object.assign(it, { st: 'new' })
    seen.add(n + ext)
    if (!it.author) it.author = it.target?.authors || (it.st === 'new' ? t('（导入后识别）') : '')
    return it
  })
}

export function ImportPanel({ files }) {
  const [picked, setPicked] = useState(null)
  const real = picked || (Array.isArray(files) && files.length ? files : null)
  const names = real || DEMO_FILES
  const items = useMemo(() => analyze(names), [names])
  const [open, setOpen] = useState({ issue: true, merge: false, dup: false, new: true })
  const [txt, setTxt] = useState(null)
  const [fetchMeta, setFetchMeta] = useState(true)
  const [delSrc, setDelSrc] = useState(false)
  const [shelf, setShelf] = useState('')
  const fileRef = useRef(null)
  const groups = GROUPS()
  const by = st => items.filter(i => i.st === st)
  const importable = items.filter(i => i.st === 'new' || i.st === 'merge' || (i.st === 'issue' && i.act !== 'skip' && i.act !== 'drm')).length

  return <div className="overlay lib-imp-ov" onMouseDown={e => { if (e.target === e.currentTarget) closeOverlay() }}>
    <div className="dialog lib-imp" role="dialog" aria-label={t('导入')}>
      {txt ? <TxtPreview item={txt} onClose={() => setTxt(null)} /> : <>
        <header>
          <b>{t('导入 {n} 个文件', { n: names.length.toLocaleString() })}</b>
          {!real && <span className="demo-tag">{t('示例')}</span>}
          <span className="sp" />
          <button className="icon-btn" title={t('关闭 (Esc)')} onClick={closeOverlay}><Icon name="x" /></button>
        </header>
        {!real && <div className="lib-imp-pick">
          <Icon name="import" style={{ width: 28, height: 28, color: 'var(--accent)' }} />
          <div><b>{t('选择要导入的书')}</b><div className="muted">{t('或直接把文件、文件夹拖进窗口。下面是一个示例导入预览。')}</div></div>
          <span className="sp" />
          <button className="btn primary" onClick={() => fileRef.current?.click()}>{t('选择文件…')}</button>
          <input ref={fileRef} type="file" multiple hidden onChange={e => { const l = [...(e.target.files || [])].map(f => f.name); if (l.length) setPicked(l) }} />
        </div>}
        <div className="lib-imp-sum">
          <span className="muted">{t('识别为 {n} 本书', { n: items.filter(i => i.st !== 'dup').length })}</span>
          {groups.map(([st, label]) => <button key={st} className={'sumchip ' + st} onClick={() => setOpen(o => ({ ...o, [st]: true }))}>{label} <b>{by(st).length}</b></button>)}
        </div>
        <div className="lib-imp-body">
          {groups.map(([st, label, ic]) => {
            const l = by(st); if (!l.length) return null
            return <section key={st}>
              <div className="gh" onClick={() => setOpen(o => ({ ...o, [st]: !o[st] }))}>
                <span className="tw">{open[st] ? '▾' : '▸'}</span><Icon name={ic} size={13} /><b>{label}</b><span className="muted">({l.length})</span>
                {!open[st] && st === 'merge' && <span className="muted ell">“{l[0].name}” → {l[0].msg}</span>}
              </div>
              {open[st] && <div className="tbl">
                {l.map(it => <ImpRow key={it.key} it={it} onTxt={() => setTxt(it)} />)}
              </div>}
            </section>
          })}
        </div>
        <footer>
          <label><input type="checkbox" checked={fetchMeta} onChange={e => setFetchMeta(e.target.checked)} /> {t('导入后联网补全元数据')}</label>
          <label><input type="checkbox" checked={delSrc} onChange={e => setDelSrc(e.target.checked)} /> {t('导入后删除原文件')}</label>
          <label>{t('加入书单')} <select value={shelf} onChange={e => setShelf(e.target.value)}><option value="">{t('无')}</option>{shelves.map(s => <option key={s.id} value={s.id}>{s.name}</option>)}</select></label>
          <span className="sp" />
          <button className="btn" onClick={closeOverlay}>{t('取消')}</button>
          <button className="btn primary" disabled={!importable} onClick={() => wip(t('导入'))}>{t('导入 {n} 本', { n: importable })}</button>
        </footer>
      </>}
    </div>
  </div>
}

function ImpRow({ it, onTxt }) {
  const [title, setTitle] = useState(it.title), [author, setAuthor] = useState(it.author)
  const [skip, setSkip] = useState(it.st === 'dup')
  const target = it.st === 'merge' ? t('合并到《{title}》', { title: it.target?.title }) : it.st === 'dup' ? t('跳过') : it.act === 'skip' ? t('跳过') : t('书库')
  return <div className={'irow' + (skip ? ' off' : '')}>
    <span className={'st ' + it.st}>{it.st === 'issue' ? '⚠' : it.st === 'merge' ? '⇢' : it.st === 'dup' ? '≡' : '+'}</span>
    <div className="file"><div className="fn" title={it.name}>{it.name}</div>{it.msg && <div className="msg">{it.msg}</div>}</div>
    <div className="md">
      <input value={title} onChange={e => setTitle(e.target.value)} title={t('书名')} spellCheck={false} />
      <input className="au" value={author} onChange={e => setAuthor(e.target.value)} title={t('作者')} spellCheck={false} placeholder={t('作者')} />
    </div>
    <span className="fmt">{it.ext || '?'}</span>
    <span className="tgt muted" title={target}>{target}</span>
    <div className="ra">
      {it.act === 'txt' && <button className="btn sm" onClick={onTxt}>{t('预览分章')}</button>}
      {it.act === 'drm' && <button className="btn sm" onClick={() => wip(t('仅保存记录'))}>{t('仅保存记录')}</button>}
      {it.act === 'suggest' && <span className="sug">✦ 《{it.sug[0]}》{it.sug[1]} <button className="btn sm" onClick={() => { setTitle(it.sug[0]); setAuthor(it.sug[1]) }}>{t('采用')}</button></span>}
      <label className="skip" title={t('跳过这个文件')}><input type="checkbox" checked={!skip} onChange={e => setSkip(!e.target.checked)} /></label>
    </div>
  </div>
}

// ---------------------------------------------------------------- TXT chapter split preview
const RULES = () => [
  ['auto', t('自动：第X章'), /^\s*第[0-9０-９零〇一二三四五六七八九十百千两]+[章回节卷集部篇](?:\s.*|$)/],
  ['chapter', 'Chapter N', /^\s*chapter\s+[0-9ivxlc]+\b.*/i],
  ['num', t('数字序号：1、 / 1.'), /^\s*\d{1,4}\s*[、.．]\s*\S.*/],
  ['custom', t('自定义正则…'), null],
]
const AD = /本书由.*(整理|提供)|更多精彩.*尽在|www\.[a-z0-9-]+\.(com|net|org)|手机阅读/i
const NUMS = ['一', '二', '三', '四', '五', '六', '七', '八', '九', '十', '十一', '十二']
const NAMES = ['陨落的天才', '斗气大陆', '客人', '云岚宗', '借来的时间', '退婚', '修炼', '药老', '坊市', '拍卖会', '离开', '魔兽山脉']
const SAMPLE = ['（本书由 示例小说网 整理，更多精彩尽在 www.example-novel.com）', '', '序', '这是一段放在第一章之前的引子。', '',
  ...NAMES.flatMap((nm, k) => [`第${NUMS[k]}章 ${nm}`, '',
    `“斗之力，${NUMS[k]}段！”`, '望着测验魔石碑上面闪亮得甚至有些刺眼的五个大字，少年面无表情，唇角有着一抹自嘲，',
    '紧握的手掌，因为大力，而导致略微尖锐的指甲深深的刺进了掌心之中，带来一阵阵钻心的疼痛……', '',
    '这是示例正文，用来演示分章规则与清理选项的效果。断开的一行', '会在“合并断行”打开时与上一行连起来。', '',
    ...(k % 4 === 1 ? ['本书由 示例小说网 整理', ''] : [])])].join('\n')

function split(text, re) {
  const lines = text.split('\n'), out = []
  const pre = t('前言')
  let cur = { title: pre, lines: [] }
  for (const ln of lines) {
    if (re && re.test(ln)) { if (cur.lines.some(l => l.trim())) out.push(cur); cur = { title: ln.trim(), lines: [] } }
    else cur.lines.push(ln)
  }
  if (cur.lines.some(l => l.trim()) || cur.title !== pre) out.push(cur)
  return out
}
function clean(lines, { ads, join }) {
  let l = ads ? lines.filter(x => !AD.test(x)) : lines
  if (join) {
    const o = []
    for (const x of l) {
      const prev = o[o.length - 1]
      if (prev && prev.trim() && x.trim() && !/[。！？”」…）.!?"]$/.test(prev.trim())) o[o.length - 1] = prev + x.trim()
      else o.push(x)
    }
    l = o
  }
  return l
}

function TxtPreview({ item, onClose }) {
  const [enc, setEnc] = useState('GBK')
  const [rule, setRule] = useState('auto')
  const [custom, setCustom] = useState('^第.+章')
  const [ads, setAds] = useState(true), [join, setJoin] = useState(true)
  const [cur, setCur] = useState(0)
  const rules = RULES()
  let re = rules.find(r => r[0] === rule)?.[2], reErr = ''
  if (rule === 'custom') { try { re = custom ? new RegExp(custom) : null } catch (e) { re = null; reErr = t('正则无效：{error}', { error: e.message }) } }
  const chapters = useMemo(() => split(SAMPLE, re), [re?.source, re?.flags]) // eslint-disable-line react-hooks/exhaustive-deps
  const adN = SAMPLE.split('\n').filter(x => AD.test(x)).length
  const ch = chapters[Math.min(cur, chapters.length - 1)]
  const body = ch ? clean(ch.lines, { ads, join }) : []
  return <>
    <header>
      <button className="icon-btn" title={t('返回')} onClick={onClose}><Icon name="back" /></button>
      <b>{t('{name} · 分章预览', { name: item.name })}</b><span className="demo-tag">{t('示例文本')}</span>
      <span className="sp" />
      <button className="icon-btn" title={t('关闭 (Esc)')} onClick={closeOverlay}><Icon name="x" /></button>
    </header>
    <div className="lib-txt-opts">
      <label>{t('编码')} <select value={enc} onChange={e => setEnc(e.target.value)}>{['UTF-8', 'GBK', 'GB18030', 'Big5', 'UTF-16'].map(x => <option key={x}>{x}</option>)}</select></label>
      <label>{t('分章规则')} <select value={rule} onChange={e => { setRule(e.target.value); setCur(0) }}>{rules.map(([k, label]) => <option key={k} value={k}>{label}</option>)}</select></label>
      {rule === 'custom' && <input className="re" value={custom} onChange={e => { setCustom(e.target.value); setCur(0) }} spellCheck={false} placeholder={t('正则表达式，匹配章节标题行')} />}
      <span className="sp" />
      <span className={reErr ? 'err' : 'muted'}>{reErr || t('识别 {n} 章', { n: chapters.length })}</span>
    </div>
    <div className="lib-txt">
      <div className="toc">{chapters.length <= 1 && !reErr && <div className="muted pad">{t('未识别到章节，试试其他规则')}</div>}
        {chapters.map((c, k) => <div key={k} className={'ci' + (k === cur ? ' on' : '')} onClick={() => setCur(k)}>{c.title}</div>)}</div>
      <div className="pv">{ch && <><h3>{ch.title}</h3>{body.map((l, k) => l.trim() ? <p key={k} className={AD.test(l) ? 'ad' : ''}>{l}</p> : null)}</>}</div>
    </div>
    <footer>
      <label><input type="checkbox" checked={ads} onChange={e => setAds(e.target.checked)} /> {t('删除广告行（检测到 {n} 处）', { n: adN })}</label>
      <label><input type="checkbox" checked={join} onChange={e => setJoin(e.target.checked)} /> {t('合并断行')}</label>
      <span className="sp" />
      <button className="btn" onClick={onClose}>{t('取消')}</button>
      <button className="btn primary" onClick={() => { toast(t('已应用分章规则 · {n} 章（示例）', { n: chapters.length }), { icon: 'done' }); onClose() }}>{t('确定')}</button>
    </footer>
  </>
}
