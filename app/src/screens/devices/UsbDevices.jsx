// Real USB e-readers (F-301 Kobo / F-303 Kindle / F-304 MTP notice / F-307): data from devices.js (app/src-tauri/src/devices.rs).
import { useCallback, useEffect, useMemo, useState } from 'react'
import { get, nav, useStore } from '../../store.js'
import { Icon, toast, MOD } from '../../ui/kit.jsx'
import { Cover, Pill, Seg } from '../settings/controls.jsx'
import { useJobs, cancelJob } from '../activity/activity.js'
import { t, tn, fmtDate } from '../../i18n.js'
import { deviceBooks, deleteFromDevice, importNotes, ejectDevice, forgetDevice, sendToDevice, converterPath, onDeviceBooks, deviceJobs, fmtBytes } from './devices.js'
import { errMsg } from '../../errors.js'
import { openExternal } from '../../api.js'
import { openKindle, AMAZON_HELP } from '../send/send.js'

export function UsbDevice({ d }) {
  if (!d.connected) return <Offline d={d} />
  if (d.kind === 'mtp') return <Mtp d={d} />
  return <Connected d={d} />
}

export function NoDevices() {
  return <div className="dv-off">
    <div className="art"><Icon name="dev" size={44} /><i /></div>
    <b>{t('还没有发现电子阅读器')}</b>
    <span>{t('用 USB 线连接 Kobo 或 Kindle 并解锁，Bookshelf 会自动识别。')}</span>
  </div>
}

const kindName = d => d.kind === 'kobo' ? 'Kobo' : d.kind === 'kindle' ? 'Kindle' : 'MTP'

function Header({ d, children }) {
  const used = d.total != null && d.free != null ? d.total - d.free : null
  return <header className="dv-h">
    <div className={'dv-ic' + (d.connected ? '' : ' off')}><Icon name="dev" size={26} /></div>
    <div className="dv-title">
      <h1>{d.name}</h1>
      <div className="sub">{children}{d.model && d.model !== d.name && <span>{d.model}</span>}{d.firmware && <span className="muted">{t('固件 {v}', { v: d.firmware })}</span>}</div>
    </div>
    {d.connected && d.total > 0 && <div className="dv-storage">
      <div className="lbl"><span>{t('已用 {used} / {total}', { used: fmtBytes(used), total: fmtBytes(d.total) })}</span><span className="muted">{t('剩余 {free}', { free: fmtBytes(d.free) })}</span></div>
      <div className="dv-bar"><i className="b" style={{ width: (used / d.total * 100) + '%' }} /></div>
    </div>}
  </header>
}

function Connected({ d }) {
  const sel = useStore(s => s.selection)
  const job = deviceJobs(useJobs(), d.id)
  const [conv, setConv] = useState(undefined)
  useEffect(() => { if (d.kind === 'kindle') converterPath().then(setConv) }, [d.kind])
  const send = () => sel.length ? sendToDevice(sel, { deviceId: d.id }) : (nav('library'), toast(t('在书库中选中要发送的书，然后按 {keys} 或右键「发送到设备」', { keys: MOD + '⇧D' }), { icon: 'dev', ms: 6000 }))
  return <>
    <Header d={d}><Pill kind="ok">● {t('USB 已连接')}</Pill><span>{kindName(d)}</span>{d.formats?.length > 0 && <><span>·</span><span>{d.formats.join(' / ')}</span></>}</Header>
    <div className="dv-actions">
      <button className="btn primary" onClick={send} disabled={d.busy}><Icon name="export" />{sel.length ? tn('发送所选 {n} 本', sel.length) : t('发送书籍…')}</button>
      <button className="btn" onClick={() => importNotes(d)} disabled={d.busy}><Icon name="note" />{t('导入笔记与阅读状态')}</button>
      <span className="sp" />
      <button className="btn ghost" onClick={() => ejectDevice(d)} disabled={d.busy}>⏏ {t('弹出')}</button>
    </div>
    {job && <div className="dv-sync">
      <span>{job.kind === 'device-send' ? t('正在发送：{what}', { what: job.current || '…' }) : t('正在导入笔记…')}</span>
      <span className="ctl-bar"><i style={{ width: (job.total ? job.done / job.total * 100 : 0) + '%' }} /></span>
      <b>{job.done}/{job.total || '…'}</b>
      <button className="icon-btn" title={t('取消')} onClick={() => cancelJob(job.id)}>✕</button>
    </div>}
    {d.kind === 'kindle' && conv === null && <div className="dv-callout">{t('只有 EPUB 的书需要转换成 AZW3 才能用 USB 发送到 Kindle。安装 Calibre（提供 ebook-convert）后 Bookshelf 会自动转换；也可以改用 Send to Kindle 邮件发送 EPUB。')}</div>}
    {d.kind === 'kobo' && <div className="dv-hint muted">{t('书会放在设备的 Bookshelf 文件夹；EPUB 以 Kepub 格式发送。拔下设备后 Kobo 会自动导入。')}</div>}
    <div className="dv-body"><Books d={d} /></div>
  </>
}

