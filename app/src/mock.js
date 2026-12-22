// Demo data for UI features whose backend doesn't exist yet, and for running in a plain browser.
// Workers may ADD exports here (append at the end of the file, under a comment with your worker name).
import { collate } from './i18n.js'
export function rnd(s) { const x = Math.sin(s * 9301 + 49297) * 233280; return x - Math.floor(x) }
export function hash(str) { let h = 0; for (const c of String(str)) h = (h * 31 + c.charCodeAt(0)) | 0; return Math.abs(h) }

const SEED = [
  ['三体', '刘慈欣', '地球往事', 1, ['科幻', '小说']], ['黑暗森林', '刘慈欣', '地球往事', 2, ['科幻', '小说']],
  ['死神永生', '刘慈欣', '地球往事', 3, ['科幻', '小说']], ['活着', '余华', '', 0, ['小说']],
  ['人类简史', '尤瓦尔·赫拉利', '', 0, ['历史', '非虚构']], ['百年孤独', '加西亚·马尔克斯', '', 0, ['小说']],
  ['红楼梦', '曹雪芹', '', 0, ['小说', '古典']], ['The Left Hand of Darkness', 'Ursula K. Le Guin', 'Hainish Cycle', 4, ['Sci-Fi']],
  ['Dune', 'Frank Herbert', 'Dune', 1, ['Sci-Fi']], ['思考，快与慢', '丹尼尔·卡尼曼', '', 0, ['心理', '非虚构']],
  ['沉默的大多数', '王小波', '', 0, ['随笔']], ['Pride and Prejudice', 'Jane Austen', '', 0, ['Classic', 'Fiction']],
]
const W1 = ['夜', '海', '山', '风', '雪', '光', '城', '河', '梦', '月', '星', '雨'], W2 = ['之歌', '的边界', '往事', '纪年', '笔记', '之书', '旅人', '史', '的孩子', '与诗']
const AU = ['林小雨', '陈默', '周远', '苏晴', '王一川', 'Mara Lindqvist', 'Theo Okafor', 'Ines Duarte', 'Kenji Ward']
const TAGS = ['小说', '科幻', '历史', '哲学', '经济', '心理', '传记', '诗歌', 'Fantasy', 'Programming', 'Design', '非虚构']
const FM = [['EPUB'], ['EPUB', 'PDF'], ['AZW3'], ['PDF'], ['MOBI'], ['EPUB', 'MOBI'], ['TXT']]

const N = 5000
export const books = Array.from({ length: N }, (_, i) => {
  let b
  if (i < SEED.length) { const s = SEED[i]; b = { title: s[0], authors: [s[1]], series: s[2], series_index: s[3], tags: s[4] } }
  else {
    b = { title: W1[Math.floor(rnd(i + 1) * W1.length)] + W2[Math.floor(rnd(i + 2) * W2.length)], authors: [AU[Math.floor(rnd(i + 3) * AU.length)]] }
    b.series = rnd(i + 4) < .12 ? b.title.slice(0, 1) + '系列' : ''; b.series_index = b.series ? 1 + Math.floor(rnd(i + 5) * 6) : 0
    b.tags = [...new Set([TAGS[Math.floor(rnd(i + 6) * TAGS.length)], ...(rnd(i + 7) < .4 ? [TAGS[Math.floor(rnd(i + 8) * TAGS.length)]] : [])])]
  }
  b.id = N - i; b.cover = false; b.v = 0
  b.rating = Math.floor(rnd(i + 9) * 6) * 2
  b.formats = FM[Math.floor(rnd(i + 12) * FM.length)]
  b.pubdate = `${1950 + Math.floor(rnd(i + 20) * 75)}-01-01`
  b.timestamp = new Date(Date.UTC(2026, 11, 20) - i * 3600e3 * 7).toISOString()
  return b
})
const byId = new Map(books.map(b => [b.id, b]))

