// Settings (UI.md §4.10). Real: theme / coverSize / view / sidebar / inspector (store). Everything else: session-local demo.
import { useEffect, useState } from 'react'
import { useStore, set, get, nav } from '../../store.js'
import { Icon, toast, wip, MOD } from '../../ui/kit.jsx'
import { devices, HL_COLORS } from '../../mock.js'
import { isTauri, libWindow } from '../../api.js'
import { KIND, switchLib, addLib, removeLib, openLibMenu } from '../../shell/libraries.js'
import { Toggle, Seg, Select, Row, Pill, useLocal } from './controls.jsx'
import './settings.css'

const TABS = [
  ['general', '通用', 'gear'], ['library', '书库', 'lib'], ['reading', '阅读', 'book'], ['notes', '笔记', 'note'],
  ['devices', '设备', 'dev'], ['metadata', '元数据', 'tag'], ['ai', 'AI', 'sparkle'], ['advanced', '高级', 'keyboard'],
]
// search index: [tab, label]
const INDEX = [
  ['general', '外观 主题 深色 浅色 跟随系统'], ['general', '强调色'], ['general', '封面大小'], ['general', '默认视图 封面墙 列表'], ['general', '侧栏'], ['general', '检查器'],
  ['general', '启动时打开 首页'], ['general', '语言'], ['general', '减少动态效果'], ['general', '删除前确认'],
  ['library', 'Calibre 书库 只读 附加'], ['library', '书库位置 移动'], ['library', '文件组织 命名模板'], ['library', '监视文件夹 自动导入'], ['library', '回收站 保留'], ['library', '体检 维护'],
  ['reading', '阅读主题 纸 深 纯黑'], ['reading', '阅读器跟随界面'], ['reading', '字体 字号 行高'], ['reading', '翻页 滚动 分页'], ['reading', '新窗口打开'], ['reading', '剩余时间'],
  ['notes', '默认高亮颜色'], ['notes', '导出格式 模板 Markdown'], ['notes', 'Kindle 笔记回收'], ['notes', 'Readwise 同步'], ['notes', '每日回顾'],
  ['devices', '设备 Kindle Kobo'], ['devices', 'Send to Kindle 邮件'], ['devices', '自动转换 格式'],
  ['metadata', '元数据来源 豆瓣 Google Books Open Library'], ['metadata', '导入时补全'], ['metadata', '覆盖规则'], ['metadata', '高清封面'],
  ['ai', 'AI 提供方 Ollama Claude API Key'], ['ai', '命令面板 理解长句'], ['ai', '自动标签 分类'], ['ai', '笔记摘要'], ['ai', '隐私'],
  ['advanced', '数据目录'], ['advanced', '缓存 缩略图 清理'], ['advanced', '全文索引 重建'], ['advanced', '日志'], ['advanced', '开发者 性能'], ['advanced', '重置所有设置'],
]

export function Settings({ params = {} }) {
  const tab = TABS.some(t => t[0] === params.tab) ? params.tab : 'general'
  const [q, setQ] = useState('')
  const hits = q.trim() ? INDEX.filter(([, l]) => l.toLowerCase().includes(q.trim().toLowerCase())) : null
  const go = t => { setQ(''); nav('settings', { tab: t, title: TABS.find(x => x[0] === t)?.[1] }) }
  const Pane = PANES[tab]
  return <div className="st">
    <aside className="st-side">
      <div className="st-search"><Icon name="search" size={14} />
        <input placeholder="搜索设置" value={q} onChange={e => setQ(e.target.value)} onKeyDown={e => e.key === 'Escape' && setQ('')} /></div>
      {hits ? <div className="st-hits">
        {hits.length ? hits.map(([t, l], i) => <div key={i} className="st-hit" onClick={() => go(t)}>
          <span>{l.split(' ')[0]}</span><em>{TABS.find(x => x[0] === t)[1]}</em></div>) : <div className="st-nohit">没有匹配的设置</div>}
      </div>
        : TABS.map(([k, l, ic]) => <div key={k} className={'st-tab' + (k === tab ? ' on' : '')} onClick={() => go(k)}>
          <Icon name={ic} /><span>{l}</span>{k === 'library' && <i className="dot" title="只读附加" />}</div>)}
      <div className="st-sfoot">设置即时生效 · {MOD}, 打开</div>
    </aside>
    <section className="st-pane"><div className="st-inner"><Pane /></div></section>
  </div>
}