function Books({ d }) {
  const [rows, setRows] = useState(null)
  const [err, setErr] = useState('')
  const [f, setF] = useState('all')
  const [q, setQ] = useState('')
  const load = useCallback(() => deviceBooks(d.id).then(v => { setRows(v); setErr('') }, e => setErr(errMsg(e))), [d.id])
  useEffect(() => { load() }, [load, d.books])
  useEffect(() => onDeviceBooks(id => { if (!id || id === d.id) load() }), [d.id, load])
  const list = useMemo(() => (rows || []).filter(b => (f === 'all' || (f === 'lib' ? b.book_id != null : b.book_id == null))
    && (!q || (b.title + ' ' + b.authors.join(' ')).toLowerCase().includes(q.toLowerCase()))), [rows, f, q])
  if (err) return <div className="dv-empty"><b>{t('读取设备失败')}</b><span>{err}</span></div>
  if (!rows) return <div className="dv-empty sm muted">{t('正在读取设备…')}</div>
  if (!rows.length) return <div className="dv-empty"><b>{t('设备上还没有书')}</b><span>{t('在书库中选中书，按 {keys} 发送到设备', { keys: MOD + '⇧D' })}</span></div>
  const inLib = rows.filter(b => b.book_id != null).length
  const open = b => b.book_id != null && nav('book', { id: b.book_id, title: b.title })
  return <>
    <div className="dv-filter">
      <Seg small value={f} onChange={setF} options={[['all', t('全部 {n}', { n: rows.length })], ['lib', t('在书库中 {n}', { n: inLib })], ['device', t('仅在设备上 {n}', { n: rows.length - inLib })]]} />
      <span className="sp" />
      <label className="dv-q"><Icon name="search" size={14} /><input placeholder={t('筛选')} value={q} onChange={e => setQ(e.target.value)} /></label>
    </div>
    <div className="dv-list">
      <div className="dv-row hd"><span /><span>{t('书名')}</span><span>{t('状态')}</span><span>{t('进度')}</span><span>{t('格式')}</span><span>{t('大小')}</span><span /></div>
      {list.map(b => <div key={b.path || b.content_id} className="dv-row" onDoubleClick={() => open(b)} title={b.path}>
        <Cover row={{ id: b.book_id, title: b.title, authors: b.authors, cover: b.cover, v: b.v }} width={26} />
        <span className="tt"><b>{b.title}</b><small>{b.authors.join(' & ')}</small></span>
        <span>{b.book_id != null ? <span className="ok">{t('在书库中')} ✓</span> : b.store ? <Pill kind="mute">{t('Kobo 商店')}</Pill> : <Pill kind="mute">{t('仅在设备上')}</Pill>}</span>
        <span className="num">{b.progress > 0 ? <><span className="mini"><i style={{ width: Math.min(100, b.progress) + '%' }} /></span>{Math.round(b.progress)}%</>
          : b.read_status === 2 ? <span className="ok">{t('已读完')}</span> : <span className="muted">—</span>}</span>
        <span className="muted">{b.fmt}</span>
        <span className="num muted">{b.size ? fmtBytes(b.size) : '—'}</span>
        <span className="act">{b.path && <button className="icon-btn" title={t('从设备删除')} disabled={d.busy} onClick={() => deleteFromDevice(d, [b])}><Icon name="trash" size={14} /></button>}</span>
      </div>)}
      {!list.length && <div className="dv-empty sm">{t('没有符合条件的书')}</div>}
    </div>
  </>
}

