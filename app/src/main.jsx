import { createRoot } from 'react-dom/client'
import { invoke } from '@tauri-apps/api/core'
import { Wall } from './Wall.jsx'
import { runHighlightBench } from './reader.js'

const cfg = await invoke('bench_config')
window.__cfg = cfg
window.blog = m => invoke('bench_log', { msg: String(m) }).catch(() => {})
addEventListener('error', e => blog('error: ' + (e.error?.stack ?? e.message)))
addEventListener('unhandledrejection', e => blog('unhandled: ' + (e.reason?.stack ?? e.reason)))

if (cfg.mode === 'hl-write' || cfg.mode === 'hl-verify') {
  runHighlightBench(cfg).catch(async e => {
    await invoke('bench_report', { report: { bench: cfg.mode, fatal: String(e?.stack ?? e) }, exit: true })
  })
} else {
  createRoot(document.getElementById('root')).render(<Wall cfg={cfg} />)
}
