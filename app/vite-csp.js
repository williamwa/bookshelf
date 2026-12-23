// Dev-only CSP (ADR-0020). In `tauri dev` the WebView loads devUrl directly, so
// Tauri's CSP (app.security.csp, applied to tauri:// assets in builds) is not
// in effect. Inject the same policy as a <meta> so dev behaves like the build:
// book content (blob: iframes inherit the policy) can't run script in dev either.
// Additions for dev only: hashes of Vite's inline module preambles (React
// refresh) and the HMR websocket.
import { createHash } from 'node:crypto'
import { readFileSync } from 'node:fs'

export function devCsp({ port = 5173 } = {}) {
  const conf = JSON.parse(readFileSync(new URL('./src-tauri/tauri.conf.json', import.meta.url), 'utf8'))
  const base = conf.app.security.csp
  return {
    name: 'shelfmere-dev-csp',
    apply: 'serve',
    transformIndexHtml: {
      order: 'post',
      handler(html) {
        const hashes = [...html.matchAll(/<script\b(?![^>]*\bsrc=)[^>]*>([\s\S]*?)<\/script>/g)]
          .map(m => `'sha256-${createHash('sha256').update(m[1]).digest('base64')}'`)
        const p = { ...base }
        p['script-src'] = [p['script-src'], ...hashes].join(' ')
        p['connect-src'] = `${p['connect-src']} ws://localhost:${port}`
        const policy = Object.entries(p).map(([k, v]) => `${k} ${Array.isArray(v) ? v.join(' ') : v}`).join('; ')
        return html.replace(/<head>/i, `<head>\n    <meta http-equiv="Content-Security-Policy" content="${policy}" />`)
      },
    },
  }
}
