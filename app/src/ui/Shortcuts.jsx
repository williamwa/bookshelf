// ⌘/ shortcuts cheat-sheet (UI.md §5.4). Owned by W4.
import { useEffect, useRef, useState } from 'react'
import { closeOverlay } from '../store.js'
import { Icon, MOD, isMac } from './kit.jsx'
import './palette.css'

const M = isMac ? '⌘' : 'Ctrl'
const OPT = isMac ? '⌥' : 'Alt'
const SHIFT = isMac ? '⇧' : 'Shift'
// each key combo is an array of key caps; alternatives separated by '/'
const GROUPS = [
  { name: '全局', icon: 'keyboard', rows: [
    ['命令面板 / 搜索', [[M, 'K']]],
    ['命令模式', [[M, SHIFT, 'P']]],
    ['快捷键一览', [[M, '/']]],
    ['后退 / 前进', [[M, '['], '/', [M, ']']]],
    ['切换侧栏', [[M, OPT, 'S']]],
    ['切换检查器', [[M, OPT, 'I']]],
    ['导入书籍', [[M, 'O']]],
    ['设置', [[M, ',']]],
    ['撤销 / 重做', [[M, 'Z'], '/', [SHIFT, M, 'Z']]],
    ['关闭面板 / 弹窗', [['Esc']]],
  ] },
  { name: '书库', icon: 'lib', rows: [
    ['封面墙 / 列表', [[M, '1'], '/', [M, '2']]],
    ['移动选择', [['↑'], ['↓'], ['←'], ['→']]],
    ['扩展选择', [[SHIFT, '↑↓←→']]],
    ['全选', [[M, 'A']]],
    ['阅读', [['↵']]],
    ['打开书籍页', [[M, 'I']]],
    ['快速预览', [['空格']]],
    ['编辑当前字段', [['F2'], '/', [M, 'E']]],
    ['评分', [['1'], '–', ['5']]],
    ['标为读完', [[M, SHIFT, 'R']]],
    ['加入书单…', [[M, 'L']]],
    ['发送到默认设备', [[M, SHIFT, 'D']]],
    ['移到回收站', [[isMac ? '⌫' : 'Del']]],
    ['直接打字', [['a–z']], '过滤当前视图'],
  ] },
  { name: '阅读器', icon: 'book', rows: [
    ['翻页', [['←'], '/', ['→']]],
    ['目录', [['T']]],
    ['笔记面板', [['N']]],
    ['书内搜索', [[M, 'F']]],
    ['书签', [[M, 'D']]],
    ['用颜色高亮选区', [['1'], '–', ['5']]],
    ['退出全屏 / 返回书库', [['Esc']]],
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
  const groups = GROUPS.map(g => ({ ...g, rows: g.rows.filter(r => !ql || (r[0] + ' ' + (r[2] || '') + ' ' + g.name).toLowerCase().includes(ql)
    || JSON.stringify(r[1]).toLowerCase().includes(ql)) })).filter(g => g.rows.length)
  return <div className="overlay sc-ov" onMouseDown={e => { if (e.target === e.currentTarget) closeOverlay() }}>
    <div className="dialog shortcuts" role="dialog" aria-label="快捷键">
      <div className="hd">
        <Icon name="keyboard" />
        <h2>键盘快捷键</h2>
        <span className="sp" />
        <input ref={ref} placeholder="筛选…" value={q} onChange={e => setQ(e.target.value)} spellCheck={false}
          onKeyDown={e => { if (e.key === 'Escape') { e.preventDefault(); e.stopPropagation(); q ? setQ('') : closeOverlay() } }} />
        <button className="icon-btn" title="关闭 (Esc)" onClick={closeOverlay}><Icon name="x" /></button>
      </div>
      <div className="body">
        {groups.map(g => <section key={g.name}>
          <h4><Icon name={g.icon} size={13} />{g.name}</h4>
          {g.rows.map(([label, keys, note]) => <div className="k" key={label}>
            <span>{label}{note && <small style={{ color: 'var(--text-3)', marginLeft: 6 }}>{note}</small>}</span>
            <Combo keys={keys} />
          </div>)}
        </section>)}
        {!groups.length && <div className="muted" style={{ gridColumn: '1/-1', padding: 20, textAlign: 'center' }}>没有匹配 “{q}” 的快捷键</div>}
      </div>
      <div className="ft">单键快捷键只在没有输入焦点时生效 · 命令面板中每条命令旁也会显示快捷键 · 随时按 <kbd>{MOD}/</kbd> 打开本页</div>
    </div>
  </div>
}