export function libWindow({ sort, query, offset, limit }) {
  let list = books
  if (query) { const q = query.toLowerCase(); list = list.filter(b => (b.title + ' ' + b.authors.join(' ') + ' ' + b.tags.join(' ')).toLowerCase().includes(q)) }
  const cmp = { title: (a, b) => collate(a.title, b.title), author: (a, b) => collate(a.authors[0], b.authors[0]), pubdate: (a, b) => b.pubdate.localeCompare(a.pubdate) }[sort]
  if (cmp) list = list.slice().sort(cmp)
  return Promise.resolve({ total: list.length, offset, rust_ms: 0, rows: list.slice(offset, offset + limit).map(b => ({ id: b.id, title: b.title, authors: b.authors.join(' & '), cover: b.cover, v: b.v })) })
}

export function bookDetail(id) {
  const b = byId.get(id) || { ...books[0], id, title: `Book ${id}` }
  return Promise.resolve({
    id: b.id, title: b.title, sort: b.title, authors: b.authors, author_sort: b.authors[0], series: b.series || null, series_index: b.series_index,
    tags: b.tags, publisher: '示例出版社', pubdate: b.pubdate, timestamp: b.timestamp, last_modified: b.timestamp, languages: ['zho'],
    formats: b.formats.map(fmt => ({ fmt, size: 300000 + hash(b.title + fmt) % 4000000 })), rating: b.rating,
    identifiers: { isbn: '978' + String(hash(b.title)).padStart(10, '0').slice(0, 10) },
    comments: `<p>《${b.title}》的内容简介（示例数据）。这里会显示 Calibre 中保存的书籍简介 HTML。</p>`,
    path: `${b.authors[0]}/${b.title} (${b.id})`, has_cover: false, v: 0, demo: true,
  })
}

/** Deterministic demo reading state per book id (real store arrives with M2 sidecar DB). */
export function readingMeta(id) {
  const st = rnd(id + 10)
  const status = st < .04 ? 'reading' : st < .30 ? 'done' : st < .40 ? 'want' : ''
  return {
    status, progress: status === 'reading' ? Math.floor(5 + rnd(id + 11) * 90) : status === 'done' ? 100 : 0,
    notes: status ? Math.floor(rnd(id + 13) * 30) : 0, onDevice: rnd(id + 14) < .06,
    lastRead: status === 'reading' ? Math.floor(rnd(id + 15) * 20) : null, // days ago
  }
}

/** Generated cover style (UI.md §8: colour block + serif title). */
export function genCover(title, author) {
  const h = hash(title + (author || '')) % 360
  return { hue: h, style: hash(title) % 3, bg: `linear-gradient(160deg,hsl(${h} 32% 46%),hsl(${(h + 24) % 360} 38% 30%))` }
}

export const shelves = [{ id: 'l1', name: '2026 想读', n: 18 }, { id: 'l2', name: '给孩子的书', n: 7 }]
export const smartShelves = [{ id: 's1', name: '高分科幻', rule: 'tag:科幻 rating:>=8' }, { id: 's2', name: '有笔记的书', rule: 'has:notes' }]
export const devices = [
  { id: 'kindle', name: 'Kindle Paperwhite', kind: 'usb', connected: true, free: '5.1 GB', total: '7.2 GB', books: 214, formats: ['AZW3', 'MOBI', 'PDF'] },
  { id: 'stk', name: 'Send to Kindle', kind: 'email', connected: true, address: 'you_xxx@kindle.com' },
  { id: 'kobo', name: 'Kobo Clara', kind: 'usb', connected: false, lastSeen: '3 天前' },
]
export const HL_COLORS = { yellow: '#F6D365', green: '#A8D5A2', blue: '#9CC3E6', pink: '#F2A7B8', purple: '#C5B3E6' }
export const notes = Array.from({ length: 40 }, (_, i) => {
  const b = books[i % 8]
  return {
    id: 'n' + i, bookId: b.id, bookTitle: b.title, author: b.authors[0], chapter: `第 ${1 + (i % 12)} 章`,
    color: Object.keys(HL_COLORS)[i % 5],
    text: ['给岁月以文明，而不是给文明以岁月。', '弱小和无知不是生存的障碍，傲慢才是。', '人是为了活着本身而活着，而不是为了活着之外的任何事物所活着。',
      'It is good to have an end to journey toward; but it is the journey that matters, in the end.', '我们所有的不快乐，都来自不能独自待在房间里。'][i % 5],
    note: i % 3 === 0 ? '这一段值得反复读。' : '', at: new Date(Date.UTC(2026, 11, 20) - i * 86400e3 * 1.7).toISOString(),
  }
})
