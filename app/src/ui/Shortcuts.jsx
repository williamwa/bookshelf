// ⌘/ shortcuts cheat-sheet (UI.md §5.4). Owned by W4.
import { useEffect, useRef, useState } from 'react'
import { closeOverlay } from '../store.js'
import { Icon, MOD, isMac } from './kit.jsx'
import { t } from '../i18n.js'
import './palette.css'

const M = isMac ? '⌘' : 'Ctrl'
const OPT = isMac ? '⌥' : 'Alt'
const SHIFT = isMac ? '⇧' : 'Shift'
// each key combo is an array of key caps; alternatives separated by '/'
const groupsDef = () => [
  { name: t('全局'), icon: 'keyboard', rows: [
    [t('命令面板 / 搜索'), [[M, 'K']]],
    [t('命令模式'), [[M, SHIFT, 'P']]],
    [t('快捷键一览'), [[M, '/']]],
    [t('后退 / 前进'), [[M, '['], '/', [M, ']']]],
    [t('切换侧栏'), [[M, OPT, 'S']]],
    [t('切换检查器'), [[M, OPT, 'I']]],
    [t('导入书籍'), [[M, 'O']]],
    [t('设置'), [[M, ',']]],
    [t('撤销 / 重做'), [[M, 'Z'], '/', [SHIFT, M, 'Z']]],
    [t('关闭面板 / 弹窗'), [['Esc']]],
  ] },
  { name: t('书库'), icon: 'lib', rows: [
    [t('封面墙 / 列表'), [[M, '1'], '/', [M, '2']]],
    [t('移动选择'), [['↑'], ['↓'], ['←'], ['→']]],
    [t('扩展选择'), [[SHIFT, '↑↓←→']]],
    [t('全选'), [[M, 'A']]],
    [t('阅读'), [['↵']]],
    [t('打开书籍页'), [[M, 'I']]],
    [t('快速预览'), [[t('空格')]]],
    [t('编辑元数据'), [['F2'], '/', [M, 'E']]],
    [t('保存 / 取消编辑'), [[M, 'S'], '/', ['Esc']]],
    [t('评分'), [['1'], '–', ['5']]],
    [t('标为读完'), [[M, SHIFT, 'R']]],
    [t('加入书单…'), [[M, 'L']]],
    [t('发送到默认设备'), [[M, SHIFT, 'D']]],
    [t('移到废纸篓'), [[isMac ? '⌫' : 'Del']]],
    [t('直接打字'), [['a–z']], t('过滤当前视图')],
  ] },
  { name: t('阅读器'), icon: 'book', rows: [
    [t('翻页'), [['←'], '/', ['→']]],
    [t('目录'), [['T']]],
    [t('笔记面板'), [['N']]],
    [t('书内搜索'), [[M, 'F']]],
    [t('书签'), [[M, 'D']]],
    [t('用颜色高亮选区'), [['1'], '–', ['5']]],
    [t('退出全屏 / 返回书库'), [['Esc']]],
  ] },
]

function Combo({ keys }) {
  return <span className="keys">{keys.map((k, i) => typeof k === 'string'
    ? <span key={i} style={{ color: 'var(--text-3)', padding: '0 2px' }}>{k}</span>
    : k.map((c, j) => <kbd key={i + '-' + j}>{c}</kbd>))}</span>
}

export function Shortcuts() {
  const [q, setQ] = useState('')
  const ref = useRef(null)
  useEffect(() => { ref.current?.focus() }, [])
  const ql = q.trim().toLowerCase()
  const groups = groupsDef().map(g => ({ ...g, rows: g.rows.filter(r => !ql || (r[0] + ' ' + (r[2] || '') + ' ' + g.name).toLowerCase().includes(ql)
    || JSON.stringify(r[1]).toLowerCase().includes(ql)) })).filter(g => g.rows.length)
  return <div className="overlay sc-ov" onMouseDown={e => { if (e.target === e.currentTarget) closeOverlay() }}>
    <div className="dialog shortcuts" role="dialog" aria-label={t('快捷键')}>
      <div className="hd">
        <Icon name="keyboard" />
        <h2>{t('键盘快捷键')}</h2>
        <span className="sp" />
        <input ref={ref} placeholder={t('筛选…')} value={q} onChange={e => setQ(e.target.value)} spellCheck={false}
          onKeyDown={e => { if (e.key === 'Escape') { e.preventDefault(); e.stopPropagation(); q ? setQ('') : closeOverlay() } }} />
        <button className="icon-btn" title={t('关闭 (Esc)')} onClick={closeOverlay}><Icon name="x" /></button>
      </div>
      <div className="body">
        {groups.map(g => <section key={g.name}>
          <h4><Icon name={g.icon} size={13} />{g.name}</h4>
          {g.rows.map(([label, keys, note]) => <div className="k" key={label}>
            <span>{label}{note && <small style={{ color: 'var(--text-3)', marginInlineStart: 6 }}>{note}</small>}</span>
            <Combo keys={keys} />
          </div>)}
        </section>)}
        {!groups.length && <div className="muted" style={{ gridColumn: '1/-1', padding: 20, textAlign: 'center' }}>{t('没有匹配 “{q}” 的快捷键', { q })}</div>}
      </div>
      <div className="ft">{t('单键快捷键只在没有输入焦点时生效 · 命令面板中每条命令旁也会显示快捷键')} · {t('随时按 {key} 打开本页').split('{key}')[0]}<kbd>{MOD}/</kbd>{t('随时按 {key} 打开本页').split('{key}')[1]}</div>
    </div>
  </div>
}
