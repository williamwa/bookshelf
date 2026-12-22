// Bench mode `userdata`: end-to-end check of the reading-data commands in the real app.
// phase 'write': progress/status/highlight/bookmark on two books, then switch to a second library and
// check isolation; phase 'verify' (fresh process, same BS_DATA_DIR): everything is still there.
import { invoke } from '@tauri-apps/api/core'

const ms = () => performance.now()

export async function runUdProbe(cfg) {
  const p = cfg.params || {}
  const checks = []
  const ok = (name, cond, info) => checks.push({ name, ok: !!cond, ...(info === undefined ? {} : { info }) })
  const timings = {}
  const time = async (k, f) => { const t0 = ms(); const r = await f(); timings[k] = +(ms() - t0).toFixed(2); return r }

  const w = await invoke('lib_window', { sort: 'added', query: '', offset: 0, limit: 2 })
  const [a, b] = w.rows.map(r => r.id)
  const hl = { id: 'epubcfi(/6/4!/4/2,/1:0,/1:9)', kind: 'hl', cfi: 'epubcfi(/6/4!/4/2,/1:0,/1:9)', color: 'yellow', text: '给岁月以文明', note: '', chapter: 'Ch 1', pos: 100, fraction: 0.1, extra: { index: 2 }, created: 0, updated: 0 }
  if (p.phase === 'write') {
    await time('reading_get_touch', () => invoke('reading_get', { id: a, touch: true }))
    await time('reading_progress', () => invoke('reading_progress', { id: a, cfi: 'epubcfi(/6/8!/4/2/1:0)', fraction: 0.42 }))
    await time('ann_put', () => invoke('ann_put', { id: a, ann: hl }))
    await invoke('ann_put', { id: a, ann: { ...hl, note: '值得反复读' } })
    await invoke('ann_put', { id: a, ann: { ...hl, id: 'bm:x', kind: 'bookmark', color: null, text: '', cfi: 'epubcfi(/6/8!/4/2/1:0)' } })
    await invoke('ann_put', { id: a, ann: { ...hl, id: 'tmp', cfi: 'tmp' } })
    ok('ann_del', await invoke('ann_del', { id: a, annId: 'tmp' }))
    await invoke('reading_status', { id: b, status: 'want' })
    let bad = null
    try { await invoke('reading_status', { id: b, status: 'bogus' }) } catch (e) { bad = String(e) }
    ok('rejects bad status', bad, bad)
    const g = await invoke('reading_get', { id: a, touch: false })
    ok('write: counts', g.counts.hl === 1 && g.counts.note === 1 && g.counts.bookmark === 1, g.counts)
    // second library: same numeric ids must not see library 1's data
    if (p.lib2) {
      const e = await invoke('library_add', { path: p.lib2 })
      await invoke('library_switch', { id: e.id })
      const w2 = await invoke('lib_window', { sort: 'added', query: '', offset: 0, limit: 1 })
      const g2 = await invoke('reading_get', { id: w2.rows[0].id, touch: false })
      ok('lib2: isolated', g2.anns.length === 0 && g2.status == null, { status: g2.status, anns: g2.anns.length })
      const cur = await invoke('notes_list', { all: false }), all = await invoke('notes_list', { all: true })
      ok('lib2: notes scope', cur.length === 0 && all.length === 1 && all[0].book_id == null, { cur: cur.length, all: all.length })
    }
  } else {
    const g = await time('reading_get', () => invoke('reading_get', { id: a, touch: false }))
    ok('verify: progress', g.cfi === 'epubcfi(/6/8!/4/2/1:0)' && Math.abs(g.fraction - 0.42) < 1e-9 && g.status === 'reading', { cfi: g.cfi, fraction: g.fraction, status: g.status })
    const h = g.anns.find(x => x.id === hl.id)
    ok('verify: highlight', h && h.note === '值得反复读' && h.extra?.index === 2 && h.created > 0 && h.updated >= h.created, h)
    ok('verify: bookmark', g.anns.some(x => x.id === 'bm:x' && x.kind === 'bookmark'))
    ok('verify: deleted stays deleted', !g.anns.some(x => x.id === 'tmp'))
    const list = await time('reading_list', () => invoke('reading_list'))
    ok('verify: reading_list', list.find(x => x.id === a)?.hls === 1 && list.find(x => x.id === b)?.status === 'want', list.map(x => [x.id, x.status, x.hls]))
    const notes = await time('notes_list', () => invoke('notes_list', { all: false }))
    ok('verify: notes_list', notes.length === 1 && notes[0].book_id === a && notes[0].id === hl.id && notes[0].title, notes[0])
  }
  const report = { bench: cfg.mode, phase: p.phase, ids: [a, b], ok: checks.every(c => c.ok), checks, timings }
  await invoke('bench_report', { report, exit: true })
}

