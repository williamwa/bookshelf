// README screenshots (bench/shots.py → BS_BENCH=shot). Drives the real App through
// a list of scenes and logs `SCENE <name>` when each is painted; the script
// captures the window, then we move on. The user's UI prefs in localStorage are
// saved first and restored before exit, so this never changes them.
import { invoke } from '@tauri-apps/api/core'

const sleep = ms => new Promise(r => setTimeout(r, ms))
async function until(f, ms, what) {
  const end = performance.now() + ms
  while (performance.now() < end) { try { if (await f()) return } catch {} await sleep(100) }
  throw new Error('timeout: ' + what)
}
const KEEP = ['bs-ui', 'bs-onboarded', 'bs-reader-help-off']

/** Call before store.js is imported (it reads prefs at import time). */
export function prepShot(cfg) {
  const p = cfg.params || {}
  window.__shotSaved = Object.fromEntries(KEEP.map(k => [k, localStorage.getItem(k)]))
  localStorage.setItem('bs-onboarded', '1')
  localStorage.setItem('bs-reader-help-off', 'true')
  // the captured window may be in the background, where WebKit can pause CSS animations at frame 0
  const st = document.createElement('style'); st.textContent = '*,*::before,*::after{animation:none!important;transition:none!important}'; document.head.appendChild(st)
  localStorage.setItem('bs-ui', JSON.stringify({ theme: p.theme || 'light', lang: p.lang || 'en', view: 'wall', inspector: p.inspector ?? true, sidebar: true, coverSize: p.coverSize ?? 2, sort: p.sort || 'author' }))
}

function restore() {
  for (const [k, v] of Object.entries(window.__shotSaved || {})) v == null ? localStorage.removeItem(k) : localStorage.setItem(k, v)
}

