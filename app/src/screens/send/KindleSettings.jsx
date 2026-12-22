// Settings › 设备 › Send to Kindle (F-302): Kindle addresses + the sender's SMTP account.
// The password goes to the OS keychain (never JSON); "测试连接" logs in without sending.
import { useEffect, useState } from 'react'
import { Icon, toast } from '../../ui/kit.jsx'
import { kindleConfigGet, kindleConfigSet, kindleTest, openExternal } from '../../api.js'
import { t } from '../../i18n.js'
import { Row, Seg, Select, Pill } from '../settings/controls.jsx'
import { AMAZON_HELP } from './send.js'
import './send.css'
import { errMsg } from '../../errors.js'

export const appPasswordHint = id => ({
  gmail: t('Gmail 需要开启两步验证，并在 Google 账号里生成“应用专用密码”填在这里。'),
  outlook: t('Outlook.com 需要开启两步验证并使用应用密码；部分账户已停用 SMTP 密码登录，失败时请换用其他邮箱。'),
  icloud: t('iCloud 需要在 account.apple.com 生成“App 专用密码”；用户名填完整的 iCloud 邮箱地址。'),
  qq: t('QQ 邮箱需在 设置 › 账号 中开启 SMTP 服务，并用生成的“授权码”作为密码。'),
  163: t('网易邮箱需在 设置 › POP3/SMTP/IMAP 中开启 SMTP 服务，并用“授权码”作为密码。'),
}[id] || t('很多邮箱要求使用“应用专用密码”或“授权码”，而不是登录密码。'))

const EMPTY = { preset: 'custom', host: '', port: 587, security: 'starttls', username: '', from: '' }