const H = ({ children, sub }) => <><h1 className="st-h1">{children}</h1>{sub && <p className="st-lead">{sub}</p>}</>
const Group = ({ title, children, note }) => <><h3 className="st-g">{title}</h3><div className="ctl-card st-card">{children}</div>{note && <p className="st-note">{note}</p>}</>
const Demo = () => <span className="st-demo" title="此设置暂未接入后端，仅本次会话有效">示例</span>

// ---------------------------------------------------------------- 通用
const SIZES = [92, 116, 140, 172, 214]
function General() {
  const theme = useStore(s => s.theme), coverSize = useStore(s => s.coverSize), view = useStore(s => s.view)
  const sidebar = useStore(s => s.sidebar), inspector = useStore(s => s.inspector)
  const [p, setP] = useLocal('st-general', { accent: 'cinnabar', start: 'home', lang: 'zh', motion: false, confirmDel: true })
  const s = k => v => setP({ ...p, [k]: v })
  return <>
    <H sub="外观与基本行为。">通用</H>
    <Group title="外观">
      <Row label="主题" hint="阅读器主题可在「阅读」中单独设置">
        <div className="st-themes">{[['light', '浅色'], ['dark', '深色'], ['system', '跟随系统']].map(([k, l]) =>
          <button key={k} className={'st-th ' + k + (theme === k ? ' on' : '')} onClick={() => set({ theme: k })}>
            <span className="sw"><i /><i /><i /></span>{l}</button>)}</div>
      </Row>
      <Row label={<>强调色 <Demo /></>}><Seg value={p.accent} onChange={s('accent')} options={[['cinnabar', '● 朱砂'], ['system', '跟随系统']]} /></Row>
      <Row label="封面大小" hint={`${SIZES[coverSize] ?? 140} px · 也可以在书库中用 − ○ + 调整`}>
        <span className="st-range"><small>小</small><input type="range" min={0} max={4} step={1} value={coverSize ?? 2} onChange={e => set({ coverSize: +e.target.value })} /><small>大</small></span>
      </Row>
      <Row label="默认视图" hint={`${MOD}1 封面墙 · ${MOD}2 列表`}><Seg value={view} onChange={v => set({ view: v })} options={[['wall', '封面墙'], ['list', '列表']]} /></Row>
      <Row label="显示侧栏" hint={`${MOD}⌥S`}><Toggle on={sidebar} onChange={v => set({ sidebar: v })} /></Row>
      <Row label="显示检查器" hint={`${MOD}⌥I · 窗口宽度 < 1280px 时默认收起`}><Toggle on={inspector} onChange={v => set({ inspector: v })} /></Row>
    </Group>
    <Group title="行为">
      <Row label={<>启动时打开 <Demo /></>}><Select value={p.start} onChange={s('start')} options={[['home', '首页'], ['library', '书库'], ['last', '上次的位置']]} /></Row>
      <Row label={<>语言 <Demo /></>}><Select value={p.lang} onChange={s('lang')} options={[['zh', '简体中文'], ['zh-TW', '繁體中文'], ['en', 'English']]} /></Row>
      <Row label={<>减少动态效果 <Demo /></>} hint="默认跟随系统设置"><Toggle on={p.motion} onChange={s('motion')} /></Row>
      <Row label={<>删除前确认 <Demo /></>} hint="关闭后直接删除，可用撤销恢复"><Toggle on={p.confirmDel} onChange={s('confirmDel')} /></Row>
    </Group>
  </>
}

