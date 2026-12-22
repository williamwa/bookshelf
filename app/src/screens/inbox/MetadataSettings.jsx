// Settings › 元数据 (real, in the app): cleanup rules on import (per library, default on),
// online auto-fetch (default off), optional Google Books API key.
import { useEffect, useState } from 'react'
import { Icon, toast } from '../../ui/kit.jsx'
import { inboxSettingsGet, inboxSettingsSet, inboxScan } from '../../api.js'
import { t, tn } from '../../i18n.js'
import { Toggle, Row } from '../settings/controls.jsx'
import { errMsg } from '../../errors.js'

export function MetadataSettings({ H, Group }) {
  const [p, setP] = useState(null), [key, setKey] = useState(''), [busy, setBusy] = useState(false)
  useEffect(() => { inboxSettingsGet().then(r => { setP(r); setKey(r.google_key || '') }, e => toast(errMsg(e), { icon: 'x' })) }, [])
  const save = async patch => {
    try { await inboxSettingsSet(patch); setP(x => ({ ...x, ...patch })) } catch (e) { toast(errMsg(e), { icon: 'x' }) }
  }
  const scan = async () => {
    setBusy(true)
    try { toast(tn('检查完成：{n} 条建议', await inboxScan()), { icon: 'done' }) } catch (e) { toast(errMsg(e), { icon: 'x' }) } finally { setBusy(false) }
  }
  if (!p) return <H>{t('元数据')}</H>
  const noShelf = p.auto_rules == null
  return <>
    <H sub={t('整理规则只给建议，放进“待整理”，由你决定是否接受。')}>{t('元数据')}</H>
    <Group title={t('清理规则')} note={noShelf ? t('当前书库不是 Bookshelf 书库（只读），规则不会运行。') : t('文件名识别、大小写、作者姓名顺序、空白与标点、识别语言、疑似重复、损坏的文件。')}>
      <Row label={t('导入新书后自动检查')} hint={t('只针对当前书库')}><Toggle on={!!p.auto_rules} disabled={noShelf} onChange={v => save({ auto_rules: v })} /></Row>
      <Row label={t('检查整个书库')}><button className="btn" disabled={noShelf || busy} onClick={scan}><Icon name="sync" />{busy ? t('正在检查…') : t('立即检查')}</button></Row>
    </Group>
    <Group title={t('联网补全')} note={t('只发送 ISBN、书名和作者，不发送任何个人信息。手动补全：在书的右键菜单里选“联网补全元数据…”。锁定的字段永远不会被联网补全或清理规则修改。')}>
      <Row label={t('来源')} hint={t('先按 ISBN 查，再按书名和作者查')}><span className="muted">Open Library · Google Books</span></Row>
      <Row label={t('导入后自动按 ISBN 补全')} hint={t('默认关闭。开启后，新导入且带 ISBN 的书会把 ISBN 发给 Open Library（填了 Key 时也发给 Google Books）；结果放进“待整理”，只补空字段。')}>
        <Toggle on={p.auto_fetch} onChange={v => save({ auto_fetch: v })} /></Row>
      <Row label={t('Google Books API Key')} hint={t('可选。不填时使用公共额度，经常不够用。Key 只保存在本机。')}>
        <input className="ctl-input mono" type="password" style={{ width: 260 }} placeholder="AIza…" value={key} autoComplete="off" spellCheck={false}
          onChange={e => setKey(e.target.value)} onBlur={() => key !== (p.google_key || '') && save({ google_key: key })} />
      </Row>
    </Group>
  </>
}
