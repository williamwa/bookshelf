// First launch & Calibre migration wizard (UI.md §5.7) — port of design/migrate.html. Owned by W4.
// Real today: the app attaches ONE Calibre library read-only (path from env BS_LIB in this build); the book count
// shown for it comes from the real backend. Other detected libraries, mapping and progress are demo.
import { useEffect, useRef, useState } from 'react'
import { useStore, set, nav } from '../../store.js'
import { libWindow, isTauri } from '../../api.js'
import { toast, wip, isMac } from '../../ui/kit.jsx'
import { t } from '../../i18n.js'
import { createLib } from '../../shell/libraries.js'
import './onboarding.css'

const P = {
  check: '<path d="m3.5 8.5 3 3 6-7"/>',
  book: '<path d="M2.5 3.5c2-1 4-1 5.5 0v10c-1.5-1-3.5-1-5.5 0ZM13.5 3.5c-2-1-4-1-5.5 0v10c1.5-1 3.5-1 5.5 0Z"/>',
  copy: '<rect x="5" y="5" width="8.5" height="8.5" rx="1.5"/><path d="M11 5V3.5A1 1 0 0 0 10 2.5H3.5a1 1 0 0 0-1 1V10a1 1 0 0 0 1 1H5"/>',
  link: '<path d="M6.5 9.5l3-3M7 4.5l1-1a2.8 2.8 0 0 1 4 4l-1 1M9 11.5l-1 1a2.8 2.8 0 0 1-4-4l1-1"/>',
  chev: '<path d="m6 4 4 4-4 4"/>',
  warn: '<path d="M8 2.5 14 13H2Z"/><path d="M8 6.5v3M8 11.2v.1"/>',
  info: '<circle cx="8" cy="8" r="5.5"/><path d="M8 7.5v3.5M8 5.2v.1"/>',
  folder: '<path d="M2 4.5a1 1 0 0 1 1-1h3l1.5 1.5H13a1 1 0 0 1 1 1V12a1 1 0 0 1-1 1H3a1 1 0 0 1-1-1Z"/>',
  sun: '<circle cx="8" cy="8" r="3"/><path d="M8 1.5v1.5M8 13v1.5M1.5 8H3M13 8h1.5M3.4 3.4l1 1M11.6 11.6l1 1M12.6 3.4l-1 1M4.4 11.6l-1 1"/>',
  moon: '<path d="M13 9.5A5.5 5.5 0 1 1 6.5 3a4.5 4.5 0 0 0 6.5 6.5Z"/>',
}
const Svg = ({ n, className = '' }) => <svg className={'i ' + className} viewBox="0 0 16 16" dangerouslySetInnerHTML={{ __html: P[n] }} />
/** Inject React nodes into a translated string: fill(translated, { x: <b/> }) replaces {x}. */
const fill = (str, parts) => str.split(/\{(\w+)\}/).map((s, i) => i % 2 ? <span key={i}>{parts[s]}</span> : s)

// Functions (not constants) so strings are translated at render time.
const STEPS = () => [t('欢迎'), t('选择书库'), t('迁移方式'), t('映射确认'), t('迁移中'), t('完成')]
const DEMO_LIBS = () => [
  { nm: t('学术论文'), path: '~/Documents/Papers Library', books: 1306, size: 9.4, last: t('3 个月前'), demo: true },
  { nm: t('Calibre Library (旧)'), path: '/Volumes/Backup/Calibre Library', books: 4211, size: 11.7, last: t('2 年前'), note: t('外接磁盘'), demo: true },
]
const COLS = () => [
  ['#read', t('是/否'), [t('阅读状态 · 读完'), t('标签'), t('自定义字段'), t('不迁移')], 'ok'],
  ['#rating_goodreads', t('评分'), [t('自定义字段 · 评分'), t('我的评分（覆盖）'), t('不迁移')], 'ok'],
  ['#genre', t('文本，多值'), [t('标签（前缀 genre/）'), t('标签（无前缀）'), t('自定义字段')], 'ok'],
  ['#date_read', t('日期'), [t('阅读状态 · 读完日期'), t('自定义字段 · 日期')], 'ok'],
  ['#shelf', t('枚举：在读/想读/搁置'), [t('阅读状态（在读/想读/放弃）'), t('书单（每个值一个书单）')], 'ok'],
  ['#pages', t('整数'), [t('自定义字段 · 整数')], 'ok'],
  ['#summary_len', t('复合列（模板）'), null, 'warn'],
]
// [name, raw Calibre query (not translated), translation, status]
const SAVED = () => [
  [t('待读科幻'), 'tags:"=科幻" and not #read:true', t('智能书架：标签 是 科幻 · 阅读状态 不是 读完'), 'ok'],
  [t('五星'), 'rating:5', t('智能书架：评分 = 5'), 'ok'],
  [t('近 30 天添加'), 'date:>30daysago', t('智能书架：添加时间 在最近 30 天'), 'ok'],
  [t('无封面'), 'cover:false', t('智能书架：封面 为空'), 'ok'],
  [t('复杂查询'), 'template:"program: …"#@#:t:1', '⚠ ' + t('无法翻译，保存为原始查询文本'), 'warn'],
]
const fmt = n => Number(n || 0).toLocaleString('en-US')

