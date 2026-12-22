// Library search syntax (F-105), mirrored from crates/bs-calibre/src/search.rs `parse`.
// The backend does the matching; this side only splits the query into clauses
// for the filter chips, the highlight term and the browser mock.
//   author: title: tag: series: publisher: isbn: format: rating:>=4
//   "quoted phrase"   -negation   field:=exact   field:="exact phrase"

export const FIELDS = ['title', 'author', 'tag', 'series', 'publisher', 'isbn', 'rating', 'format']
const ALIAS = { authors: 'author', tags: 'tag', formats: 'format' }

/** → [{start, end, neg, field ('' = any), value, exact, phrase}]; start/end index into `q`. */
export function parseQuery(q) {
  const s = String(q || ''), n = s.length, out = []
  let i = 0
  while (i < n) {
    while (i < n && /\s/.test(s[i])) i++
    if (i >= n) break
    const start = i
    let neg = false
    if (s[i] === '-' && i + 1 < n && !/\s/.test(s[i + 1])) { neg = true; i++ }
    let field = ''
    const m = /^([A-Za-z]+):/.exec(s.slice(i))
    if (m) {
      const f = ALIAS[m[1].toLowerCase()] || m[1].toLowerCase()
      if (FIELDS.includes(f)) { field = f; i += m[0].length }
    }
    let exact = false
    if (field && field !== 'rating' && s[i] === '=' && s[i + 1] === '"') { exact = true; i++ }
    let value, phrase = false
    if (s[i] === '"') {
      const e = s.indexOf('"', i + 1)
      value = s.slice(i + 1, e < 0 ? n : e); i = e < 0 ? n : e + 1; phrase = true
    } else {
      const b = i
      while (i < n && !/\s/.test(s[i])) i++
      value = s.slice(b, i)
    }
    value = value.trim()
    if (field && field !== 'rating' && value.startsWith('=')) { exact = true; value = value.slice(1).trim() }
    if (value) out.push({ start, end: i, neg, field, value, exact, phrase })
  }
  return out
}

/** `q` without clause `c` (as returned by parseQuery(q)). */
export function removeClause(q, c) {
  return (q.slice(0, c.start) + ' ' + q.slice(c.end)).replace(/\s+/g, ' ').trim()
}

/** True when the query uses any syntax beyond plain words. */
export const hasSyntax = cs => cs.some(c => c.field || c.neg || c.phrase) || cs.length > 1

/** The term worth highlighting in titles/authors: first positive any/title/author clause. */
export function highlightTerm(q) {
  const c = parseQuery(q).find(c => !c.neg && (c.field === '' || c.field === 'title' || c.field === 'author'))
  return c ? c.value : ''
}

/** Rough client-side match for the browser mock (no folding, no pinyin). */
export function mockMatch(b, cs) {
  const lc = x => String(x ?? '').toLowerCase()
  const fieldText = {
    '': [b.title, ...b.authors, ...(b.tags || []), b.series || ''],
    title: [b.title], author: b.authors, tag: b.tags || [], series: [b.series || ''], publisher: [''], isbn: [''],
    format: b.formats || [],
  }
  return cs.every(c => {
    let hit
    if (c.field === 'rating') {
      const m = /^(>=|<=|>|<|=)?\s*(\d+(?:\.\d+)?)/.exec(c.value), r = (b.rating || 0) / 2
      if (!m) return true
      const x = +m[2]
      hit = { '>=': r >= x, '<=': r <= x, '>': r > x, '<': r < x }[m[1]] ?? Math.abs(r - x) < 0.26
    } else {
      const v = lc(c.value)
      hit = fieldText[c.field].some(f => (c.exact ? lc(f) === v : lc(f).includes(v)))
    }
    return c.neg ? !hit : hit
  })
}