// ---------------------------------------------------------------- 书库
function Library() {
  const total = useStore(s => s.libTotal), lib = useStore(s => s.lib), libs = useStore(s => s.libs)
  useEffect(() => {
    if (get().libTotal != null) return
    libWindow({ sort: 'added', offset: 0, limit: 1 }).then(r => { if (get().libTotal == null && typeof r?.total === 'number') set({ libTotal: r.total }) }).catch(() => {})
  }, [])
  const [p, setP] = useLocal('st-library', { tpl: '{author}/{title}/', watch: ['~/Downloads'], inPlace: true, trash: '30' })
  const s = k => v => setP({ ...p, [k]: v })
  const preview = p.tpl.replace('{author}', '刘慈欣').replace('{title}', '三体').replace('{series}', '地球往事').replace('{year}', '2008') + '三体.epub'
  return <>
    <H sub="当前书库与文件组织方式。">书库</H>
    <div className="st-lib">
      <div className="ic"><Icon name={lib?.kind === 'folder' ? 'folder' : 'lib'} size={22} /></div>
      <div className="body">
        <div className="t"><b>{lib?.name || '书库'}</b><Pill kind="acc">{lib?.kind === 'folder' ? '文件夹 · 只读' : '只读附加'}</Pill>{!isTauri && <Pill kind="mute">浏览器预览 · 示例数据</Pill>}</div>
        <div className="sub"><span className="st-path sm">{lib?.path}</span></div>
        <div className="sub">{total != null ? `${total.toLocaleString()} 本书` : '正在读取…'} · {lib?.kind === 'folder'
          ? '扫描文件夹中的 EPUB/PDF/MOBI 等文件，同名不同格式合并为一本；文件变化会自动刷新'
          : '打开时直接读取 metadata.db，书库变化会自动刷新'}</div>
        <div className="ro"><Icon name="done" size={14} />{lib?.kind === 'folder'
          ? '只读：不会在该文件夹中写入、移动或重命名任何文件。封面缓存、阅读进度与笔记保存在 Bookshelf 自己的数据中。'
          : '只读附加，不会修改 Calibre 书库。编辑元数据、阅读进度与笔记将保存在 Bookshelf 自己的数据中。'}</div>
      </div>
      <div className="acts">
        <button className="btn" onClick={e => openLibMenu(e.currentTarget)}>切换…</button>
      </div>
    </div>
    <Group title="所有书库">
      {libs.map(l => <Row key={l.id} label={<span className="st-libname"><Icon name={l.kind === 'folder' ? 'folder' : 'lib'} />{l.name}</span>}
        hint={<span className="st-path sm">{l.path}</span>}>
        <Pill kind="mute">{KIND[l.kind]}</Pill>
        {l.id === lib?.id ? <Pill kind="ok">当前</Pill> : <>
          <button className="btn" onClick={() => switchLib(l.id)}>切换</button>
          <button className="btn ghost" title="从列表移除（不会删除任何文件）" onClick={() => removeLib(l.id)}><Icon name="x" size={12} /></button>
        </>}
      </Row>)}
      <Row label="添加书库" hint="选择一个 Calibre 书库（含 metadata.db）或任意存放电子书的文件夹，自动识别类型">
        <button className="btn primary" onClick={() => addLib()}><Icon name="plus" />添加…</button>
      </Row>
    </Group>
    <div className="st-mig">
      <div><b>迁移到 Bookshelf 书库</b><span>获得完整的编辑、整理与导入功能。原 Calibre 书库保持不变，可随时回退。</span></div>
      <button className="btn primary" onClick={() => nav('onboarding')}>开始迁移…</button>
    </div>

    <Group title="Bookshelf 书库（迁移后可用）">
      <div className="st-disabled">
        <Row label="位置"><span className="st-path">~/Bookshelf</span><button className="btn" disabled>移动…</button></Row>
        <Row label="文件组织" hint={<>预览：<span className="st-path sm">{preview}</span></>}>
          <input className="ctl-input mono" style={{ width: 200 }} value={p.tpl} onChange={e => s('tpl')(e.target.value)} />
        </Row>
        <Row label="监视文件夹" hint="新文件出现时自动导入" top>
          <div className="st-watch">{p.watch.map(w => <span key={w} className="st-path">{w}
            <button title="移除" onClick={() => s('watch')(p.watch.filter(x => x !== w))}><Icon name="x" size={12} /></button></span>)}
            <label className="st-inline"><Toggle on={p.inPlace} onChange={s('inPlace')} />原地（不复制文件）</label>
            <button className="btn" onClick={() => wip('添加监视文件夹')}><Icon name="plus" />添加</button></div>
        </Row>
        <Row label="回收站"><Select value={p.trash} onChange={s('trash')} options={[['7', '保留 7 天'], ['30', '保留 30 天'], ['90', '保留 90 天'], ['forever', '永久保留']]} /></Row>
        <Row label="维护" hint="上次体检：今天 09:12 · 无问题"><button className="btn" onClick={() => wip('书库体检')}>立即体检</button></Row>
      </div>
    </Group>
  </>
}

