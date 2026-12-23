// Settings (UI.md §4.10). Real: theme / coverSize / view / sidebar / inspector (store). Everything else: session-local demo.
import { useEffect, useState } from 'react'
import { useStore, set, get, nav } from '../../store.js'
import { Icon, toast, wip, MOD } from '../../ui/kit.jsx'
import { HL_COLORS } from '../../mock.js'
import { useDevices, fmtBytes } from '../devices/devices.js'
import { isTauri, libWindow, shelfTidy, shelfTrashList, askConfirm, shelfTrashEmpty, shelfRestore } from '../../api.js'
import { switchLib, addLib, removeLib, openLibMenu, createLib } from '../../shell/libraries.js'
import { t, tn, langOptions, setLang, langMeta, fmtDate } from '../../i18n.js'
import { Toggle, Seg, Select, Row, Pill, useLocal } from './controls.jsx'
import './settings.css'
import { MetadataSettings } from '../inbox/MetadataSettings.jsx'
import { NotifyRow, UpdatesGroup, CrashGroup } from './SystemSettings.jsx'
import { DoctorRows } from './Doctor.jsx'
import { KindleSettings } from '../send/KindleSettings.jsx'
import { errMsg } from '../../errors.js'

// Functions (not constants) so labels are translated at render time.
const TABS = () => [
  ['general', t('通用'), 'gear'], ['library', t('书库'), 'lib'], ['reading', t('阅读|section'), 'book'], ['notes', t('笔记'), 'note'],
  ['devices', t('设备'), 'dev'], ['metadata', t('元数据'), 'tag'], ['ai', 'AI', 'sparkle'], ['advanced', t('高级'), 'keyboard'],
]
// search index: [tab, label, extra keywords]
const INDEX = () => [
  ['general', t('主题'), t('外观 深色 浅色 跟随系统')], ['general', t('强调色')], ['general', t('封面大小')], ['general', t('默认视图'), t('封面墙 列表')], ['general', t('显示侧栏')], ['general', t('显示检查器')],
  ['general', t('启动时打开'), t('首页')], ['general', t('语言')], ['general', t('减少动态效果')], ['general', t('删除前确认')], ['general', t('任务完成时发送系统通知'), t('通知 活动')],
  ['library', t('所有书库'), t('Calibre 书库 只读 附加 切换')], ['library', t('位置'), t('书库位置 移动')], ['library', t('文件组织'), t('命名模板')], ['library', t('监视文件夹'), t('自动导入')], ['library', t('废纸篓'), t('保留')], ['library', t('维护'), t('体检')],
  ['reading', t('阅读主题'), t('纸 深 纯黑')], ['reading', t('阅读器跟随界面主题')], ['reading', t('字体'), t('字号 行高')], ['reading', t('翻页方式'), t('滚动 分页')], ['reading', t('打开方式'), t('新窗口')], ['reading', t('显示本章剩余时间')],
  ['notes', t('默认高亮颜色')], ['notes', t('默认格式'), t('导出 模板 Markdown')], ['notes', t('插入 Kindle 时回收笔记')], ['notes', t('同步到 Readwise')], ['notes', t('每日回顾')],
  ['devices', t('已知设备'), 'Kindle Kobo'], ['devices', t('添加 Send to Kindle 邮箱…'), t('邮件')], ['devices', t('发送前自动转换为设备偏好格式')],
  ['metadata', t('来源（按优先级）'), t('豆瓣读书') + ' Google Books Open Library'], ['metadata', t('导入后自动补全')], ['metadata', t('覆盖方式')], ['metadata', t('优先使用高分辨率封面')],
  ['ai', t('提供方'), 'AI Ollama Claude API Key'], ['ai', t('命令面板理解长句')], ['ai', t('待整理：建议书名、作者与标签'), t('自动标签 分类')], ['ai', t('为一本书的笔记生成摘要')], ['ai', t('隐私')],
  ['advanced', t('数据目录')], ['advanced', t('缩略图缓存'), t('清理')], ['advanced', t('全文索引'), t('重建')], ['advanced', t('日志级别')], ['advanced', t('显示性能浮层')], ['advanced', t('恢复默认界面设置')], ['advanced', t('检查更新'), t('更新 版本 通道 测试版')], ['advanced', t('崩溃报告'), t('诊断 错误')],
]

