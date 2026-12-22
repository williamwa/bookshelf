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
// write: typography (global, then 仅本书 override), move to ~30%, highlight + note, bookmark, close.
// verify (fresh process): reopen → prefs, position, highlight (drawn), note, bookmark restored; TOC jump
// updates the current-chapter indicator; in-book search finds + jumps; notes export (JSON + Markdown);
// open at the highlight's CFI → lands on it. Only the adapter API is used (no foliate-js internals).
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
    // typography: global first, then a per-book override on top
    R().setTypo({ theme: 'dark', fs: 22, font: 'sans' })
    await sleep(600)
    R().setScope('book')
    await sleep(100)
    R().setTypo({ fs: 24, lh: 2 })
    await sleep(600)
    const doc0 = R().eng().contents()[0]?.doc
    const fsPx = doc0 ? parseFloat(getComputedStyle(doc0.documentElement).fontSize) : null
    ok('typography applied', fsPx === 24 && document.querySelector('.rd')?.dataset.t === 'dark', { fsPx, theme: document.querySelector('.rd')?.dataset.t })
    R().eng().goToFraction(0.3)
    await until(() => R().get().loc.fraction > 0.2, 10000, 'relocate to 30%')
    await sleep(1800) // progress save is debounced ~1s
    const c = R().eng().contents().find(x => x.doc?.body)
    const tw = c.doc.createTreeWalker(c.doc.body, NodeFilter.SHOW_TEXT, { acceptNode: n => n.data.trim().length > 30 ? 1 : 3 })
    const node = tw.nextNode()
    if (!node) throw new Error('no text on page')
    const range = c.doc.createRange(); const s0 = node.data.search(/\S/); range.setStart(node, s0); range.setEnd(node, s0 + 20)
    R().eng().selectRange(c.index, range)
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
    const pr = await invoke('reader_prefs_get', { id })
    ok('prefs stored (global + 仅本书)', pr.global?.theme === 'dark' && pr.global?.fs === 22 && pr.book?.fs === 24 && pr.book?.lh === 2, pr)
    ok('stored', g.counts.hl === 1 && g.counts.note === 1 && g.counts.bookmark === 1 && Math.abs((g.fraction ?? -1) - frac) < 0.02,
      { counts: g.counts, fraction: g.fraction, ui_fraction: frac, cfi: g.cfi })
    await invoke('bench_report', { report: { bench: cfg.mode, phase: 'write', id, ok: checks.every(c => c.ok), checks, timings }, exit: true })
    return
  }
  const g = await invoke('reading_get', { id, touch: false })
  timings.open_ms = await open({})
  await sleep(500)
  const st = R().get(), hl = g.anns.find(a => a.kind === 'hl')
  ok('prefs restored', st.typo.fs === 24 && st.typo.lh === 2 && st.typo.theme === 'dark' && st.typo.font === 'sans' && st.scope === 'book',
    { typo: st.typo, scope: st.scope })
  ok('position restored', Math.abs(st.loc.fraction - (g.fraction ?? 0)) < 0.03, { ui: st.loc.fraction, stored: g.fraction })
  ok('highlight restored', st.hls.length === 1 && st.hls[0].id === hl?.id && st.hls[0].note === 'probe note', st.hls[0])
  ok('bookmark restored', st.bms.length === 1, st.bms)
  // highlight drawn (the page we reopened on is the one it was made on)
  const drawn = await until(() => R().eng().isDrawn(hl.id), 3000, 'highlight drawn').catch(() => false)
  ok('highlight drawn', drawn)

  // notes export through the export dialog: JSON and Markdown both contain the highlight + note
  {
    const { closeOverlay } = await import('./store.js')
    R().exportNotes()
    await until(() => document.querySelector('.ex pre'), 5000, 'export dialog')
    const pick = async label => {
      const b = [...document.querySelectorAll('.ex-fmt')].find(x => x.querySelector('b')?.textContent === label)
      b?.click(); await sleep(150)
      return document.querySelector('.ex pre')?.textContent || ''
    }
    const js = await pick('JSON'); let parsed = null
    try { parsed = JSON.parse(js) } catch {}
    const jh = parsed?.books?.[0]?.highlights?.[0]
    ok('export JSON', jh && jh.text === hl.text && jh.note === 'probe note' && jh.cfi === hl.cfi && parsed.count === 1, jh || js.slice(0, 200))
    const md = await pick('Markdown')
    ok('export Markdown', md.includes('> ' + hl.text) && md.includes('✎ probe note'), md.slice(0, 200))
    closeOverlay(); await sleep(100)
  }

  // TOC: jump to another chapter → current-chapter indicator follows
  {
    const toc = st.toc, cur = R().get().loc.tocIdx
    const i = toc.length > 1 ? toc.findIndex((x, k) => k > cur && k >= Math.floor(toc.length / 2) && x.target) : -1
    if (i >= 0) {
      const t0 = performance.now()
      await R().eng().goTo(toc[i].target)
      const got = await until(() => R().get().loc.tocIdx === i, 5000, 'toc indicator').catch(() => false)
      timings.toc_jump_ms = +(performance.now() - t0).toFixed(0)
      ok('toc jump + current chapter', got, { want: i, got: R().get().loc.tocIdx, label: toc[i].label, chapter: R().get().loc.chapterLabel })
    } else ok('toc jump + current chapter', toc.length < 2, { skipped: 'book has < 2 TOC entries (adapter regression covers toc_jump)', toc: toc.length, cur })
  }

  // in-book search: a word from the highlight; results carry excerpts; jumping lands on the match
  {
    const word = (hl.text.match(/[\p{L}]{5,}/u) || hl.text.match(/[\p{L}]{2,}/u) || [hl.text.slice(0, 4)])[0]
    R().openSearch(); await sleep(100)
    const t0 = performance.now()
    const res = await R().runSearch(word)
    timings.search_ms = +(performance.now() - t0).toFixed(0)
    const n = res?.length ?? 0
    await sleep(150) // let the result list render
    ok('search results', n > 0 && res.every(r => r.match.toLowerCase().includes(word.toLowerCase())) && document.querySelectorAll('.rd-sres').length === Math.min(n, 1000),
      { word, n, first: res?.[0] })
    if (n) {
      const k = Math.min(n - 1, Math.floor(n / 2))
      R().showResult(k, res)
      const landed = await until(() => R().eng().isHere(res[k].cfi), 5000, 'search jump').catch(() => false)
      ok('search jump', landed && R().get().scur === k, { k, cfi: res[k].cfi, loc: R().get().loc.cfi })
    }
    R().closeSearch()
  }

  // macOS traffic lights: centred in the top bar and clear of its buttons; hidden when idle, never while a panel is
  // open, back on mousemove and after leaving the reader. Off macOS: just the command round-trip.
  const wbInfo = () => R()?.windowButtonsInfo() ?? null
  let wbOff = null
  {
    await sleep(200)
    R().setTocOpen(false); await sleep(100)
    const i0 = await wbInfo()
    const ws = R().get().wbState
    ok('window_buttons invoked', ws.calls > 0 && !ws.err, { ...ws, info: i0 })
    if (i0 && !i0.fullscreen) {
      window.dispatchEvent(new MouseEvent('mousemove')); await sleep(300)
      const bar = document.querySelector('.rd-top').getBoundingClientRect()
      const b1 = document.querySelector('.rd-top .rd-tbtn').getBoundingClientRect()
      const i1 = await wbInfo()
      ok('traffic lights centred in top bar', !i1.hidden && Math.abs(i1.center_y - (bar.top + bar.height / 2)) <= 3 && i1.right_x + 4 <= b1.left,
        { center_y: i1.center_y, bar_mid: bar.top + bar.height / 2, right_x: i1.right_x, first_btn_left: b1.left, stage_top: document.querySelector('.rd-stage').getBoundingClientRect().top })
      await until(() => R().get().idle, 6000, 'idle').catch(() => false)
      await sleep(200)
      const i2 = await wbInfo()
      ok('traffic lights hidden when idle', R().get().idle && i2.hidden, { idle: R().get().idle, info: i2, panels: R().get().panels, ws: R().get().wbState })
      window.dispatchEvent(new MouseEvent('mousemove')); await sleep(300)
      const i3 = await wbInfo()
      ok('traffic lights back on mousemove', !i3.hidden, i3)
      R().openSearch()
      await sleep(3200) // past the 2.5s idle timer
      const i4 = await wbInfo()
      ok('traffic lights stay while a panel is open', !i4.hidden, { idle: R().get().idle, tocOpen: R().get().tocOpen, info: i4 })
      R().closeSearch(); R().setTocOpen(false)
      // idle again, then leave → restored for the other screens
      await until(() => R().get().idle, 6000, 'idle').catch(() => false)
      await sleep(200)
      wbOff = (await wbInfo())?.hidden
    }
  }
  // open at the highlight (notes page → reader)
  nav('library', { filter: 'all' }); await until(() => !R() || get().route.name !== 'reader', 5000, 'leave reader'); await sleep(300)
  if (wbOff != null) {
    const i5 = await invoke('reader_traffic_lights')
    ok('traffic lights restored after leaving reader', wbOff === true && !i5.hidden, { before: wbOff, after: i5 })
  }
  await invoke('reading_progress', { id, cfi: g.cfi, fraction: g.fraction }) // keep stored position
  await open({ cfi: hl.cfi })
  await sleep(500)
  ok('open at highlight cfi', R().eng().isHere(hl.cfi) || Math.abs(R().get().loc.fraction - (hl.fraction ?? -9)) < 0.03, { loc: R().get().loc.cfi, hl: hl.cfi })
  await invoke('bench_report', { report: { bench: cfg.mode, phase: 'verify', id, ok: checks.every(c => c.ok), checks, timings }, exit: true })
}