// ---------------------------------------------------------------- 阅读
const RTHEMES = [['light', '浅', '#FFFFFF', '#1F1F1F'], ['paper', '纸', '#F4ECD8', '#3B3224'], ['dark', '深', '#1E1E1E', '#D6D2CA'], ['black', '纯黑', '#000000', '#BDB8AF']]
function Reading() {
  const [p, setP] = useLocal('st-reading', { theme: 'paper', follow: false, font: 'serif', size: 18, lh: 1.8, flow: 'paged', open: 'main', autoHide: true, timeLeft: true, margins: 'm' })
  const s = k => v => setP({ ...p, [k]: v })
  const th = RTHEMES.find(t => t[0] === p.theme) || RTHEMES[1]
  return <>
    <H sub="新打开的书使用这些默认值；每本书可在阅读器 Aa 面板中单独调整。">阅读 <Demo /></H>
    <div className="st-rprev" style={{ background: th[2], color: th[3], fontFamily: p.font === 'sans' ? 'var(--ui)' : p.font === 'mono' ? 'var(--mono)' : 'var(--serif)', fontSize: p.size * .8, lineHeight: p.lh }}>
      <b>第一章 · 疯狂年代</b>
      <p>给岁月以文明，而不是给文明以岁月。弱小和无知不是生存的障碍，傲慢才是。</p>
    </div>
    <Group title="排版">
      <Row label="阅读主题">
        <div className="st-rthemes">{RTHEMES.map(([k, l, bg, fg]) => <button key={k} className={p.theme === k ? 'on' : ''} style={{ background: bg, color: fg }} onClick={() => s('theme')(k)}>{l}</button>)}</div>
      </Row>
      <Row label="阅读器跟随界面主题" hint="开启后界面为深色时阅读器自动使用「深」"><Toggle on={p.follow} onChange={s('follow')} /></Row>
      <Row label="字体"><Seg value={p.font} onChange={s('font')} options={[['serif', '衬线'], ['sans', '无衬线'], ['mono', '等宽']]} /></Row>
      <Row label="字号" hint={`${p.size} px`}><span className="st-range"><small>A</small><input type="range" min={12} max={30} value={p.size} onChange={e => s('size')(+e.target.value)} /><small style={{ fontSize: 15 }}>A</small></span></Row>
      <Row label="行高" hint={p.lh.toFixed(1)}><span className="st-range"><input type="range" min={1.2} max={2.4} step={0.1} value={p.lh} onChange={e => s('lh')(+e.target.value)} /></span></Row>
      <Row label="页边距"><Seg value={p.margins} onChange={s('margins')} options={[['s', '窄'], ['m', '适中'], ['l', '宽']]} /></Row>
    </Group>
    <Group title="行为">
      <Row label="翻页方式"><Seg value={p.flow} onChange={s('flow')} options={[['paged', '分页'], ['scroll', '连续滚动']]} /></Row>
      <Row label="打开方式" hint={`${MOD}↵ 总是在新窗口打开`}><Seg value={p.open} onChange={s('open')} options={[['main', '主窗口内'], ['window', '新窗口']]} /></Row>
      <Row label="阅读时自动隐藏界面"><Toggle on={p.autoHide} onChange={s('autoHide')} /></Row>
      <Row label="显示本章剩余时间"><Toggle on={p.timeLeft} onChange={s('timeLeft')} /></Row>
    </Group>
  </>
}