export function Settings({ params = {} }) {
  const tabs = TABS()
  const tab = tabs.some(x => x[0] === params.tab) ? params.tab : 'general'
  const [q, setQ] = useState('')
  const needle = q.trim().toLowerCase()
  const hits = needle ? INDEX().filter(([, l, k = '']) => (l + ' ' + k).toLowerCase().includes(needle)) : null
  const go = k => { setQ(''); nav('settings', { tab: k, title: tabs.find(x => x[0] === k)?.[1] }) }
  const Pane = PANES[tab]
  return <div className="st">
    <aside className="st-side">
      <div className="st-search"><Icon name="search" size={14} />
        <input placeholder={t('搜索设置')} value={q} onChange={e => setQ(e.target.value)} onKeyDown={e => e.key === 'Escape' && setQ('')} /></div>
      {hits ? <div className="st-hits">
        {hits.length ? hits.map(([k, l], i) => <div key={i} className="st-hit" onClick={() => go(k)}>
          <span>{l}</span><em>{tabs.find(x => x[0] === k)[1]}</em></div>) : <div className="st-nohit">{t('没有匹配的设置')}</div>}
      </div>
        : tabs.map(([k, l, ic]) => <div key={k} className={'st-tab' + (k === tab ? ' on' : '')} onClick={() => go(k)}>
          <Icon name={ic} /><span>{l}</span>{k === 'library' && <i className="dot" title={t('只读附加')} />}</div>)}
      <div className="st-sfoot">{t('设置即时生效 · {mod}, 打开', { mod: MOD })}</div>
    </aside>
    <section className="st-pane"><div className="st-inner"><Pane /></div></section>
  </div>
}

const H = ({ children, sub }) => <><h1 className="st-h1">{children}</h1>{sub && <p className="st-lead">{sub}</p>}</>
const Group = ({ title, children, note }) => <><h3 className="st-g">{title}</h3><div className="ctl-card st-card">{children}</div>{note && <p className="st-note">{note}</p>}</>
const Demo = () => <span className="st-demo" title={t('此设置暂未接入后端，仅本次会话有效')}>{t('示例')}</span>

