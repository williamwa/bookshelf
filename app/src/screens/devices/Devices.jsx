// Device page (UI.md §4.8). All demo: mock.devices + mock.books; actions → wip / simulated progress.
import { useEffect, useRef, useState } from 'react'
import { nav } from '../../store.js'
import { Icon, toast, wip } from '../../ui/kit.jsx'
import { devices, books, shelves, rnd } from '../../mock.js'
import { Cover, Pill, Row, Seg, Select, Toggle, useLocal } from '../settings/controls.jsx'
import './devices.css'

const gb = s => parseFloat(String(s || '0')) || 0

export function Devices({ params = {} }) {
  const d = devices.find(x => x.id === params.id) || devices[0]
  if (!d) return <div className="placeholder">没有设备</div>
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
      if (n >= 100) { clearInterval(timer.current); setTimeout(() => { setSync(null); toast('已回收 12 条新笔记、3 本书的阅读进度（示例）', { icon: 'sync' }) }, 250); return 100 }
      return n
    }), 140)
  }

  return <>
    <header className="dv-h">
      <div className="dv-ic"><Icon name="dev" size={26} /></div>
      <div className="dv-title">
        <h1>{d.name}</h1>
        <div className="sub"><Pill kind="ok">● USB 已连接</Pill><span>设备上 {d.books ?? 0} 本</span><span>·</span><span>{(d.formats || []).join(' / ')}</span></div>
      </div>
      <div className="dv-storage">
        <div className="lbl"><span>已用 {used.toFixed(1)} / {total.toFixed(1)} GB</span><span className="muted">剩余 {d.free}</span></div>
        <div className="dv-bar" title={`书籍 ${bookGb.toFixed(1)} GB · 其他 ${(used - bookGb).toFixed(1)} GB · 可用 ${free.toFixed(1)} GB`}>
          <i className="b" style={{ width: (bookGb / total * 100) + '%' }} /><i className="o" style={{ width: ((used - bookGb) / total * 100) + '%' }} />
        </div>
        <div className="legend"><span><i className="b" />书籍</span><span><i className="o" />其他</span><span><i />可用</span></div>
      </div>
    </header>
    <div className="dv-actions">
      <button className="btn primary" onClick={() => wip('发送书籍到设备')}><Icon name="export" />发送书籍…</button>
      <button className="btn" onClick={runSync} disabled={sync != null}><Icon name="sync" />{sync != null ? '正在同步…' : '同步阅读进度'}</button>
      <button className="btn" onClick={() => wip(`同步“${shelves[0]?.name || '书单'}”到设备`)}><Icon name="list" />同步书单</button>
      <span className="sp" />
      <button className="btn ghost" onClick={() => wip('弹出设备')}>⏏ 弹出</button>
    </div>
    {sync != null && <div className="dv-sync"><span>正在回收笔记与阅读进度…</span><span className="ctl-bar"><i style={{ width: Math.min(sync, 100) + '%' }} /></span><b>{Math.floor(Math.min(sync, 100))}%</b></div>}

    <div className="dv-tabs">
      <Seg value={tab} onChange={setTab} options={[['books', `设备上的书 ${d.books ?? ''}`], ['rules', '同步规则'], ['prefs', '格式与设置']]} />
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
  if (!rows.length) return <div className="dv-empty"><b>设备上还没有书</b><span>把书拖到侧栏的设备上即可发送</span></div>
  return <>
    <div className="dv-filter">
      <Seg small value={f} onChange={setF} options={[['all', '全部'], ['lib', '在书库中'], ['device', '仅在设备上'], ['stale', '版本较旧']]} />
      <span className="sp" />
      <label className="dv-q"><Icon name="search" size={14} /><input placeholder="筛选" value={q} onChange={e => setQ(e.target.value)} /></label>
    </div>
    <div className="dv-list">
      <div className="dv-row hd"><span /><span>书名</span><span>状态</span><span>进度</span><span>格式</span><span>大小</span><span /></div>
      {list.map(({ b, state, fmt, size, prog }) => <div key={b.id} className="dv-row" onDoubleClick={() => state !== 'device' && nav('book', { id: b.id, title: b.title })}>
        <Cover row={{ id: b.id, title: b.title, authors: b.authors, cover: false }} width={26} />
        <span className="tt"><b>{b.title}</b><small>{b.authors.join(' & ')}</small></span>
        <span>{state === 'lib' ? <span className="ok">在书库中 ✓</span> : state === 'device' ? <Pill kind="mute">仅在设备上</Pill> : <Pill kind="warn">元数据较旧</Pill>}</span>
        <span className="num">{prog ? <><span className="mini"><i style={{ width: prog + '%' }} /></span>{prog}%</> : <span className="muted">—</span>}</span>
        <span className="muted">{fmt}</span>
        <span className="num muted">{size} MB</span>
        <span className="act">{state === 'device' ? <button className="btn" onClick={() => wip('从设备导入书库')}>导入书库</button>
          : state === 'stale' ? <button className="btn" onClick={() => wip('更新设备上的元数据')}>更新</button>
            : <button className="icon-btn" title="从设备删除" onClick={() => wip('从设备删除')}><Icon name="trash" size={14} /></button>}</span>
      </div>)}
      {!list.length && <div className="dv-empty sm">没有符合条件的书</div>}
    </div>
  </>
}

