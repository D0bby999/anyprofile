// SPDX-License-Identifier: AGPL-3.0-or-later
import { describe, expect, it } from 'vitest'
import { parseReleaseNotes, releaseTagUrl, splitInlineCode } from './release-notes'

describe('parseReleaseNotes', () => {
  it('strips redundant top title and parses headings, bullets with leads, and inline code', () => {
    const raw = `AnyProfile 2.0.0

Highlights:
- Windows signed installer: verified EV code signing and silent in-place update.
- Shared mobile storage: pure-Rust \`super-gms.img\` removes \`scratch.img\` bloat.
- Simple bullet without lead

See full details on GitHub.`

    const blocks = parseReleaseNotes(raw, '2.0.0')
    expect(blocks).toEqual([
      { kind: 'heading', text: 'Highlights' },
      {
        kind: 'list',
        items: [
          { lead: 'Windows signed installer', text: 'verified EV code signing and silent in-place update.' },
          { lead: 'Shared mobile storage', text: 'pure-Rust `super-gms.img` removes `scratch.img` bloat.' },
          { text: 'Simple bullet without lead' },
        ],
      },
      { kind: 'paragraph', text: 'See full details on GitHub.' },
    ])

    expect(splitInlineCode('Use `--super` and `⌘K` now')).toEqual([
      { kind: 'text', text: 'Use ' },
      { kind: 'code', text: '--super' },
      { kind: 'text', text: ' and ' },
      { kind: 'code', text: '⌘K' },
      { kind: 'text', text: ' now' },
    ])
  })

  it('builds GitHub release tag URLs', () => {
    expect(releaseTagUrl('2.0.0')).toBe('https://github.com/D0bby999/anyprofile/releases/tag/v2.0.0')
    expect(releaseTagUrl('v2.0.0')).toBe('https://github.com/D0bby999/anyprofile/releases/tag/v2.0.0')
    expect(releaseTagUrl('')).toBe('https://github.com/D0bby999/anyprofile/releases')
  })
})
