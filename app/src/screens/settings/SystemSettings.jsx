// Settings rows backed by app prefs (app/src-tauri/src/prefs.rs): system notifications (F-210),
// updates and local crash reports (F-211 scaffolding; nothing is uploaded).
import { useEffect, useState, useSyncExternalStore } from 'react'
import { invoke } from '@tauri-apps/api/core'
import { listen } from '@tauri-apps/api/event'
import { isTauri, askConfirm } from '../../api.js'
import { Icon, toast } from '../../ui/kit.jsx'
import { t, tn, fmtDate, uiLocale } from '../../i18n.js'
import { Toggle, Seg, Row, Pill, Check } from './controls.jsx'
import { errMsg } from '../../errors.js'

// ---- prefs store (shared by every row on the page)
let prefs = isTauri ? null : { notify_system: false, crash_reports: false, update_channel: 'stable', update_auto_check: false }
const subs = new Set()
const sub = f => (subs.add(f), () => subs.delete(f))
let loading = false
function usePrefs() {
  useEffect(() => {
    if (prefs || loading || !isTauri) return
    loading = true
    invoke('prefs_get').then(p => { prefs = p; subs.forEach(f => f()) }).catch(() => {}).finally(() => { loading = false })
  }, [])
  return useSyncExternalStore(sub, () => prefs)
}
async function setPref(patch) {
  const old = prefs
  prefs = { ...prefs, ...patch }; subs.forEach(f => f())
  if (!isTauri) return
  try { prefs = await invoke('prefs_set', { patch }); subs.forEach(f => f()) }
  catch (e) { prefs = old; subs.forEach(f => f()); toast(errMsg(e), { icon: 'x' }) }
}

// ---- 通用 › 行为
export function NotifyRow() {
  const p = usePrefs()
  return <Row label={t('任务完成时发送系统通知')} hint={t('仅在窗口不在前台、且任务超过 5 秒时；应用内始终会提示')}>
    <Toggle on={!!p?.notify_system} disabled={!p} onChange={v => setPref({ notify_system: v })} /></Row>
}

// ---- 高级 › 更新
export function UpdatesGroup({ Group }) {
  const p = usePrefs()
  const [st, setSt] = useState(null), [busy, setBusy] = useState(false), [found, setFound] = useState(undefined), [dl, setDl] = useState(null)
  useEffect(() => { if (isTauri) invoke('update_status').then(s => { setSt(s); if (s.last_check) setFound(s.available) }).catch(() => {}) }, [])
  useEffect(() => isTauri ? (() => { const u = listen('update-progress', e => setDl(e.payload)); return () => u.then(f => f()) })() : undefined, [])
  const configured = !!st?.configured
  const check = async () => {
    setBusy(true)
    try { const r = await invoke('update_check'); setFound(r); if (!r) toast(t('已是最新版本'), { icon: 'done' }) }
    catch (e) { toast(errMsg(e), { icon: 'x', ms: 6000 }) } finally { setBusy(false) }
  }
  const install = async () => {
    setBusy(true); setDl([0, null])
    try { await invoke('update_install') } catch (e) { toast(errMsg(e), { icon: 'x', ms: 6000 }); setDl(null) } finally { setBusy(false) }
  }
  const pct = dl && dl[1] ? Math.round(dl[0] / dl[1] * 100) : null
  return <Group title={t('更新')} note={configured ? null : t('此版本没有配置更新源与签名公钥，自动更新已停用。请从发布页下载新版本。')}>
    <Row label={t('当前版本')} hint={found ? t('有新版本 {v}', { v: found.version }) : found === null ? t('已是最新版本') : null}>
      <span className="st-path">{st?.version || '—'}</span>
      {!configured ? <Pill kind="mute">{t('未配置')}</Pill>
        : found ? <button className="btn primary" disabled={busy} onClick={install}>{dl ? (pct != null ? t('下载中 {p}%', { p: pct }) : t('下载中…')) : t('下载并重启')}</button>
          : <button className="btn" disabled={busy} onClick={check}>{busy ? t('正在检查…') : t('检查更新')}</button>}
    </Row>
    {found?.notes && <Row label={t('更新说明')} top><span className="st-note-pre">{found.notes}</span></Row>}
    <Row label={t('更新通道')} hint={t('测试版更早获得新功能，也可能更不稳定')}>
      <Seg value={p?.update_channel || 'stable'} onChange={v => { setFound(undefined); setPref({ update_channel: v }) }} options={[['stable', t('稳定版')], ['beta', t('测试版')]]} /></Row>
    <Row label={t('自动检查更新')} hint={configured ? t('启动一分钟后在后台检查一次，只提示不自动安装') : t('配置更新源后可用')}>
      <Toggle on={configured && !!p?.update_auto_check} disabled={!configured || !p} onChange={v => setPref({ update_auto_check: v })} /></Row>
  </Group>
}

