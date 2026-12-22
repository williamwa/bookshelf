// Metadata editing (F-203): pure helpers shared by the inspector edit form and batch edit.
// No imports on purpose, so `node scripts/edit-test.mjs` can test it without a bundler.
// Shapes sent to Rust (bs-library edit::set_field): title, title_sort, authors:[name], author_sort,
// series:[{name, index}] | null, tags:[..], languages:[..], identifiers:{scheme: value}, publisher,
// pubdate:'YYYY-MM-DD' | null, description (HTML) | null, rating 0-10.

const LIST_SEP = /\s*[,，、;；\n]\s*/
const uniq = a => { const s = new Set(), o = []; for (const x of a) { const k = x.toLowerCase(); if (!s.has(k)) { s.add(k); o.push(x) } } return o }
/** "a, b，c、d" → ['a','b','c','d'] (trimmed, empty dropped, case-insensitive dedupe). */
export const splitList = (s, sep = LIST_SEP) => uniq(String(s ?? '').split(sep).map(x => x.trim()).filter(Boolean))
/** Authors are separated by '&' (Calibre convention) or new lines; commas stay inside names ("Tolkien, J. R. R."). */
export const splitAuthors = s => splitList(s, /\s*[&\n]\s*/)

// ---- dates ----
/** User date → 'YYYY-MM-DD' | '' (empty) | null (invalid). Accepts YYYY, YYYY-M, YYYY-M-D with - / . or 年月日. */
export function normDate(s) {
  s = String(s ?? '').trim()
  if (!s) return ''
  const m = /^(\d{4})(?:\s*[-/.年]\s*(\d{1,2})(?:\s*[-/.月]\s*(\d{1,2})\s*日?)?\s*月?)?$/.exec(s)
  if (!m) return null
  const y = +m[1], mo = m[2] ? +m[2] : 1, d = m[3] ? +m[3] : 1
  if (y < 1000 || mo < 1 || mo > 12 || d < 1) return null
  const dim = new Date(Date.UTC(y, mo, 0)).getUTCDate()
  if (d > dim) return null
  return `${m[1]}-${String(mo).padStart(2, '0')}-${String(d).padStart(2, '0')}`
}
/** Stored pubdate ('2020-01-01 00:00:00+00:00') → form value ('2020-01-01'); Calibre's "undefined" (0101) → ''. */
export const dateOf = v => { const s = String(v ?? '').slice(0, 10); return /^\d{4}-\d{2}-\d{2}$/.test(s) && +s.slice(0, 4) >= 1000 ? s : '' }

