// Calibre → Bookshelf migration (F-202): pick a Calibre library → preview → job (import-progress events) → report.
// Target is the active Bookshelf library; from a Calibre library the panel first asks for one (new or existing).
// The Calibre library is only read; re-running updates changed books and skips unchanged ones.
import { useEffect, useState } from 'react'
import { closeOverlay, openOverlay, get, set, useStore } from '../../store.js'
import { Icon, toast } from '../../ui/kit.jsx'
import { shelfMigratePreview, shelfMigrateStart, shelfMigrateReport, shelfImportCancel, onImportProgress, onMigrateDone, pickCalibre } from '../../api.js'
import { createLib, switchLib } from '../../shell/libraries.js'
import { t, tn } from '../../i18n.js'
import './library.css'
import './migrate.css'
import { errMsg } from '../../errors.js'

const mb = n => n >= 1e9 ? (n / 1e9).toFixed(1) + ' GB' : (n / 1e6).toFixed(n < 1e7 ? 1 : 0) + ' MB'
const pct = x => (Math.floor(x * 100) / 100).toFixed(2) + '%'

/** Toast the end of a migration even when the panel was closed. */
function watchJob(job) {
  const un1 = onImportProgress(p => {
    if (p.job_id === job && p.state === 'running') set({ status: t('正在迁移 Calibre 书库 {done}/{total}…', { done: p.done, total: p.total }) })
  })
  const un2 = onMigrateDone(d => {
    if (d.job !== job) return
    un1(); un2(); set({ status: '' })
    if (!d.ok) { toast(t('迁移失败：{error}', { error: errMsg(d.error) }), { icon: 'x', ms: 8000 }); return }
    const r = d.report.report
    if (r.state === 'cancelled') toast(t('已暂停迁移，下次可以继续'), { ms: 6000 })
    else toast(t('迁移完成：新增 {n}，更新 {u}，字段覆盖率 {p}', { n: r.new, u: r.updated, p: pct(r.coverage.percent) }), { icon: 'done', ms: 8000 })
  })
}