// ---- 高级 › 崩溃报告
export function CrashGroup({ Group }) {
  const p = usePrefs()
  const [list, setList] = useState(null), [open, setOpen] = useState(null)
  const load = () => isTauri ? invoke('crash_list').then(setList).catch(() => setList([])) : setList([])
  useEffect(() => { load() }, [])
  const del = async id => {
    if (!id && !(await askConfirm(t('删除全部 {n} 份崩溃报告？', { n: list.length }), { warning: true, ok: t('删除') }))) return
    try { const n = await invoke('crash_delete', { id: id || null }); toast(tn('已删除 {n} 份报告', n), { icon: 'trash' }); if (open === id || !id) setOpen(null); load() }
    catch (e) { toast(errMsg(e), { icon: 'x' }) }
  }
  const folder = () => invoke('crash_open_folder').catch(e => toast(errMsg(e), { icon: 'x' }))
  return <Group title={t('崩溃报告')} note={t('报告只保存在本机，不会上传。默认已去除书名、文件名与路径；如需排查，可对单份报告选择包含这些信息后再复制。')}>
    <Row label={t('记录崩溃报告')} hint={t('程序崩溃或界面出错时，在本机保存一份诊断报告')}>
      <Toggle on={!!p?.crash_reports} disabled={!p} onChange={v => setPref({ crash_reports: v })} /></Row>
    <Row label={t('已保存的报告')} hint={list ? (list.length ? tn('{n} 份', list.length) : t('没有报告')) : null}>
      <button className="btn" disabled={!isTauri} onClick={folder}><Icon name="folder" size={13} />{t('打开文件夹')}</button>
      {list?.length > 0 && <button className="btn danger" onClick={() => del(null)}>{t('全部删除')}</button>}
    </Row>
    {list?.map(r => <CrashRow key={r.id} r={r} open={open === r.id} onToggle={() => setOpen(open === r.id ? null : r.id)} onDelete={() => del(r.id)} />)}
  </Group>
}

function CrashRow({ r, open, onToggle, onDelete }) {
  const [details, setDetails] = useState(false), [text, setText] = useState('')
  useEffect(() => {
    if (!open) return
    let dead = false
    invoke('crash_get', { id: r.id, details }).then(s => { if (!dead) setText(s) }).catch(e => { if (!dead) setText(errMsg(e)) })
    return () => { dead = true }
  }, [open, details, r.id])
  const copy = async () => { try { await navigator.clipboard.writeText(text); toast(t('已复制报告'), { icon: 'copy' }) } catch (e) { toast(errMsg(e), { icon: 'x' }) } }
  const time = fmtDate(new Date(r.time_ms), { year: 'numeric', month: 'short', day: 'numeric' }) + ' ' + new Date(r.time_ms).toLocaleTimeString(uiLocale(), { hour: '2-digit', minute: '2-digit' })
  return <div className="st-crash">
    <div className="ctl-row">
      <div className="lb"><div className="ell">{r.title || t('未知错误')}</div><small>{time} · {r.kind === 'panic' ? t('程序崩溃') : t('界面错误')} · v{r.version}</small></div>
      <div className="ct">
        <button className="btn ghost" aria-expanded={open} onClick={onToggle}>{open ? t('收起') : t('查看')}</button>
        <button className="icon-btn" title={t('删除')} onClick={onDelete}><Icon name="trash" size={14} /></button>
      </div>
    </div>
    {open && <div className="st-crash-body">
      <pre>{text}</pre>
      <div className="st-crash-acts">
        <Check on={details} onChange={setDetails}>{t('包含书名与路径')}</Check>
        <span style={{ flex: 1 }} />
        <button className="btn" onClick={copy}><Icon name="copy" size={13} />{t('复制报告')}</button>
      </div>
    </div>}
  </div>
}