function markOnboarded() { try { localStorage.setItem('bs-onboarded', '1') } catch {} }
function finish(to = ['home', {}]) { markOnboarded(); set({ onboarded: true }); nav(...to) }
// New empty Bookshelf library (M2 slice 1): pick folder → create → switch → land in the (empty) library view.
function newLib() { createLib().then(e => { if (e) { markOnboarded(); set({ onboarded: true }); nav('library', { filter: 'all' }) } }) }
function skip() { markOnboarded(); set({ onboarded: true }); nav('library', { filter: 'all' }) }

export function Onboarding() {
  const theme = useStore(s => s.theme)
  const [step, setStep] = useState(0)
  const [detected, setDetected] = useState(null)     // null = scanning
  const [real, setReal] = useState(null)             // real book count of the attached library
  const [libs, setLibs] = useState([true, false, false])
  const [mode] = useState('attach')                  // only read-only attach is implemented
  const [annots, setAnnots] = useState(true)
  const [myatoms, setMyatoms] = useState(false)
  const [started, setStarted] = useState(false)
  const [paused, setPaused] = useState(false)
  const [prog, setProg] = useState({ meta: 0, thumbs: 0, t0: 0, metaMs: 0 })
  const mainRef = useRef(null)

  // ---- detection: real count from the attached library (min 700ms so the scan reads as a scan) ----
  useEffect(() => {
    let dead = false
    const t0 = performance.now()
    libWindow({ query: '', offset: 0, limit: 1 })
      .then(r => r && typeof r.total === 'number' ? r.total : null, () => null)
      .then(total => setTimeout(() => {
        if (dead) return
        setReal(total); setDetected(total != null && total > 0)
      }, Math.max(0, 700 - (performance.now() - t0))))
    return () => { dead = true }
  }, [])

  const LIBS = [
    { nm: t('Calibre 书库'), path: isTauri ? t('$BS_LIB（当前附加）') : t('~/Calibre 书库'), books: real || 12480, size: +((real || 12480) * 0.0031).toFixed(1), last: t('刚刚'), current: true },
    ...DEMO_LIBS(),
  ]
  const selLibs = LIBS.filter((_, i) => libs[i])
  const B = selLibs.reduce((a, l) => a + l.books, 0)
  const anyDemo = selLibs.some(l => l.demo)

  // ---- progress animation (demo) ----
  const allDone = started && prog.meta >= B && prog.thumbs >= B
  useEffect(() => {
    if (!started || paused || allDone) return
    const id = setInterval(() => {
      setProg(p => {
        if (p.meta < B) {
          const meta = Math.min(B, p.meta + B / 14)
          return { ...p, meta, metaMs: meta >= B ? performance.now() - p.t0 : p.metaMs }
        }
        if (p.thumbs < B) return { ...p, thumbs: Math.min(B, p.thumbs + B / 32) }
        return p
      })
    }, 180)
    return () => clearInterval(id)
  }, [started, paused, allDone, B])

  const go = s => { setStep(s); mainRef.current?.scrollTo?.(0, 0) }
  const next = () => go(Math.min(5, step + 1))
  const prev = () => go(Math.max(0, step - 1))
  const start = () => { setStarted(true); setPaused(false); setProg({ meta: 0, thumbs: 0, t0: performance.now(), metaMs: 0 }); go(4) }
  const toggleTheme = () => set({ theme: document.documentElement.dataset.theme === 'dark' ? 'light' : 'dark' })

  let view
  if (step === 0) view = <Welcome {...{ detected, setDetected, LIBS, real, next }} />
  else if (step === 1) view = <ChooseLibs {...{ LIBS, libs, setLibs, selLibs, B, anyDemo, prev, next }} />
  else if (step === 2) view = <Mode {...{ prev, next, B }} />
  else if (step === 3) view = <Mapping {...{ annots, setAnnots, myatoms, setMyatoms, B, mode, prev, start }} />
  else if (step === 4) view = <Progress {...{ prog, B, annots, myatoms, paused, setPaused, go }} />
  else view = <Report {...{ B, selLibs, prog }} />

  return <div className="ob">
    <div className="ob-tb" data-tauri-drag-region>
      {isMac && <div style={{ width: 64, flex: 'none' }} data-tauri-drag-region />}
      <span data-tauri-drag-region>{t('Bookshelf · 欢迎')}</span>
      <span className="sp" data-tauri-drag-region />
      <button className="tbb" title={t('切换主题')} onClick={toggleTheme}><Svg n={theme === 'dark' || document.documentElement.dataset.theme === 'dark' ? 'sun' : 'moon'} />{t('主题')}</button>
      <button className="tbb" title={t('跳过向导，直接进入书库')} onClick={skip}>{t('跳过')}</button>
    </div>
    <div className="ob-wrap">
      <nav className="steps">
        <div className="brand"><span className="logo"><Svg n="book" /></span>Bookshelf</div>
        {STEPS().map((n, i) => {
          const locked = started && i < 4
          const c = i === step ? 'on' : i < step ? 'done' + (locked ? ' locked' : '') : ''
          return <div key={i} className={'st ' + c} onClick={() => { if (i < step && !locked) go(i) }}>
            <span className="n">{i < step ? <Svg n="check" /> : i + 1}</span>{n}
          </div>
        })}
        <div className="foot">{t('原 Calibre 书库不会被修改。')}<br />{t('迁移随时可以中断，下次启动继续。')}<br /><span className="lnk" onClick={skip}>{t('跳过向导 →')}</span></div>
      </nav>
      <main className="ob-main" ref={mainRef}><div className="pane" key={step}>{view}</div></main>
    </div>
  </div>
}