// F-304: a Kindle over MTP (2024+ models; macOS IOKit / Windows SetupAPI / Linux sysfs, see bs_device::mtp) —
// recognised, not supported: no transfer over MTP, so point to Send to Kindle (email) instead.
function Mtp({ d }) {
  const sel = useStore(s => s.selection)
  const mail = () => sel.length ? openKindle(sel) : (nav('library'), toast(t('在书库中选中要发送的书，然后右键「发送到 Kindle…」'), { icon: 'mail', ms: 6000 }))
  return <>
    <Header d={d}><Pill kind="warn">● {t('MTP 连接')}</Pill><Pill kind="mute">{t('不支持')}</Pill>{d.serial && <span className="muted">{d.serial}</span>}</Header>
    <div className="dv-off dv-mtp">
      <div className="art"><Icon name="dev" size={44} /><i /></div>
      <b>{t('暂不支持通过 MTP 连接的设备')}</b>
      <span>{t('较新的 Kindle（2024 年起的型号）通过 MTP 而不是 U 盘模式连接，Bookshelf 还不能直接读写。可以先用 Send to Kindle 邮件发送书籍。')}</span>
      <ol className="dv-steps">
        <li>{t('在 设置 › 设备 中填写 Kindle 邮箱和发件邮箱')}</li>
        <li>{t('把发件地址加入亚马逊的“已认可的发件人电子邮箱列表”')}</li>
        <li>{t('在书库中选中书，选择“发送到 Kindle…”；Kindle 联网后就会收到')}</li>
      </ol>
      <div className="btns">
        <button className="btn primary" onClick={mail}><Icon name="mail" />{sel.length ? tn('用邮件发送所选 {n} 本', sel.length) : t('用邮件发送书籍…')}</button>
        <button className="btn" onClick={() => nav('settings', { tab: 'devices' })}><Icon name="gear" />{t('设置 Send to Kindle')}</button>
        <button className="btn ghost" onClick={() => openExternal(AMAZON_HELP)}>{t('了解 Send to Kindle')}</button>
      </div>
    </div>
  </>
}

function Offline({ d }) {
  return <>
    <Header d={d}><Pill kind="mute">○ {t('未连接')}</Pill>{d.last_seen && <span>{t('上次连接：{time}', { time: fmtDate(d.last_seen) })}</span>}</Header>
    <div className="dv-off">
      <div className="art"><Icon name="dev" size={44} /><i /></div>
      <b>{t('{name} 未连接', { name: d.name })}</b>
      <span>{t('用 USB 线连接并解锁设备，Bookshelf 会自动识别。')}</span>
      <div className="facts">
        <div><em>{t('类型')}</em><b>{kindName(d)}</b></div>
        <div><em>{t('设备上的书')}</em><b>{d.books != null ? tn('{n} 本', d.books) : '—'}</b></div>
      </div>
      <div className="btns">
        <button className="btn ghost" onClick={async () => { if (await forgetDevice(d) && get().route?.name === 'devices') nav('devices', {}) }}>{t('忘记此设备')}</button>
      </div>
    </div>
  </>
}
