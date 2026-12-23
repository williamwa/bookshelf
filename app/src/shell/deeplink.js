// shelfmere://open?book=<uuid>&loc=<cfi> back-links (from notes export). Rust parses and queues them
// (src-tauri/src/deeplink.rs); here the queue is drained on start and on every `deeplink` event, the book is
// looked up in the open library and the reader opens at the CFI. Only the newest link of a batch is opened.
import { nav } from '../store.js'
import { toast } from '../ui/kit.jsx'
import { errMsg } from '../errors.js'
import { isTauri, deeplinkTake, deeplinkResolve, onDeeplink } from '../api.js'

let started = false, busy = Promise.resolve()

async function drain() {
  const items = await deeplinkTake().catch(() => [])
  const last = items[items.length - 1]
  if (!last) return
  if (last.error) { toast(errMsg(last.error), { icon: 'x', ms: 5000 }); return }
  try {
    const b = await deeplinkResolve(last.book)
    nav('reader', { id: b.id, title: b.title, ...(last.loc ? { cfi: last.loc } : {}) })
  } catch (e) { toast(errMsg(e), { icon: 'x', ms: 6000 }) }
}

export function initDeeplink() {
  if (!isTauri || started) return
  started = true
  const run = () => { busy = busy.then(drain, drain) }
  onDeeplink(run)
  run()
}