export function KindleSettings({ Group }) {
  const [cfg, setCfg] = useState(null), [addr, setAddr] = useState('')
  const [smtp, setSmtp] = useState(EMPTY), [pw, setPw] = useState(''), [busy, setBusy] = useState(''), [test, setTest] = useState(null)
  useEffect(() => { kindleConfigGet().then(c => { setCfg(c); setSmtp(c.smtp || EMPTY) }, e => toast(errMsg(e), { icon: 'x' })) }, [])
  if (!cfg) return null

  const saveAddrs = async list => {
    try { setCfg(await kindleConfigSet({ addresses: list })); return true } catch (e) { toast(errMsg(e), { icon: 'x', ms: 6000 }); return false }
  }
  const add = async () => { const a = addr.trim(); if (a && await saveAddrs([...cfg.addresses, a])) setAddr('') }
  const s = k => v => { setSmtp(x => ({ ...x, [k]: v })); setTest(null) }
  const pick = id => {
    const p = cfg.presets.find(x => x.id === id)
    setSmtp(x => p ? { ...x, preset: id, host: p.host, port: p.port, security: p.security } : { ...x, preset: 'custom' }); setTest(null)
  }
  const dirty = JSON.stringify(smtp) !== JSON.stringify(cfg.smtp || EMPTY) || pw !== ''
  const save = async () => {
    setBusy('save')
    try { const c = await kindleConfigSet({ smtp, password: pw || null }); setCfg(c); setSmtp(c.smtp || EMPTY); setPw(''); toast(t('已保存发件邮箱'), { icon: 'done' }) }
    catch (e) { toast(errMsg(e), { icon: 'x', ms: 6000 }) } finally { setBusy('') }
  }
  const forget = async () => {
    try { setCfg(await kindleConfigSet({ password: '' })); toast(t('已从钥匙串删除密码'), { icon: 'done' }) } catch (e) { toast(errMsg(e), { icon: 'x' }) }
  }
  const runTest = async () => {
    setBusy('test'); setTest(null)
    try { await kindleTest(smtp, pw || null); setTest({ ok: true }) } catch (e) { setTest({ ok: false, msg: errMsg(e) }) } finally { setBusy('') }
  }
  const from = (smtp.from || smtp.username || '').trim()

  return <>
    <Group title={t('Send to Kindle 邮箱')} note={<>
      {t('亚马逊只接收“已认可的发件人电子邮箱列表”中的地址发来的文档。请在亚马逊“管理内容和设备 › 首选项 › 个人文档设置”中添加发件地址{from}。', { from: from ? ` ${from} ` : '' })}{' '}
      <a href="#" onClick={e => { e.preventDefault(); openExternal(AMAZON_HELP) }}>{t('了解 Send to Kindle')}</a></>}>
      {cfg.addresses.map(a => <div key={a} className="snd-addr">
        <Icon name="mail" /><span className="ell">{a}</span><span className="sp" />
        <button className="icon-btn" title={t('移除')} onClick={() => saveAddrs(cfg.addresses.filter(x => x !== a))}><Icon name="x" /></button>
      </div>)}
      <div className="snd-addr add">
        <input id="kindle-addr" className="ctl-input" placeholder="name@kindle.com" value={addr} autoComplete="off" spellCheck={false}
          onChange={e => setAddr(e.target.value)} onKeyDown={e => { if (e.key === 'Enter') add() }} />
        <button className="btn" disabled={!addr.trim()} onClick={add}><Icon name="plus" />{t('添加')}</button>
      </div>
    </Group>
    <Group title={t('发件邮箱（SMTP）')} note={t('邮件通过你自己的邮箱发送，Bookshelf 不经过任何中转服务器。密码保存在系统钥匙串中。单个文件不能超过 50 MB；MOBI/AZW 已不被亚马逊接收，请先转换为 EPUB。')}>
      <Row label={t('邮箱服务商')} hint={appPasswordHint(smtp.preset)}>
        <Select value={cfg.presets.some(p => p.id === smtp.preset) ? smtp.preset : 'custom'} onChange={pick}
          options={[...cfg.presets.map(p => [p.id, p.name]), ['custom', t('其他（手动填写）')]]} /></Row>
      <Row label={t('SMTP 服务器')}><span className="snd-hp">
        <input className="ctl-input mono" style={{ width: 200 }} placeholder="smtp.example.com" value={smtp.host} spellCheck={false} onChange={e => s('host')(e.target.value)} />
        <input className="ctl-input mono" style={{ width: 64 }} inputMode="numeric" value={smtp.port || ''} onChange={e => s('port')(parseInt(e.target.value.replace(/\D/g, '')) || 0)} />
      </span></Row>
      <Row label={t('加密方式')} hint={t('587 端口通常用 STARTTLS，465 端口用 SSL/TLS')}>
        <Seg small value={smtp.security === 'tls' ? 'tls' : 'starttls'} onChange={s('security')} options={[['starttls', 'STARTTLS'], ['tls', 'SSL/TLS']]} /></Row>
      <Row label={t('用户名')}><input className="ctl-input" style={{ width: 268 }} placeholder="you@example.com" value={smtp.username} autoComplete="off" spellCheck={false} onChange={e => s('username')(e.target.value)} /></Row>
      <Row label={t('发件地址')} hint={t('留空则使用用户名')}><input className="ctl-input" style={{ width: 268 }} placeholder={smtp.username || 'you@example.com'} value={smtp.from} autoComplete="off" spellCheck={false} onChange={e => s('from')(e.target.value)} /></Row>
      <Row label={t('密码')} hint={cfg.has_password ? t('已保存在系统钥匙串中；留空保持不变') : t('保存在系统钥匙串中')}>
        <span className="snd-hp">
          <input className="ctl-input" type="password" style={{ width: 200 }} value={pw} autoComplete="new-password" placeholder={cfg.has_password ? '••••••••' : ''} onChange={e => { setPw(e.target.value); setTest(null) }} />
          {cfg.has_password && <button className="btn" onClick={forget}>{t('删除')}</button>}
        </span></Row>
      <Row label={test ? (test.ok ? <Pill kind="ok">{t('连接成功')}</Pill> : <span className="snd-err">{test.msg}</span>) : ''}>
        <span className="snd-hp">
          <button className="btn" disabled={!!busy || !smtp.host || !smtp.username || (!pw && !cfg.has_password)} onClick={runTest}><Icon name="sync" />{busy === 'test' ? t('正在测试…') : t('测试连接')}</button>
          <button className="btn primary" disabled={!!busy || !dirty} onClick={save}>{busy === 'save' ? t('正在保存…') : t('保存')}</button>
        </span></Row>
    </Group>
  </>
}