// ---------------------------------------------------------------- 笔记
const DEFAULT_TPL = '> {{highlight}}\n\n{{#note}}✎ {{note}}\n{{/note}}— {{chapter}} · {{date}}'
function NotesTab() {
  const [p, setP] = useLocal('st-notes', { color: 'yellow', fmt: 'md', tpl: DEFAULT_TPL, kindle: true, readwise: false, token: '', review: true, reviewN: '5' })
  const s = k => v => setP({ ...p, [k]: v })
  return <>
    <H sub="高亮、批注与导出。">笔记 <Demo /></H>
    <Group title="高亮">
      <Row label="默认高亮颜色">
        <div className="st-colors">{Object.entries(HL_COLORS).map(([k, c]) => <button key={k} className={p.color === k ? 'on' : ''} style={{ '--c': c }} onClick={() => s('color')(k)} title={k} />)}</div>
      </Row>
      <Row label="插入 Kindle 时回收笔记" hint="读取 My Clippings.txt，自动匹配到书库中的书并去重"><Toggle on={p.kindle} onChange={s('kindle')} /></Row>
      <Row label="每日回顾" hint="在首页随机展示过去的高亮">
        <Toggle on={p.review} onChange={s('review')} />
        <Select value={p.reviewN} onChange={s('reviewN')} options={[['3', '每天 3 条'], ['5', '每天 5 条'], ['10', '每天 10 条']]} />
      </Row>
    </Group>
    <Group title="导出">
      <Row label="默认格式"><Select value={p.fmt} onChange={s('fmt')} options={[['md', 'Markdown'], ['html', 'HTML'], ['pdf', 'PDF'], ['anki', 'Anki CSV'], ['readwise', 'Readwise CSV']]} /></Row>
      <Row label="单条笔记模板" hint="Markdown 导出时每条高亮使用此模板" top>
        <div className="st-tpl">
          <textarea className="ctl-textarea" value={p.tpl} onChange={e => s('tpl')(e.target.value)} spellCheck={false} />
          <button className="ctl-kbd-link" onClick={() => s('tpl')(DEFAULT_TPL)}>恢复默认</button>
        </div>
      </Row>
    </Group>
    <Group title="同步">
      <Row label="同步到 Readwise" hint="新高亮自动推送到 Readwise（单向）">
        <Toggle on={p.readwise} onChange={s('readwise')} />
      </Row>
      {p.readwise && <Row label="Access Token" hint="在 readwise.io/access_token 获取">
        <input className="ctl-input mono" type="password" style={{ width: 220 }} placeholder="粘贴 token" value={p.token} onChange={e => s('token')(e.target.value)} />
        <button className="btn" onClick={() => wip('验证 Readwise 连接')}>验证</button>
      </Row>}
      <Row label="Notion" hint="每本书生成一个页面"><button className="btn" onClick={() => wip('连接 Notion')}>连接 Notion…</button></Row>
    </Group>
  </>
}

// ---------------------------------------------------------------- 设备
function DevicesTab() {
  const [p, setP] = useLocal('st-devices', { pull: true, convert: true, ask: false, eject: true })
  const s = k => v => setP({ ...p, [k]: v })
  return <>
    <H sub="电子书阅读器与 Send to Kindle。">设备</H>
    <h3 className="st-g">已知设备</h3>
    <div className="ctl-card st-card">
      {devices.map(d => <div key={d.id} className="st-dev" onClick={() => nav('devices', { id: d.id, title: d.name })}>
        <div className={'ic' + (d.connected ? '' : ' off')}><Icon name={d.kind === 'email' ? 'mail' : 'dev'} /></div>
        <div className="b"><b>{d.name}</b><small>{d.kind === 'email' ? (d.address || '邮件发送') : d.connected ? `USB · 设备上 ${d.books ?? 0} 本 · 剩余 ${d.free}` : `未连接 · 上次 ${d.lastSeen || '—'}`}</small></div>
        {d.kind === 'email' ? <Pill kind="ok">已配置</Pill> : d.connected ? <Pill kind="ok">已连接</Pill> : <Pill kind="mute">未连接</Pill>}
        <Icon name="fwd" className="chev" />
      </div>)}
      <div className="st-dev add" onClick={() => wip('添加 Send to Kindle 邮箱')}>
        <div className="ic"><Icon name="plus" /></div><div className="b"><b>添加 Send to Kindle 邮箱…</b></div>
      </div>
    </div>
    <Group title={<>通用 <Demo /></>}>
      <Row label="插入设备时回收笔记与进度"><Toggle on={p.pull} onChange={s('pull')} /></Row>
      <Row label="发送前自动转换为设备偏好格式" hint="转换在后台进行，原文件不受影响"><Toggle on={p.convert} onChange={s('convert')} /></Row>
      <Row label="发送前总是询问格式"><Toggle on={p.ask} onChange={s('ask')} /></Row>
      <Row label="同步完成后自动弹出"><Toggle on={p.eject} onChange={s('eject')} /></Row>
    </Group>
  </>
}

