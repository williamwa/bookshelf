// Import (F-201, UI.md §4.7): real preview → import job → progress, into the active Bookshelf library.
// Calibre libraries and plain folders are read-only: the panel says so and offers to create a Bookshelf library.
// Paths come from drag-drop (full paths in the app), the native file/folder picker, or `files` props.
// The TXT chapter-split preview below is still a demo on sample text.
import { useEffect, useMemo, useRef, useState } from 'react'
import { closeOverlay, openOverlay, get, set, useStore } from '../../store.js'
import { Icon, toast } from '../../ui/kit.jsx'
import { isTauri, isNotShelf, shelfImportPreview, shelfImportStart, shelfImportCancel, shelfImportResume, shelfStatus, onImportProgress, pickImport } from '../../api.js'
import { createLib, switchLib, KIND } from '../../shell/libraries.js'
import { t, tn } from '../../i18n.js'
import './library.css'
import { errMsg } from '../../errors.js'

const GROUPS = () => [['issue', t('需要处理'), 'smart'], ['dup', t('重复·跳过'), 'x'], ['new', t('新书'), 'plus']]
const ST = { new: 'new', duplicate: 'dup', error: 'issue' }
const baseName = p => String(p).split(/[\\/]/).pop()
const mb = n => n >= 1e9 ? (n / 1e9).toFixed(1) + ' GB' : (n / 1e6).toFixed(n < 1e7 ? 1 : 0) + ' MB'
const REASON = () => ({
  'unsupported format': t('不支持的格式'), 'not found': t('找不到文件'), 'inside this library': t('已在本书库中'),
  'no e-books in archive': t('压缩包里没有电子书'), 'cannot read folder': t('无法读取文件夹'),
})
const reason = r => REASON()[r] || r

/** Report the end of an import even when the panel was closed (runs in the background). */
function watchJob(job) {
  const un = onImportProgress(p => {
    if (p.job_id !== job) return
    if (p.state === 'running') { set({ status: t('正在导入 {done}/{total}…', { done: p.done, total: p.total }) }); return }
    un(); set({ status: '' })
    if (p.state === 'cancelled') toast(t('已取消导入：已新增 {n} 本', { n: p.imported }))
    else if (p.state === 'failed') toast(t('导入失败：{error}', { error: errMsg(p.current) }), { icon: 'x', ms: 8000 })
    else toast(t('导入完成：新增 {n} 本，重复 {d}，失败 {f}', { n: p.imported, d: p.duplicates, f: p.failed }), { icon: 'done', ms: 6000 })
  })
}

export function ImportPanel({ files }) {
  const lib = useStore(s => s.lib), libs = useStore(s => s.libs) || []
  const [paths, setPaths] = useState(Array.isArray(files) && files.length ? files : null)
  const [pv, setPv] = useState(null), [err, setErr] = useState(null), [busy, setBusy] = useState(false)
  const [skip, setSkip] = useState(() => new Set())
  const [open, setOpen] = useState({ issue: true, dup: false, new: true })
  const [txt, setTxt] = useState(null)
  const [job, setJob] = useState(null), [prog, setProg] = useState(null)
  const [resumable, setResumable] = useState([])
  const fileRef = useRef(null)
  const writable = lib?.kind === 'bookshelf'

  useEffect(() => { if (writable && !paths) shelfStatus().then(s => setResumable(s.resumable || [])).catch(() => {}) }, [writable, paths])
  useEffect(() => {
    if (!paths || !writable) return
    let dead = false
    setBusy(true); setErr(null); setPv(null)
    shelfImportPreview(paths).then(r => { if (!dead) { setPv(r); setSkip(new Set()) } })
      .catch(e => { if (!dead) setErr(e) }).finally(() => { if (!dead) setBusy(false) })
    return () => { dead = true }
  }, [paths, writable])
  useEffect(() => job == null ? undefined : onImportProgress(p => { if (p.job_id === job) setProg(p) }), [job])

  const pick = async dir => {
    if (!isTauri && !dir) { fileRef.current?.click(); return }
    const r = await pickImport(dir)
    if (r?.length) setPaths(r)
  }
  const start = async () => {
    try {
      const j = await shelfImportStart(paths, [...skip])
      setJob(j); setProg({ job_id: j, total: pv.items.length, done: 0, imported: 0, duplicates: 0, failed: 0, current: '', state: 'running' })
      watchJob(j)
    } catch (e) { setErr(e) }
  }
  const resume = async j => { await shelfImportResume(j.id); setJob(j.id); setProg({ job_id: j.id, total: j.total, done: j.done, imported: 0, duplicates: 0, failed: 0, current: '', state: 'running' }); watchJob(j.id) }

  let body
  if (!writable) body = <ReadOnly lib={lib} libs={libs} paths={paths} />
  else if (job != null) body = <ImportProgress p={prog} onCancel={() => shelfImportCancel(job)} />
  else if (!paths) body = <>
    <div className="lib-imp-pick">
      <Icon name="import" style={{ width: 28, height: 28, color: 'var(--accent)' }} />
      <div><b>{t('选择要导入的书')}</b><div className="muted">{t('或直接把文件、文件夹、ZIP 压缩包拖进窗口。原文件不会被改动。')}</div></div>
      <span className="sp" />
      <button className="btn" onClick={() => pick(true)}><Icon name="folder" />{t('选择文件夹…')}</button>
      <button className="btn primary" onClick={() => pick(false)}>{t('选择文件…')}</button>
      <input ref={fileRef} type="file" multiple hidden onChange={e => { const l = [...(e.target.files || [])].map(f => f.name); if (l.length) setPaths(l) }} />
    </div>
    <div className="lib-imp-resume">
      <Icon name="lib" /><span>{t('已经在用 Calibre？可以把整个 Calibre 书库迁移过来（含自定义列、保存的搜索和阅读进度）。')}</span><span className="sp" />
      <button className="btn sm" onClick={() => openOverlay('migrate')}>{t('从 Calibre 迁移…')}</button>
    </div>
    {resumable.map(j => <div key={j.id} className="lib-imp-resume">
      <Icon name="smart" /><span>{t('上次的导入没有完成（{done}/{total}）', { done: j.done, total: j.total })}</span><span className="sp" />
      <button className="btn sm primary" onClick={() => resume(j)}>{t('继续导入')}</button>
    </div>)}
    <div className="lib-imp-body" />
  </>
  else body = <PreviewView {...{ pv, err, busy, skip, setSkip, open, setOpen, setTxt, start, paths }} />

  return <div className="overlay lib-imp-ov" onMouseDown={e => { if (e.target === e.currentTarget) closeOverlay() }}>
    <div className="dialog lib-imp" role="dialog" aria-label={t('导入')}>
      {txt ? <TxtPreview item={txt} onClose={() => setTxt(null)} /> : <>
        <header>
          <b>{paths ? t('导入 {n} 个项目', { n: paths.length.toLocaleString() }) : t('导入')}</b>
          {writable && <span className="muted ell">→ {lib.name}</span>}
          <span className="sp" />
          <button className="icon-btn" title={t('关闭 (Esc)')} onClick={closeOverlay}><Icon name="x" /></button>
        </header>
        {body}
      </>}
    </div>
  </div>
}

