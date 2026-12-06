// SPDX-License-Identifier: AGPL-3.0-or-later

export type NoteItem = { lead?: string; text: string }
export type NoteBlock =
  | { kind: 'heading'; text: string }
  | { kind: 'list'; items: NoteItem[] }
  | { kind: 'paragraph'; text: string }

export type InlineToken = { kind: 'text' | 'code'; text: string }

const RELEASES_BASE = 'https://github.com/D0bby999/anyprofile/releases'

/** GitHub release page for a version tag, or the releases index when empty. */
export function releaseTagUrl(version: string): string {
  const clean = version.trim().replace(/^v/i, '')
  return clean ? `${RELEASES_BASE}/tag/v${clean}` : RELEASES_BASE
}

function splitBulletLead(raw: string): NoteItem {
  const idx = raw.indexOf(': ')
  if (idx > 0 && idx <= 56 && !raw.slice(0, idx).includes('://')) {
    return { lead: raw.slice(0, idx).trim(), text: raw.slice(idx + 2).trim() }
  }
  return { text: raw }
}

/** Parses plain-text or lightweight Markdown release notes into structured blocks. */
export function parseReleaseNotes(raw: string, version?: string): NoteBlock[] {
  const lines = raw.replace(/\r\n?/g, '\n').split('\n').map((l) => l.trim())
  const ver = (version ?? '').trim().replace(/^v/i, '')
  const blocks: NoteBlock[] = []
  let firstSeen = false

  for (const line of lines) {
    if (!line) continue
    if (!firstSeen) {
      firstSeen = true
      if (ver) {
        const lower = line.toLowerCase()
        if (lower === `anyprofile ${ver}` || lower === `anyprofile v${ver}` || lower === `v${ver}` || lower === ver) {
          continue
        }
      }
    }

    const mdHeading = /^#{1,3}\s+(.+)$/.exec(line)
    if (mdHeading) {
      blocks.push({ kind: 'heading', text: mdHeading[1].replace(/:$/, '').trim() })
      continue
    }

    const bullet = /^(?:[-*•])\s+(.+)$/.exec(line)
    if (bullet) {
      const item = splitBulletLead(bullet[1].trim())
      const prev = blocks[blocks.length - 1]
      if (prev && prev.kind === 'list') prev.items.push(item)
      else blocks.push({ kind: 'list', items: [item] })
      continue
    }

    if (line.endsWith(':') && line.length <= 48 && !line.includes('://')) {
      blocks.push({ kind: 'heading', text: line.slice(0, -1).trim() })
      continue
    }

    blocks.push({ kind: 'paragraph', text: line })
  }

  return blocks
}

/** Splits inline backtick code spans without HTML injection. */
export function splitInlineCode(text: string): InlineToken[] {
  const out: InlineToken[] = []
  const re = /`([^`]+)`/g
  let last = 0
  let m: RegExpExecArray | null
  while ((m = re.exec(text)) !== null) {
    if (m.index > last) out.push({ kind: 'text', text: text.slice(last, m.index) })
    out.push({ kind: 'code', text: m[1] })
    last = m.index + m[0].length
  }
  if (last < text.length) out.push({ kind: 'text', text: text.slice(last) })
  return out.length > 0 ? out : [{ kind: 'text', text }]
}
