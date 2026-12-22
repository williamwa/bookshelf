// Device page (UI.md §4.8). In the app: real USB readers (UsbDevices.jsx, F-301/F-303/F-307).
// The browser preview keeps the demo below (mock.devices + mock.books; actions → wip / simulated progress);
// EmailDevice (Send to Kindle) stays a demo until F-305.
import { useEffect, useRef, useState } from 'react'
import { nav } from '../../store.js'
import { Icon, toast, wip } from '../../ui/kit.jsx'
import { isTauri } from '../../api.js'
import { books, shelves, rnd } from '../../mock.js'
import { useDevices } from './devices.js'
import { UsbDevice as RealDevice, NoDevices } from './UsbDevices.jsx'
import { Cover, Pill, Row, Seg, Select, Toggle, useLocal } from '../settings/controls.jsx'
import { t, tn } from '../../i18n.js'
import './devices.css'

const gb = s => parseFloat(String(s || '0')) || 0

export function Devices({ params = {} }) {
  const devices = useDevices()
  const d = devices.find(x => x.id === params.id) || devices.find(x => x.connected) || devices[0]
  if (isTauri) return <div className="dv">{d ? <RealDevice key={d.id} d={d} /> : <NoDevices />}</div>
  if (!d) return <div className="placeholder">{t('没有设备')}</div>
  return <div className="dv">
    {d.kind === 'email' ? <EmailDevice d={d} /> : d.connected ? <UsbDevice d={d} /> : <OfflineDevice d={d} />}
  </div>
}

// ---------------------------------------------------------------- USB, connected
function UsbDevice({ d }) {
  const [tab, setTab] = useState('books')
  const [sync, setSync] = useState(null) // null | 0..100
  const timer = useRef(null)
  useEffect(() => () => clearInterval(timer.current), [])
  const total = gb(d.total), free = gb(d.free), used = Math.max(0, total - free)
  const bookGb = Math.min(used, used * .72)

  const runSync = () => {
    if (sync != null) return
    setSync(0)
    timer.current = setInterval(() => setSync(p => {
      const n = (p ?? 0) + 7 + Math.random() * 9
      if (n >= 100) { clearInterval(timer.current); setTimeout(() => { setSync(null); toast(t('已回收 {notes} 条新笔记、{books} 本书的阅读进度（示例）', { notes: 12, books: 3 }), { icon: 'sync' }) }, 250); return 100 }
      return n
    }), 140)
  }

  return <>
    <header className="dv-h">
      <div className="dv-ic"><Icon name="dev" size={26} /></div>
      <div className="dv-title">
        <h1>{d.name}</h1>
        <div className="sub"><Pill kind="ok">● {t('USB 已连接')}</Pill><span>{tn('设备上 {n} 本', d.books ?? 0)}</span><span>·</span><span>{(d.formats || []).join(' / ')}</span></div>
      </div>
      <div className="dv-storage">
        <div className="lbl"><span>{t('已用 {used} / {total} GB', { used: used.toFixed(1), total: total.toFixed(1) })}</span><span className="muted">{t('剩余 {free}', { free: d.free })}</span></div>
        <div className="dv-bar" title={t('书籍 {books} GB · 其他 {other} GB · 可用 {free} GB', { books: bookGb.toFixed(1), other: (used - bookGb).toFixed(1), free: free.toFixed(1) })}>
          <i className="b" style={{ width: (bookGb / total * 100) + '%' }} /><i className="o" style={{ width: ((used - bookGb) / total * 100) + '%' }} />
        </div>
        <div className="legend"><span><i className="b" />{t('书籍')}</span><span><i className="o" />{t('其他')}</span><span><i />{t('可用')}</span></div>
      </div>
    </header>
    <div className="dv-actions">
      <button className="btn primary" onClick={() => wip(t('发送书籍到设备'))}><Icon name="export" />{t('发送书籍…')}</button>
      <button className="btn" onClick={runSync} disabled={sync != null}><Icon name="sync" />{sync != null ? t('正在同步…') : t('同步阅读进度')}</button>
      <button className="btn" onClick={() => wip(t('同步“{name}”到设备', { name: shelves[0]?.name || t('书单') }))}><Icon name="list" />{t('同步书单')}</button>
      <span className="sp" />
      <button className="btn ghost" onClick={() => wip(t('弹出设备'))}>⏏ {t('弹出')}</button>
    </div>
    {sync != null && <div className="dv-sync"><span>{t('正在回收笔记与阅读进度…')}</span><span className="ctl-bar"><i style={{ width: Math.min(sync, 100) + '%' }} /></span><b>{Math.floor(Math.min(sync, 100))}%</b></div>}

    <div className="dv-tabs">
      <Seg value={tab} onChange={setTab} options={[['books', d.books != null ? t('设备上的书 {n}', { n: d.books }) : t('设备上的书')], ['rules', t('同步规则')], ['prefs', t('格式与设置')]]} />
    </div>
    <div className="dv-body">
      {tab === 'books' && <DeviceBooks d={d} />}
      {tab === 'rules' && <SyncRules d={d} />}
      {tab === 'prefs' && <FormatPrefs d={d} />}
    </div>
  </>
}