// ---------------------------------------------------------------- 元数据
const SOURCES = [['douban', '豆瓣读书', '中文书首选'], ['google', 'Google Books', ''], ['openlib', 'Open Library', ''], ['amazon', 'Amazon', '封面质量高'], ['isbndb', 'ISBNdb', '需要 API Key']]
function Metadata() {
  const [p, setP] = useLocal('st-meta', { on: { douban: true, google: true, openlib: true, amazon: false, isbndb: false }, order: SOURCES.map(x => x[0]), onImport: true, rule: 'empty', hiCover: true, tags: 'merge' })
  const s = k => v => setP({ ...p, [k]: v })
  const move = (i, d) => { const o = p.order.slice(); const j = i + d; if (j < 0 || j >= o.length) return; [o[i], o[j]] = [o[j], o[i]]; s('order')(o) }
  return <>
    <H sub="联网补全书名、作者、简介、封面与 ISBN。">元数据 <Demo /></H>
    <Group title="来源（按优先级）" note="拖动或用箭头调整顺序；靠前的来源优先。">
      {p.order.map((k, i) => { const src = SOURCES.find(x => x[0] === k); return <div key={k} className="st-src">
        <span className="n">{i + 1}</span><b>{src[1]}</b>{src[2] && <small>{src[2]}</small>}
        <span className="sp" />
        <button className="icon-btn" disabled={i === 0} onClick={() => move(i, -1)} title="上移"><Icon name="back" size={14} style={{ transform: 'rotate(90deg)' }} /></button>
        <button className="icon-btn" disabled={i === p.order.length - 1} onClick={() => move(i, 1)} title="下移"><Icon name="fwd" size={14} style={{ transform: 'rotate(90deg)' }} /></button>
        <Toggle on={p.on[k]} onChange={v => s('on')({ ...p.on, [k]: v })} />
      </div> })}
    </Group>
    <Group title="规则">
      <Row label="导入后自动补全"><Toggle on={p.onImport} onChange={s('onImport')} /></Row>
      <Row label="覆盖方式"><Seg value={p.rule} onChange={s('rule')} options={[['empty', '只填空字段'], ['ask', '逐项确认'], ['all', '全部覆盖']]} /></Row>
      <Row label="标签"><Select value={p.tags} onChange={s('tags')} options={[['merge', '合并'], ['replace', '替换'], ['ignore', '忽略']]} /></Row>
      <Row label="优先使用高分辨率封面"><Toggle on={p.hiCover} onChange={s('hiCover')} /></Row>
    </Group>
  </>
}

