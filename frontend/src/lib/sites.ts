// SPDX-License-Identifier: AGPL-3.0-or-later
import { site } from '../api'

export type Site = site.Site

export function glyphColors(hex: string): { background: string; color: string } {
  const m = /^#?([0-9a-f]{6})$/i.exec(hex.trim())
  if (!m) return { background: hex, color: '#fff' }
  const n = parseInt(m[1], 16)
  const r = ((n >> 16) & 255) / 255
  const g = ((n >> 8) & 255) / 255
  const b = (n & 255) / 255
  const lum = 0.2126 * r + 0.7152 * g + 0.0722 * b
  return { background: hex, color: lum > 0.6 ? '#111' : '#fff' }
}

export function guessSite(url: string, sites: Site[]): string | null {
  let host: string
  try {
    host = new URL(url).hostname.replace(/^www\./, '').toLowerCase()
  } catch {
    return null
  }
  let best: string | null = null
  let bestLen = -1
  for (const s of sites) {
    for (const d of s.domains ?? []) {
      if ((host === d || host.endsWith('.' + d)) && d.length > bestLen) {
        best = s.id
        bestLen = d.length
      }
    }
  }
  return best
}

export function siteById(sites: Site[], id: string): Site {
  for (const s of sites) if (s.id === id) return s
  for (const s of sites) if (s.id === 'other') return s
  return site.Site.createFrom({
    id, name: id, group: 'other', domains: [], startUrl: '', icon: '', color: '#6B7280', custom: false,
  })
}

export function startUrlFor(s: Site | undefined, cc: string): string {
  return s?.startUrls?.[cc.toUpperCase()] ?? s?.startUrl ?? ''
}

function isStartUrl(s: Site | undefined, u: string): boolean {
  return !!u && !!s && (u === s.startUrl || Object.values(s.startUrls ?? {}).includes(u))
}

export function syncStartUrls(text: string, before: string[], after: string[], sites: Site[], cc = ''): string {
  const byId = (id: string) => sites.find((s) => s.id === id)
  const removed = before.filter((id) => !after.includes(id)).map(byId)
  const lines = text.split('\n').map((l) => l.trim()).filter((l) => l && !removed.some((s) => isStartUrl(s, l)))
  for (const id of after) {
    const s = byId(id), u = startUrlFor(s, cc)
    if (u && !before.includes(id) && !lines.some((l) => isStartUrl(s, l))) lines.push(u)
  }
  return lines.join('\n')
}

export function regionStartUrls(text: string, ids: string[], sites: Site[], cc: string): string {
  const chosen = sites.filter((s) => ids.includes(s.id))
  const lines = text.split('\n').map((l) => {
    const s = chosen.find((x) => isStartUrl(x, l.trim()))
    return s ? startUrlFor(s, cc) : l
  })
  return [...new Set(lines)].join('\n')
}