function DeviceBooks({ d }) {
  const [f, setF] = useState('all')
  const [q, setQ] = useState('')
  const rows = books.slice(0, 48).map((b, i) => {
    const r = rnd(b.id + 77)
    const state = i === 3 || r < .12 ? 'device' : r < .24 ? 'stale' : 'lib'
    const fmt = (d.formats || ['AZW3'])[Math.floor(rnd(b.id + 5) * (d.formats?.length || 1))]
    return { b, state, fmt, size: (0.4 + rnd(b.id + 9) * 4).toFixed(1), prog: rnd(b.id + 3) < .35 ? Math.floor(rnd(b.id + 4) * 100) : 0 }
  })
  const list = rows.filter(x => (f === 'all' || x.state === f) && (!q || (x.b.title + x.b.authors.join()).toLowerCase().includes(q.toLowerCase())))
  if (!rows.length) return <div className="dv-empty"><b>{t('设备上还没有书')}</b><span>{t('把书拖到侧栏的设备上即可发送')}</span></div>
  return <>
    <div className="dv-filter">
      <Seg small value={f} onChange={setF} options={[['all', t('全部')], ['lib', t('在书库中')], ['device', t('仅在设备上')], ['stale', t('版本较旧')]]} />
      <span className="sp" />
      <label className="dv-q"><Icon name="search" size={14} /><input placeholder={t('筛选')} value={q} onChange={e => setQ(e.target.value)} /></label>
    </div>
    <div className="dv-list">
      <div className="dv-row hd"><span /><span>{t('书名')}</span><span>{t('状态')}</span><span>{t('进度')}</span><span>{t('格式')}</span><span>{t('大小')}</span><span /></div>
      {list.map(({ b, state, fmt, size, prog }) => <div key={b.id} className="dv-row" onDoubleClick={() => state !== 'device' && nav('book', { id: b.id, title: b.title })}>
        <Cover row={{ id: b.id, title: b.title, authors: b.authors, cover: false }} width={26} />
        <span className="tt"><b>{b.title}</b><small>{b.authors.join(' & ')}</small></span>
        <span>{state === 'lib' ? <span className="ok">{t('在书库中')} ✓</span> : state === 'device' ? <Pill kind="mute">{t('仅在设备上')}</Pill> : <Pill kind="warn">{t('元数据较旧')}</Pill>}</span>
        <span className="num">{prog ? <><span className="mini"><i style={{ width: prog + '%' }} /></span>{prog}%</> : <span className="muted">—</span>}</span>
        <span className="muted">{fmt}</span>
        <span className="num muted">{size} MB</span>
        <span className="act">{state === 'device' ? <button className="btn" onClick={() => wip(t('从设备导入书库'))}>{t('导入书库')}</button>
          : state === 'stale' ? <button className="btn" onClick={() => wip(t('更新设备上的元数据'))}>{t('更新')}</button>
            : <button className="icon-btn" title={t('从设备删除')} onClick={() => wip(t('从设备删除'))}><Icon name="trash" size={14} /></button>}</span>
      </div>)}
      {!list.length && <div className="dv-empty sm">{t('没有符合条件的书')}</div>}
    </div>
  </>
}