// ---------------------------------------------------------------- 通用
const SIZES = [92, 116, 140, 172, 214]
function General() {
  const theme = useStore(s => s.theme), coverSize = useStore(s => s.coverSize), view = useStore(s => s.view)
  const sidebar = useStore(s => s.sidebar), inspector = useStore(s => s.inspector), lang = useStore(s => s.lang)
  const [p, setP] = useLocal('st-general', { accent: 'cinnabar', start: 'home', motion: false, confirmDel: true })
  const s = k => v => setP({ ...p, [k]: v })
  return <>
    <H sub={t('外观与基本行为。')}>{t('通用')}</H>
    <Group title={t('外观')}>
      <Row label={t('主题')} hint={t('阅读器主题可在「阅读」中单独设置')}>
        <div className="st-themes">{[['light', t('浅色')], ['dark', t('深色')], ['system', t('跟随系统')]].map(([k, l]) =>
          <button key={k} className={'st-th ' + k + (theme === k ? ' on' : '')} onClick={() => set({ theme: k })}>
            <span className="sw"><i /><i /><i /></span>{l}</button>)}</div>
      </Row>
      <Row label={<>{t('强调色')} <Demo /></>}><Seg value={p.accent} onChange={s('accent')} options={[['cinnabar', '● ' + t('朱砂')], ['system', t('跟随系统')]]} /></Row>
      <Row label={t('封面大小')} hint={t('{px} px · 也可以在书库中用 − ○ + 调整', { px: SIZES[coverSize] ?? 140 })}>
        <span className="st-range"><small>{t('小')}</small><input type="range" min={0} max={4} step={1} value={coverSize ?? 2} onChange={e => set({ coverSize: +e.target.value })} /><small>{t('大')}</small></span>
      </Row>
      <Row label={t('默认视图')} hint={t('{mod}1 封面墙 · {mod}2 列表', { mod: MOD })}><Seg value={view} onChange={v => set({ view: v })} options={[['wall', t('封面墙')], ['list', t('列表')]]} /></Row>
      <Row label={t('显示侧栏')} hint={`${MOD}⌥S`}><Toggle on={sidebar} onChange={v => set({ sidebar: v })} /></Row>
      <Row label={t('显示检查器')} hint={t('{mod}⌥I · 窗口宽度 < 1280px 时默认收起', { mod: MOD })}><Toggle on={inspector} onChange={v => set({ inspector: v })} /></Row>
    </Group>
    <Group title={t('行为')}>
      <Row label={<>{t('启动时打开')} <Demo /></>}><Select value={p.start} onChange={s('start')} options={[['home', t('首页')], ['library', t('书库')], ['last', t('上次的位置')]]} /></Row>
      <Row label={t('语言')} hint={langMeta()?.reviewed === false ? t('翻译草稿（{status}），欢迎帮助改进', { status: langMeta().status === 'opencc' ? t('由简体自动转换') : t('机器翻译') }) : null}>
        <Select value={lang} onChange={v => setLang(v)} options={langOptions()} /></Row>
      <Row label={<>{t('减少动态效果')} <Demo /></>} hint={t('默认跟随系统设置')}><Toggle on={p.motion} onChange={s('motion')} /></Row>
      <Row label={<>{t('删除前确认')} <Demo /></>} hint={t('关闭后直接删除，可用撤销恢复')}><Toggle on={p.confirmDel} onChange={s('confirmDel')} /></Row>
      <NotifyRow />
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
    <H sub={t('当前书库与文件组织方式。')}>{t('书库')}</H>
    <div className="st-lib">
      <div className="ic"><Icon name={lib?.kind === 'folder' ? 'folder' : 'lib'} size={22} /></div>
      <div className="body">
        <div className="t"><b>{lib?.name || t('书库')}</b><Pill kind="acc">{lib?.kind === 'bookshelf' ? t('Bookshelf 书库') : lib?.kind === 'folder' ? t('文件夹 · 只读') : t('只读附加')}</Pill>{!isTauri && <Pill kind="mute">{t('浏览器预览 · 示例数据')}</Pill>}</div>
        <div className="sub"><span className="st-path sm">{lib?.path}</span></div>
        <div className="sub">{total != null ? tn('{n} 本书', total) : t('正在读取…')} · {lib?.kind === 'bookshelf' ? t('Bookshelf 自己管理的书库：导入的书复制进书库文件夹，原文件不动')
          : lib?.kind === 'folder'
          ? t('扫描文件夹中的 EPUB/PDF/MOBI 等文件，同名不同格式合并为一本；文件变化会自动刷新')
          : t('打开时直接读取 metadata.db，书库变化会自动刷新')}</div>
        <div className="ro"><Icon name="done" size={14} />{lib?.kind === 'bookshelf'
          ? t('每本书一个文件夹（书名 - 作者.格式），附 metadata.opf；改元数据不会重命名文件，可随时“整理文件名”。删除的书先进废纸篓。')
          : lib?.kind === 'folder'
          ? t('只读：不会在该文件夹中写入、移动或重命名任何文件。封面缓存、阅读进度与笔记保存在 Bookshelf 自己的数据中。')
          : t('只读附加，不会修改 Calibre 书库。编辑元数据、阅读进度与笔记将保存在 Bookshelf 自己的数据中。')}</div>
      </div>
      <div className="acts">
        <button className="btn" onClick={e => openLibMenu(e.currentTarget)}>{t('切换…')}</button>
      </div>
    </div>
    <Group title={t('所有书库')}>
      {libs.map(l => <Row key={l.id} label={<span className="st-libname"><Icon name={l.kind === 'folder' ? 'folder' : 'lib'} />{l.name}</span>}
        hint={<span className="st-path sm">{l.path}</span>}>
        <Pill kind="mute">{l.kind === 'bookshelf' ? t('Bookshelf 书库') : l.kind === 'folder' ? t('文件夹') : t('Calibre 书库')}</Pill>
        {l.id === lib?.id ? <Pill kind="ok">{t('当前')}</Pill> : <>
          <button className="btn" onClick={() => switchLib(l.id)}>{t('切换')}</button>
          <button className="btn ghost" title={t('从列表移除（不会删除任何文件）')} onClick={() => removeLib(l.id)}><Icon name="x" size={12} /></button>
        </>}
      </Row>)}
      <Row label={t('添加书库')} hint={t('选择一个 Calibre 书库（含 metadata.db）或任意存放电子书的文件夹，自动识别类型')}>
        <button className="btn primary" onClick={() => addLib()}><Icon name="plus" />{t('添加…')}</button>
      </Row>
      <Row label={t('新建 Bookshelf 书库')} hint={t('在一个空文件夹里新建 Bookshelf 自己的书库，可以导入、编辑和整理')}>
        <button className="btn" onClick={() => createLib()}><Icon name="plus" />{t('新建…')}</button>
      </Row>
    </Group>
    {lib?.kind === 'bookshelf' && <ShelfTools />}
    <div className="st-mig">
      <div><b>{t('迁移到 Bookshelf 书库')}</b><span>{t('获得完整的编辑、整理与导入功能。原 Calibre 书库保持不变，可随时回退。')}</span></div>
      <button className="btn primary" onClick={() => nav('onboarding')}>{t('开始迁移…')}</button>
    </div>

    <Group title={t('Bookshelf 书库（迁移后可用）')}>
      <div className="st-disabled">
        <Row label={t('位置')}><span className="st-path">~/Bookshelf</span><button className="btn" disabled>{t('移动…')}</button></Row>
        <Row label={t('文件组织')} hint={<>{t('预览：')}<span className="st-path sm">{preview}</span></>}>
          <input className="ctl-input mono" style={{ width: 200 }} value={p.tpl} onChange={e => s('tpl')(e.target.value)} />
        </Row>
        <Row label={t('监视文件夹')} hint={t('新文件出现时自动导入')} top>
          <div className="st-watch">{p.watch.map(w => <span key={w} className="st-path">{w}
            <button title={t('移除')} onClick={() => s('watch')(p.watch.filter(x => x !== w))}><Icon name="x" size={12} /></button></span>)}
            <label className="st-inline"><Toggle on={p.inPlace} onChange={s('inPlace')} />{t('原地（不复制文件）')}</label>
            <button className="btn" onClick={() => wip(t('添加监视文件夹'))}><Icon name="plus" />{t('添加')}</button></div>
        </Row>
        <Row label={t('废纸篓')}><Select value={p.trash} onChange={s('trash')} options={[['7', t('保留 7 天')], ['30', t('保留 30 天')], ['90', t('保留 90 天')], ['forever', t('永久保留')]]} /></Row>
        <Row label={t('维护')} hint={t('上次体检：今天 09:12 · 无问题')}><button className="btn" onClick={() => wip(t('书库体检'))}>{t('立即体检')}</button></Row>
      </div>
    </Group>
  </>
}

