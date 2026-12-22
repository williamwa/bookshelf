// M3 send (F-302 Send to Kindle, F-305 convert): entry points + backend error text.
// Overlays: 'kindle' (SendKindleDialog), 'convert' (ConvertDialog); props {ids}.
import { get, openOverlay } from '../../store.js'
import { toast } from '../../ui/kit.jsx'
import { t } from '../../i18n.js'

export const CALIBRE_URL = 'https://calibre-ebook.com/download'
export const AMAZON_HELP = 'https://www.amazon.com/sendtokindle/email'

const ids = x => (Array.isArray(x) ? x : x != null ? [x] : get().selection || []).filter(v => v != null)
export function openKindle(x) { const v = ids(x); if (v.length) openOverlay('kindle', { ids: v }); else toast(t('没有选中的书')) }
export function openConvert(x) { const v = ids(x); if (v.length) openOverlay('convert', { ids: v }); else toast(t('没有选中的书')) }

export const fmtMB = b => (b / 1048576).toFixed(b >= 10 * 1048576 ? 0 : 1) + ' MB'