export function MigratePanel({ source: initial, report }) {
  const lib = useStore(s => s.lib), libs = useStore(s => s.libs) || []
  const [source, setSource] = useState(initial || null)
  const [pv, setPv] = useState(null), [err, setErr] = useState(null), [busy, setBusy] = useState(false)
  const [job, setJob] = useState(null), [prog, setProg] = useState(null), [done, setDone] = useState(null)
  const [importDup, setImportDup] = useState(false)
  const writable = lib?.kind === 'bookshelf'

  useEffect(() => {
    if (!source || !writable) return
    let dead = false
    setBusy(true); setErr(null); setPv(null)
    shelfMigratePreview(source).then(r => { if (!dead) setPv(r) }).catch(e => { if (!dead) setErr(e) }).finally(() => { if (!dead) setBusy(false) })
    return () => { dead = true }
  }, [source, writable])
  useEffect(() => job == null ? undefined : onImportProgress(p => { if (p.job_id === job) setProg(p) }), [job])
  useEffect(() => job == null ? undefined : onMigrateDone(d => { if (d.job === job) setDone(d) }), [job])

  // opened from the activity centre (F-210): show that job's saved report
  useEffect(() => {
    if (report == null || !writable) return
    shelfMigrateReport(report).then(r => { if (r) setDone({ ok: true, report: r }) }).catch(e => toast(errMsg(e), { icon: 'x' }))
  }, [report, writable])
  const pick = async () => { const p = await pickCalibre(); if (p) setSource(p) }
  const start = async () => {
    try {
      const j = await shelfMigrateStart(source, importDup)
      setJob(j); setProg({ job_id: j, total: pv.new + pv.changed - (importDup ? 0 : pv.duplicates || 0), done: 0, imported: 0, duplicates: 0, failed: 0, current: '', state: 'running' })
      watchJob(j)
    } catch (e) { setErr(e) }
  }
  const lastReport = async () => {
    try { const r = await shelfMigrateReport(null); if (r) setDone({ ok: true, report: r }); else toast(t('这个书库还没有迁移记录')) }
    catch (e) { toast(errMsg(e), { icon: 'x' }) }
  }

  let body
  if (!writable) body = <PickTarget lib={lib} libs={libs} source={source || (lib?.kind === 'calibre' ? lib.path : null)} />
  else if (done) body = <Report d={done} />
  else if (job != null) body = <Progress p={prog} onCancel={() => shelfImportCancel(job)} />
  else if (!source) body = <>
    <div className="lib-imp-pick">
      <Icon name="lib" style={{ width: 28, height: 28, color: 'var(--accent)' }} />
      <div><b>{t('选择要迁移的 Calibre 书库')}</b><div className="muted">{t('书目、元数据、封面、格式、自定义列、保存的搜索、阅读位置和高亮都会迁移过来。Calibre 书库只读取，不会被改动。')}</div></div>
      <span className="sp" />
      <button className="btn primary" onClick={pick}><Icon name="folder" />{t('选择文件夹…')}</button>
    </div>
    <div className="lib-imp-body mig-list">
      {libs.filter(l => l.kind === 'calibre').map(l => <button key={l.id} className="btn" onClick={() => setSource(l.path)}><Icon name="lib" />{l.name}<span className="muted ell">{l.path}</span></button>)}
    </div>
    <footer><span className="sp" /><button className="btn" onClick={lastReport}>{t('上次的迁移报告')}</button><button className="btn" onClick={closeOverlay}>{t('取消')}</button></footer>
  </>
  else body = <PreviewView {...{ pv, err, busy, start, source, setSource, importDup, setImportDup }} />

  return <div className="overlay lib-imp-ov" onMouseDown={e => { if (e.target === e.currentTarget) closeOverlay() }}>
    <div className="dialog lib-imp mig" role="dialog" aria-label={t('从 Calibre 迁移')}>
      <header>
        <b>{t('从 Calibre 迁移')}</b>
        {writable && <span className="muted ell">→ {lib.name}</span>}
        <span className="sp" />
        <button className="icon-btn" title={t('关闭 (Esc)')} onClick={closeOverlay}><Icon name="x" /></button>
      </header>
      {body}
    </div>
  </div>
}

/** Active library is not a Bookshelf library: create one or switch, then come back with the same source. */
function PickTarget({ lib, libs, source }) {
  const shelves = libs.filter(l => l.kind === 'bookshelf')
  const reopen = () => { if (get().lib?.kind === 'bookshelf') openOverlay('migrate', { source }) }
  const create = async () => { const e = await createLib(); if (e) setTimeout(reopen, 50) }
  const go = async id => { await switchLib(id); setTimeout(reopen, 50) }
  return <div className="lib-imp-ro">
    <Icon name="lib" style={{ width: 32, height: 32, color: 'var(--accent)' }} />
    <b>{t('迁移到哪个 Bookshelf 书库？')}</b>
    <p className="muted">{t('Calibre 书库会被完整复制到一个 Bookshelf 书库（书和文件都复制过去，原书库保持不动）。可以新建一个，也可以合并进已有的书库；以后再运行迁移只会更新有变化的书。')}</p>
    {source && <p className="muted sm ell">{t('来源：{path}', { path: source })}</p>}
    <div className="acts">
      <button className="btn primary" onClick={create}><Icon name="plus" />{t('新建 Bookshelf 书库…')}</button>
      {shelves.map(l => <button key={l.id} className="btn" onClick={() => go(l.id)}>{t('迁移到「{name}」', { name: l.name })}</button>)}
      <button className="btn" onClick={closeOverlay}>{t('取消')}</button>
    </div>
  </div>
}

