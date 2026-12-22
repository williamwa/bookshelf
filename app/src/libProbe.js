// Bench mode `library` (M2 slice 1): the Bookshelf library end to end in the real app.
// phase 'import' (BS_LIB = a plain folder): import is refused there → shelf_create + library_switch →
//   preview → import job (progress events) → wall/detail/cover → edit + undo/redo → trash/restore →
//   re-preview says "all duplicates" → optional big import (params.big) for throughput.
// phase 'verify' (fresh process, BS_LIB = the new library): books, history and reading data persisted.
// phase 'migrate' (BS_LIB = a synthetic Calibre library): Calibre → Bookshelf migration (F-202).
import { invoke, convertFileSrc } from '@tauri-apps/api/core'
import { listen } from '@tauri-apps/api/event'

const ms = () => performance.now()
const sleep = n => new Promise(r => setTimeout(r, n))

async function windowTotal(expect, timeout = 20000) {
  const t0 = ms()
  let w
  while (ms() - t0 < timeout) {
    w = await invoke('lib_window', { sort: 'added', query: '', offset: 0, limit: 50 })
    if (expect == null || w.total === expect) return w
    await sleep(100)
  }
  return w
}

// run one import job, resolve with its final progress event
async function importJob(paths, skip) {
  let jobId = null, last = null, events = 0, done
  const fin = new Promise(r => { done = r })
  const un = await listen('import-progress', ev => {
    const p = ev.payload
    if (jobId != null && p.job_id !== jobId) return
    events++
    last = p
    if (p.state && p.state !== 'running') done(p)
  })
  const t0 = ms()
  jobId = await invoke('shelf_import_start', { paths, skip })
  const end = await Promise.race([fin, sleep(600000).then(() => ({ state: 'timeout', ...last }))])
  un()
  return { job: jobId, ms: +(ms() - t0).toFixed(1), events, ...end }
}