// Bench mode `ui-reader`: the real reader screen on a real EPUB (foliate-js), persisted through the store.
// write: move to ~30%, highlight + note, bookmark, close. verify (fresh process): reopen → position,
// highlight (drawn), note, bookmark restored; open at the highlight's CFI → lands on it.
const sleep = ms => new Promise(r => setTimeout(r, ms))
async function until(f, ms = 20000, what = 'condition') {
  const end = performance.now() + ms
  for (;;) { const v = f(); if (v) return v; if (performance.now() > end) throw new Error('timeout: ' + what); await sleep(50) }
}

export async function runReaderProbe(cfg) {
  const p = cfg.params || {}
  const { nav, get } = await import('./store.js')
  const checks = [], timings = {}
  const ok = (name, cond, info) => checks.push({ name, ok: !!cond, ...(info === undefined ? {} : { info }) })
  const R = () => window.__bsReader
  const w = await invoke('lib_window', { sort: 'title', query: '', offset: 0, limit: 200 })
  let id = null
  for (const r of w.rows) { const d = await invoke('book_detail', { id: r.id }); if (d.formats.some(f => f.fmt === 'EPUB')) { id = r.id; break } }
  if (id == null) throw new Error('no EPUB in library')
  const open = async params => {
    const t0 = performance.now()
    nav('reader', { id, ...params })
    await until(() => R()?.get().phase === 'ready' && R().get().src?.kind === 'foliate' && R().get().loc.cfi, 30000, 'reader ready')
    return +(performance.now() - t0).toFixed(0)
  }
  if (p.phase === 'write') {
    timings.open_ms = await open({})
    R().eng().goToFraction(0.3)
    await until(() => R().get().loc.fraction > 0.2, 10000, 'relocate to 30%')
    await sleep(1800) // progress save is debounced ~1s
    const c = R().eng().view.renderer.getContents().find(x => x.doc?.body)
    const tw = c.doc.createTreeWalker(c.doc.body, NodeFilter.SHOW_TEXT, { acceptNode: n => n.data.trim().length > 30 ? 1 : 3 })
    const node = tw.nextNode()
    if (!node) throw new Error('no text on page')
    const range = c.doc.createRange(); const s0 = node.data.search(/\S/); range.setStart(node, s0); range.setEnd(node, s0 + 20)
    R().eng().sel = { index: c.index, range, doc: c.doc }
    const hid = R().addHL('green')
    ok('highlight created', hid, hid)
    await sleep(100)
    R().saveNote(hid, 'probe note')
    await sleep(100)
    R().bookmark()
    await sleep(600)
    const st = R().get()
    ok('ui state', st.hls.length === 1 && st.hls[0].note === 'probe note' && st.bms.length === 1, { hls: st.hls.length, bms: st.bms.length })
    const frac = st.loc.fraction
    R().exit()
    await sleep(800)
    const g = await invoke('reading_get', { id, touch: false })
    ok('stored', g.counts.hl === 1 && g.counts.note === 1 && g.counts.bookmark === 1 && Math.abs((g.fraction ?? -1) - frac) < 0.02,
      { counts: g.counts, fraction: g.fraction, ui_fraction: frac, cfi: g.cfi })
    await invoke('bench_report', { report: { bench: cfg.mode, phase: 'write', id, ok: checks.every(c => c.ok), checks, timings }, exit: true })
    return
  }
  const g = await invoke('reading_get', { id, touch: false })
  timings.open_ms = await open({})
  await sleep(500)
  const st = R().get(), hl = g.anns.find(a => a.kind === 'hl')
  ok('position restored', Math.abs(st.loc.fraction - (g.fraction ?? 0)) < 0.03, { ui: st.loc.fraction, stored: g.fraction })
  ok('highlight restored', st.hls.length === 1 && st.hls[0].id === hl?.id && st.hls[0].note === 'probe note' && R().eng().anns.has(hl.id), st.hls[0])
  ok('bookmark restored', st.bms.length === 1, st.bms)
  // highlight drawn in the visible page's overlay
  const drawn = R().eng().view.renderer.getContents().some(c => c.overlayer?.element?.querySelector('[data-value]') || c.overlayer?.element?.childElementCount > 0)
  ok('highlight drawn', drawn)
  // open at the highlight (notes page → reader)
  nav('library', { filter: 'all' }); await until(() => !R() || get().route.name !== 'reader', 5000, 'leave reader'); await sleep(300)
  await invoke('reading_progress', { id, cfi: g.cfi, fraction: g.fraction }) // keep stored position
  await open({ cfi: hl.cfi })
  await sleep(500)
  ok('open at highlight cfi', R().eng().isHere(hl.cfi) || Math.abs(R().get().loc.fraction - (hl.fraction ?? -9)) < 0.03, { loc: R().get().loc.cfi, hl: hl.cfi })
  await invoke('bench_report', { report: { bench: cfg.mode, phase: 'verify', id, ok: checks.every(c => c.ok), checks, timings }, exit: true })
}