function Stat({ label, n, warn }) {
  return <div className={'mig-stat' + (warn && n ? ' warn' : '')}><b>{Number(n || 0).toLocaleString()}</b><span>{label}</span></div>
}

function PreviewView({ pv, err, busy, start, source, setSource, importDup, setImportDup }) {
  if (err) return <>
    <div className="lib-imp-body pad err">{errMsg(err)}</div>
    <footer><span className="sp" /><button className="btn" onClick={() => setSource(null)}>{t('换一个书库')}</button></footer>
  </>
  if (busy || !pv) return <div className="lib-imp-body pad muted">{t('正在读取 Calibre 书库（只读）…')}</div>
  const dups = pv.duplicates || 0
  const work = pv.new + pv.changed - (importDup ? 0 : dups)
  const short = pv.free_bytes != null && pv.bytes > pv.free_bytes
  const composite = pv.custom_columns.filter(c => !c.field).length
  const sd = pv.self_duplicates || []
  return <>
    <div className="lib-imp-sum"><span className="muted ell" title={source}>{source}</span></div>
    <div className="lib-imp-body pad">
      <div className="mig-stats">
        <Stat label={t('Calibre 中的书')} n={pv.books} />
        <Stat label={t('新书')} n={pv.new - dups} />
        <Stat label={t('已在书库中（跳过）')} n={dups} warn />
        <Stat label={t('有更新')} n={pv.changed} />
        <Stat label={t('未变化（跳过）')} n={pv.unchanged} />
        <Stat label={t('在 Bookshelf 改过（保留）')} n={pv.conflicts} warn />
        <Stat label={t('已从 Calibre 删除（不删除）')} n={pv.deleted.length} warn />
      </div>
      <ul className="mig-notes">
        <li>{t('{n} 个文件，{size}', { n: pv.formats.toLocaleString(), size: mb(pv.bytes) })}{pv.clone_supported ? t('（同一磁盘上用写时复制，几乎不占额外空间）') : ''}</li>
        {pv.missing_files > 0 && <li className="warn">{t('{n} 个文件在磁盘上找不到，会记入报告', { n: pv.missing_files })}</li>}
        <li>{t('自定义列 {n} 个', { n: pv.custom_columns.length })}{composite ? t('（其中 {n} 个组合列不迁移）', { n: composite }) : ''}</li>
        <li>{t('保存的搜索 {s} 个、虚拟书库 {v} 个 → 智能书架', { s: pv.saved_searches, v: pv.virtual_libraries })}</li>
        <li>{t('Calibre 阅读器的高亮、书签和阅读位置 {n} 条', { n: pv.annotations })}</li>
        {pv.access && pv.access !== 'direct' && <li className="muted">{t('Calibre 正在使用这个书库，将读取它的快照')}</li>}
        {dups > 0 && <li>{t('{n} 本新书已在这个书库里（uuid、ISBN 或书名 + 作者相同），默认不导入，报告里会列出对应的书', { n: dups.toLocaleString() })}
          <label className="mig-dup"><input type="checkbox" checked={importDup} onChange={e => setImportDup(e.target.checked)} />{t('仍然导入重复的书')}</label></li>}
        {sd.length > 0 && <li>{t('{n} 组共 {books} 条 Calibre 记录看起来是同一本书（ISBN 或书名 + 作者相同）：都会照常导入，不会合并，报告里会列出', { n: sd.length.toLocaleString(), books: selfBooks(sd).toLocaleString() })}</li>}
      </ul>
      {sd.length > 0 && <><h4>{t('Calibre 书库内疑似重复的书')}</h4><SelfDups groups={sd} /></>}
    </div>
    <footer>
      {short && <span className="err">{t('磁盘空间不足：需要 {need}，可用 {free}', { need: mb(pv.bytes), free: mb(pv.free_bytes) })}</span>}
      <span className="muted sm">{t('Calibre 书库只读取，不会被改动；中断后可以继续。')}</span>
      <span className="sp" />
      <button className="btn" onClick={closeOverlay}>{t('取消')}</button>
      <button className="btn primary" disabled={short || (!work && !pv.deleted.length && !pv.annotations)} onClick={start}>{work ? t('迁移 {n} 本', { n: work }) : t('检查并生成报告')}</button>
    </footer>
  </>
}

