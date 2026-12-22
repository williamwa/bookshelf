// 书库体检 (F-212): Settings › 书库 › 维护. Examine the active Bookshelf library, tick fixes, apply them
// (each one logged in .bookshelf/reports/), or rebuild library.db from the books' metadata.opf.
import { useState } from 'react'
import { toast } from '../../ui/kit.jsx'
import { shelfDoctor, shelfDoctorFix, shelfRebuildDb, askConfirm } from '../../api.js'
import { t, tn } from '../../i18n.js'
import { Row } from './controls.jsx'
import { errMsg } from '../../errors.js'

const KEY = 'bs-doctor-last'

// Functions so labels are translated at render time.
const KIND = () => ({
  db_unreadable: t('数据库无法读取'), schema_newer: t('数据库来自更新版本的应用'), schema_older: t('数据库待升级（打开时自动完成）'),
  missing_table: t('数据库缺少表'), dangling_rows: t('无效的关联记录'), missing_dir: t('书的文件夹不见了'), missing_file: t('书的文件不见了'),
  size_mismatch: t('文件大小与记录不符'), hash_mismatch: t('文件内容与记录不符'), orphan_dir: t('书库不认识的文件夹'), orphan_file: t('书库不认识的文件'),
  partial_file: t('未完成的临时文件'), stray_marker: t('残留的导入标记'), broken_cover: t('封面损坏'), leftover_staging: t('中断操作留下的临时文件'),
  trash_missing: t('废纸篓中的书文件夹不见了'), trash_orphan: t('废纸篓中不认识的文件夹'), purged_leftover: t('已永久删除的书仍有文件夹'),
})
const FIX = () => ({
  relink: t('重新关联'), forget: t('移除记录'), drop_file: t('移除该文件的记录'), accept: t('以磁盘上的文件为准'), adopt: t('收回书库'),
  quarantine: t('移到 .bookshelf/orphans'), delete: t('删除临时文件'), drop_cover: t('移除封面'), drop_rows: t('删除无效记录'), create: t('重建'),
  restore: t('从 metadata.opf 重建数据库'),
})
// Fixes ticked by default: all but the ones that drop a book record.
const ASK = new Set(['forget', 'restore'])

export function DoctorRows() {
  const [last, setLast] = useState(() => { try { return JSON.parse(localStorage.getItem(KEY)) } catch { return null } })
  const [rep, setRep] = useState(null)
  const [busy, setBusy] = useState('')
  const [sel, setSel] = useState(() => new Set())
  const kinds = KIND(), fixes = FIX()

  const run = async deep => {
    setBusy(deep ? 'deep' : 'quick')
    try {
      const r = await shelfDoctor(deep)
      setRep(r)
      setSel(new Set(r.issues.filter(i => i.fix && !ASK.has(i.fix)).map(i => i.id)))
      const l = { at: Date.now(), n: r.issues.filter(i => i.severity !== 'info').length, all: r.issues.length, deep }
      localStorage.setItem(KEY, JSON.stringify(l)); setLast(l)
    } catch (e) { toast(errMsg(e), { icon: 'x', ms: 6000 }) }
    setBusy('')
  }
  const fix = async () => {
    setBusy('fix')
    try {
      const r = await shelfDoctorFix([...sel], !!rep?.deep)
      toast(r.failed ? t('已修复 {n} 项，{m} 项失败', { n: r.fixed, m: r.failed }) : tn('已修复 {n} 项', r.fixed), { icon: r.failed ? 'x' : 'done', ms: 5000 })
    } catch (e) { toast(errMsg(e), { icon: 'x', ms: 6000 }) }
    setBusy('')
    run(!!rep?.deep)
  }
  const rebuild = async () => {
    if (!await askConfirm(t('从每本书文件夹里的 metadata.opf 重建书库数据库？现有数据库会移到 .bookshelf/backup/ 保留。书架和自定义字段会尽量从旧数据库复制。'), { ok: t('重建') })) return
    setBusy('rebuild')
    try {
      const r = await shelfRebuildDb()
      toast(t('已重建：{n} 本书，废纸篓 {m} 本', { n: r.books, m: r.trashed }), { icon: 'done', ms: 6000 })
      setRep(null)
    } catch (e) { toast(errMsg(e), { icon: 'x', ms: 8000 }) }
    setBusy('')
  }
  const toggle = id => setSel(s => { const n = new Set(s); n.has(id) ? n.delete(id) : n.add(id); return n })

  const hint = busy === 'quick' || busy === 'deep' ? t('正在体检…')
    : last ? t('上次体检：{when} · {result}', { when: new Date(last.at).toLocaleString(), result: last.all ? tn('{n} 个问题', last.all) : t('无问题') })
    : t('检查文件、封面、数据库与废纸篓是否一致')
  const fixable = rep?.issues.filter(i => i.fix && i.fix !== 'restore') || []
  return <>
    <Row label={t('维护')} hint={hint}>
      <button className="btn" disabled={!!busy} onClick={() => run(false)}>{t('立即体检')}</button>
      <button className="btn" disabled={!!busy} title={t('同时校验每个文件的 SHA-256，书多时较慢')} onClick={() => run(true)}>{t('深度体检')}</button>
    </Row>
    {rep && <div className="st-doc">
      <div className="st-doc-head">
        <span>{rep.issues.length ? tn('{n} 个问题', rep.issues.length) : t('无问题')} · {t('{n} 本书，{m} 个文件', { n: rep.books, m: rep.files })} · {Math.round(rep.ms)} ms</span>
        {fixable.length > 0 && <button className="btn primary" disabled={!!busy || !sel.size} onClick={fix}>{t('修复所选（{n}）', { n: sel.size })}</button>}
      </div>
      {rep.issues.map(i => <label key={i.id} className={'st-doc-row ' + i.severity}>
        <input type="checkbox" disabled={!i.fix || i.fix === 'restore'} checked={sel.has(i.id)} onChange={() => toggle(i.id)} />
        <span className="dot" />
        <span className="b">
          <b>{kinds[i.kind] || i.kind}{i.title ? ` 《${i.title}》` : ''}</b>
          <small className="mono">{i.path}{i.detail && i.fix !== 'relink' ? ` · ${errMsg(i.detail)}` : ''}</small>
        </span>
        {i.fix && <span className="fx">{fixes[i.fix] || i.fix}{i.fix === 'relink' && i.detail ? ` → ${i.detail}` : ''}</span>}
      </label>)}
      <div className="st-doc-foot">{t('修复不会删除你的文件：不认识的文件和文件夹移到 .bookshelf/orphans/，每次修复记录在 .bookshelf/reports/。')}</div>
    </div>}
    <Row label={t('重建数据库')} hint={t('数据库损坏或丢失时，从每本书的 metadata.opf 重建。旧数据库保留在 .bookshelf/backup/。')}>
      <button className="btn" disabled={!!busy} onClick={rebuild}>{busy === 'rebuild' ? t('正在重建…') : t('重建…')}</button>
    </Row>
  </>
}