function Welcome({ detected, setDetected, LIBS, real, next }) {
  const scanning = detected === null, L = LIBS[0]
  return <>
    <h1>{t('欢迎使用 Bookshelf')}</h1>
    <p className="lead">{t('一个安静、快速的书房。先把你的书搬进来。')}</p>
    <div className="scan">
      {scanning ? <><span className="ob-spin" />{t('正在查找已有的 Calibre 书库…')}</>
        : detected ? <><span className="check"><Svg n="check" /></span>{t('找到 {n} 个 Calibre 书库（读取自 Calibre 设置，未扫描磁盘）', { n: LIBS.length })}</>
          : t('未发现 Calibre 书库')}
    </div>
    {scanning ? <div className="card ghost" /> : detected ? <>
      <div className="card detect">
        <div className="big"><Svg n="book" /></div>
        <div>
          <b>{L.nm}</b> <span className="meta mono">{L.path}</span>
          <div className="meta">{t('{n} 本书 · 约 {size} GB · 最近使用：{last}', { n: fmt(L.books), size: L.size, last: L.last })}</div>
          <div className="meta">{t('另有 {n} 个书库，可在下一步选择', { n: LIBS.length - 1 })}<span className="tag-demo">{t('演示')}</span></div>
        </div>
      </div>
      <div className="actions">
        <button className="btn pri" onClick={next} autoFocus>{t('从 Calibre 迁移 →')}</button>
        <button className="btn" onClick={newLib}>{t('新建空书库')}</button>
        <span className="spacer" />
        <span className="lnk" onClick={() => toast(t('本构建中书库路径由环境变量 BS_LIB 指定；文件夹选择器开发中'), { icon: 'folder' })}>{t('书库在别处…')}</span>
      </div>
      <div className="note-callout"><b>{t('不确定？')}</b>{t('Bookshelf 以只读方式附加 Calibre 书库，Calibre 照常可用。两边可以并行用一段时间，满意再离开。')}</div>
    </> : <>
      <div className="card detect">
        <div className="big"><Svg n="folder" /></div>
        <div><b>{t('从一个空书库开始')}</b><div className="meta">{t('之后可以把文件或文件夹直接拖进窗口。')}</div></div>
      </div>
      <div className="actions">
        <button className="btn pri" onClick={newLib}>{t('新建书库')}</button>
        <span className="spacer" />
        <span className="lnk" onClick={() => setDetected(true)}>{t('我的 Calibre 书库在别处…')}</span>
      </div>
      <div className="note-callout"><b>{t('提示：')}</b>{fill(t('本构建通过环境变量 {var} 指定要附加的 Calibre 书库目录（含 metadata.db）。'), { var: <span className="mono">BS_LIB</span> })}</div>
    </>}
  </>
}