function SyncRules({ d }) {
  const [p, setP] = useLocal('dev-rules-' + d.id, { pull: true, auto: true, shelf: shelves[0]?.id || '', removed: 'keep', progress: true, kindleNotes: true })
  const s = k => v => setP({ ...p, [k]: v })
  return <div className="ctl-card dv-card">
    <Row label="插入时回收笔记与阅读进度" hint="Kindle 的 My Clippings 与阅读位置会合并到书库中的同一本书"><Toggle on={p.pull} onChange={s('pull')} /></Row>
    <Row label="把阅读进度写回设备" hint="在电脑上读过的位置，下次插入时同步给设备"><Toggle on={p.progress} onChange={s('progress')} /></Row>
    <Row label="自动同步书单" hint="书单里新增的书会在插入时自动发送">
      <Toggle on={p.auto} onChange={s('auto')} />
      <Select value={p.shelf} onChange={s('shelf')} options={shelves.map(x => [x.id, x.name])} />
    </Row>
    <Row label="移出书单的书"><Select value={p.removed} onChange={s('removed')} options={[['keep', '保留在设备上'], ['delete', '从设备删除'], ['ask', '每次询问']]} /></Row>
    <Row label="导入仅在设备上的书" hint="设备里有、书库里没有的书"><Select value={p.importDev || 'ask'} onChange={s('importDev')} options={[['ask', '提示我'], ['auto', '自动导入'], ['never', '忽略']]} /></Row>
  </div>
}

function FormatPrefs({ d }) {
  const fmts = d.formats?.length ? d.formats : ['AZW3', 'MOBI', 'PDF']
  const [p, setP] = useLocal('dev-fmt-' + d.id, { fmt: fmts[0], convert: true, thumbs: true, seriesPrefix: false, collections: true, pdfCrop: false })
  const s = k => v => setP({ ...p, [k]: v })
  return <>
    <div className="ctl-card dv-card">
      <Row label="偏好格式" hint="发送时优先使用；书库里没有该格式时按下面的规则处理">
        <Select value={p.fmt} onChange={s('fmt')} options={fmts.map((f, i) => [f, f + (i === 0 ? '（推荐）' : '')])} />
      </Row>
      <Row label="自动转换" hint={`书库中只有 EPUB / TXT 时，发送前自动转换为 ${p.fmt}`}><Toggle on={p.convert} onChange={s('convert')} /></Row>
      <Row label="修复封面缩略图" hint="解决设备书库中封面显示为灰色或缺失的问题"><Toggle on={p.thumbs} onChange={s('thumbs')} /></Row>
      <Row label="标题前加丛书序号" hint="例：「03 · 死神永生」"><Toggle on={p.seriesPrefix} onChange={s('seriesPrefix')} /></Row>
      <Row label="按标签生成设备收藏夹"><Toggle on={p.collections} onChange={s('collections')} /></Row>
      <Row label="PDF 自动裁边"><Toggle on={p.pdfCrop} onChange={s('pdfCrop')} /></Row>
    </div>
    {d.connected && <div className="dv-foot"><button className="btn ghost" onClick={() => wip('忘记此设备')}>忘记此设备</button></div>}
  </>
}

