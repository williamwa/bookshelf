// Trash (废纸篓) of a Shelfmere library: list deleted books, restore, empty (F-203).
import { useEffect, useState } from 'react'
import { shelfTrashList, shelfTrashEmpty, askConfirm, onLibraryChanged } from '../../api.js'
import { useStore, set } from '../../store.js'
import { Icon, toast } from '../../ui/kit.jsx'
import { fmtSize, ago } from './parts.jsx'
import { canEdit, readOnlyReason, restoreBooks, fail, refreshHistory } from './edit.js'
import { t, tn, fmtNum } from '../../i18n.js'
import './edit.css'

const when = ms => { if (!ms) return ''; const iso = new Date(ms).toISOString(); return ago(iso) || iso.slice(0, 10) }

export function TrashView() {
  const lib = useStore(s => s.lib)
  const [list, setList] = useState(null)
  const [sel, setSel] = useState(() => new Set())
  const [busy, setBusy] = useState(false)
  const ok = canEdit()
  const load = () => shelfTrashList().then(l => { setList(l || []); setSel(s => new Set([...s].filter(id => (l || []).some(x => x.id === id)))) }, () => setList([]))
  useEffect(() => { set({ selection: [] }); if (ok) { load(); return onLibraryChanged(load) } }, [lib?.id]) // eslint-disable-line react-hooks/exhaustive-deps

  if (!ok) return <div className="lib ed-trash"><div className="ed-trash-head"><h1>{t('废纸篓')}</h1></div><p className="muted">{readOnlyReason()}</p></div>

  const restore = async ids => { setBusy(true); if (await restoreBooks(ids)) setSel(new Set()); setBusy(false) }
  const empty = async () => {
    const n = list?.length || 0
    if (!n) return
    const size = list.reduce((a, x) => a + (x.size || 0), 0)
    if (!await askConfirm(tn('永久删除废纸篓中的 {n} 本书（{size}）？此操作不能撤销。', n, { size: fmtSize(size) }), { ok: t('清空废纸篓'), warning: true })) return
    setBusy(true)
    try { const k = await shelfTrashEmpty(); refreshHistory(); toast(tn('已永久删除 {n} 本书', k), { icon: 'trash' }) } catch (e) { fail(e, t('清空废纸篓')) }
    setBusy(false); load()
  }
  const toggle = id => setSel(s => { const n = new Set(s); n.has(id) ? n.delete(id) : n.add(id); return n })
  const total = (list || []).reduce((a, x) => a + (x.size || 0), 0)

  return <div className="lib ed-trash">
    <div className="ed-trash-head">
      <h1>{t('废纸篓')}</h1>
      <span className="muted">{list == null ? '…' : list.length ? t('{n} 本 · {size}', { n: fmtNum(list.length), size: fmtSize(total) }) : ''}</span>
      <span style={{ flex: 1 }} />
      {sel.size > 0 && <button className="btn" disabled={busy} onClick={() => restore([...sel])}>{tn('恢复所选（{n}）', sel.size)}</button>}
      <button className="btn" disabled={busy || !list?.length} onClick={() => restore(list.map(x => x.id))}>{t('全部恢复')}</button>
      <button className="btn" disabled={busy || !list?.length} onClick={empty}><Icon name="trash" />{t('清空废纸篓…')}</button>
    </div>
    <p className="muted sm">{t('移到废纸篓的书仍在磁盘上，可随时恢复或撤销；清空后才会真正删除文件。')}</p>
    {list == null ? <p className="muted"><span className="spin" />{t('正在读取…')}</p>
      : !list.length ? <div className="ed-empty"><Icon name="trash" size={28} /><p>{t('废纸篓是空的')}</p></div>
      : <table className="ed-tt"><thead><tr><th /><th>{t('书名')}</th><th>{t('作者')}</th><th>{t('格式')}</th><th>{t('大小')}</th><th>{t('删除于')}</th><th /></tr></thead>
        <tbody>{list.map(x => <tr key={x.id} className={sel.has(x.id) ? 'on' : ''} onClick={() => toggle(x.id)}>
          <td><input type="checkbox" checked={sel.has(x.id)} onChange={() => toggle(x.id)} onClick={e => e.stopPropagation()} aria-label={t('选择')} /></td>
          <td className="ttl">{x.title}</td>
          <td className="muted">{(x.authors || []).join(' & ')}</td>
          <td>{(x.formats || []).map(f => <span key={f} className="fmt">{f}</span>)}</td>
          <td className="muted">{fmtSize(x.size)}</td>
          <td className="muted" title={x.deleted_at ? new Date(x.deleted_at).toLocaleString() : ''}>{when(x.deleted_at)}</td>
          <td><button className="btn ghost" disabled={busy} onClick={e => { e.stopPropagation(); restore([x.id]) }}>{t('恢复')}</button></td>
        </tr>)}</tbody></table>}
  </div>
}
