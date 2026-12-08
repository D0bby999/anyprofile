// SPDX-License-Identifier: AGPL-3.0-or-later
import { isWindows, modDown } from './platform'

export type Shortcut = {
  combo: string
  run: (e: KeyboardEvent) => void
  global?: boolean
  when?: () => boolean
}

const tables = new Set<Shortcut[]>()
let listening = false

const names: Record<string, string> = { arrowup: 'up', arrowdown: 'down', ' ': 'space' }

export function comboOf(e: Pick<KeyboardEvent, 'key' | 'metaKey' | 'ctrlKey' | 'altKey'>): string {
  const key = e.key.toLowerCase()
  return (modDown(e) ? 'mod+' : '') + (names[key] ?? key)
}

function typingIn(target: EventTarget | null): boolean {
  return target instanceof Element && !!target.closest('input, textarea, select, [contenteditable="true"], [contenteditable=""]')
}

export function handleKey(e: KeyboardEvent) {
  if (e.isComposing || e.keyCode === 229) return
  if (e.altKey || (isWindows ? e.metaKey : e.ctrlKey)) return
  const combo = comboOf(e)
  const typing = typingIn(e.target)
  const pressing = (combo === 'enter' || combo === 'space') && e.target instanceof Element &&
    !!e.target.closest('button, a, [role="tab"], [role^="menuitem"], [role="option"]')
  const overlay = typeof document !== 'undefined' && document.querySelector('.backdrop')
  for (const table of [...tables].reverse()) {
    for (const s of table) {
      if (s.combo !== combo) continue
      if ((typing || pressing) && !s.global) continue
      if (overlay) continue
      if (s.when && !s.when()) continue
      e.preventDefault()
      s.run(e)
      return
    }
  }
}

export function registerShortcuts(table: Shortcut[]): () => void {
  if (!listening && typeof window !== 'undefined') {
    window.addEventListener('keydown', handleKey)
    listening = true
  }
  tables.add(table)
  return () => { tables.delete(table) }
}