// ---------------------------------------------------------------- AI
function AI() {
  const [p, setP] = useLocal('st-ai', { on: false, provider: 'local', model: 'qwen2.5:7b', key: '', palette: true, tags: true, summary: false, upload: false })
  const s = k => v => setP({ ...p, [k]: v })
  return <>
    <H sub="可选功能。关闭时 Bookshelf 不会发起任何 AI 请求。">AI <Demo /></H>
    <Group title="服务">
      <Row label="启用 AI 功能"><Toggle on={p.on} onChange={s('on')} /></Row>
      <div className={p.on ? '' : 'st-disabled'}>
        <Row label="提供方"><Seg value={p.provider} onChange={s('provider')} options={[['local', '本地 (Ollama)'], ['claude', 'Claude'], ['openai', 'OpenAI 兼容']]} /></Row>
        {p.provider === 'local'
          ? <Row label="模型" hint="在本机运行，内容不离开电脑"><input className="ctl-input mono" style={{ width: 180 }} value={p.model} onChange={e => s('model')(e.target.value)} /><button className="btn" onClick={() => wip('检测本地模型')}>检测</button></Row>
          : <Row label="API Key" hint="保存在系统钥匙串中"><input className="ctl-input mono" type="password" style={{ width: 240 }} placeholder="sk-…" value={p.key} onChange={e => s('key')(e.target.value)} /><button className="btn" onClick={() => wip('验证 API Key')}>验证</button></Row>}
      </div>
    </Group>
    <Group title="功能">
      <div className={p.on ? '' : 'st-disabled'}>
        <Row label="命令面板理解长句" hint="例：「去年读完的科幻里评分最高的」"><Toggle on={p.palette} onChange={s('palette')} /></Row>
        <Row label="待整理：建议书名、作者与标签"><Toggle on={p.tags} onChange={s('tags')} /></Row>
        <Row label="为一本书的笔记生成摘要"><Toggle on={p.summary} onChange={s('summary')} /></Row>
      </div>
    </Group>
    <Group title="隐私">
      <Row label="允许发送书籍正文片段" hint="默认只发送书名、作者与你的笔记；正文从不上传，除非开启此项"><Toggle on={p.upload} onChange={s('upload')} /></Row>
    </Group>
  </>
}

// ---------------------------------------------------------------- 高级
function Advanced() {
  const [p, setP] = useLocal('st-adv', { perf: false, log: 'info', gpu: true })
  const s = k => v => setP({ ...p, [k]: v })
  const reset = () => {
    const old = (({ theme, coverSize, view, sidebar, inspector }) => ({ theme, coverSize, view, sidebar, inspector }))(get())
    set({ theme: 'system', coverSize: 2, view: 'wall', sidebar: true, inspector: innerWidth >= 1280 })
    toast('已恢复默认界面设置', { icon: 'sync', undo: () => set(old) })
  }
  return <>
    <H sub="数据、缓存与诊断。">高级</H>
    <Group title="数据">
      <Row label="数据目录" hint="阅读进度、笔记、缩略图缓存与索引"><span className="st-path">~/Library/Application Support/Bookshelf</span><button className="btn" onClick={() => wip('打开数据目录')}>显示</button></Row>
      <Row label="缩略图缓存" hint="312 MB · 12,480 张"><button className="btn" onClick={() => wip('清理缩略图缓存')}>清理</button></Row>
      <Row label="全文索引" hint="2,310 / 12,480 本已索引"><span className="ctl-bar st-mini"><i style={{ width: '18.5%' }} /></span><button className="btn" onClick={() => wip('重建全文索引')}>重建</button></Row>
    </Group>
    <Group title="诊断">
      <Row label={<>日志级别 <Demo /></>}><Select value={p.log} onChange={s('log')} options={['error', 'warn', 'info', 'debug']} /><button className="btn" onClick={() => wip('打开日志')}>打开日志</button></Row>
      <Row label={<>显示性能浮层 <Demo /></>} hint="帧率、虚拟滚动窗口与查询耗时"><Toggle on={p.perf} onChange={s('perf')} /></Row>
      <Row label={<>硬件加速 <Demo /></>}><Toggle on={p.gpu} onChange={s('gpu')} /></Row>
    </Group>
    <Group title="重置">
      <Row label="恢复默认界面设置" hint="主题、封面大小、视图、侧栏与检查器；可撤销"><button className="btn danger" onClick={reset}>恢复默认</button></Row>
    </Group>
  </>
}

const PANES = { general: General, library: Library, reading: Reading, notes: NotesTab, devices: DevicesTab, metadata: Metadata, ai: AI, advanced: Advanced }