function ChooseLibs({ LIBS, libs, setLibs, selLibs, B, anyDemo, prev, next }) {
  const tot = +selLibs.reduce((a, l) => a + l.size, 0).toFixed(1)
  return <>
    <h1>{t('选择要迁移的书库')}</h1>
    <p className="lead">{fill(t('勾选多个时，会合并为一个 Bookshelf 书库；来源会记录为标签 {tag}，重复的书自动合并。'), { tag: <span className="mono">{t('来源/书库名')}</span> })}</p>
    <div className="libs">
      {LIBS.map((l, i) => <div key={i} className={'lib' + (libs[i] ? ' on' : '')} onClick={() => setLibs(v => v.map((x, j) => j === i ? !x : x))}>
        <span className="cb"><Svg n="check" /></span>
        <div style={{ minWidth: 0 }}>
          <div className="nm">{l.nm}{l.note && <> <span className="pill warn">{l.note}</span></>}{l.current && <> <span className="pill ok">{t('当前附加')}</span></>}{l.demo && <span className="tag-demo">{t('演示')}</span>}</div>
          <div className="meta mono">{l.path}</div>
        </div>
        <div className="r">{t('{n} 本 · {size} GB', { n: fmt(l.books), size: l.size })}<br />{t('最近使用：{last}', { last: l.last })}</div>
      </div>)}
    </div>
    <p className="hint">{t('已选 {libs} 个书库 · {n} 本书 · {size} GB', { libs: selLibs.length, n: fmt(B), size: tot })}{selLibs.length > 1 ? ' · ' + t('预计约 3% 为重复书（按 ISBN + 书名作者判断，迁移后可在 待整理 中确认）') : ''}</p>
    {anyDemo && <div className="note-callout"><b>{t('说明：')}</b>{t('本构建只附加一个书库（当前附加的那个）；合并多个书库仍在开发中，后续步骤中其余书库为演示。')}</div>}
    <div className="actions">
      <button className="btn" onClick={prev}>{t('← 返回')}</button><span className="spacer" />
      <button className="btn pri" onClick={next} disabled={!selLibs.length}>{t('继续')}</button>
    </div>
  </>
}

