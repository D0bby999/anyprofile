// SPDX-License-Identifier: AGPL-3.0-or-later
import { en, type Messages } from './en'
import { vi } from './vi'
import { EXTRA_PRO_LOCALES } from './pro-locales'

export const LANGUAGES = ['en', 'vi', 'zh', 'ja', 'ko', 'es'] as const
export type Language = (typeof LANGUAGES)[number]

export const LANGUAGE_LABELS: Record<Language, string> = {
  en: 'English',
  vi: 'Tiếng Việt',
  zh: '中文',
  ja: '日本語',
  ko: '한국어',
  es: 'Español',
}

export const isLanguage = (v: string): v is Language =>
  (LANGUAGES as readonly string[]).includes(v)

const withPro = (lang: 'zh' | 'ja' | 'ko' | 'es'): Messages => ({
  ...en,
  pro: EXTRA_PRO_LOCALES[lang],
})

export const catalogs: Record<Language, Messages> = {
  en,
  vi,
  zh: withPro('zh'),
  ja: withPro('ja'),
  ko: withPro('ko'),
  es: withPro('es'),
}

export let t: Messages = en
export let language: Language = 'en'

export function setLanguage(lang: string): Language {
  language = isLanguage(lang) ? lang : 'en'
  t = catalogs[language]
  if (typeof document !== 'undefined') document.documentElement.lang = language
  return language
}

export type { Messages }
