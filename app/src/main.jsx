import { createRoot } from 'react-dom/client'
import { invoke } from '@tauri-apps/api/core'

// Bench modes (driven by bench/run.py via BS_BENCH_*) keep the original M0 code paths untouched.
// Don't import api.js/mock.js here: bench paths must not pay for the new UI's modules.
const isTauri = !!window.__TAURI_INTERNALS__
const cfg = isTauri ? await invoke('bench_config') : { mode: '' }
window.__cfg = cfg
window.blog = m => isTauri ? invoke('bench_log', { msg: String(m) }).catch(() => {}) : console.log(m)
// F-211: also hand JS errors to the local crash-report store (Rust drops them unless the user opted in)
const crash = (message, stack) => isTauri && invoke('crash_report_js', { message: String(message).slice(0, 2000), stack: stack ? String(stack).slice(0, 8000) : null, route: location.hash.split('?')[0] || null }).catch(() => {})
addEventListener('error', e => { blog('error: ' + (e.error?.stack ?? e.message)); crash(e.message, e.error?.stack) })
addEventListener('unhandledrejection', e => { blog('unhandled: ' + (e.reason?.stack ?? e.reason)); crash(e.reason?.message ?? e.reason, e.reason?.stack) })

const root = createRoot(document.getElementById('root'))
if (cfg.mode === 'hl-write' || cfg.mode === 'hl-verify') {
  const { runHighlightBench } = await import('./reader.js')
  runHighlightBench(cfg).catch(async e => {
    await invoke('bench_report', { report: { bench: cfg.mode, fatal: String(e?.stack ?? e) }, exit: true })
  })
} else if (cfg.mode === 'userdata') {
  const { runUdProbe } = await import('./udProbe.js')
  runUdProbe(cfg).catch(async e => {
    await invoke('bench_report', { report: { bench: cfg.mode, fatal: String(e?.stack ?? e) }, exit: true })
  })
} else if (cfg.mode === 'library') {
  const { runLibProbe } = await import('./libProbe.js')
  runLibProbe(cfg).catch(async e => {
    await invoke('bench_report', { report: { bench: cfg.mode, fatal: String(e?.stack ?? e) }, exit: true })
  })
} else if (cfg.mode === 'ui-reader') {
  // the real UI, driven by a probe (bench/run.py --only app-reader-ui)
  const { initI18n } = await import('./i18n.js')
  await initI18n()
  const { App } = await import('./shell/App.jsx')
  root.render(<App />)
  const { runReaderProbe } = await import('./udProbe.js')
  runReaderProbe(cfg).catch(async e => {
    await invoke('bench_report', { report: { bench: cfg.mode, fatal: String(e?.stack ?? e) }, exit: true })
  })
} else if (cfg.mode === 'shot') {
  // README / i18n screenshots (bench/shots.py)
  const { prepShot, runShots } = await import('./shotMode.js')
  prepShot(cfg)
  const { initI18n } = await import('./i18n.js')
  await initI18n()
  const { App } = await import('./shell/App.jsx')
  root.render(<App />)
  runShots(cfg).catch(async e => {
    await invoke('bench_report', { report: { bench: cfg.mode, fatal: String(e) + ' ' + (e?.stack ?? '') }, exit: true })
  })
} else if (cfg.mode === 'reader-adapter') {
  // ADR-0007 regression set: the reader adapter on every format (bench/run.py --only app-reader-adapter)
  const { runReaderAdapterProbe } = await import('./readerProbe.js')
  runReaderAdapterProbe(cfg).catch(async e => {
    await invoke('bench_report', { report: { bench: cfg.mode, fatal: String(e?.stack ?? e) }, exit: true })
  })
} else if (cfg.mode === 'csp-probe') {
  // content security of the real reader (bench/run.py --only app-csp)
  const { initI18n } = await import('./i18n.js')
  await initI18n()
  const { App } = await import('./shell/App.jsx')
  root.render(<App />)
  const { runCspProbe } = await import('./cspProbe.js')
  runCspProbe(cfg).catch(async e => {
    await invoke('bench_report', { report: { bench: cfg.mode, fatal: String(e?.stack ?? e) }, exit: true })
  })
} else if (cfg.mode === 'bg-task') {
  // the real UI idles while Rust runs the workload (hardening::maybe_bg_bench)
  const { initI18n } = await import('./i18n.js')
  await initI18n()
  const { App } = await import('./shell/App.jsx')
  root.render(<App />)
} else if (cfg.mode) {
  await import('./app.css')
  const { Wall } = await import('./Wall.jsx')
  root.render(<Wall cfg={cfg} />)
} else {
  const { initI18n } = await import('./i18n.js')
  await initI18n()
  const { App } = await import('./shell/App.jsx')
  const { useStore } = await import('./store.js')
  // keyed on language: switching remounts the shell so every t() re-evaluates
  const Root = () => <App key={useStore(s => s.lang)} />
  root.render(<Root />)
}