// ---------------------------------------------------------------- 阅读
const RTHEMES = () => [['light', t('浅'), '#FFFFFF', '#1F1F1F'], ['paper', t('纸'), '#F4ECD8', '#3B3224'], ['dark', t('深'), '#1E1E1E', '#D6D2CA'], ['black', t('纯黑'), '#000000', '#BDB8AF']]
function Reading() {
  const [p, setP] = useLocal('st-reading', { theme: 'paper', follow: false, font: 'serif', size: 18, lh: 1.8, flow: 'paged', open: 'main', autoHide: true, timeLeft: true, margins: 'm' })
  const s = k => v => setP({ ...p, [k]: v })
  const rthemes = RTHEMES()
  const th = rthemes.find(x => x[0] === p.theme) || rthemes[1]
  return <>
    <H sub={t('新打开的书使用这些默认值；每本书可在阅读器 Aa 面板中单独调整。')}>{t('阅读|section')} <Demo /></H>
    <div className="st-rprev" style={{ background: th[2], color: th[3], fontFamily: p.font === 'sans' ? 'var(--ui)' : p.font === 'mono' ? 'var(--mono)' : 'var(--serif)', fontSize: p.size * .8, lineHeight: p.lh }}>
      <b>{t('第一章 · 疯狂年代')}</b>
      <p>{t('给岁月以文明，而不是给文明以岁月。弱小和无知不是生存的障碍，傲慢才是。')}</p>
    </div>
    <Group title={t('排版')}>
      <Row label={t('阅读主题')}>
        <div className="st-rthemes">{rthemes.map(([k, l, bg, fg]) => <button key={k} className={p.theme === k ? 'on' : ''} style={{ background: bg, color: fg }} onClick={() => s('theme')(k)}>{l}</button>)}</div>
      </Row>
      <Row label={t('阅读器跟随界面主题')} hint={t('开启后界面为深色时阅读器自动使用「深」')}><Toggle on={p.follow} onChange={s('follow')} /></Row>
      <Row label={t('字体')}><Seg value={p.font} onChange={s('font')} options={[['serif', t('衬线')], ['sans', t('无衬线')], ['mono', t('等宽')]]} /></Row>
      <Row label={t('字号')} hint={`${p.size} px`}><span className="st-range"><small>A</small><input type="range" min={12} max={30} value={p.size} onChange={e => s('size')(+e.target.value)} /><small style={{ fontSize: 15 }}>A</small></span></Row>
      <Row label={t('行高')} hint={p.lh.toFixed(1)}><span className="st-range"><input type="range" min={1.2} max={2.4} step={0.1} value={p.lh} onChange={e => s('lh')(+e.target.value)} /></span></Row>
      <Row label={t('页边距')}><Seg value={p.margins} onChange={s('margins')} options={[['s', t('窄')], ['m', t('适中')], ['l', t('宽')]]} /></Row>
    </Group>
    <Group title={t('行为')}>
      <Row label={t('翻页方式')}><Seg value={p.flow} onChange={s('flow')} options={[['paged', t('分页')], ['scroll', t('连续滚动')]]} /></Row>
      <Row label={t('打开方式')} hint={t('{mod}↵ 总是在新窗口打开', { mod: MOD })}><Seg value={p.open} onChange={s('open')} options={[['main', t('主窗口内')], ['window', t('新窗口')]]} /></Row>
      <Row label={t('阅读时自动隐藏界面')}><Toggle on={p.autoHide} onChange={s('autoHide')} /></Row>
      <Row label={t('显示本章剩余时间')}><Toggle on={p.timeLeft} onChange={s('timeLeft')} /></Row>
    </Group>
  </>
}