function SyncRules({ d }) {
  const [p, setP] = useLocal('dev-rules-' + d.id, { pull: true, auto: true, shelf: shelves[0]?.id || '', removed: 'keep', progress: true, kindleNotes: true })
  const s = k => v => setP({ ...p, [k]: v })
  return <div className="ctl-card dv-card">
    <Row label={t('插入时回收笔记与阅读进度')} hint={t('Kindle 的 My Clippings 与阅读位置会合并到书库中的同一本书')}><Toggle on={p.pull} onChange={s('pull')} /></Row>
    <Row label={t('把阅读进度写回设备')} hint={t('在电脑上读过的位置，下次插入时同步给设备')}><Toggle on={p.progress} onChange={s('progress')} /></Row>
    <Row label={t('自动同步书单')} hint={t('书单里新增的书会在插入时自动发送')}>
      <Toggle on={p.auto} onChange={s('auto')} />
      <Select value={p.shelf} onChange={s('shelf')} options={shelves.map(x => [x.id, x.name])} />
    </Row>
    <Row label={t('移出书单的书')}><Select value={p.removed} onChange={s('removed')} options={[['keep', t('保留在设备上')], ['delete', t('从设备删除')], ['ask', t('每次询问')]]} /></Row>
    <Row label={t('导入仅在设备上的书')} hint={t('设备里有、书库里没有的书')}><Select value={p.importDev || 'ask'} onChange={s('importDev')} options={[['ask', t('提示我')], ['auto', t('自动导入')], ['never', t('忽略')]]} /></Row>
  </div>
}

function FormatPrefs({ d }) {
  const fmts = d.formats?.length ? d.formats : ['AZW3', 'MOBI', 'PDF']
  const [p, setP] = useLocal('dev-fmt-' + d.id, { fmt: fmts[0], convert: true, thumbs: true, seriesPrefix: false, collections: true, pdfCrop: false })
  const s = k => v => setP({ ...p, [k]: v })
  return <>
    <div className="ctl-card dv-card">
      <Row label={t('偏好格式')} hint={t('发送时优先使用；书库里没有该格式时按下面的规则处理')}>
        <Select value={p.fmt} onChange={s('fmt')} options={fmts.map((f, i) => [f, i === 0 ? t('{fmt}（推荐）', { fmt: f }) : f])} />
      </Row>
      <Row label={t('自动转换')} hint={t('书库中只有 EPUB / TXT 时，发送前自动转换为 {fmt}', { fmt: p.fmt })}><Toggle on={p.convert} onChange={s('convert')} /></Row>
      <Row label={t('修复封面缩略图')} hint={t('解决设备书库中封面显示为灰色或缺失的问题')}><Toggle on={p.thumbs} onChange={s('thumbs')} /></Row>
      <Row label={t('标题前加丛书序号')} hint={t('例：「03 · 死神永生」')}><Toggle on={p.seriesPrefix} onChange={s('seriesPrefix')} /></Row>
      <Row label={t('按标签生成设备收藏夹')}><Toggle on={p.collections} onChange={s('collections')} /></Row>
      <Row label={t('PDF 自动裁边')}><Toggle on={p.pdfCrop} onChange={s('pdfCrop')} /></Row>
    </div>
    {d.connected && <div className="dv-foot"><button className="btn ghost" onClick={() => wip(t('忘记此设备'))}>{t('忘记此设备')}</button></div>}
  </>
}

