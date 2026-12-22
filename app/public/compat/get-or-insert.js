// Map/WeakMap.prototype.getOrInsert(Computed) (TC39 "upsert", Safari 26+). The vendored
// pdf.js 5.5 calls getOrInsertComputed unguarded, so on older WebKit (macOS 15's
// WKWebView) every PDF fails to open. Plain script module: imported by the app
// (foliateEngine) and by the pdf.js worker wrapper (pdf.worker.js).
for (const C of [Map, WeakMap]) {
  const p = C.prototype
  if (!p.getOrInsert) Object.defineProperty(p, 'getOrInsert', {
    value(k, v) { if (this.has(k)) return this.get(k); this.set(k, v); return v },
    writable: true, configurable: true,
  })
  if (!p.getOrInsertComputed) Object.defineProperty(p, 'getOrInsertComputed', {
    value(k, f) { if (this.has(k)) return this.get(k); const v = f(k); this.set(k, v); return v },
    writable: true, configurable: true,
  })
}