export async function runLibProbe(cfg) {
  const p = cfg.params || {}
  const checks = []
  const ok = (name, cond, info) => checks.push({ name, ok: !!cond, ...(info === undefined ? {} : { info }) })
  const R = { bench: 'library', phase: p.phase, checks }

  if (p.phase === 'import') {
    // 1. the active library is a plain folder: import must be refused, not written there
    let err = null
    try { await invoke('shelf_import_preview', { paths: [p.src] }) } catch (e) { err = String(e) }
    ok('refuses import into folder library', err && err.startsWith('NOT_BOOKSHELF:'), err)

    // 2. create + switch
    const e = await invoke('shelf_create', { path: p.newlib })
    ok('created kind bookshelf', e.kind === 'bookshelf', e)
    await invoke('library_switch', { id: e.id })
    const w0 = await windowTotal(0)
    ok('new library empty', w0.total === 0, w0.total)
    const st0 = await invoke('shelf_status')
    ok('status writable', st0.writable && st0.kind === 'bookshelf', st0)

    // 3. preview
    let t0 = ms()
    const pv = await invoke('shelf_import_preview', { paths: [p.src] })
    R.preview = { ms: +(ms() - t0).toFixed(1), rust_ms: pv.elapsed_ms, new: pv.new_count, dup: pv.duplicate_count, err: pv.error_count, skipped: pv.skipped_count, clone: pv.clone_supported, bytes_new: pv.bytes_new }
    ok('preview finds books', pv.new_count > 0, R.preview)

    // 4. import, skipping the first new item (user un-ticked it)
    const skipIdx = pv.items.find(i => i.status === 'new')?.idx
    const imp = await importJob([p.src], skipIdx == null ? [] : [skipIdx])
    R.import = imp
    const expect = pv.new_count - (skipIdx == null ? 0 : 1)
    ok('import done', imp.state === 'done', imp.state)
    ok('imported = new - skipped', imp.imported === expect, { imported: imp.imported, expect })
    ok('progress events', imp.events >= 1, imp.events)

    // 5. wall, detail, cover
    const w = await windowTotal(expect)
    ok('wall shows imported books', w.total === expect, w.total)
    const row = w.rows.find(r => r.cover) || w.rows[0]
    const d = await invoke('book_detail', { id: row.id })
    ok('book_detail has a format path', (d.formats || []).length > 0, d.formats)
    if (row.cover) {
      const res = await fetch(`${convertFileSrc(String(row.id), 'cover')}?v=${row.v}&l=probe`)
      const b = await res.blob()
      ok('cover served', res.ok && b.size > 500, { status: res.status, bytes: b.size })
    }
    const sb = await invoke('shelf_book', { id: row.id })
    ok('shelf_book has sha256', sb.files?.every(f => /^[0-9a-f]{64}$/.test(f.sha256)), sb.files?.map(f => f.format))

    // 6. edit → search finds the new title → undo → redo
    const title0 = sb.title
    t0 = ms()
    await invoke('shelf_update', { id: row.id, fields: { title: 'Probe Title Zyx' } })
    R.update_ms = +(ms() - t0).toFixed(1)
    const q = await invoke('lib_window', { sort: 'added', query: 'Zyx', offset: 0, limit: 5 })
    ok('edited title searchable', q.total === 1 && q.rows[0].id === row.id, q.total)
    const u = await invoke('shelf_undo')
    ok('undo restores title', u && (await invoke('shelf_book', { id: row.id })).title === title0, u)
    await invoke('shelf_redo')
    ok('redo re-applies', (await invoke('shelf_book', { id: row.id })).title === 'Probe Title Zyx')
    await invoke('shelf_undo')

    // 7. trash → wall shrinks → restore
    await invoke('shelf_trash', { ids: [row.id] })
    const tl = await invoke('shelf_trash_list')
    ok('trash list', tl.length === 1, tl.length)
    ok('trashed book hidden', (await windowTotal(expect - 1, 5000)).total === expect - 1)
    await invoke('shelf_restore', { ids: [row.id] })
    ok('restored', (await windowTotal(expect, 5000)).total === expect)

    // 7b. F-203: a batch edit is one undo step; inspector save with a new cover file, undone
    const ids3 = w.rows.slice(0, 3).map(r => r.id)
    const book = id => invoke('shelf_book', { id })
    const before = await Promise.all(ids3.map(book))
    t0 = ms()
    const g = await invoke('shelf_batch', { ids: ids3, edit: { set: { publisher: 'Probe Pub' }, add_tags: ['probe-tag'], remove_tags: [], series: { name: 'Probe Series', start: 1, step: 1 } } })
    R.batch_ms = +(ms() - t0).toFixed(1)
    const after = await Promise.all(ids3.map(book))
    ok('batch applied', g != null && after.every((b, k) => b.publisher === 'Probe Pub' && b.tags.includes('probe-tag') && b.series[0]?.[0] === 'Probe Series' && b.series[0][1] === k + 1),
      after.map(b => [b.publisher, b.tags, b.series]))
    const h = await invoke('shelf_history')
    ok('batch is one undo group', h.undo?.grp === g && h.undo.books.length === ids3.length, h.undo)
    await invoke('shelf_undo')
    const back = await Promise.all(ids3.map(book))
    ok('batch undone', back.every((b, k) => b.publisher === before[k].publisher && JSON.stringify(b.tags) === JSON.stringify(before[k].tags) && JSON.stringify(b.series) === JSON.stringify(before[k].series)))
    const donor = before.find((b, k) => k > 0 && b.has_cover)
    if (donor) {
      const img = `${e.path.replace(/\/$/, '')}/${donor.path}/cover.jpg`
      t0 = ms()
      const g2 = await invoke('shelf_edit', { id: ids3[0], fields: { title: 'Probe Cover Edit' }, cover: img })
      R.edit_cover_ms = +(ms() - t0).toFixed(1)
      const b2 = await book(ids3[0])
      ok('edit with new cover', g2 != null && b2.title === 'Probe Cover Edit' && b2.has_cover, { g2, title: b2.title })
      const u2 = await invoke('shelf_undo')
      ok('edit + cover undone together', u2?.fields?.includes('cover') && u2.fields.includes('title') && (await book(ids3[0])).title === before[0].title, u2)
    } else ok('cover donor found', false, before.map(b => b.has_cover))
    let bad = null
    try { await invoke('shelf_batch', { ids: [...ids3, 987654321], edit: { set: { publisher: 'Nope' } } }) } catch (x) { bad = String(x) }
    ok('batch with a bad id is refused atomically', bad && (await book(ids3[0])).publisher === before[0].publisher, bad)

    // 8. reading data on a shelf book (keyed by library uuid + book uuid)
    await invoke('reading_progress', { id: row.id, cfi: 'epubcfi(/6/8!/4/2/1:0)', fraction: 0.37 })

    // 9. importing the same source again: everything is a duplicate (except the skipped one)
    const pv2 = await invoke('shelf_import_preview', { paths: [p.src] })
    ok('re-preview: all known', pv2.new_count === (skipIdx == null ? 0 : 1) && pv2.duplicate_count >= expect, { new: pv2.new_count, dup: pv2.duplicate_count })

    // 10. throughput on a generated corpus
    if (p.big) {
      t0 = ms()
      const pvb = await invoke('shelf_import_preview', { paths: [p.big] })
      const plan_ms = +(ms() - t0).toFixed(1)
      const big = await importJob([p.big], [])
      const wb = await windowTotal(expect + big.imported, 30000)
      R.big = { plan_ms, ...big, books_per_s: +(big.imported / (big.ms / 1000)).toFixed(1), wall_total: wb.total }
      ok('big import', big.state === 'done' && big.imported === pvb.new_count && wb.total === expect + big.imported, R.big)
    }
    R.row = { id: row.id, title0 }
    R.expect_total = (await windowTotal(null)).total
  } else if (p.phase === 'migrate') {
    // F-202 (M2 slice 3): active library = a synthetic Calibre library → new Bookshelf library →
    // migrate it (job + import-progress + migrate-done) → wall + coverage → re-run is all unchanged.
    let err = null
    try { await invoke('shelf_migrate_preview', { source: p.calibre }) } catch (e) { err = String(e) }
    ok('migrate needs a Bookshelf target', err && err.startsWith('NOT_BOOKSHELF:calibre'), err)
    const e = await invoke('shelf_create', { path: p.newlib })
    await invoke('library_switch', { id: e.id })
    await windowTotal(0)
    const run = async () => {
      let jobId = null, events = 0, done
      const fin = new Promise(r => { done = r })
      const un1 = await listen('import-progress', ev => { if (jobId == null || ev.payload.job_id === jobId) events++ })
      const un2 = await listen('migrate-done', ev => { if (jobId == null || ev.payload.job === jobId) done(ev.payload) })
      const t0 = ms()
      jobId = await invoke('shelf_migrate_start', { source: p.calibre })
      const d = await Promise.race([fin, sleep(600000).then(() => ({ ok: false, error: 'timeout' }))])
      un1(); un2()
      return { ms: +(ms() - t0).toFixed(1), events, d }
    }
    let t0 = ms()
    const pv = await invoke('shelf_migrate_preview', { source: p.calibre })
    R.preview = { ms: +(ms() - t0).toFixed(1), books: pv.books, new: pv.new, columns: pv.custom_columns.length, saved_searches: pv.saved_searches, virtual_libraries: pv.virtual_libraries }
    ok('preview: all new', pv.books > 0 && pv.new === pv.books, R.preview)
    const a = await run()
    const r = a.d.report?.report
    R.migrate = { ms: a.ms, events: a.events, ok: a.d.ok, error: a.d.error, new: r?.new, failed: r?.failed, coverage: r?.coverage?.percent, checked: r?.coverage?.checked, shelves: r?.shelves?.length, books_per_s: r ? +(r.new / (a.ms / 1000)).toFixed(1) : null }
    ok('migration done', a.d.ok && r.state === 'done' && r.new === pv.books && r.failed === 0, R.migrate)
    ok('coverage >= 99%', r?.coverage?.percent >= 99, r?.coverage?.percent)
    ok('summary text', /Calibre → Bookshelf/.test(a.d.report?.summary || ''))
    const w = await windowTotal(pv.books, 30000)
    ok('wall shows migrated books', w.total === pv.books, w.total)
    const b = await run()
    const r2 = b.d.report?.report
    R.rerun = { ms: b.ms, unchanged: r2?.unchanged, new: r2?.new, updated: r2?.updated }
    ok('re-run: all unchanged', b.d.ok && r2.unchanged === pv.books && r2.new === 0 && r2.updated === 0, R.rerun)
  } else {
    // verify: fresh process opened straight into the Bookshelf library
    const w = await windowTotal(p.expect_total, 20000)
    ok('books persisted', w.total === p.expect_total, { total: w.total, expect: p.expect_total })
    const st = await invoke('shelf_status')
    ok('active library is bookshelf', st.writable && st.kind === 'bookshelf', st.kind)
    ok('no resumable jobs', st.resumable.length === 0, st.resumable.length)
    ok('undo history persisted', st.history?.can_undo, st.history)
    const b = await invoke('shelf_book', { id: p.row.id })
    ok('undone edit stayed undone', b.title === p.row.title0, b.title)
    const g = await invoke('reading_get', { id: p.row.id, touch: false })
    ok('reading progress persisted', Math.abs((g.fraction ?? 0) - 0.37) < 1e-6, g)
  }
  R.ok = checks.every(c => c.ok)
  await invoke('bench_report', { report: R, exit: true })
}
