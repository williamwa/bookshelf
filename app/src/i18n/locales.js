// Locale registry: every UI language Bookshelf ships.
// Adding a language = one row here + one src/i18n/<code>.json (see docs/M1-PROGRESS.md "Slice 6").
//   code     store/file code (also the name of src/i18n/<code>.json; 'zh' is the source and has no file)
//   name     native name, shown in the language picker
//   intl     BCP 47 tag for Intl.* (dates, numbers, plural rules)
//   html     value for <html lang> — picks CJK glyph variants (ja vs zh-Hans vs zh-Hant vs ko)
//   dir      'ltr' | 'rtl'
//   fallback 'en' (missing key → English → Chinese source) or null (→ source; zh variants)
//   font     optional { ui, serif } CSS stacks; default is the Simplified-Chinese-friendly stack in base.css

const SYS = '-apple-system,BlinkMacSystemFont,"SF Pro Text","Segoe UI"'
const F = {
  zhHant: { ui: `${SYS},"PingFang TC","Microsoft JhengHei UI","Noto Sans CJK TC",sans-serif`, serif: '"New York","Songti TC","Source Han Serif TC","Noto Serif CJK TC",Georgia,serif' },
  zhHK: { ui: `${SYS},"PingFang HK","Microsoft JhengHei UI","Noto Sans CJK HK","Noto Sans CJK TC",sans-serif`, serif: '"New York","Songti TC","Source Han Serif HC","Noto Serif CJK TC",Georgia,serif' },
  ja: { ui: `${SYS},"Hiragino Sans","Hiragino Kaku Gothic ProN","Yu Gothic UI","Meiryo UI","Noto Sans CJK JP",sans-serif`, serif: '"New York","Hiragino Mincho ProN","Yu Mincho","Source Han Serif JP","Noto Serif CJK JP",Georgia,serif' },
  ko: { ui: `${SYS},"Apple SD Gothic Neo","Malgun Gothic","Noto Sans CJK KR",sans-serif`, serif: '"New York","AppleMyungjo","Batang","Noto Serif CJK KR",Georgia,serif' },
  ar: { ui: `${SYS},"SF Arabic","Geeza Pro","Segoe UI","Noto Sans Arabic",Tahoma,"PingFang SC",sans-serif`, serif: '"New York","Al Nile","Noto Naskh Arabic","Times New Roman",serif' },
}

export const LOCALES = [
  { code: 'zh', name: '简体中文', intl: 'zh-CN', html: 'zh-Hans', dir: 'ltr', fallback: null },
  { code: 'zh-TW', name: '繁體中文（台灣）', intl: 'zh-TW', html: 'zh-Hant-TW', dir: 'ltr', fallback: null, font: F.zhHant },
  { code: 'zh-HK', name: '繁體中文（香港）', intl: 'zh-HK', html: 'zh-Hant-HK', dir: 'ltr', fallback: null, font: F.zhHK },
  { code: 'en', name: 'English', intl: 'en-US', html: 'en', dir: 'ltr', fallback: null },
  { code: 'ja', name: '日本語', intl: 'ja', html: 'ja', dir: 'ltr', fallback: 'en', font: F.ja },
  { code: 'ko', name: '한국어', intl: 'ko', html: 'ko', dir: 'ltr', fallback: 'en', font: F.ko },
  { code: 'de', name: 'Deutsch', intl: 'de', html: 'de', dir: 'ltr', fallback: 'en' },
  { code: 'fr', name: 'Français', intl: 'fr', html: 'fr', dir: 'ltr', fallback: 'en' },
  { code: 'es', name: 'Español', intl: 'es', html: 'es', dir: 'ltr', fallback: 'en' },
  { code: 'pt-BR', name: 'Português (Brasil)', intl: 'pt-BR', html: 'pt-BR', dir: 'ltr', fallback: 'en' },
  { code: 'it', name: 'Italiano', intl: 'it', html: 'it', dir: 'ltr', fallback: 'en' },
  { code: 'nl', name: 'Nederlands', intl: 'nl', html: 'nl', dir: 'ltr', fallback: 'en' },
  { code: 'pl', name: 'Polski', intl: 'pl', html: 'pl', dir: 'ltr', fallback: 'en' },
  { code: 'ru', name: 'Русский', intl: 'ru', html: 'ru', dir: 'ltr', fallback: 'en' },
  { code: 'uk', name: 'Українська', intl: 'uk', html: 'uk', dir: 'ltr', fallback: 'en' },
  { code: 'tr', name: 'Türkçe', intl: 'tr', html: 'tr', dir: 'ltr', fallback: 'en' },
  { code: 'vi', name: 'Tiếng Việt', intl: 'vi', html: 'vi', dir: 'ltr', fallback: 'en' },
  { code: 'id', name: 'Bahasa Indonesia', intl: 'id', html: 'id', dir: 'ltr', fallback: 'en' },
  // Latin digits: not every number in the UI goes through Intl, so mixing digit systems would look broken.
  { code: 'ar', name: 'العربية', intl: 'ar-u-nu-latn', html: 'ar', dir: 'rtl', fallback: 'en', font: F.ar },
]

export const SOURCE = 'zh'
export const byCode = Object.fromEntries(LOCALES.map(l => [l.code, l]))

/** Plural category for `n` in a locale ('one' | 'few' | 'many' | 'other' …). */
const PR = {}
export function pluralCategory(code, n) {
  const l = byCode[code] || byCode.en
  return (PR[l.code] ||= new Intl.PluralRules(l.intl)).select(n)
}

/** Best registry match for a list of BCP 47 tags (navigator.languages), or null. */
export function matchLocale(tags) {
  for (const raw of tags || []) {
    const tag = String(raw).toLowerCase()
    if (/^zh\b/.test(tag)) {
      if (/-(hk|mo)\b/.test(tag)) return 'zh-HK'
      if (/-(tw|hant)\b/.test(tag)) return 'zh-TW'
      return 'zh'
    }
    const exact = LOCALES.find(l => l.code.toLowerCase() === tag)
    if (exact) return exact.code
    const base = tag.split('-')[0]
    if (base === 'pt') return 'pt-BR'
    const b = LOCALES.find(l => l.code.split('-')[0] === base)
    if (b) return b.code
  }
  return null
}
