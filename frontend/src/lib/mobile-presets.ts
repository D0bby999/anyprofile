// SPDX-License-Identifier: AGPL-3.0-or-later
export const RAM_CHOICES = [2048, 3072, 4096, 6144, 8192]
export const CPU_CHOICES = [1, 2, 3, 4, 6, 8]
export const PRESETS = {
  automation: { ram: 2048, cpus: 2, screenW: 540, screenH: 1170, density: 220, withGms: false },
  afk: { ram: 3072, cpus: 2, screenW: 720, screenH: 1280, density: 240, withGms: true },
  balanced: { ram: 4096, cpus: 3, screenW: 780, screenH: 1688, density: 320, withGms: true },
  interactive: { ram: 4096, cpus: 6, screenW: 780, screenH: 1688, density: 320, withGms: true },
} as const
export type Preset = keyof typeof PRESETS

export const SCREEN_CHOICES = [
  { key: 'iphone2x', w: 780, h: 1688, dpi: 320 },
  { key: 'fhd', w: 1080, h: 2400, dpi: 420 },
  { key: 'iphone3x', w: 1170, h: 2532, dpi: 460 },
  { key: 'qhd', w: 1440, h: 2560, dpi: 480 },
  { key: 'light', w: 540, h: 1170, dpi: 220 },
  { key: 'game720', w: 1280, h: 720, dpi: 240 },
  { key: 'game900', w: 1600, h: 900, dpi: 280 },
] as const

export const MODELS: readonly [string, string][] = [
  ['google-pixel-9-pro', 'Google Pixel 9 Pro'],
  ['google-pixel-8-pro', 'Google Pixel 8 Pro'],
  ['google-pixel-7', 'Google Pixel 7'],
  ['samsung-galaxy-s24-ultra', 'Samsung Galaxy S24 Ultra'],
  ['samsung-galaxy-s24', 'Samsung Galaxy S24'],
  ['samsung-galaxy-a54', 'Samsung Galaxy A54 5G'],
  ['samsung-galaxy-a52s-5g', 'Samsung Galaxy A52s 5G'],
  ['xiaomi-mi-11', 'Xiaomi Mi 11'],
  ['redmi-note-13-pro-5g', 'Redmi Note 13 Pro 5G'],
  ['redmi-note-11', 'Redmi Note 11'],
  ['poco-f6', 'POCO F6'],
  ['poco-x6-pro', 'POCO X6 Pro'],
]

export type DeviceIdentity = {
  template?: string
  model?: string
  brand?: string
  manufacturer?: string
  serial?: string
  imei?: string
  glVendor?: string
  glRenderer?: string
}

export function parseIdentity(raw?: string): DeviceIdentity | null {
  if (!raw) return null
  try {
    return JSON.parse(raw) as DeviceIdentity
  } catch {
    return null
  }
}