function ReadOnly({ lib, libs, paths }) {
  const shelves = libs.filter(l => l.kind === 'bookshelf')
  const reopen = () => { if (paths && get().lib?.kind === 'bookshelf') openOverlay('import', { files: paths }) }
  const create = async () => { const e = await createLib(); if (e) setTimeout(reopen, 50) }
  const go = async id => { await switchLib(id); setTimeout(reopen, 50) }
  return <div className="lib-imp-ro">
    <Icon name="lib" style={{ width: 32, height: 32, color: 'var(--accent)' }} />
    <b>{t('「{name}」是只读的{kind}', { name: lib?.name || '', kind: KIND[lib?.kind] || '' })}</b>
    <p className="muted">{t('Bookshelf 不会在 Calibre 书库或普通文件夹里写入任何文件。要导入书，请新建一个 Bookshelf 书库（或切换到已有的）——之后可以把 Calibre 书库也迁移过来。')}</p>
    <div className="acts">
      {lib?.kind === 'calibre' && <button className="btn primary" onClick={() => openOverlay('migrate', { source: lib.path })}><Icon name="import" />{t('迁移到 Bookshelf 书库…')}</button>}
      <button className={'btn' + (lib?.kind === 'calibre' ? '' : ' primary')} onClick={create}><Icon name="plus" />{t('新建 Bookshelf 书库…')}</button>
      {shelves.map(l => <button key={l.id} className="btn" onClick={() => go(l.id)}>{t('切换到「{name}」', { name: l.name })}</button>)}
      <button className="btn" onClick={closeOverlay}>{t('取消')}</button>
    </div>
    {paths && <p className="muted sm">{t('待导入：{names}', { names: paths.slice(0, 4).map(baseName).join('、') + (paths.length > 4 ? '…' : '') })}</p>}
  </div>
}

