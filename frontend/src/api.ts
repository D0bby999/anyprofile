// SPDX-License-Identifier: AGPL-3.0-or-later

export { api, engine, main, mobile, service, site, store, netproxy, vm } from './api-types'
import type { ApiMethods } from './api-methods'
import { debounce } from './lib/debounce'

export type LaunchInfo = { profileId: string; state: string; mode?: string; pid: number; cdpPort: number; error: string }
export type EngineProgress = { engine: string; version?: string; done: number; total: number }
export type DataKind = 'profiles' | 'proxies' | 'sites' | 'settings' | 'snapshots' | 'extensions' | 'update' | 'agent' | 'handoff' | 'engines' | 'pro' | 'mobile' | 'apk'
export type MobileInfo = { deviceId: string; state: string; error?: string; phase?: string }
export type APKProgress = { package: string; phase: string; done: number; total: number }

interface TauriInternals {
  invoke<T = unknown>(cmd: string, args?: Record<string, unknown>): Promise<T>
  transformCallback<T = unknown>(callback?: (response: T) => void, once?: boolean): number
}

declare global {
  interface Window {
    __TAURI_INTERNALS__?: TauriInternals
    go?: { main?: { App?: Record<string, (...args: unknown[]) => Promise<unknown>> } }
    runtime?: {
      EventsOnMultiple?: (eventName: string, callback: (...data: unknown[]) => void, maxCallbacks: number) => () => void
    }
  }
}

function getTauri(): TauriInternals | undefined {
  if (typeof window !== 'undefined' && typeof window.__TAURI_INTERNALS__?.invoke === 'function') {
    return window.__TAURI_INTERNALS__
  }
  return undefined
}

function callRpc<T = any>(method: string, ...args: unknown[]): Promise<T> {
  const tauri = getTauri()
  if (tauri) {
    return tauri.invoke<T>('rpc', { method, args })
  }
  // Browser preview / Vitest stub fallback
  const stub = typeof window !== 'undefined' ? window.go?.main?.App?.[method] : undefined
  if (typeof stub === 'function') {
    return stub(...args) as Promise<T>
  }
  return Promise.reject(new Error(`AnyProfile backend unavailable for ${method}`))
}

// Typed Proxy preserving 100% of the 242 Api.<Method>(...args) call sites across frontend/src.
export const Api: ApiMethods = new Proxy(
  {},
  {
    get(_target, prop: string) {
      return (...args: unknown[]) => callRpc(prop, ...args)
    },
  },
) as unknown as ApiMethods

function listenEvent(topic: string, callback: (...args: any[]) => void): () => void {
  const tauri = getTauri()
  if (tauri && typeof tauri.transformCallback === 'function') {
    let unsubscribed = false
    let resolvedId: number | undefined
    const handler = tauri.transformCallback<{ payload?: unknown }>((event) => {
      if (!unsubscribed) {
        callback(event?.payload)
      }
    })
    void tauri
      .invoke<number>('plugin:event|listen', {
        event: topic,
        target: { kind: 'Any' },
        handler,
      })
      .then((eventId) => {
        if (unsubscribed) {
          void tauri.invoke('plugin:event|unlisten', { event: topic, eventId })
        } else {
          resolvedId = eventId
        }
      })
      .catch(() => {})
    return () => {
      if (unsubscribed) return
      unsubscribed = true
      if (resolvedId !== undefined) {
        void tauri.invoke('plugin:event|unlisten', { event: topic, eventId: resolvedId })
      }
    }
  }
  if (typeof window !== 'undefined' && typeof window.runtime?.EventsOnMultiple === 'function') {
    return window.runtime.EventsOnMultiple(topic, callback, -1)
  }
  return () => {}
}

export const copyText = (s: string): Promise<boolean> => {
  const tauri = getTauri()
  if (tauri) {
    return tauri
      .invoke('plugin:clipboard-manager|write_text', { text: s })
      .then(() => true)
      .catch(() => false)
  }
  if (typeof navigator !== 'undefined' && navigator.clipboard?.writeText) {
    return navigator.clipboard.writeText(s).then(() => true).catch(() => false)
  }
  return Promise.resolve(false)
}

export function openExternal(url: string) {
  if (new URL(url).protocol !== 'https:') throw new Error(`not an https link: ${url}`)
  const tauri = getTauri()
  if (tauri) {
    void tauri.invoke('plugin:opener|open_url', { url })
  } else if (typeof window !== 'undefined') {
    window.open(url, '_blank', 'noopener,noreferrer')
  }
}

export function onDataChanged(kinds: DataKind[], fn: () => void): () => void {
  const run = debounce(fn, 150)
  const off = listenEvent('data:changed', (kind: DataKind) => { if (kinds.includes(kind)) run() })
  return () => { run.cancel(); off() }
}

export function onProEvent(fn: (what: 'activated' | 'updated', version: string) => void): () => void {
  const a = listenEvent('pro:activated', (v: string) => fn('activated', v))
  const b = listenEvent('pro:updated', (v: string) => fn('updated', v))
  return () => { a(); b() }
}

export function onLaunchChanged(fn: (info: LaunchInfo) => void): () => void {
  return listenEvent('launch:changed', fn)
}

export function onMobileChanged(fn: (info: MobileInfo) => void): () => void {
  return listenEvent('mobile:changed', fn)
}

export type MobileRealtimeEvent = {
  deviceId: string
  seq: number
  kind: string
  payload: Record<string, unknown> | null
}

export function onMobileRealtime(fn: (ev: MobileRealtimeEvent) => void): () => void {
  return listenEvent('mobile:realtime', fn)
}

export function onEngineProgress(fn: (p: EngineProgress) => void): () => void {
  return listenEvent('engine:progress', fn)
}

export function onMenu(fn: (what: string) => void): () => void {
  return listenEvent('menu', fn)
}

export function onUpdateProgress(fn: (done: number, total: number) => void): () => void {
  return listenEvent('update:progress', (p: any) => {
    if (Array.isArray(p)) fn(p[0], p[1])
    else if (p && typeof p === 'object') fn(p.done ?? 0, p.total ?? 0)
  })
}

export function onAPKProgress(fn: (p: APKProgress) => void): () => void {
  return listenEvent('apk:progress', fn)
}