// ---------------------------------------------------------------- 笔记
const DEFAULT_TPL = '> {{highlight}}\n\n{{#note}}✎ {{note}}\n{{/note}}— {{chapter}} · {{date}}'
function NotesTab() {
  const [p, setP] = useLocal('st-notes', { color: 'yellow', fmt: 'md', tpl: DEFAULT_TPL, kindle: true, readwise: false, token: '', review: true, reviewN: '5' })
  const s = k => v => setP({ ...p, [k]: v })
  return <>
    <H sub={t('高亮、批注与导出。')}>{t('笔记')} <Demo /></H>
    <Group title={t('高亮')}>
      <Row label={t('默认高亮颜色')}>
        <div className="st-colors">{Object.entries(HL_COLORS).map(([k, c]) => <button key={k} className={p.color === k ? 'on' : ''} style={{ '--c': c }} onClick={() => s('color')(k)} title={k} />)}</div>
      </Row>
      <Row label={t('插入 Kindle 时回收笔记')} hint={t('读取 My Clippings.txt，自动匹配到书库中的书并去重')}><Toggle on={p.kindle} onChange={s('kindle')} /></Row>
      <Row label={t('每日回顾')} hint={t('在首页随机展示过去的高亮')}>
        <Toggle on={p.review} onChange={s('review')} />
        <Select value={p.reviewN} onChange={s('reviewN')} options={[['3', t('每天 3 条')], ['5', t('每天 5 条')], ['10', t('每天 10 条')]]} />
      </Row>
    </Group>
    <Group title={t('导出')}>
      <Row label={t('默认格式')}><Select value={p.fmt} onChange={s('fmt')} options={[['md', 'Markdown'], ['html', 'HTML'], ['pdf', 'PDF'], ['anki', 'Anki CSV'], ['readwise', 'Readwise CSV']]} /></Row>
      <Row label={t('单条笔记模板')} hint={t('Markdown 导出时每条高亮使用此模板')} top>
        <div className="st-tpl">
          <textarea className="ctl-textarea" value={p.tpl} onChange={e => s('tpl')(e.target.value)} spellCheck={false} />
          <button className="ctl-kbd-link" onClick={() => s('tpl')(DEFAULT_TPL)}>{t('恢复默认')}</button>
        </div>
      </Row>
    </Group>
    <Group title={t('同步')}>
      <Row label={t('同步到 Readwise')} hint={t('新高亮自动推送到 Readwise（单向）')}>
        <Toggle on={p.readwise} onChange={s('readwise')} />
      </Row>
      {p.readwise && <Row label="Access Token" hint={t('在 readwise.io/access_token 获取')}>
        <input className="ctl-input mono" type="password" style={{ width: 220 }} placeholder={t('粘贴 token')} value={p.token} onChange={e => s('token')(e.target.value)} />
        <button className="btn" onClick={() => wip(t('验证 Readwise 连接'))}>{t('验证')}</button>
      </Row>}
      <Row label="Notion" hint={t('每本书生成一个页面')}><button className="btn" onClick={() => wip(t('连接 Notion'))}>{t('连接 Notion…')}</button></Row>
    </Group>
  </>
}

