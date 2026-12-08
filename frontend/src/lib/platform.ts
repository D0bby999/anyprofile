// SPDX-License-Identifier: AGPL-3.0-or-later

export const isWindows = typeof navigator !== 'undefined' && /Windows/.test(navigator.userAgent)

export const modLabel = isWindows ? 'Ctrl+' : '⌘'

export function modDown(e: Pick<KeyboardEvent, 'metaKey' | 'ctrlKey'>): boolean {
  return isWindows ? e.ctrlKey : e.metaKey
}
