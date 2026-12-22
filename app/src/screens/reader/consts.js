// Reader constants shared by the chrome and both engines (UI.md §2.2 reader themes, highlight palette).
import { HL_COLORS } from '../../mock.js'

export const HL = HL_COLORS // {yellow, green, blue, pink, purple} → hex
export const HL_KEYS = Object.keys(HL)
export const HL_NAMES = { yellow: '重要', green: '可用于写作', blue: '概念', pink: '质疑', purple: '灵感' }

export const THEMES = {
  light: { label: '浅', bg: '#FFFFFF', fg: '#1F1F1F', dark: false },
  paper: { label: '纸', bg: '#F4ECD8', fg: '#3B3224', dark: false },
  dark: { label: '深', bg: '#1E1E1E', fg: '#D6D2CA', dark: true },
  black: { label: '黑', bg: '#000000', fg: '#BDB8AF', dark: true },
}

export const FONTS = {
  serif: { label: '宋体（衬线）', css: '"Songti SC","Source Han Serif SC","Noto Serif CJK SC","STSong",Georgia,serif' },
  sans: { label: '黑体（无衬线）', css: '-apple-system,"PingFang SC","Source Han Sans SC","Noto Sans CJK SC","Microsoft YaHei",sans-serif' },
  kai: { label: '楷体', css: '"Kaiti SC","STKaiti","KaiTi",serif' },
  latin: { label: 'Literata / Georgia', css: 'Literata,Georgia,"Songti SC","Noto Serif CJK SC",serif' },
}

export const DEFAULT_TYPO = {
  mode: 'mine', theme: 'paper', font: 'serif', fs: 19, lh: 1.8, margin: 72, align: 'justify', para: 'indent', layout: 'page',
}

/** Formats foliate-js can open, in order of preference. */
export const READABLE = ['EPUB', 'KEPUB', 'AZW3', 'AZW', 'MOBI', 'PRC', 'FB2', 'FBZ', 'CBZ', 'PDF']