// ---------------------------------------------------------------- 设备
function DevicesTab() {
  const [p, setP] = useLocal('st-devices', { pull: true, convert: true, ask: false, eject: true })
  const s = k => v => setP({ ...p, [k]: v })
  const devices = useDevices()
  const size = v => typeof v === 'number' ? fmtBytes(v) : (v || '—')
  const when = d => d.last_seen ? fmtDate(d.last_seen) : d.lastSeen || '—'
  return <>
    <H sub={t('电子书阅读器与 Send to Kindle。')}>{t('设备')}</H>
    <h3 className="st-g">{t('已知设备')}</h3>
    <div className="ctl-card st-card">
      {!devices.length && <div className="st-dev"><div className="ic off"><Icon name="dev" /></div><div className="b"><b>{t('还没有发现电子阅读器')}</b><small>{t('用 USB 线连接 Kobo 或 Kindle 并解锁，Bookshelf 会自动识别。')}</small></div></div>}
      {devices.map(d => <div key={d.id} className="st-dev" onClick={() => nav('devices', { id: d.id, title: d.name })}>
        <div className={'ic' + (d.connected ? '' : ' off')}><Icon name={d.kind === 'email' ? 'mail' : 'dev'} /></div>
        <div className="b"><b>{d.name}</b><small>{d.kind === 'email' ? (d.address || t('邮件发送')) : d.kind === 'mtp' ? t('MTP · 暂不支持，请改用 Send to Kindle 邮件发送') : d.connected ? t('USB · 设备上 {n} 本 · 剩余 {free}', { n: d.books ?? 0, free: size(d.free) }) : t('未连接 · 上次 {when}', { when: when(d) })}</small></div>
        {d.kind === 'email' ? <Pill kind="ok">{t('已配置')}</Pill> : d.kind === 'mtp' ? <Pill kind="warn">{t('不支持')}</Pill> : d.connected ? <Pill kind="ok">{t('已连接')}</Pill> : <Pill kind="mute">{t('未连接')}</Pill>}
        <Icon name="fwd" className="chev" />
      </div>)}
      <div className="st-dev add" onClick={() => { const el = document.getElementById('kindle-addr'); el?.scrollIntoView({ block: 'center', behavior: 'smooth' }); el?.focus() }}>
        <div className="ic"><Icon name="plus" /></div><div className="b"><b>{t('添加 Send to Kindle 邮箱…')}</b></div>
      </div>
    </div>
    <KindleSettings Group={Group} />
    <Group title={<>{t('通用')} <Demo /></>}>
      <Row label={t('插入设备时回收笔记与进度')}><Toggle on={p.pull} onChange={s('pull')} /></Row>
      <Row label={t('发送前自动转换为设备偏好格式')} hint={t('转换在后台进行，原文件不受影响')}><Toggle on={p.convert} onChange={s('convert')} /></Row>
      <Row label={t('发送前总是询问格式')}><Toggle on={p.ask} onChange={s('ask')} /></Row>
      <Row label={t('同步完成后自动弹出')}><Toggle on={p.eject} onChange={s('eject')} /></Row>
    </Group>
  </>
}