function Mode({ prev, next }) {
  const need = 0.3, free = 210
  return <>
    <h1>{t('文件怎么处理？')}</h1>
    <p className="lead">{t('两种方式都不会修改 Calibre 书库里的任何文件。')}</p>
    <div className="opts">
      <button className="opt on">
        <span className="rec">{t('推荐')}</span><span className="ic"><Svg n="link" /></span>
        <h4>{t('只读附加')}</h4>
        <p>{t('不复制文件，Bookshelf 只读地使用 Calibre 文件夹里的书和 metadata.db。在 Calibre 里的改动会自动同步过来。')}</p>
        <ul><li>{t('几乎不占额外空间（仅缩略图与索引）')}</li><li>{t('几秒即可开始使用')}</li><li>{t('以后可随时一键“收进书库”')}</li></ul>
      </button>
      <button className="opt" onClick={() => wip(t('导入副本'))}>
        <span className="rec wip">{t('开发中')}</span><span className="ic"><Svg n="copy" /></span>
        <h4>{t('导入副本')}</h4>
        <p>{t('Bookshelf 拥有一份独立副本，Calibre 保持原样，两边互不影响。')}</p>
        <ul><li>{t('需要与书库同等的额外空间')}</li><li>{t('复制在后台进行，不用等')}</li><li>{t('以后可安全卸载 Calibre')}</li></ul>
      </button>
    </div>
    <div className="disk">
      <span>{t('磁盘')}</span>
      <div className="diskbar"><i style={{ width: (500 - free) / 500 * 100 + '%', background: 'var(--text-3)' }} /><i style={{ width: Math.max(0.6, need / 500 * 100) + '%', background: 'var(--accent)' }} /></div>
      <span>{t('需要 {need} GB · 剩余 {free} GB', { need, free })} <span style={{ color: 'var(--ok)' }}>✓</span></span>
    </div>
    <h3>{t('附加的 Calibre 书库')}</h3>
    <div className="loc"><div className="field mono">{isTauri ? '$BS_LIB' : t('~/Calibre 书库')}</div><button className="btn sm" onClick={() => wip(t('更改书库位置'))}>{t('更改…')}</button></div>
    <p className="hint">{fill(t('本构建中书库目录由环境变量 {var} 配置。Bookshelf 自己的数据（阅读进度、笔记、缩略图）存放在独立的数据目录，不写入 Calibre 文件夹。'), { var: <span className="mono">BS_LIB</span> })}</p>
    <div className="actions"><button className="btn" onClick={prev}>{t('← 返回')}</button><span className="spacer" /><button className="btn pri" onClick={next}>{t('继续')}</button></div>
  </>
}