// ---------------------------------------------------------------- Send to Kindle (email)
function EmailDevice({ d }) {
  const [p, setP] = useLocal('dev-mail-' + d.id, { to: d.address || '', from: 'me@example.com', smtp: 'smtp.example.com', port: '465', user: 'me@example.com', pass: '••••••••••', fmt: 'EPUB', convertTxt: true })
  const s = k => v => setP({ ...p, [k]: v })
  const sent = books.slice(0, 5).map((b, i) => ({ b, at: ['今天 09:12', '昨天 22:40', '12-17', '12-15', '12-09'][i], ok: i !== 2 }))
  return <>
    <header className="dv-h">
      <div className="dv-ic mail"><Icon name="mail" size={26} /></div>
      <div className="dv-title">
        <h1>{d.name}</h1>
        <div className="sub"><Pill kind="ok">● 已配置</Pill><span className="dv-mono">{p.to || '未设置地址'}</span></div>
      </div>
      <div className="dv-actions in-h">
        <button className="btn primary" onClick={() => wip('通过邮件发送书籍')}><Icon name="export" />发送书籍…</button>
        <button className="btn" onClick={() => wip('发送测试邮件')}>发送测试邮件</button>
      </div>
    </header>
    <div className="dv-body">
      <h3 className="dv-sec">邮箱配置</h3>
      <div className="ctl-card dv-card">
        <Row label="Kindle 接收地址" hint="在亚马逊「管理内容和设备 › 首选项 › 个人文档设置」中查看">
          <input className="ctl-input mono" style={{ width: 240 }} value={p.to} onChange={e => s('to')(e.target.value)} placeholder="name_xxx@kindle.com" />
        </Row>
        <Row label="发件邮箱"><input className="ctl-input mono" style={{ width: 240 }} value={p.from} onChange={e => s('from')(e.target.value)} /></Row>
        <Row label="SMTP 服务器">
          <input className="ctl-input mono" style={{ width: 170 }} value={p.smtp} onChange={e => s('smtp')(e.target.value)} />
          <input className="ctl-input mono" style={{ width: 62 }} value={p.port} onChange={e => s('port')(e.target.value)} />
        </Row>
        <Row label="用户名 / 授权码" hint="密码保存在系统钥匙串中">
          <input className="ctl-input mono" style={{ width: 140 }} value={p.user} onChange={e => s('user')(e.target.value)} />
          <input className="ctl-input mono" style={{ width: 96 }} type="password" value={p.pass} onChange={e => s('pass')(e.target.value)} />
        </Row>
        <Row label="发送格式" hint="亚马逊现已支持 EPUB，会自动转为 Kindle 格式">
          <Seg value={p.fmt} onChange={s('fmt')} options={[['EPUB', 'EPUB（推荐）'], ['PDF', 'PDF'], ['DOCX', 'DOCX']]} />
        </Row>
        <Row label="TXT / MOBI 先转换为 EPUB"><Toggle on={p.convertTxt} onChange={s('convertTxt')} /></Row>
      </div>
      <div className="dv-callout"><b>别忘了：</b>把发件邮箱 <span className="dv-mono">{p.from}</span> 加入亚马逊的「已认可的发件人电子邮箱列表」，否则邮件会被拒收。单个附件不超过 50 MB。</div>

      <h3 className="dv-sec">最近发送</h3>
      <div className="dv-list">
        {sent.map(({ b, at, ok }) => <div key={b.id} className="dv-row sent">
          <Cover row={{ id: b.id, title: b.title, authors: b.authors, cover: false }} width={26} />
          <span className="tt"><b>{b.title}</b><small>{b.authors.join(' & ')}</small></span>
          <span>{ok ? <span className="ok">已送达 ✓</span> : <Pill kind="err">被拒收</Pill>}</span>
          <span className="muted">{p.fmt}</span>
          <span className="muted num">{at}</span>
          <span className="act">{!ok && <button className="btn" onClick={() => wip('重新发送')}>重试</button>}</span>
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
        <div className="sub"><Pill kind="mute">○ 未连接</Pill>{d.lastSeen && <span>上次连接：{d.lastSeen}</span>}</div>
      </div>
    </header>
    <div className="dv-off">
      <div className="art"><Icon name="dev" size={44} /><i /></div>
      <b>{d.name} 未连接</b>
      <span>用 USB 线连接并解锁设备，Bookshelf 会自动识别，并回收笔记与阅读进度。</span>
      <div className="facts">
        <div><em>上次同步</em><b>{d.lastSeen || '—'}</b></div>
        <div><em>设备上的书</em><b>86 本</b></div>
        <div><em>待发送</em><b>3 本</b></div>
      </div>
      <div className="btns">
        <button className="btn" onClick={() => wip('排队发送到设备')}><Icon name="list" />查看待发送</button>
        <button className="btn ghost" onClick={() => wip('忘记此设备')}>忘记此设备</button>
      </div>
    </div>
    <div className="dv-body narrow">
      <h3 className="dv-sec">连接后的格式偏好</h3>
      <FormatPrefs d={{ ...d, formats: d.formats || ['EPUB', 'KEPUB', 'PDF'] }} />
    </div>
  </>
}

