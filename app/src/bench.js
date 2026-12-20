// In-app benchmark drivers. Results go back to Rust via `bench_report`.
import { flushSync } from 'react-dom'

export function stats(arr) {
  if (!arr.length) return null
  const v = [...arr].sort((a, b) => a - b)
  const q = p => v[Math.min(v.length - 1, Math.round((v.length - 1) * p))]
  return { n: v.length, mean: v.reduce((a, b) => a + b, 0) / v.length, p50: q(0.5), p95: q(0.95), p99: q(0.99), max: v[v.length - 1] }
}

const frame = () => new Promise(r => requestAnimationFrame(r))

/// Yield to the event loop without timers (hidden pages throttle setTimeout).
export const yieldTask = () => new Promise(r => {
  const ch = new MessageChannel()
  ch.port1.onmessage = () => r()
  ch.port2.postMessage(0)
})
// Idle gap between keystrokes; timer-free when hidden.
const gapWait = async ms => {
  if (document.visibilityState === 'visible') return new Promise(r => setTimeout(r, ms))
  const end = performance.now() + ms
  while (performance.now() < end) await yieldTask()
}

/// Next painted frame, or a 200ms timeout when the page is hidden (locked
/// screen / occluded window: WebKit pauses rAF). Returns true if painted.
export const nextPaint = () => new Promise(r => {
  if (document.visibilityState !== 'visible') return yieldTask().then(() => r(false))
  const to = setTimeout(() => r(false), 200)
  requestAnimationFrame(() => setTimeout(() => { clearTimeout(to); r(true) }, 0))
})

// Measure the display's frame interval while idle.
async function refreshInterval(ms = 1000) {
  const d = []
  let last = await frame()
  const end = last + ms
  while (last < end) {
    const t = await frame()
    d.push(t - last)
    last = t
  }
  return stats(d).p50
}

/// Programmatic constant-velocity scroll (main-thread driven: a pessimistic
/// proxy for wheel/trackpad scrolling, which WebKit/Chromium scroll on the
/// compositor thread). Records rAF-to-rAF frame times.
export async function runScrollBench(el, coverLatency, params) {
  if (document.visibilityState !== 'visible') return runScrollProxy(el, coverLatency, params)
  const speeds = params.speeds ?? [1500, 6000]
  const seconds = params.seconds ?? 8
  const interval = await refreshInterval()
  const out = { refresh_interval_ms: interval, refresh_hz: 1000 / interval, runs: [] }
  for (const speed of speeds) {
    el.scrollTop = 0
    await frame(); await frame()
    coverLatency.samples = []
    coverLatency.on = true
    const dts = []
    let last = await frame()
    const start = last
    let pos = 0
    while (last - start < seconds * 1000) {
      const t = await frame()
      const dt = t - last
      dts.push(dt)
      last = t
      pos += (speed * dt) / 1000
      if (pos > el.scrollHeight - el.clientHeight) pos = 0
      el.scrollTop = pos
    }
    coverLatency.on = false
    const dur = last - start
    const budget = interval * 1.5
    // covers still on screen without an image after the run
    const missing = [...document.querySelectorAll('.cover')].filter(c => c.getBoundingClientRect().top < innerHeight && !c.querySelector('img')?.complete).length
    out.runs.push({
      speed_px_s: speed,
      seconds: dur / 1000,
      frames: dts.length,
      fps: (dts.length * 1000) / dur,
      frame_ms: stats(dts),
      dropped_pct: (100 * dts.filter(d => d > budget).length) / dts.length,
      long_frames_50ms: dts.filter(d => d > 50).length,
      cover_latency_ms: stats(coverLatency.samples),
      cover_latency_le_100ms_pct: coverLatency.samples.length ? (100 * coverLatency.samples.filter(x => x <= 100).length) / coverLatency.samples.length : null,
      covers_loaded: coverLatency.samples.length,
      visible_without_cover_at_end: missing,
    })
    await new Promise(r => setTimeout(r, 300))
  }
  return out
}

/// Types each query one character at a time; measures keystroke → painted results.
export async function runSearchBench(typeChar, params) {
  const queries = params.queries ?? ['sherlock', 'dickens', 'history of', '红楼', '小说', '张']
  const gap = params.gap_ms ?? 120
  const per = []
  const all = []
  for (const q of queries) {
    const steps = []
    for (let i = 1; i <= [...q].length; i++) {
      const prefix = [...q].slice(0, i).join('')
      if (params.debug) blog('type ' + prefix)
      const r = await typeChar(prefix)
      if (params.debug) blog('done ' + prefix + ' ' + r.ms)
      steps.push({ q: prefix, ...r })
      all.push(r.ms)
      await gapWait(gap)
    }
    per.push({ query: q, steps })
    await typeChar('')
    await gapWait(gap)
  }
  return { visibility: document.visibilityState, keystroke_to_paint_ms: stats(all), per_query: per }
}

/// Hidden-page fallback (locked screen / occluded window): no rAF, no paint,
/// so fps cannot be measured. Instead step the same virtualized scroll at
/// 60 steps per simulated second and time each step's main-thread work:
/// scroll event → virtualizer → React commit → forced style+layout.
/// Excludes raster/composite/GPU — a lower bound on frame cost, not fps.
async function runScrollProxy(el, coverLatency, params) {
  const speeds = params.speeds ?? [1500, 6000]
  const steps = params.proxy_steps ?? 240
  const out = { mode: 'hidden-proxy', note: 'synchronous main-thread work per simulated 60Hz frame (scroll→virtualizer→React commit→layout); paint/raster/composite/image decode NOT included', runs: [] }
  for (const speed of speeds) {
    el.scrollTop = 0
    el.dispatchEvent(new Event('scroll'))
    await yieldTask(); await yieldTask()
    coverLatency.samples = []
    coverLatency.on = true
    const work = []
    let pos = 0
    for (let i = 0; i < steps; i++) {
      const t = performance.now()
      pos += speed / 60
      if (pos > el.scrollHeight - el.clientHeight) pos = 0
      // synchronous: no task hops inside the timed region, so the hidden
      // process's scheduler throttling does not pollute the measurement
      flushSync(() => {
        el.scrollTop = pos
        el.dispatchEvent(new Event('scroll'))
      })
      void document.body.offsetHeight     // force style + layout
      el.querySelector('.row')?.getBoundingClientRect()
      const w = performance.now() - t
      work.push(w)
      await yieldTask() // let image loads / onload handlers run; not timed
      if (params.debug && i % 20 === 0) blog(`proxy ${speed} step ${i} work ${w.toFixed(1)}`)
    }
    coverLatency.on = false
    out.runs.push({
      speed_px_s: speed,
      steps,
      step_work_ms: stats(work),
      over_budget_pct: (100 * work.filter(w => w > 1000 / 60).length) / work.length,
      cover_latency_ms: stats(coverLatency.samples),
      cover_latency_le_100ms_pct: coverLatency.samples.length ? (100 * coverLatency.samples.filter(x => x <= 100).length) / coverLatency.samples.length : null,
      covers_loaded: coverLatency.samples.length,
    })
  }
  return out
}