function PreviewView({ pv, err, busy, skip, setSkip, open, setOpen, setTxt, start, paths }) {
  const groups = GROUPS()
  const rows = useMemo(() => {
    if (!pv) return []
    const r = pv.items.map(it => ({ ...it, st: ST[it.status] || 'issue' }))
    for (const [path, why] of pv.skipped) r.push({ idx: -1, key: 'skip:' + path, st: 'issue', title: baseName(path), authors: [], formats: [], size: 0, sources: [path], message: reason(why), skipped: true })
    return r
  }, [pv])
  if (err) return <div className="lib-imp-body pad err">{isNotShelf(err) ? t('当前书库是只读的') : errMsg(err)}</div>
  if (busy || !pv) return <div className="lib-imp-body pad muted">{t('正在分析 {n} 个项目（读取元数据、计算校验和）…', { n: paths.length })}</div>
  const by = st => rows.filter(i => i.st === st)
  const n = pv.items.filter(i => i.status === 'new' && !skip.has(i.idx)).length
  const toggle = idx => setSkip(s => { const x = new Set(s); if (x.has(idx)) x.delete(idx); else x.add(idx); return x })
  const short = pv.free_bytes != null && pv.bytes_needed > pv.free_bytes
  return <>
    <div className="lib-imp-sum">
      <span className="muted">{t('识别为 {n} 本书', { n: pv.items.length })}</span>
      {groups.map(([st, label]) => <button key={st} className={'sumchip ' + st} onClick={() => setOpen(o => ({ ...o, [st]: true }))}>{label} <b>{by(st).length}</b></button>)}
      <span className="sp" />
      <span className="muted sm">{pv.clone_supported ? t('{size} · 同一磁盘上用写时复制，几乎不占额外空间', { size: mb(pv.bytes_new) }) : t('{size} 将复制到书库', { size: mb(pv.bytes_new) })}</span>
    </div>
    <div className="lib-imp-body">
      {groups.map(([st, label, ic]) => {
        const l = by(st); if (!l.length) return null
        return <section key={st}>
          <div className="gh" onClick={() => setOpen(o => ({ ...o, [st]: !o[st] }))}>
            <span className="tw">{open[st] ? '▾' : '▸'}</span><Icon name={ic} size={13} /><b>{label}</b><span className="muted">({l.length})</span>
          </div>
          {open[st] && <div className="tbl">
            {l.map(it => <ImpRow key={it.key || it.idx} it={it} off={it.st !== 'new' || skip.has(it.idx)} onToggle={it.st === 'new' ? () => toggle(it.idx) : null} onTxt={() => setTxt({ name: baseName(it.sources[0]) })} />)}
          </div>}
        </section>
      })}
    </div>
    <footer>
      {short && <span className="err">{t('磁盘空间不足：需要 {need}，可用 {free}', { need: mb(pv.bytes_needed), free: mb(pv.free_bytes) })}</span>}
      <span className="muted sm">{t('原文件保持不动；重复的书（内容完全相同）会跳过。')}</span>
      <span className="sp" />
      <button className="btn" onClick={closeOverlay}>{t('取消')}</button>
      <button className="btn primary" disabled={!n || short} onClick={start}>{t('导入 {n} 本', { n })}</button>
    </footer>
  </>
}

function ImpRow({ it, off, onToggle, onTxt }) {
  const msg = it.message || (it.duplicate_of ? (it.duplicate_of.in_trash ? t('与废纸篓中的《{title}》相同', { title: it.duplicate_of.title }) : t('书库里已有《{title}》', { title: it.duplicate_of.title }))
    : it.duplicate_in_selection != null ? t('与本次导入的另一个文件相同') : '')
  const src = it.sources.map(baseName).join(' + ')
  const target = it.skipped ? t('跳过') : it.st === 'dup' ? t('跳过') : it.st === 'issue' ? t('无法导入') : off ? t('跳过') : t('书库')
  return <div className={'irow' + (off ? ' off' : '')}>
    <span className={'st ' + it.st}>{it.st === 'issue' ? '⚠' : it.st === 'dup' ? '≡' : '+'}</span>
    <div className="file"><div className="fn" title={it.sources.join('\n')}>{src}</div>{msg && <div className="msg" title={msg}>{msg}</div>}</div>
    <div className="md"><span className="ell" title={it.title}>{it.title}</span><span className="au ell muted">{it.authors.join(' & ')}</span></div>
    <span>{it.formats.map(f => <span key={f} className="fmt">{f}</span>)}</span>
    <span className="tgt muted">{target}{it.size ? ' · ' + mb(it.size) : ''}</span>
    <div className="ra">
      {it.formats.includes('TXT') && <button className="btn sm" onClick={onTxt}>{t('预览分章')}</button>}
      {onToggle && <label className="skip" title={t('跳过这个文件')}><input type="checkbox" checked={!off} onChange={onToggle} /></label>}
    </div>
  </div>
}

function ImportProgress({ p, onCancel }) {
  if (!p) return null
  const pct = p.total ? Math.round(p.done / p.total * 100) : 0
  const running = p.state === 'running'
  return <>
    <div className="lib-imp-prog">
      <div className="bar"><i style={{ width: pct + '%' }} /></div>
      <div className="row">
        <b>{running ? t('正在导入 {done}/{total}', { done: p.done, total: p.total }) : p.state === 'cancelled' ? t('已取消') : p.state === 'failed' ? t('导入失败') : t('导入完成')}</b>
        <span className="sp" /><span className="muted">{t('新增 {n} · 重复 {d} · 失败 {f}', { n: p.imported, d: p.duplicates, f: p.failed })}</span>
      </div>
      {running && p.current && <div className="muted ell sm">{p.current}</div>}
      {p.state === 'failed' && <div className="err">{p.current}</div>}
    </div>
    <div className="lib-imp-body" />
    <footer>
      <span className="muted sm">{running ? t('可以关闭这个窗口，导入会在后台继续；中断后下次可以继续。') : ''}</span>
      <span className="sp" />
      {running && <button className="btn" onClick={onCancel}>{t('取消导入')}</button>}
      <button className="btn primary" onClick={closeOverlay}>{running ? t('后台继续') : t('完成')}</button>
    </footer>
  </>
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
