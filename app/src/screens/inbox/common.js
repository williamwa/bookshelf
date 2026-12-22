// Shared labels/formatting for the Inbox, merge and online dialogs (M2 slice 5).
import { t } from '../../i18n.js'

export const FIELD = () => ({
  title: t('书名'), authors: t('作者'), series: t('丛书'), tags: t('标签'), languages: t('语言'), publisher: t('出版社'),
  pubdate: t('出版日期'), description: t('简介'), identifiers: t('标识符'), rating: t('评分'), cover: t('封面'),
})

export const RULE = () => ({
  filename: t('从文件名识别'), whitespace: t('空白与标点'), author_order: t('作者姓名顺序'), casing: t('大小写'),
  language: t('识别语言'), online: t('联网补全'), duplicate: t('可能重复'), broken: t('文件损坏'), import: t('导入失败'), weak: t('信息不足'),
})

export const DUP_WHY = () => ({ isbn: t('ISBN 相同'), exact: t('书名和作者相同'), title: t('书名相同'), fuzzy: t('书名相近') })

export const BROKEN_WHY = () => ({
  missing: t('文件不见了'), size: t('文件大小与记录不符'), unreadable: t('无法读取'), zip: t('压缩包已损坏'),
  container: t('EPUB 缺少 container.xml'), header: t('文件头不对，可能不是这种格式'),
})

const empty = v => v == null || v === '' || (Array.isArray(v) && !v.length) || (typeof v === 'object' && !Array.isArray(v) && !Object.keys(v).length)

/** Display a field value (shapes as in shelf_update). */
export function fmtVal(v, field) {
  if (empty(v)) return t('（空）')
  if (field === 'series' && Array.isArray(v)) return v.map(s => (Array.isArray(s) ? `${s[0]} #${s[1]}` : s.index != null ? `${s.name} #${s.index}` : s.name)).join('；')
  if (field === 'rating') return '★'.repeat(Math.round(v / 2)) || t('（空）')
  if (field === 'pubdate') return String(v).slice(0, 10)
  if (Array.isArray(v)) return v.map(x => (Array.isArray(x) ? x.join(':') : String(x))).join(' & ')
  if (typeof v === 'object') return Object.entries(v).map(([k, x]) => `${k}:${x}`).join(', ')
  return String(v)
}
export { empty as isEmpty }

/** Stable JSON-ish equality for small values. */
export const same = (a, b) => JSON.stringify(a ?? null) === JSON.stringify(b ?? null)
