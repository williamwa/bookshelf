// PLACEHOLDER overlay — to be replaced by worker.
import { closeOverlay } from '../store.js'
export function CommandPalette() { return <div className="overlay" onClick={closeOverlay}><div className="dialog" style={{ padding: 40 }}>命令面板 · 开发中</div></div> }