export async function runShots(cfg) {
  const p = cfg.params || {}
  const { nav, set, openOverlay, closeOverlay } = await import('./store.js')
  const { t } = await import('./i18n.js')
  const R = () => window.__bsReader
  const w = await invoke('lib_window', { sort: 'title', query: '', offset: 0, limit: 200 })
  const find = re => w.rows.find(r => re.test(r.title))?.id
  const book = find(/pride/i) ?? w.rows[0].id
  const scene = async (name, settle = 1500) => {
    invoke('bench_log', { msg: 'scene-start ' + name })
    await sleep(settle)
    // wait for every visible image (covers) to decode
    try { await until(() => [...document.images].every(i => i.complete && i.naturalWidth > 0), 15000, 'images') } catch {}
    await sleep(300)
    if (p.shot_dir) {
      // in-app WKWebView snapshot: works while the bench window is invisible
      const path = `${p.shot_dir}/${p.name}-${name}.png`
      try { await invoke('bench_log', { msg: 'capture ' + name }); await invoke('shot_capture', { path }) } catch (e) { await invoke('bench_log', { msg: 'SHOT-ERR ' + name + ' ' + e }) }
      await invoke('bench_log', { msg: 'SCENE ' + name })
    } else {
      await invoke('bench_log', { msg: 'SCENE ' + name })
      await sleep(p.hold ?? 1800) // screencapture window (BS_BENCH_VISIBLE)
    }
  }
  await sleep(2500) // covers decode
  for (const s of p.scenes || []) {
    if (s === 'wall') { nav('library', {}); await scene(s, 2500) }
    else if (s === 'list') { set({ view: 'list' }); nav('library', {}); await scene(s, 2000); set({ view: 'wall' }) }
    else if (s === 'book') { nav('book', { id: book }); await scene(s, 2500) }
    else if (s === 'home') { nav('home', {}); await scene(s, 2500) }
    else if (s === 'notes') { nav('notes', {}); await scene(s, 2000) }
    else if (s === 'settings') { nav('settings', {}); await scene(s, 1500) }
    else if (s === 'devices') { nav('devices', {}); await scene(s, 1500) }
    else if (s === 'onboarding') { nav('onboarding', {}); await scene(s, 1500) }
    // M2 screens (need a Bookshelf library for edit/inbox/trash)
    else if (s === 'inbox' || s === 'trash' || s === 'content') { nav('library', { filter: s }); await scene(s, 2500) }
    else if (s === 'edit') {
      nav('library', {}); await sleep(1200); set({ selection: [book] })
      const { startEdit } = await import('./screens/library/edit.js'); startEdit([book]); await scene(s, 1500)
      set({ editing: null })
    }
    else if (s === 'batch') {
      nav('library', {}); await sleep(1200)
      const ids = w.rows.slice(0, 3).map(r => r.id); set({ selection: ids })
      const { startEdit } = await import('./screens/library/edit.js'); startEdit(ids); await scene(s, 1500)
      set({ editing: null, selection: [] })
    }
    else if (s === 'shelf') { nav('library', {}); openOverlay('shelf', { kind: 'smart', query: p.sq || 'rating:4..5 -tag:fiction' }); await scene(s, 1500); closeOverlay() }
    else if (s === 'migrate') { nav('library', {}); openOverlay('migrate'); await scene(s, 1200); closeOverlay() }
    else if (s === 'activity') { nav('library', {}); await sleep(800); document.querySelector('.act-btn')?.click(); await scene(s, 1200); document.querySelector('.act-btn')?.click() }
    // M3 screens (BS_DEVICE_DIRS=fake device folders, BS_FAKE_MTP=1 a fake MTP Kindle)
    else if (s === 'kindle' || s === 'convert') { nav('library', {}); await sleep(1000); set({ selection: [book] }); openOverlay(s, { ids: [book] }); await scene(s, 1500); closeOverlay() }
    else if (s === 'devsettings') { nav('settings', { tab: 'devices' }); await scene(s, 1500) }
    else if (s === 'devkobo' || s === 'devkindle') {
      const { getDevices, refreshDevices } = await import('./screens/devices/devices.js'); await refreshDevices(); await sleep(500)
      const d = getDevices().find(x => x.connected && (s === 'devkobo' ? x.kind === 'kobo' : x.kind === 'kindle'))
      nav('devices', { id: d?.id }); await scene(s, 2500)
    }
    else if (s === 'mtp') { // BS_FAKE_MTP=1: a Kindle over MTP, shown as unsupported (F-304)
      const { getDevices, refreshDevices } = await import('./screens/devices/devices.js'); await refreshDevices(); await sleep(500)
      const d = getDevices().find(x => x.connected && x.kind === 'mtp')
      if (!d) invoke('bench_log', { msg: 'no MTP device (set BS_FAKE_MTP=1)' })
      nav('devices', { id: d?.id }); await scene(s, 1500)
    }
    else if (s === 'maint') { nav('settings', { tab: 'library' }); await sleep(1200); [...document.querySelectorAll('.st-pane button')].find(b => b.textContent === t('立即体检'))?.click(); await sleep(2500); (document.querySelector('.st-doc') || document.querySelector('.st-pane .st-inner > :last-child'))?.scrollIntoView({ block: 'end' }); await scene(s, 800) }
    else if (s === 'menu') {
      // right-click menu on the first cover (long labels: "Send 3 books to device")
      nav('library', {}); await sleep(1500)
      const el = document.querySelector('.lib-cell, .lib-cv')
      if (el) { const r = el.getBoundingClientRect(); el.dispatchEvent(new MouseEvent('contextmenu', { bubbles: true, clientX: r.left + 30, clientY: r.top + 40 })) }
      await scene(s, 600); closeOverlay()
    }
    else if (s === 'search') {
      nav('library', {}); await sleep(800)
      set({ query: p.query || 'alice' }); await scene(s, 1500); set({ query: '' })
    }
    else if (s === 'palette') {
      nav('library', {}); openOverlay('palette'); await sleep(500)
      const inp = document.querySelector('.palette input')
      if (inp) {
        Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, 'value').set.call(inp, p.pq || 'sher')
        inp.dispatchEvent(new Event('input', { bubbles: true }))
      }
      await scene(s, 1200); closeOverlay()
    }
    else if (s === 'reader' || s === 'reader-hl') {
      nav('reader', { id: book })
      await until(() => R()?.get().phase === 'ready' && R().get().loc.cfi, 30000, 'reader ready')
      R().eng().goToFraction(p.fraction ?? 0.12)
      await sleep(1500)
      if (s === 'reader-hl') {
        // highlight two real sentences on the visible page, with a note on one
        const c = R().eng().view.renderer.getContents().find(x => x.doc?.body)
        const mk = (phrase, color, note) => {
          const tw = c.doc.createTreeWalker(c.doc.body, NodeFilter.SHOW_TEXT)
          let tn; while ((tn = tw.nextNode()) && !tn.data.includes(phrase)) {}
          if (!tn) { invoke('bench_log', { msg: 'no text: ' + phrase }); return }
          const s0 = tn.data.indexOf(phrase), e = tn.data.indexOf(';', s0 + 20)
          const r = c.doc.createRange(); r.setStart(tn, s0); r.setEnd(tn, e > 0 ? e : s0 + phrase.length)
          R().eng().sel = { index: c.index, range: r, doc: c.doc }
          const id = R().addHL(color)
          invoke('bench_log', { msg: 'hl ' + id })
          return note && id ? [id, note] : null
        }
        const n1 = mk(p.hl1 || 'The village of Longbourn', 'yellow', p.note || 'Austen maps the whole social world of the novel in two sentences.')
        await sleep(300)
        mk(p.hl2 || 'Their visits to Mrs. Philips', 'green')
        await sleep(600)
        if (n1) { R().saveNote(...n1); await sleep(600) }
      }
      await scene(s, 1200)
      R()?.exit?.()
    }
  }
  restore()
  await invoke('bench_report', { report: { bench: 'shot', ok: true }, exit: true })
}