// ---- description: plain-text editing when the HTML is only paragraphs / line breaks ----
const ENT = { amp: '&', lt: '<', gt: '>', quot: '"', '#39': "'", apos: "'", nbsp: ' ' }
const unesc = s => s.replace(/&(amp|lt|gt|quot|#39|apos|nbsp);/g, (_, k) => ENT[k])
const esc = s => s.replace(/&/g, '&amp;').replace(/</g, '&lt;').replace(/>/g, '&gt;')
/** True if `html` uses no tags other than p / div / br (so it can be edited as plain text without loss). */
export const simpleHtml = html => [...String(html ?? '').matchAll(/<\/?\s*([a-zA-Z0-9]+)[^>]*>/g)].every(m => /^(p|div|br)$/i.test(m[1]))
export function descToText(html) {
  const s = String(html ?? '')
  if (!s) return ''
  return unesc(s.replace(/\r/g, '').replace(/\s*<br\s*\/?>\s*/gi, '\n').replace(/\s*<\/(p|div)>\s*<(p|div)[^>]*>\s*/gi, '\n\n')
    .replace(/<\/?(p|div)[^>]*>/gi, '')).trim()
}
export function textToDesc(text) {
  const s = String(text ?? '').replace(/\r/g, '').trim()
  if (!s) return ''
  return s.split(/\n{2,}/).map(p => '<p>' + esc(p.trim()).replace(/\n/g, '<br>') + '</p>').join('')
}

// ---- form <-> book ----
/** shelfBook() result → form state (all strings / arrays, ready for inputs). */
export function fromBook(b) {
  const plain = simpleHtml(b.description)
  return {
    title: b.title || '',
    title_sort: b.title_sort || '',
    authors: (b.authors || []).map(a => Array.isArray(a) ? a[0] : a).filter(Boolean),
    author_sort: b.author_sort || '',
    series: b.series?.[0]?.[0] || '',
    series_index: b.series?.[0] ? String(b.series[0][1]) : '',
    tags: [...(b.tags || [])],
    publisher: b.publisher || '',
    pubdate: dateOf(b.pubdate),
    languages: (b.languages || []).join(', '),
    rating: Math.round((b.rating || 0) / 2),
    identifiers: (b.identifiers || []).map(([scheme, value]) => ({ scheme, value })),
    descPlain: plain,
    description: plain ? descToText(b.description) : String(b.description || ''),
  }
}

/** Validation → {field: code}. Codes are translated by the UI (EditForm ERR table). */
export function validate(f) {
  const e = {}
  if (!f.title.trim()) e.title = 'title_empty'
  if (f.series.trim() && f.series_index.trim() !== '' && !(Number.isFinite(+f.series_index) && +f.series_index >= 0)) e.series_index = 'index_nan'
  if (f.pubdate.trim() && normDate(f.pubdate) === null) e.pubdate = 'date_bad'
  if (!(f.rating >= 0 && f.rating <= 5)) e.rating = 'rating_bad'
  const seen = new Set()
  f.identifiers.forEach((x, i) => {
    const k = x.scheme.trim().toLowerCase(), v = x.value.trim()
    if (!k && !v) return
    if (!k) { e['id' + i] = 'id_scheme'; return }
    if (!/^[a-z0-9_:.-]+$/.test(k)) { e['id' + i] = 'id_scheme_bad'; return }
    if (seen.has(k)) { e['id' + i] = 'id_dup'; return }
    seen.add(k)
    if (!v) { e['id' + i] = 'id_value'; return }
    if (k === 'isbn' && !isbnOk(v)) e['id' + i] = 'isbn_bad'
  })
  return e
}
/** ISBN-10 / ISBN-13 shape (hyphens and spaces ignored; checksum not enforced: real data has bad ones). */
export const isbnOk = v => { const s = String(v).replace(/[\s-]/g, ''); return /^\d{13}$/.test(s) || /^\d{9}[\dXx]$/.test(s) }

const same = (a, b) => JSON.stringify(a) === JSON.stringify(b)
const idObj = list => Object.fromEntries(list.filter(x => x.scheme.trim() && x.value.trim()).map(x => [x.scheme.trim().toLowerCase(), x.value.trim()]))

/** Fields that changed between the original form (`o`) and the edited one (`f`), in the Rust shapes.
 *  Sort fields are only sent when the user changed them, so the backend re-derives them otherwise. */
export function diff(o, f) {
  const d = {}
  const str = k => { const a = f[k].trim(); if (a !== o[k].trim()) d[k] = a }
  str('title'); str('publisher')
  if (f.title_sort.trim() && f.title_sort.trim() !== o.title_sort.trim()) d.title_sort = f.title_sort.trim()
  const au = f.authors.map(x => x.trim()).filter(Boolean)
  if (!same(au, o.authors)) d.authors = au
  if (f.author_sort.trim() && f.author_sort.trim() !== o.author_sort.trim()) d.author_sort = f.author_sort.trim()
  const sn = f.series.trim(), si = f.series_index.trim() === '' ? 1 : +f.series_index
  if (sn !== o.series || (sn && si !== (o.series_index === '' ? 1 : +o.series_index))) d.series = sn ? [{ name: sn, index: si }] : null
  const tg = uniq(f.tags.map(x => x.trim()).filter(Boolean))
  if (!same(tg, o.tags)) d.tags = tg
  const pd = normDate(f.pubdate)
  if (pd !== null && pd !== o.pubdate) d.pubdate = pd || null
  const lg = splitList(f.languages), lo = splitList(o.languages)
  if (!same(lg, lo)) d.languages = lg
  if (f.rating !== o.rating) d.rating = f.rating * 2
  const io = idObj(o.identifiers), ii = idObj(f.identifiers)
  if (!same(Object.entries(ii).sort(), Object.entries(io).sort())) d.identifiers = ii
  if (f.description.trim() !== o.description.trim()) {
    const v = f.descPlain ? textToDesc(f.description) : f.description.trim()
    d.description = v || null
  }
  return d
}

// ---- batch ----
/** Empty batch form. Blank / null fields mean "leave unchanged". */
export const emptyBatch = () => ({ authors: '', publisher: '', languages: '', rating: null, series: '', seriesStart: '1', addTags: [], removeTags: [] })
export function validateBatch(b) {
  const e = {}
  if (b.series.trim() && !(Number.isFinite(+b.seriesStart) && +b.seriesStart >= 0)) e.seriesStart = 'index_nan'
  if (b.rating != null && !(b.rating >= 0 && b.rating <= 5)) e.rating = 'rating_bad'
  return e
}
/** Batch form → shelf_batch payload {set, add_tags, remove_tags, series} or null when it changes nothing. */
export function batchPayload(b) {
  const set = {}
  const au = splitAuthors(b.authors)
  if (au.length) set.authors = au
  if (b.publisher.trim()) set.publisher = b.publisher.trim()
  const lg = splitList(b.languages)
  if (lg.length) set.languages = lg
  if (b.rating != null) set.rating = b.rating * 2
  const p = { set, add_tags: uniq(b.addTags), remove_tags: uniq(b.removeTags) }
  if (b.series.trim()) p.series = { name: b.series.trim(), start: b.seriesStart.trim() === '' ? 1 : +b.seriesStart, step: 1 }
  return Object.keys(set).length || p.add_tags.length || p.remove_tags.length || p.series ? p : null
}