function Progress({ p, onCancel }) {
  if (!p) return null
  const pc = p.total ? Math.round(p.done / p.total * 100) : 0
  const running = p.state === 'running'
  return <>
    <div className="lib-imp-prog">
      <div className="bar"><i style={{ width: pc + '%' }} /></div>
      <div className="row">
        <b>{running ? t('正在迁移 {done}/{total}', { done: p.done, total: p.total }) : p.state === 'cancelled' ? t('已暂停') : p.state === 'failed' ? t('迁移失败') : t('正在核对字段并生成报告…')}</b>
        <span className="sp" /><span className="muted">{t('已迁移 {n} · 失败 {f}', { n: p.imported, f: p.failed })}</span>
      </div>
      {running && p.current && <div className="muted ell sm">{p.current}</div>}
      {p.state === 'failed' && <div className="err">{p.current}</div>}
    </div>
    <div className="lib-imp-body" />
    <footer>
      <span className="muted sm">{running ? t('可以关闭这个窗口，迁移会在后台继续；中断后再次迁移同一个书库会接着做。') : ''}</span>
      <span className="sp" />
      {running && <button className="btn" onClick={onCancel}>{t('暂停')}</button>}
      <button className="btn primary" onClick={closeOverlay}>{running ? t('后台继续') : t('关闭')}</button>
    </footer>
  </>
}

const dupWhy = w => ({ uuid: t('uuid 相同'), isbn: t('ISBN 相同'), title_authors: t('书名和作者相同') }[w] || w)
const selfWhy = g => (g.why || []).map(dupWhy).join(' / ')
const selfBooks = groups => groups.reduce((n, g) => n + g.books.length, 0)