function Mapping({ annots, setAnnots, myatoms, setMyatoms, B, prev, start }) {
  return <>
    <h1>{t('确认怎么对应')}</h1>
    <p className="lead">{t('大部分已自动匹配好。只需看一下标黄的项。这些以后都可以在设置里修改。')}</p>
    <details className="sec" open>
      <summary><Svg n="chev" className="chev" />{t('自定义列')}<span className="sum"><span className="pill ok">{t('{n} 自动匹配', { n: 6 })}</span><span className="pill warn">{t('{n} 需注意', { n: 1 })}</span></span></summary>
      {COLS().map(([c, typ, opts, st]) => <div key={c} className={'map' + (st === 'warn' ? ' bad' : '')}>
        <div className="src"><code>{c}</code><small>{typ}</small></div>
        <span className="arr">→</span>
        <div>{opts ? <select className="sel" defaultValue={opts[0]}>{opts.map(o => <option key={o}>{o}</option>)}</select>
          : <><code>{'{#pages:…}'}</code> {t('模板无法迁移，保留为只读备注')}</>}</div>
        <div>{st === 'ok' ? <span className="pill ok">{t('已匹配')}</span> : <span className="pill warn">{t('保留')}</span>}</div>
      </div>)}
    </details>
    <details className="sec" open>
      <summary><Svg n="chev" className="chev" />{t('保存的搜索与虚拟书库 → 智能书架')}<span className="sum"><span className="pill ok">{t('{n} 已翻译', { n: 4 })}</span><span className="pill warn">{t('{n} 无法翻译', { n: 1 })}</span></span></summary>
      {SAVED().map(([n, q, to, st]) => <div key={n} className={'map wide' + (st === 'warn' ? ' bad' : '')}>
        <div className="src">{n}<small className="mono">{q}</small></div>
        <span className="arr">→</span>
        <div style={{ fontSize: 12 }}>{to}</div>
        <div>{st === 'ok' ? <span className="pill ok">{t('已翻译')}</span> : <span className="pill warn">{t('原样')}</span>}</div>
      </div>)}
    </details>
    <details className="sec">
      <summary><Svg n="chev" className="chev" />{t('笔记与阅读进度')}<span className="sum">{t('1,204 条标注 · 386 本的阅读位置')}</span></summary>
      <div className="row">
        <span className={'toggle' + (annots ? ' on' : '')} role="switch" aria-checked={annots} onClick={() => setAnnots(v => !v)} />
        <div style={{ flex: 1 }}>{t('迁移 Calibre 阅读器中的高亮与批注')}<div className="meta">{t('1,204 条 → 笔记，保留颜色与时间；阅读位置一并迁移')}</div></div>
      </div>
      <div className="row">
        <span className={'toggle' + (myatoms ? ' on' : '')} role="switch" aria-checked={myatoms} onClick={() => setMyatoms(v => !v)} />
        <div style={{ flex: 1 }}>{t('同步到 myatoms')}<div className="meta">{t('每条高亮成为一条原子笔记，可在 myatoms 中用 AI 回顾。')}
          {myatoms ? <span style={{ color: 'var(--ok)' }}>{t('已开启 · 迁移完成后在后台上传（演示）')}</span> : t('需要登录 · 也可以以后在设置里开启')}</div></div>
        {!myatoms && <button className="btn sm" onClick={() => wip(t('登录 myatoms'))}>{t('登录 myatoms')}</button>}
      </div>
    </details>
    <details className="sec">
      <summary><Svg n="chev" className="chev" />{t('其他')}<span className="sum">{t('插件数据、设备、偏好')}</span></summary>
      <div className="row"><Svg n="info" className="i-info" /><div style={{ flex: 1 }}>{t('插件数据（Goodreads Sync、Count Pages）')}<div className="meta">{t('插件写入自定义列的数据会迁移；插件本身的设置不会迁移')}</div></div></div>
      <div className="row"><Svg n="info" className="i-info" /><div style={{ flex: 1 }}>{t('设备与发送设置')}<div className="meta">{t('已识别 Kindle Paperwhite（上次连接 12-14）；插入时会自动以“已同步的书”状态识别')}</div></div></div>
      <div className="row"><Svg n="info" className="i-info" /><div style={{ flex: 1 }}>{t('转换偏好、元数据下载源、列布局')}<div className="meta">{t('Bookshelf 使用自己的默认值，不迁移')}</div></div></div>
    </details>
    <p className="hint">{t('映射预览为演示数据：当前构建只读使用 Calibre 的标准字段，自定义列映射将在后续版本生效。')}</p>
    <div className="actions">
      <button className="btn" onClick={prev}>{t('← 返回')}</button><span className="spacer" />
      <span className="meta" style={{ marginRight: 6 }}>{t('{n} 本 · 只读附加', { n: fmt(B) })}</span>
      <button className="btn pri" onClick={start}>{t('开始迁移')}</button>
    </div>
  </>
}

function ProgRow({ label, val, max, state, extra }) {
  const pct = max ? Math.min(100, val / max * 100) : 0
  const ic = state === 'done' ? <span className="check"><Svg n="check" /></span> : state === 'run' ? <span className="ob-spin" /> : <span className="dot" />
  return <div className={'prog' + (state === 'done' ? ' done' : state === 'wait' ? ' wait' : state === 'idle' ? ' idle' : '')}>
    <div className="hd">{ic}<b>{label}</b><span className="v">{extra}</span></div>
    <div className="bar"><i style={{ width: (state === 'idle' ? 100 : pct) + '%' }} /></div>
  </div>
}