// ---------------------------------------------------------------- 元数据
const SOURCES = () => [['douban', t('豆瓣读书'), t('中文书首选')], ['google', 'Google Books', ''], ['openlib', 'Open Library', ''], ['amazon', 'Amazon', t('封面质量高')], ['isbndb', 'ISBNdb', t('需要 API Key')]]
// real pane in the app (M2 slice 5); the demo below stays for the browser preview
function Metadata() { return isTauri ? <MetadataSettings H={H} Group={Group} /> : <MetadataDemo /> }
function MetadataDemo() {
  const sources = SOURCES()
  const [p, setP] = useLocal('st-meta', { on: { douban: true, google: true, openlib: true, amazon: false, isbndb: false }, order: sources.map(x => x[0]), onImport: true, rule: 'empty', hiCover: true, tags: 'merge' })
  const s = k => v => setP({ ...p, [k]: v })
  const move = (i, d) => { const o = p.order.slice(); const j = i + d; if (j < 0 || j >= o.length) return; [o[i], o[j]] = [o[j], o[i]]; s('order')(o) }
  return <>
    <H sub={t('联网补全书名、作者、简介、封面与 ISBN。')}>{t('元数据')} <Demo /></H>
    <Group title={t('来源（按优先级）')} note={t('拖动或用箭头调整顺序；靠前的来源优先。')}>
      {p.order.map((k, i) => { const src = sources.find(x => x[0] === k); return <div key={k} className="st-src">
        <span className="n">{i + 1}</span><b>{src[1]}</b>{src[2] && <small>{src[2]}</small>}
        <span className="sp" />
        <button className="icon-btn" disabled={i === 0} onClick={() => move(i, -1)} title={t('上移')}><Icon name="back" size={14} style={{ transform: 'rotate(90deg)' }} /></button>
        <button className="icon-btn" disabled={i === p.order.length - 1} onClick={() => move(i, 1)} title={t('下移')}><Icon name="fwd" size={14} style={{ transform: 'rotate(90deg)' }} /></button>
        <Toggle on={p.on[k]} onChange={v => s('on')({ ...p.on, [k]: v })} />
      </div> })}
    </Group>
    <Group title={t('规则')}>
      <Row label={t('导入后自动补全')}><Toggle on={p.onImport} onChange={s('onImport')} /></Row>
      <Row label={t('覆盖方式')}><Seg value={p.rule} onChange={s('rule')} options={[['empty', t('只填空字段')], ['ask', t('逐项确认')], ['all', t('全部覆盖')]]} /></Row>
      <Row label={t('标签')}><Select value={p.tags} onChange={s('tags')} options={[['merge', t('合并')], ['replace', t('替换')], ['ignore', t('忽略')]]} /></Row>
      <Row label={t('优先使用高分辨率封面')}><Toggle on={p.hiCover} onChange={s('hiCover')} /></Row>
    </Group>
  </>
}

// ---------------------------------------------------------------- AI
function AI() {
  const [p, setP] = useLocal('st-ai', { on: false, provider: 'local', model: 'qwen2.5:7b', key: '', palette: true, tags: true, summary: false, upload: false })
  const s = k => v => setP({ ...p, [k]: v })
  return <>
    <H sub={t('可选功能。关闭时 Bookshelf 不会发起任何 AI 请求。')}>AI <Demo /></H>
    <Group title={t('服务')}>
      <Row label={t('启用 AI 功能')}><Toggle on={p.on} onChange={s('on')} /></Row>
      <div className={p.on ? '' : 'st-disabled'}>
        <Row label={t('提供方')}><Seg value={p.provider} onChange={s('provider')} options={[['local', t('本地 (Ollama)')], ['claude', 'Claude'], ['openai', t('OpenAI 兼容')]]} /></Row>
        {p.provider === 'local'
          ? <Row label={t('模型')} hint={t('在本机运行，内容不离开电脑')}><input className="ctl-input mono" style={{ width: 180 }} value={p.model} onChange={e => s('model')(e.target.value)} /><button className="btn" onClick={() => wip(t('检测本地模型'))}>{t('检测')}</button></Row>
          : <Row label="API Key" hint={t('保存在系统钥匙串中')}><input className="ctl-input mono" type="password" style={{ width: 240 }} placeholder="sk-…" value={p.key} onChange={e => s('key')(e.target.value)} /><button className="btn" onClick={() => wip(t('验证 API Key'))}>{t('验证')}</button></Row>}
      </div>
    </Group>
    <Group title={t('功能')}>
      <div className={p.on ? '' : 'st-disabled'}>
        <Row label={t('命令面板理解长句')} hint={t('例：「去年读完的科幻里评分最高的」')}><Toggle on={p.palette} onChange={s('palette')} /></Row>
        <Row label={t('待整理：建议书名、作者与标签')}><Toggle on={p.tags} onChange={s('tags')} /></Row>
        <Row label={t('为一本书的笔记生成摘要')}><Toggle on={p.summary} onChange={s('summary')} /></Row>
      </div>
    </Group>
    <Group title={t('隐私')}>
      <Row label={t('允许发送书籍正文片段')} hint={t('默认只发送书名、作者与你的笔记；正文从不上传，除非开启此项')}><Toggle on={p.upload} onChange={s('upload')} /></Row>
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
    toast(t('已恢复默认界面设置'), { icon: 'sync', undo: () => set(old) })
  }
  return <>
    <H sub={t('数据、缓存与诊断。')}>{t('高级')}</H>
    <Group title={t('数据')}>
      <Row label={t('数据目录')} hint={t('阅读进度、笔记、缩略图缓存与索引')}><span className="st-path">~/Library/Application Support/Bookshelf</span><button className="btn" onClick={() => wip(t('打开数据目录'))}>{t('显示')}</button></Row>
      <Row label={t('缩略图缓存')} hint={t('312 MB · 12,480 张')}><button className="btn" onClick={() => wip(t('清理缩略图缓存'))}>{t('清理')}</button></Row>
      <Row label={t('全文索引')} hint={t('2,310 / 12,480 本已索引')}><span className="ctl-bar st-mini"><i style={{ width: '18.5%' }} /></span><button className="btn" onClick={() => wip(t('重建全文索引'))}>{t('重建')}</button></Row>
    </Group>
    <Group title={t('诊断')}>
      <Row label={<>{t('日志级别')} <Demo /></>}><Select value={p.log} onChange={s('log')} options={['error', 'warn', 'info', 'debug']} /><button className="btn" onClick={() => wip(t('打开日志'))}>{t('打开日志')}</button></Row>
      <Row label={<>{t('显示性能浮层')} <Demo /></>} hint={t('帧率、虚拟滚动窗口与查询耗时')}><Toggle on={p.perf} onChange={s('perf')} /></Row>
      <Row label={<>{t('硬件加速')} <Demo /></>}><Toggle on={p.gpu} onChange={s('gpu')} /></Row>
    </Group>
    <UpdatesGroup Group={Group} />
    <CrashGroup Group={Group} />
    <Group title={t('重置')}>
      <Row label={t('恢复默认界面设置')} hint={t('主题、封面大小、视图、侧栏与检查器；可撤销')}><button className="btn danger" onClick={reset}>{t('恢复默认')}</button></Row>
    </Group>
  </>
}