/** Probable duplicates within the Calibre library (all imported, listed for review). */
function SelfDups({ groups }) {
  return <ul className="mig-notes">
    {groups.slice(0, 50).map((g, k) => <li key={k}>
      {g.books.map((b, i) => <span key={b.calibre_id}>{i ? ' · ' : ''}<b>《{b.title}》</b> <span className="muted">{b.authors.join(', ')} #{b.calibre_id}{b.formats.length ? ' ' + b.formats.join(', ') : ''}</span></span>)}
      <span className="muted"> — {selfWhy(g)}</span>
    </li>)}
    {groups.length > 50 && <li className="muted">{tn('另有 {n} 项', groups.length - 50)}</li>}
  </ul>
}

/** The full text report in the UI language (same content as the English one Rust saves in .bookshelf/reports). */
function fullReport(r) {
  const c = r.coverage, L = []
  const cols = r.custom_columns || [], a = r.annotations
  L.push(t('Calibre → Bookshelf 迁移报告'))
  L.push(t('来源：{path}（{access}）', { path: r.source, access: r.access }))
  L.push(t('目标：{path}', { path: r.target }))
  L.push(t('状态：{state}', { state: r.state }))
  L.push(t('书：来源 {total} 本；新增 {new}，更新 {updated}，未变 {unchanged}，冲突未覆盖 {conflicts}，失败 {failed}；Calibre 中已删除 {deleted}（未删除）',
    { total: r.books_in_source, new: r.new, updated: r.updated, unchanged: r.unchanged, conflicts: r.conflicts, failed: r.failed, deleted: r.deleted_in_source.length }))
  L.push(t('文件：{files} 个，{size}；封面 {covers}', { files: r.files, size: mb(r.bytes), covers: r.covers }))
  L.push(t('字段覆盖率：{p}（{m}/{c} 项一致，{books} 本已迁移）', { p: pct(c.percent), m: c.matched, c: c.checked, books: c.books_migrated }))
  for (const [f, v] of Object.entries(c.fields || {}))
    L.push(`  ${f.padEnd(24)} ${t('来源 {a} · 目标 {b} · 一致 {m}/{c}', { a: v.in_source, b: v.in_target, m: v.matched, c: v.checked })}  ${pct(v.checked ? v.matched * 100 / v.checked : 100)}`)
  if (c.missing_source_files > 0) L.push(t('来源中缺失的文件：{count}', { count: c.missing_source_files }))
  L.push(t('自定义列：{m}/{c} 已迁移', { m: cols.filter(x => x.status === 'migrated').length, c: cols.length }))
  for (const x of cols.filter(x => x.status !== 'migrated')) L.push('  ' + t('跳过 #{label}（{name}，{type}）：{reason}', { label: x.label, name: x.name, type: x.datatype, reason: x.reason || '' }))
  L.push(t('智能书架：{count} 个（保存的搜索 / 虚拟书库）', { count: r.shelves.length }))
  L.push(t('阅读数据：高亮 {h}，书签 {b}，阅读位置 {p}，无法映射 {s}', { h: a.highlights, b: a.bookmarks, p: a.positions, s: a.skipped }))
  if (a.unlocated) L.push('  ' + t('导入的标注 {n} 条：{l} 条有位置，{u} 条没有位置（只在笔记和导出中出现，无法跳转）', { n: a.imported, l: a.located, u: a.unlocated }))
  const dupl = r.duplicates || []
  if (dupl.length) { L.push(t('已在书库中，未导入（{count}）：', { count: dupl.length })); for (const x of dupl.slice(0, 50)) L.push(`  #${x.calibre_id} ${x.title} = ${t('书 {id}《{title}》（{why}）', { id: x.book_id, title: x.book_title, why: dupWhy(x.why) })}`) }
  const sd = r.self_duplicates || []
  L.push(t('Calibre 书库内疑似重复：{groups} 组，{books} 本（都已导入）', { groups: sd.length, books: selfBooks(sd) }))
  for (const g of sd.slice(0, 50)) L.push(`  ${selfWhy(g)}: ${g.books.map(b => `#${b.calibre_id} ${b.title} [${b.formats.join(', ')}]`).join('; ')}`)
  if (r.skipped.length) { L.push(t('跳过的项目（{count}）：', { count: r.skipped.length })); for (const k of r.skipped.slice(0, 50)) L.push(`  ${k.what}: ${errMsg(k.reason)}`) }
  if (r.warnings.length) { L.push(t('警告（{count}）：', { count: r.warnings.length })); for (const w of r.warnings.slice(0, 50)) L.push('  ' + errMsg(w)) }
  if (c.mismatches.length) {
    L.push(t('不一致样例（共 {count}）：', { count: c.mismatch_count }))
    for (const m of c.mismatches.slice(0, 20)) L.push(`  #${m.calibre_id} ${m.title}: ${m.field} ${t('来源={a} 目标={b}', { a: m.source, b: m.target })}`)
  }
  return L.join('\n')
}

function Report({ d }) {
  const [raw, setRaw] = useState(false)
  if (!d.ok) return <>
    <div className="lib-imp-body pad err">{t('迁移失败：{error}', { error: errMsg(d.error) })}</div>
    <footer><span className="sp" /><button className="btn primary" onClick={closeOverlay}>{t('关闭')}</button></footer>
  </>
  const { report: r, merged } = d.report
  const c = r.coverage
  return <>
    <div className="lib-imp-sum">
      <b className={'mig-cov' + (c.percent < 99 ? ' bad' : '')}>{t('字段覆盖率 {p}', { p: pct(c.percent) })}</b>
      <span className="muted">{t('核对 {m}/{n} 个字段值', { m: c.matched.toLocaleString(), n: c.checked.toLocaleString() })}</span>
      <span className="sp" />
      <button className="btn sm" onClick={() => setRaw(x => !x)}>{raw ? t('概览') : t('完整报告')}</button>
    </div>
    <div className="lib-imp-body pad">
      {raw ? <pre className="mig-raw">{fullReport(r)}</pre> : <>
        <div className="mig-stats">
          <Stat label={t('新增')} n={r.new} />
          <Stat label={t('更新')} n={r.updated} />
          <Stat label={t('未变化')} n={r.unchanged} />
          <Stat label={t('已在书库中（跳过）')} n={(r.duplicates || []).length} warn />
          <Stat label={t('冲突（保留 Bookshelf 的修改）')} n={r.conflicts} warn />
          <Stat label={t('失败')} n={r.failed} warn />
          <Stat label={t('已从 Calibre 删除（未删除）')} n={r.deleted_in_source.length} warn />
        </div>
        <ul className="mig-notes">
          <li>{t('文件 {n} 个，封面 {c} 张', { n: r.files, c: r.covers })}</li>
          <li>{t('自定义列 {n} 个，智能书架 {s} 个', { n: r.custom_columns.filter(x => x.field).length, s: r.shelves.length })}</li>
          <li>{t('高亮 {h}、书签 {b}、阅读位置 {p}', { h: r.annotations.highlights, b: r.annotations.bookmarks, p: r.annotations.positions })}
            {merged && (merged.annotations + merged.positions + merged.carried) ? t('（本次写入阅读数据 {n} 条）', { n: merged.annotations + merged.positions + merged.carried }) : ''}</li>
          {r.annotations.unlocated > 0 && <li>{t('导入的标注 {n} 条：{l} 条有位置，{u} 条没有位置（只在笔记和导出中出现，无法跳转）', { n: r.annotations.imported, l: r.annotations.located, u: r.annotations.unlocated })}</li>}
        </ul>
        {r.duplicates?.length > 0 && <><h4>{t('已在书库中，未导入')}</h4><ul className="mig-notes">{r.duplicates.slice(0, 50).map((x, k) => <li key={k}><b>{x.title}</b> <span className="muted">= 《{x.book_title}》 · {dupWhy(x.why)}</span></li>)}
          {r.duplicates.length > 50 && <li className="muted">{tn('另有 {n} 项', r.duplicates.length - 50)}</li>}</ul></>}
        {r.self_duplicates?.length > 0 && <><h4>{t('Calibre 书库内疑似重复的书')}</h4>
          <p className="muted sm">{t('{n} 组共 {books} 条 Calibre 记录看起来是同一本书，都已导入、没有合并；需要的话可以在书库里合并', { n: r.self_duplicates.length.toLocaleString(), books: selfBooks(r.self_duplicates).toLocaleString() })}</p>
          <SelfDups groups={r.self_duplicates} /></>}
        {r.skipped.length > 0 && <><h4>{t('跳过的项目')}</h4><ul className="mig-notes">{r.skipped.slice(0, 50).map((s, k) => <li key={k}><b>{s.what}</b> <span className="muted">{errMsg(s.reason)}</span></li>)}</ul></>}
        {r.warnings.length > 0 && <><h4>{t('警告')}</h4><ul className="mig-notes warn">{r.warnings.slice(0, 50).map((w, k) => <li key={k}>{errMsg(w)}</li>)}</ul></>}
        {c.mismatches.length > 0 && <><h4>{t('不一致的字段')}</h4><ul className="mig-notes">{c.mismatches.slice(0, 30).map((m, k) => <li key={k}>《{m.title}》 {m.field}: <span className="muted">{m.source} → {m.target}</span></li>)}</ul></>}
      </>}
    </div>
    <footer>
      <span className="muted sm ell">{t('报告已保存在书库的 .bookshelf/reports 文件夹')}</span>
      <span className="sp" />
      <button className="btn primary" onClick={closeOverlay}>{t('完成')}</button>
    </footer>
  </>
}