// ---------------------------------------------------------------- Send to Kindle (email)
function EmailDevice({ d }) {
  const [p, setP] = useLocal('dev-mail-' + d.id, { to: d.address || '', from: 'me@example.com', smtp: 'smtp.example.com', port: '465', user: 'me@example.com', pass: '••••••••••', fmt: 'EPUB', convertTxt: true })
  const s = k => v => setP({ ...p, [k]: v })
  const sent = books.slice(0, 5).map((b, i) => ({ b, at: [t('今天 {time}', { time: '09:12' }), t('昨天 {time}', { time: '22:40' }), '12-17', '12-15', '12-09'][i], ok: i !== 2 }))
  return <>
    <header className="dv-h">
      <div className="dv-ic mail"><Icon name="mail" size={26} /></div>
      <div className="dv-title">
        <h1>{d.name}</h1>
        <div className="sub"><Pill kind="ok">● {t('已配置')}</Pill><span className="dv-mono">{p.to || t('未设置地址')}</span></div>
      </div>
      <div className="dv-actions in-h">
        <button className="btn primary" onClick={() => wip(t('通过邮件发送书籍'))}><Icon name="export" />{t('发送书籍…')}</button>
        <button className="btn" onClick={() => wip(t('发送测试邮件'))}>{t('发送测试邮件')}</button>
      </div>
    </header>
    <div className="dv-body">
      <h3 className="dv-sec">{t('邮箱配置')}</h3>
      <div className="ctl-card dv-card">
        <Row label={t('Kindle 接收地址')} hint={t('在亚马逊「管理内容和设备 › 首选项 › 个人文档设置」中查看')}>
          <input className="ctl-input mono" style={{ width: 240 }} value={p.to} onChange={e => s('to')(e.target.value)} placeholder="name_xxx@kindle.com" />
        </Row>
        <Row label={t('发件邮箱')}><input className="ctl-input mono" style={{ width: 240 }} value={p.from} onChange={e => s('from')(e.target.value)} /></Row>
        <Row label={t('SMTP 服务器')}>
          <input className="ctl-input mono" style={{ width: 170 }} value={p.smtp} onChange={e => s('smtp')(e.target.value)} />
          <input className="ctl-input mono" style={{ width: 62 }} value={p.port} onChange={e => s('port')(e.target.value)} />
        </Row>
        <Row label={t('用户名 / 授权码')} hint={t('密码保存在系统钥匙串中')}>
          <input className="ctl-input mono" style={{ width: 140 }} value={p.user} onChange={e => s('user')(e.target.value)} />
          <input className="ctl-input mono" style={{ width: 96 }} type="password" value={p.pass} onChange={e => s('pass')(e.target.value)} />
        </Row>
        <Row label={t('发送格式')} hint={t('亚马逊现已支持 EPUB，会自动转为 Kindle 格式')}>
          <Seg value={p.fmt} onChange={s('fmt')} options={[['EPUB', t('{fmt}（推荐）', { fmt: 'EPUB' })], ['PDF', 'PDF'], ['DOCX', 'DOCX']]} />
        </Row>
        <Row label={t('TXT / MOBI 先转换为 EPUB')}><Toggle on={p.convertTxt} onChange={s('convertTxt')} /></Row>
      </div>
      <div className="dv-callout"><b>{t('别忘了：')}</b>{t('把发件邮箱 {email} 加入亚马逊的「已认可的发件人电子邮箱列表」，否则邮件会被拒收。单个附件不超过 50 MB。', { email: p.from })}</div>

      <h3 className="dv-sec">{t('最近发送')}</h3>
      <div className="dv-list">
        {sent.map(({ b, at, ok }) => <div key={b.id} className="dv-row sent">
          <Cover row={{ id: b.id, title: b.title, authors: b.authors, cover: false }} width={26} />
          <span className="tt"><b>{b.title}</b><small>{b.authors.join(' & ')}</small></span>
          <span>{ok ? <span className="ok">{t('已送达')} ✓</span> : <Pill kind="err">{t('被拒收')}</Pill>}</span>
          <span className="muted">{p.fmt}</span>
          <span className="muted num">{at}</span>
          <span className="act">{!ok && <button className="btn" onClick={() => wip(t('重新发送'))}>{t('重试')}</button>}</span>
        </div>)}
      </div>
    </div>
  </>
}

// ---------------------------------------------------------------- USB, not connected
function OfflineDevice({ d }) {
  return <>
    <header className="dv-h">
      <div className="dv-ic off"><Icon name="dev" size={26} /></div>
      <div className="dv-title">
        <h1>{d.name}</h1>
        <div className="sub"><Pill kind="mute">○ {t('未连接')}</Pill>{d.lastSeen && <span>{t('上次连接：{time}', { time: d.lastSeen })}</span>}</div>
      </div>
    </header>
    <div className="dv-off">
      <div className="art"><Icon name="dev" size={44} /><i /></div>
      <b>{t('{name} 未连接', { name: d.name })}</b>
      <span>{t('用 USB 线连接并解锁设备，Bookshelf 会自动识别，并回收笔记与阅读进度。')}</span>
      <div className="facts">
        <div><em>{t('上次同步')}</em><b>{d.lastSeen || '—'}</b></div>
        <div><em>{t('设备上的书')}</em><b>{tn('{n} 本', 86)}</b></div>
        <div><em>{t('待发送')}</em><b>{tn('{n} 本', 3)}</b></div>
      </div>
      <div className="btns">
        <button className="btn" onClick={() => wip(t('排队发送到设备'))}><Icon name="list" />{t('查看待发送')}</button>
        <button className="btn ghost" onClick={() => wip(t('忘记此设备'))}>{t('忘记此设备')}</button>
      </div>
    </div>
    <div className="dv-body narrow">
      <h3 className="dv-sec">{t('连接后的格式偏好')}</h3>
      <FormatPrefs d={{ ...d, formats: d.formats || ['EPUB', 'KEPUB', 'PDF'] }} />
    </div>
  </>
}