const PANES = { general: General, library: Library, reading: Reading, notes: NotesTab, devices: DevicesTab, metadata: Metadata, ai: AI, advanced: Advanced }

// Bookshelf library maintenance (M2 slice 1): tidy file names, trash.
function ShelfTools() {
  const [trash, setTrash] = useState(null)
  const load = () => shelfTrashList().then(setTrash).catch(() => setTrash([]))
  useEffect(() => { load() }, [])
  const tidy = async () => {
    try { const n = await shelfTidy(); toast(n ? t('已整理 {n} 本书的文件名（可撤销）', { n }) : t('文件名都已是最新'), { icon: 'done' }) }
    catch (e) { toast(errMsg(e), { icon: 'x', ms: 6000 }) }
  }
  const empty = async () => {
    if (!await askConfirm(t('永久删除废纸篓中的 {n} 本书？此操作不能撤销。', { n: trash.length }), { ok: t('清空废纸篓'), warning: true })) return
    try { const n = await shelfTrashEmpty(); toast(t('已永久删除 {n} 本书', { n })); load() } catch (e) { toast(errMsg(e), { icon: 'x', ms: 6000 }) }
  }
  const restoreAll = async () => {
    try { await shelfRestore(trash.map(x => x.id)); toast(t('已恢复 {n} 本书', { n: trash.length }), { icon: 'done' }); load() } catch (e) { toast(errMsg(e), { icon: 'x', ms: 6000 }) }
  }
  return <Group title={t('Bookshelf 书库')}>
    <Row label={t('整理文件名')} hint={t('按当前书名和作者重命名书的文件夹和文件（“书名 - 作者.格式”）。修改元数据时不会自动重命名。可撤销。')}>
      <button className="btn" onClick={tidy}>{t('整理…')}</button>
    </Row>
    <Row label={t('废纸篓')} hint={trash == null ? t('正在读取…') : trash.length ? t('{n} 本书：{titles}', { n: trash.length, titles: trash.slice(0, 3).map(x => x.title).join('、') + (trash.length > 3 ? '…' : '') }) : t('废纸篓是空的')}>
      <button className="btn" disabled={!trash?.length} onClick={restoreAll}>{t('全部恢复')}</button>
      <button className="btn" disabled={!trash?.length} onClick={empty}>{t('清空废纸篓…')}</button>
    </Row>
    <DoctorRows />
  </Group>
}
