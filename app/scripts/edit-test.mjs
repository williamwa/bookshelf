// Unit tests for src/screens/library/editModel.js (F-203 metadata editing): `node scripts/edit-test.mjs`
import assert from 'node:assert/strict'
import { splitList, splitAuthors, normDate, dateOf, simpleHtml, descToText, textToDesc, fromBook, validate, diff, isbnOk, emptyBatch, batchPayload, validateBatch } from '../src/screens/library/editModel.js'

let n = 0
const test = (name, f) => { try { f(); n++ } catch (e) { console.log('FAIL: ' + name); throw e } }

test('splitList', () => {
  assert.deepEqual(splitList('a, b，c、d;; A '), ['a', 'b', 'c', 'd'])
  assert.deepEqual(splitList(''), [])
  assert.deepEqual(splitAuthors('Tolkien, J. R. R. & 鲁迅\n老舍'), ['Tolkien, J. R. R.', '鲁迅', '老舍'])
})
test('normDate', () => {
  assert.equal(normDate('2020'), '2020-01-01')
  assert.equal(normDate('2020-5'), '2020-05-01')
  assert.equal(normDate('2020/5/3'), '2020-05-03')
  assert.equal(normDate('2020年5月3日'), '2020-05-03')
  assert.equal(normDate(''), '')
  assert.equal(normDate('2020-13-01'), null)
  assert.equal(normDate('2021-02-29'), null)
  assert.equal(normDate('2024-02-29'), '2024-02-29')
  assert.equal(normDate('13/45/x'), null)
  assert.equal(normDate('0999'), null)
  assert.equal(dateOf('2020-01-02 00:00:00+00:00'), '2020-01-02')
  assert.equal(dateOf('0101-01-01T00:00:00+00:00'), '')
  assert.equal(dateOf(null), '')
})
test('description round trip', () => {
  assert.ok(simpleHtml('<p>a</p><div>b<br/>c</div>'))
  assert.ok(!simpleHtml('<p><b>a</b></p>'))
  assert.equal(descToText('<p>One &amp; two</p><p>Three<br>four</p>'), 'One & two\n\nThree\nfour')
  assert.equal(textToDesc('One & two\n\nThree\nfour'), '<p>One &amp; two</p><p>Three<br>four</p>')
  assert.equal(textToDesc('  '), '')
  assert.equal(descToText(textToDesc('a <b> c\n\nd')), 'a <b> c\n\nd')
})
test('isbn', () => {
  assert.ok(isbnOk('978-7-02-000220-7')); assert.ok(isbnOk('7-02-000220-X')); assert.ok(!isbnOk('12345'))
})

const book = {
  id: 1, title: 'The Hobbit', title_sort: 'Hobbit, The', authors: [['J. R. R. Tolkien', 'Tolkien, J. R. R.']], author_sort: 'Tolkien, J. R. R.',
  series: [['Middle-earth', 1]], tags: ['fantasy'], languages: ['en'], identifiers: [['isbn', '9780261103283']], publisher: 'Allen & Unwin',
  pubdate: '1937-09-21 00:00:00+00:00', description: '<p>In a hole</p>', rating: 8,
}
test('fromBook + no-op diff', () => {
  const o = fromBook(book)
  assert.equal(o.series, 'Middle-earth'); assert.equal(o.series_index, '1'); assert.equal(o.rating, 4); assert.equal(o.pubdate, '1937-09-21')
  assert.equal(o.description, 'In a hole'); assert.ok(o.descPlain)
  assert.deepEqual(validate(o), {})
  assert.deepEqual(diff(o, structuredClone(o)), {})
  // whitespace-only edits are not changes
  assert.deepEqual(diff(o, { ...o, title: ' The Hobbit ', description: 'In a hole\n' }), {})
})
test('diff shapes', () => {
  const o = fromBook(book)
  const f = { ...structuredClone(o), title: 'Hobbit', authors: ['Tolkien', '佚名'], series: 'ME', series_index: '2.5', tags: ['a', 'A', 'b'],
    pubdate: '1937', languages: 'en, zh', rating: 5, identifiers: [{ scheme: 'ISBN', value: '9780261103283' }, { scheme: 'douban', value: '123' }],
    description: 'x < y\n\nz' }
  assert.deepEqual(diff(o, f), {
    title: 'Hobbit', authors: ['Tolkien', '佚名'], series: [{ name: 'ME', index: 2.5 }], tags: ['a', 'b'], pubdate: '1937-01-01',
    languages: ['en', 'zh'], rating: 10, identifiers: { isbn: '9780261103283', douban: '123' }, description: '<p>x &lt; y</p><p>z</p>',
  })
  // clearing
  assert.deepEqual(diff(o, { ...structuredClone(o), series: '', pubdate: '', description: '', publisher: '', identifiers: [], tags: [] }),
    { series: null, pubdate: null, description: null, publisher: '', identifiers: {}, tags: [] })
  // sort names only when touched
  assert.deepEqual(diff(o, { ...structuredClone(o), title_sort: 'Hobbit' }), { title_sort: 'Hobbit' })
  assert.deepEqual(diff(o, { ...structuredClone(o), title_sort: '' }), {})
  // complex HTML is edited raw
  const r = fromBook({ ...book, description: '<p><b>bold</b></p>' })
  assert.ok(!r.descPlain); assert.equal(r.description, '<p><b>bold</b></p>')
  assert.deepEqual(diff(r, { ...r, description: '<p><i>it</i></p>' }), { description: '<p><i>it</i></p>' })
})
test('validate', () => {
  const o = fromBook(book)
  assert.deepEqual(validate({ ...o, title: '  ' }), { title: 'title_empty' })
  assert.deepEqual(validate({ ...o, series_index: 'abc' }), { series_index: 'index_nan' })
  assert.deepEqual(validate({ ...o, series: '', series_index: 'abc' }), {})
  assert.deepEqual(validate({ ...o, pubdate: '2020-13-45' }), { pubdate: 'date_bad' })
  assert.deepEqual(validate({ ...o, identifiers: [{ scheme: 'isbn', value: '123' }] }), { id0: 'isbn_bad' })
  assert.deepEqual(validate({ ...o, identifiers: [{ scheme: 'a', value: '1' }, { scheme: 'A', value: '2' }] }), { id1: 'id_dup' })
  assert.deepEqual(validate({ ...o, identifiers: [{ scheme: '', value: '1' }, { scheme: 'x y', value: '1' }, { scheme: 'k', value: ' ' }, { scheme: '', value: '' }] }),
    { id0: 'id_scheme', id1: 'id_scheme_bad', id2: 'id_value' })
})
test('batch payload', () => {
  assert.equal(batchPayload(emptyBatch()), null)
  const b = { ...emptyBatch(), authors: 'A & B', publisher: ' P ', languages: 'zh', rating: 0, series: 'S', seriesStart: '', addTags: ['x', 'x'], removeTags: ['y'] }
  assert.deepEqual(batchPayload(b), { set: { authors: ['A', 'B'], publisher: 'P', languages: ['zh'], rating: 0 }, add_tags: ['x'], remove_tags: ['y'], series: { name: 'S', start: 1, step: 1 } })
  assert.deepEqual(batchPayload({ ...emptyBatch(), series: 'S', seriesStart: '3' }).series, { name: 'S', start: 3, step: 1 })
  assert.deepEqual(validateBatch({ ...emptyBatch(), series: 'S', seriesStart: 'x' }), { seriesStart: 'index_nan' })
})
console.log(`[edit-test] ${n} tests passed`)
