// Reader constants shared by the chrome and both engines (UI.md §2.2 reader themes, highlight palette).
import { HL_COLORS } from '../../mock.js'
import { t } from '../../i18n.js'

export const HL = HL_COLORS // {yellow, green, blue, pink, purple} → hex
export const HL_KEYS = Object.keys(HL)
// Labels are getters so they re-translate on every read (language can change at runtime).
export const HL_NAMES = {
  get yellow() { return t('重要') }, get green() { return t('可用于写作') }, get blue() { return t('概念') },
  get pink() { return t('质疑') }, get purple() { return t('灵感') },
}

export const THEMES = {
  light: { get label() { return t('浅') }, bg: '#FFFFFF', fg: '#1F1F1F', dark: false },
  paper: { get label() { return t('纸') }, bg: '#F4ECD8', fg: '#3B3224', dark: false },
  dark: { get label() { return t('深') }, bg: '#1E1E1E', fg: '#D6D2CA', dark: true },
  black: { get label() { return t('纯黑') }, bg: '#000000', fg: '#BDB8AF', dark: true },
}

export const FONTS = {
  serif: { get label() { return t('宋体（衬线）') }, css: '"Songti SC","Source Han Serif SC","Noto Serif CJK SC","STSong",Georgia,serif' },
  sans: { get label() { return t('黑体（无衬线）') }, css: '-apple-system,"PingFang SC","Source Han Sans SC","Noto Sans CJK SC","Microsoft YaHei",sans-serif' },
  kai: { get label() { return t('楷体') }, css: '"Kaiti SC","STKaiti","KaiTi",serif' },
  latin: { label: 'Literata / Georgia', css: 'Literata,Georgia,"Songti SC","Noto Serif CJK SC",serif' },
}

export const DEFAULT_TYPO = {
  mode: 'mine', theme: 'paper', font: 'serif', fs: 19, lh: 1.8, margin: 72, align: 'justify', para: 'indent', layout: 'page', zoom: 'fit-page',
}

/** Formats foliate-js can open, in order of preference. */
// TXT last: served by bookfile:// as an EPUB converted in Rust (encoding + chapters, F-209)
export const READABLE = ['EPUB', 'KEPUB', 'AZW3', 'AZW', 'MOBI', 'PRC', 'FB2', 'FBZ', 'CBZ', 'PDF', 'TXT']
