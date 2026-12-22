// Polyfills for the vendored pdf.js (modern build, v5.x) on the macOS system WebView (WebKit/Safari 18.x).
// Loaded by the reader adapter (main thread) and by worker.mjs (pdf.js worker) before pdf.js itself.
// Each one is only installed when missing. Part of the reader adapter layer (ADR-0007), not of foliate-js.
for (const M of [Map, WeakMap]) {
  const p = M.prototype
  if (typeof p.getOrInsertComputed !== 'function')
    Object.defineProperty(p, 'getOrInsertComputed', { configurable: true, writable: true, value(key, fn) {
      if (this.has(key)) return this.get(key)
      const v = fn(key); this.set(key, v); return v
    } })
  if (typeof p.getOrInsert !== 'function')
    Object.defineProperty(p, 'getOrInsert', { configurable: true, writable: true, value(key, v) {
      if (this.has(key)) return this.get(key)
      this.set(key, v); return v
    } })
}
if (typeof Promise.try !== 'function')
  Promise.try = function (fn, ...args) { return new Promise(r => r(fn(...args))) }
if (typeof globalThis.Response === 'function' && typeof Response.prototype.bytes !== 'function')
  Response.prototype.bytes = async function () { return new Uint8Array(await this.arrayBuffer()) }
if (typeof Uint8Array.prototype.toHex !== 'function')
  Uint8Array.prototype.toHex = function () { return Array.from(this, b => b.toString(16).padStart(2, '0')).join('') }
if (typeof Uint8Array.prototype.toBase64 !== 'function')
  Uint8Array.prototype.toBase64 = function () {
    let s = ''; for (let i = 0; i < this.length; i += 0x8000) s += String.fromCharCode.apply(null, this.subarray(i, i + 0x8000))
    return btoa(s)
  }
if (typeof Uint8Array.fromBase64 !== 'function')
  Uint8Array.fromBase64 = function (str) { const s = atob(String(str).replace(/\s+/g, '')); const a = new Uint8Array(s.length); for (let i = 0; i < s.length; i++) a[i] = s.charCodeAt(i); return a }
