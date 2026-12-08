// SPDX-License-Identifier: AGPL-3.0-or-later
import type { KeyboardEvent } from 'react'

export function menuArrows(e: KeyboardEvent<HTMLElement>) {
  if (e.key !== 'ArrowDown' && e.key !== 'ArrowUp') return
  const items = [...e.currentTarget.querySelectorAll<HTMLButtonElement>('[role^="menuitem"]:not(:disabled)')]
  const i = items.indexOf(document.activeElement as HTMLButtonElement)
  const next = items[(i + (e.key === 'ArrowDown' ? 1 : items.length - 1)) % items.length]
  e.preventDefault()
  next?.focus()
}

export function focusFirstItem(menu: HTMLElement | null) {
  menu?.querySelector<HTMLElement>('[role^="menuitem"]:not(:disabled)')?.focus()
}
