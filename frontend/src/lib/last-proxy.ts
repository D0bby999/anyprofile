// SPDX-License-Identifier: AGPL-3.0-or-later
import type { service } from '../api'

const KEY = 'anyprofile.lastProxy'

export function readLastProxy(storage: Pick<Storage, 'getItem'> = localStorage): string {
  return storage.getItem(KEY) ?? ''
}

export function writeLastProxy(choice: string, storage: Pick<Storage, 'setItem' | 'removeItem'> = localStorage) {
  if (choice === '') storage.removeItem(KEY)
  else storage.setItem(KEY, choice)
}

export function usableLastProxy(last: string, proxies: service.ProxyRow[] | null, fallback: string): string {
  if (last === 'auto') return last
  if (!last) return fallback
  if (proxies === null) return last
  return proxies.some((p) => p.id === last && !p.rotating) ? last : fallback
}