function Progress({ prog, B, annots, myatoms, paused, setPaused, go }) {
  const metaDone = prog.meta >= B, thDone = prog.thumbs >= B
  const secs = Math.max(1, Math.round((prog.metaMs || 0) / 1000))
  return <>
    <h1>{metaDone ? t('书库已经可以用了') : t('正在读取 Calibre 书库…')}</h1>
    <p className="lead">{metaDone ? t('剩下的工作在后台进行。现在就可以开始浏览、搜索和阅读——书会直接从 Calibre 文件夹只读打开。') : t('先读取书目信息，通常只需要几秒。')}</p>
    <ProgRow label={t('书目信息')} val={prog.meta} max={B} state={metaDone ? 'done' : 'run'} extra={metaDone ? t('{n} 本 · 用时 {s} 秒', { n: fmt(B), s: secs }) : `${fmt(Math.floor(prog.meta))} / ${fmt(B)}`} />
    {annots && <ProgRow label={t('笔记与阅读位置')} val={metaDone ? 1 : 0} max={1} state={metaDone ? 'done' : 'wait'} extra={metaDone ? t('{n} 条', { n: '1,204' }) : t('等待中')} />}
    <ProgRow label={t('生成封面缩略图')} val={prog.thumbs} max={B} state={thDone ? 'done' : metaDone ? 'run' : 'wait'} extra={metaDone ? `${fmt(Math.floor(prog.thumbs))} / ${fmt(B)}` : t('等待中')} />
    <ProgRow label={t('全文索引')} val={0} max={1} state={metaDone ? 'idle' : 'wait'} extra={metaDone ? t('电脑空闲时进行 · 可在 活动 中查看') : t('等待中')} />
    {myatoms && <ProgRow label={t('上传到 myatoms')} val={0} max={1} state="wait" extra={t('其他步骤完成后')} />}
    <div className="actions">
      <span className="lnk" onClick={() => setPaused(p => !p)}>{paused ? t('继续') : t('暂停')}</span>
      <span className="spacer" />
      {metaDone && !thDone && <span className="meta" style={{ marginRight: 6 }}>{t('后台进度会显示在状态栏')}</span>}
      <button className={'btn' + (thDone ? '' : ' pri')} disabled={!metaDone} onClick={() => finish(['library', { filter: 'all' }])}>{t('开始使用')}</button>
      {thDone && <button className="btn pri" onClick={() => go(5)} autoFocus>{t('查看迁移报告')}</button>}
    </div>
  </>
}

function Report({ B, selLibs }) {
  const readable = Math.max(0, B - 32)
  return <>
    <div className="big-ok"><span className="check"><Svg n="check" /></span><div><b style={{ fontSize: 16 }}>{t('迁移完成')}</b>
      <div className="meta">{t('{n} 本书的书目已就绪，其中 {m} 本带文件 · Calibre 书库未做任何改动', { n: fmt(B), m: fmt(readable) })}</div></div></div>
    <div className="stats">
      <div className="stat"><div className="k">{t('可阅读的书')}</div><div className="v">{fmt(readable)}</div></div>
      <div className="stat"><div className="k">{t('笔记')}</div><div className="v">1,204</div></div>
      <div className="stat"><div className="k">{t('智能书架')}</div><div className="v">5</div></div>
      <div className="stat"><div className="k">{t('用时')}</div><div className="v">{t('1 分 12 秒')}</div></div>
    </div>
    <h3>{t('需要你看一眼（{n}）', { n: 3 })}<span className="tag-demo">{t('演示')}</span></h3>
    <div className="card warns" style={{ padding: 0 }}>
      <div className="w"><Svg n="warn" className="i-warn" /><div className="t">{t('32 本书的文件在 Calibre 中已丢失')}<small>{t('书目信息已迁移，标记为“缺少文件”。可以重新拖入文件补上。')}</small></div>
        <span className="go lnk" onClick={() => finish(['library', { filter: 'inbox' }])}>{t('在 待整理 中查看 →')}</span></div>
      <div className="w"><Svg n="warn" className="i-warn" /><div className="t">{t('1 个复合列、1 个保存的搜索无法自动翻译')}<small>{t('#summary_len 保留为只读备注；“复杂查询”保存为原始文本')}</small></div>
        <span className="go lnk" onClick={() => finish(['settings', { tab: 'general' }])}>{t('打开设置 →')}</span></div>
      <div className="w"><Svg n="info" className="i-info" /><div className="t">{t('发现 {n} 组可能重复的书', { n: selLibs.length > 1 ? 41 : 6 })}<small>{t('没有自动合并，等你确认')}</small></div>
        <span className="go lnk" onClick={() => finish(['library', { filter: 'inbox' }])}>{t('在 待整理 中查看 →')}</span></div>
    </div>
    <p className="hint">{t('这份报告随时可以在 命令面板 → “重新运行迁移向导” 中再次打开。')}</p>
    <div className="actions"><span className="spacer" /><button className="btn pri" onClick={() => finish()} autoFocus>{t('进入 Bookshelf')}</button></div>
  </>
}
