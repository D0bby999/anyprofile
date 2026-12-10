// SPDX-License-Identifier: AGPL-3.0-or-later
export * as Api from '../wailsjs/go/main/App'
export { api, engine, main, mobile, service, site, store, netproxy, vm } from '../wailsjs/go/models'
import { EventsOn } from '../wailsjs/runtime/runtime'
import { BrowserOpenURL, ClipboardSetText } from '../wailsjs/runtime/runtime'
import { debounce } from './lib/debounce'

export type LaunchInfo = { profileId: string; state: string; mode?: string; pid: number; cdpPort: number; error: string }
export type EngineProgress = { engine: string; version?: string; done: number; total: number }
export type DataKind = 'profiles' | 'proxies' | 'sites' | 'settings' | 'snapshots' | 'extensions' | 'update' | 'agent' | 'handoff' | 'engines' | 'pro' | 'mobile' | 'apk'

export const copyText = (s: string) => ClipboardSetText(s)

export function openExternal(url: string) {
  if (new URL(url).protocol !== 'https:') throw new Error(`not an https link: ${url}`)
  BrowserOpenURL(url)
}

export function onDataChanged(kinds: DataKind[], fn: () => void): () => void {
  const run = debounce(fn, 150)
  const off = EventsOn('data:changed', (kind: DataKind) => { if (kinds.includes(kind)) run() })
  return () => { run.cancel(); off() }
}

export function onProEvent(fn: (what: 'activated' | 'updated', version: string) => void): () => void {
  const a = EventsOn('pro:activated', (v: string) => fn('activated', v))
  const b = EventsOn('pro:updated', (v: string) => fn('updated', v))
  return () => { a(); b() }
}

export function onLaunchChanged(fn: (info: LaunchInfo) => void): () => void {
  return EventsOn('launch:changed', fn)
}

export type MobileInfo = { deviceId: string; state: string; error?: string; phase?: string }

export function onMobileChanged(fn: (info: MobileInfo) => void): () => void {
  return EventsOn('mobile:changed', fn)
}

export function onEngineProgress(fn: (p: EngineProgress) => void): () => void {
  return EventsOn('engine:progress', fn)
}

export function onMenu(fn: (what: string) => void): () => void {
  return EventsOn('menu', fn)
}

export function onUpdateProgress(fn: (done: number, total: number) => void): () => void {
  return EventsOn('update:progress', fn)
}

export type APKProgress = { package: string; phase: string; done: number; total: number }

export function onAPKProgress(fn: (p: APKProgress) => void): () => void {
  return EventsOn('apk:progress', fn)
}
