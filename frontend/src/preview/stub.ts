// SPDX-License-Identifier: AGPL-3.0-or-later
import { defaults, engines, mobileAPKs, mobileAvailability, mobileDevices, profiles, proxies } from './fixtures'

let proActive = true
const params = new URLSearchParams(location.search)
const wanted = params.get('theme')
if (wanted === 'light' || wanted === 'dark') localStorage.setItem('anyprofile.theme', wanted)
if (params.get('pro') === '0') proActive = false
const wantedTab = params.get('tab')
const wantedSection = params.get('section')
if (wantedTab) {
  window.addEventListener('DOMContentLoaded', () => {
    setTimeout(() => {
      const target = wantedTab.toLowerCase()
      const btn = [...document.querySelectorAll('aside button, nav button, .nav button')].find((b) => {
        const txt = (b.textContent || '').toLowerCase()
        return txt.includes(target) || (target === 'settings' && txt.includes('cài đặt'))
      }) as HTMLButtonElement | undefined
      btn?.click()
      if (wantedSection) {
        setTimeout(() => {
          const navBtn = [...document.querySelectorAll('.setnav button')].find((b) =>
            (b.textContent || '').toLowerCase().includes('pro'),
          ) as HTMLButtonElement | undefined
          navBtn?.click()
          document.getElementById(wantedSection)?.scrollIntoView({ behavior: 'instant' as ScrollBehavior, block: 'start' })
        }, 300)
      }
    }, 350)
  })
}

const noop = () => {}
const unsubscribe = () => noop

const previewProfiles = profiles.map((p) => ({ ...p }))
const previewProxies = [...proxies]
let previewAPKs = [...(mobileAPKs as unknown as Array<Record<string, unknown>>)]
let previewTrashedAPKs: Array<Record<string, unknown>> = []
let previewTrashedAPKAccounts: Array<Record<string, unknown>> = []
let previewPerfMode: 'normal' | 'eco' | 'afk' = 'afk'
let previewApkHost = { hostId: 'apk-host', state: 'running', diskMb: 2840, profile: 'game', ramMb: 4096, cpus: 4, withGms: true, keepRunning: true, activePackage: 'com.zhiliaoapp.musically' }
const eventHandlers = new Map<string, Set<(...args: unknown[]) => void>>()
const emitEvent = (name: string, ...args: unknown[]) => {
  eventHandlers.get(name)?.forEach((fn) => fn(...args))
}
const setPreviewMode = (id: string, state: string, mode: string) => {
  const row = previewProfiles.find((p) => p.id === id)
  if (!row) return
  row.state = state
  row.mode = mode
  emitEvent('launch:changed', { profileId: id, state, mode, pid: state === 'running' ? 1234 : 0, cdpPort: row.cdpPort, error: '' })
}

let previewEco = false
let previewWinDriver = 'avo'
let previewFocusAudio = true
let previewHotkeys = true
const previewCheckedAt = Math.floor(Date.now() / 1000)
const previewMobileDevices: Array<Record<string, unknown>> = (mobileDevices as unknown as Array<Record<string, unknown>>).map((d, idx) => ({
  ...d,
  ...(d.withGms ? {
    playProtect: {
      status: idx === 0 ? 'uncertified' : idx === 1 ? 'certified' : 'unknown',
      kind: idx === 0 ? 'uncertified' : idx === 1 ? 'temporary' : 'expired',
      gsfId: String(1000000000 + idx), issuedAt: previewCheckedAt - 3600,
      expiresAt: previewCheckedAt + (idx < 2 ? 86400 : -60), checkedAt: previewCheckedAt - 1800,
      registrationUrl: 'https://www.google.com/android/uncertified/',
    },
  } : {}),
}))
let previewAPKAccounts: Array<Record<string, unknown>> = [
  {
    ...(mobileDevices[0] as unknown as Record<string, unknown>),
    id: 'apk-acc-1',
    name: 'TikTok #1',
    package: 'com.zhiliaoapp.musically',
    preset: 'afk',
    proxyId: previewProxies[0]?.id ?? '',
    state: 'running',
    afkBackground: false,
  },
  {
    ...(mobileDevices[0] as unknown as Record<string, unknown>),
    id: 'apk-acc-2',
    name: 'TikTok #2',
    package: 'com.zhiliaoapp.musically',
    preset: 'afk',
    proxyId: previewProxies[1]?.id ?? '',
    state: 'running',
    afkBackground: true,
  },
  {
    ...(mobileDevices[0] as unknown as Record<string, unknown>),
    id: 'apk-acc-3',
    name: 'TikTok #3',
    package: 'com.zhiliaoapp.musically',
    preset: 'afk',
    proxyId: '',
    state: 'stopped',
    afkBackground: false,
  },
]
const answers: Record<string, unknown> = {
  Language: async () => params.get('lang') || 'en',
  Onboarded: async () => true,
  StartupError: async () => '',
  SmokeMode: async () => false,
  ReportSmokeResult: async () => {},
  FileVaultOn: async () => true,
  ListProfiles: async () => previewProfiles,
  StartProfile: async (id: string) => { setPreviewMode(id, 'running', 'normal') },
  StartProfileAgent: async (id: string) => { setPreviewMode(id, 'running', 'agent') },
  FocusProfile: async (id: string) => {
    const row = previewProfiles.find((p) => p.id === id)
    if (row && row.state === 'running' && row.mode === 'agent') setPreviewMode(id, 'running', 'normal')
    return true
  },
  StopProfile: async (id: string) => { setPreviewMode(id, 'stopped', '') },
  ListProxies: async () => previewProxies,
  AddProxy: async (input: { label?: string; scheme?: string; host: string; port: number; username?: string; note?: string; expiresOn?: string }) => {
    const row = {
      id: `px-${Date.now()}`,
      label: input.label?.trim() || `${input.host}:${input.port}`,
      scheme: input.scheme || 'http',
      host: input.host,
      port: input.port,
      username: input.username || '',
      exitIp: '198.51.100.42',
      country: 'US',
      timezone: 'America/New_York',
      exitIp6: '',
      timezone6: '',
      lat: 40.71,
      lon: -74.0,
      rotating: false,
      checkedAt: new Date().toISOString(),
      failedAt: '',
      createdAt: new Date().toISOString(),
      note: input.note || '',
      expiresOn: input.expiresOn || '',
      usedBy: [],
      expiry: '',
      assignable: true,
    }
    previewProxies.push(row)
    return { proxy: row, checkErr: '' }
  },
  Engines: async () => engines,
  Defaults: async () => defaults,
  ProStatus: async () => (proActive
    ? {
        active: true,
        key: 'APRO-••••-••••-8WRP',
        state: 'active',
        kind: 'lifetime',
        source: 'admin',
        paidThrough: '',
        licenseExpiresAt: '',
        version: params.get('pack') === '0' ? '' : '2.2.1',
        notes: '',
        checkedAt: '2027-01-02T04:40:00Z',
        error: '',
        waiting: false,
      }
    : { active: false, key: '', state: '', paidThrough: '', version: '', notes: '', checkedAt: '', error: '', waiting: false }),
  ProAccountStatus: async () => ({ signedIn: false, email: '', name: '', error: '' }),
  ProDevices: async () => (proActive
    ? [
        { install_id: 'dev-mac-1', name: 'MacBook Pro (M3 Max)', platform: 'darwin-arm64', last_seen: Math.floor(Date.now() / 1000) - 60, current: true },
        { install_id: 'dev-win-2', name: 'Windows Workstation', platform: 'windows-amd64', last_seen: Math.floor(Date.now() / 1000) - 7200, current: false },
      ]
    : []),
  TakeWhatsNew: async () => (
    params.get('update') === 'whatsnew'
      ? {
          version: '2.0.0',
          notes: `AnyProfile 2.0.0

Highlights:
- Windows signed release: EV-signed installer with silent in-place auto-update and Ed25519 verification.
- Shared mobile storage: pure-Rust \`super-gms.img\` eliminates \`scratch.img\` bloat and shrinks every Android device by 2+ GB.
- Auto-trim & APFS accounting: closing a phone runs \`fstrim\` and offline compaction automatically.
- Redesigned update flow: persistent sidebar indicator, structured release notes, and one-click restart.`,
        }
      : { version: '', notes: '' }
  ),
  UpdateStatus: async () => {
    const mode = params.get('update')
    const notes = `AnyProfile 2.0.0

Highlights:
- Windows signed release: EV-signed installer with silent in-place auto-update and Ed25519 verification.
- Shared mobile storage: pure-Rust \`super-gms.img\` eliminates \`scratch.img\` bloat and shrinks every Android device by 2+ GB.
- Auto-trim & APFS accounting: closing a phone runs \`fstrim\` and offline compaction automatically.
- Redesigned update flow: persistent sidebar indicator, structured release notes, and one-click restart.`
    if (mode === 'ready' || mode === 'available') {
      return {
        current: '1.3.2',
        latest: '2.0.0',
        date: '2026-12-07',
        notes,
        available: true,
        ready: mode === 'ready',
        checkedAt: new Date(Date.now() - 8 * 60 * 1000).toISOString(),
        auto: true,
      }
    }
    return {
      current: '2.0.0',
      latest: '2.0.0',
      date: '2026-12-07',
      notes: '',
      available: false,
      ready: false,
      checkedAt: new Date(Date.now() - 5 * 60 * 1000).toISOString(),
      auto: true,
    }
  },
  CheckUpdate: async () => ({
    current: '2.0.0',
    latest: '2.0.0',
    date: '2026-12-07',
    notes: '',
    available: false,
    ready: false,
    checkedAt: new Date().toISOString(),
    auto: true,
  }),
  SetUpdateAuto: async () => {},
  InstallUpdate: async () => {
    for (let pct = 15; pct <= 100; pct += 25) {
      await new Promise((r) => setTimeout(r, 180))
      emitEvent('update:progress', { done: pct, total: 100 })
    }
  },
  Sites: async () => [
    { id: 'facebook', name: 'Facebook', group: 'social', domains: ['facebook.com'], startUrl: 'https://www.facebook.com/', icon: 'facebook', color: '#0866FF' },
    { id: 'instagram', name: 'Instagram', group: 'social', domains: ['instagram.com'], startUrl: 'https://www.instagram.com/', icon: 'instagram', color: '#E4405F' },
    { id: 'tiktok', name: 'TikTok', group: 'social', domains: ['tiktok.com'], startUrl: 'https://www.tiktok.com/', icon: 'tiktok', color: '#000000' },
    { id: 'youtube', name: 'YouTube', group: 'video', domains: ['youtube.com'], startUrl: 'https://www.youtube.com/', icon: 'youtube', color: '#FF0000' },
    { id: 'other', name: 'Other', group: '', domains: [], startUrl: '', icon: '', color: '#64748B' },
  ],
  ListMobileDevices: async () => previewMobileDevices,
  MobileAvailability: async () => {
    if (params.get('mobile') === 'win') {
      const whpx = {
        driver: 'avo', kind: 'builtin', default: previewWinDriver === 'avo', ready: true, deviceCount: 2,
        install: { runtime: { engine: 'anymobile-avo', installed: '2.0.0', latest: '2.0.0' }, image: { installed: '16968706' }, canUpdate: false },
      }
      const ld = { driver: 'ldplayer', kind: 'external', default: previewWinDriver === 'ldplayer', ready: true, deviceCount: 1 }
      return { ...(mobileAvailability as Record<string, unknown>), pro: proActive, driver: previewWinDriver, install: whpx.install, engines: [whpx.install], choices: [whpx, ld] }
    }
    return { ...(mobileAvailability as Record<string, unknown>), pro: proActive }
  },
  SetMobileEngine: async (name: string) => { previewWinDriver = name; emitEvent('data:changed', 'mobile') },
  MobileHostStats: async () => ({
    totalRamMb: 16384,
    usedRamMb: 8602,
    availableRamMb: 7782,
    cpuPercent: 24.5,
    cpuCores: 10,
    runningDevices: previewMobileDevices.filter((d) => d.state === 'running').length,
    afkDevices: previewMobileDevices.filter((d) => (d as Record<string, unknown>).afkBackground).length,
    recommendedExtra: previewPerfMode === 'afk' ? 4 : previewPerfMode === 'eco' ? 2 : 1,
    ecoMode: previewPerfMode !== 'normal',
    perfMode: previewPerfMode,
    focusAudio: previewFocusAudio,
    hotkeysEnabled: previewHotkeys,
  }),
  SetMobileEcoMode: async (on: boolean) => { previewEco = on; previewPerfMode = on ? 'eco' : 'normal' },
  SetMobilePerfMode: async (mode: 'normal' | 'eco' | 'afk') => { previewPerfMode = mode; previewEco = mode !== 'normal' },
  RotateMobileDevice: async (id: string) => {
    const dev = previewMobileDevices.find((d) => d.id === id) as Record<string, unknown> | undefined
    if (dev) dev.landscape = !dev.landscape
  },
  SetMobileOrientation: async (id: string, orientation: string) => {
    const dev = previewMobileDevices.find((d) => d.id === id) as Record<string, unknown> | undefined
    if (dev) dev.landscape = orientation === 'landscape'
  },
  BulkRotateMobileDevices: async (ids: string[]) => ({ ok: ids.length, failed: 0 }),
  SendMobileToAFK: async (id: string) => {
    const dev = (previewMobileDevices.find((d) => d.id === id) ?? previewAPKAccounts.find((d) => d.id === id)) as Record<string, unknown> | undefined
    if (dev) dev.afkBackground = true
  },
  BulkSendMobileToAFK: async (ids: string[]) => {
    for (const id of ids) {
      const dev = previewMobileDevices.find((d) => d.id === id) as Record<string, unknown> | undefined
      if (dev) dev.afkBackground = true
    }
    return { ok: ids.length, failed: 0 }
  },
  APKHostStatus: async () => previewApkHost,
  APKHostConfig: async () => previewApkHost,
  UpdateAPKHostConfig: async (cfg: Record<string, unknown>) => {
    previewApkHost = { ...previewApkHost, ...cfg }
    return previewApkHost
  },
  StartMobileDevice: async (id: string) => {
    const dev = (previewMobileDevices.find((d) => d.id === id) ?? previewAPKAccounts.find((d) => d.id === id)) as Record<string, unknown> | undefined
    if (dev) {
      dev.state = 'running'
      dev.afkBackground = false
      emitEvent('mobile:changed', { deviceId: id, state: 'running', error: '' })
    }
    return { warning: '' }
  },
  StopMobileDevice: async (id: string) => {
    const dev = (previewMobileDevices.find((d) => d.id === id) ?? previewAPKAccounts.find((d) => d.id === id)) as Record<string, unknown> | undefined
    if (dev) {
      dev.state = 'stopped'
      dev.afkBackground = false
      emitEvent('mobile:changed', { deviceId: id, state: 'stopped', error: '' })
    }
  },
  ListAPKAccounts: async (pkg: string) => (pkg ? previewAPKAccounts.filter((a) => a.package === pkg) : previewAPKAccounts),
  ListTrashedAPKAccounts: async () => previewTrashedAPKAccounts,
  TrashAPKAccount: async (id: string) => {
    const found = previewAPKAccounts.find((a) => a.id === id)
    if (found) {
      previewAPKAccounts = previewAPKAccounts.filter((a) => a.id !== id)
      previewTrashedAPKAccounts = [{ ...found, deletedAt: new Date().toISOString() }, ...previewTrashedAPKAccounts]
    }
    emitEvent('data:changed', 'apk')
  },
  RestoreAPKAccount: async (id: string) => {
    const found = previewTrashedAPKAccounts.find((a) => a.id === id)
    if (found) {
      previewTrashedAPKAccounts = previewTrashedAPKAccounts.filter((a) => a.id !== id)
      previewAPKAccounts = [{ ...found, deletedAt: '' }, ...previewAPKAccounts]
    }
    emitEvent('data:changed', 'apk')
  },
  PurgeAPKAccount: async (id: string) => {
    previewTrashedAPKAccounts = previewTrashedAPKAccounts.filter((a) => a.id !== id)
    previewAPKAccounts = previewAPKAccounts.filter((a) => a.id !== id)
    emitEvent('data:changed', 'apk')
  },
  DeleteAPKAccount: async (id: string) => {
    previewAPKAccounts = previewAPKAccounts.filter((a) => a.id !== id)
    emitEvent('data:changed', 'apk')
  },
  CloneAPKToMobile: async (pkg: string, baseName: string, count: number, _withGms?: boolean, _mode?: string, autoProxy?: boolean) => {
    const made = []
    for (let i = 0; i < count; i++) {
      const copy = {
        ...previewMobileDevices[0],
        id: `afk-${Date.now()}-${i}`,
        name: count > 1 ? `${baseName} #${i + 1}` : baseName,
        package: pkg,
        preset: 'afk',
        ramMb: 3072,
        cpus: 2,
        screenW: 1280,
        screenH: 720,
        density: 240,
        landscape: true,
        proxyId: autoProxy && previewProxies[i] ? previewProxies[i].id : '',
        state: 'stopped',
        afkBackground: false,
      }
      previewAPKAccounts.push(copy)
      made.push(copy)
    }
    emitEvent('data:changed', 'apk')
    return made
  },
  SetMobileFocusAudio: async (on: boolean) => { previewFocusAudio = on },
  SetMobileHotkeysEnabled: async (on: boolean) => { previewHotkeys = on },
  MobilePlayProtectInfo: async (id: string) => {
    const dev = previewMobileDevices.find((d) => d.id === id)
    return dev?.playProtect ?? { status: 'unknown', kind: 'unknown', gsfId: '' }
  },
  FixMobilePlayProtect: async () => {},
  VerifyMobilePlayProtect: async (id: string) => {
    const dev = previewMobileDevices.find((d) => d.id === id)
    const now = Math.floor(Date.now() / 1000)
    const info = {
      status: 'uncertified', kind: 'uncertified',
      gsfId: (dev?.playProtect as { gsfId?: string })?.gsfId ?? '',
      issuedAt: now, expiresAt: now + 86400, checkedAt: now,
      registrationUrl: 'https://www.google.com/android/uncertified/',
    }
    if (dev) dev.playProtect = info
    emitEvent('data:changed', 'mobile')
    return info
  },
  CompactMobileDisk: async () => ({ beforeMb: 4820, afterMb: 3410, freedMb: 1410 }),
  CloneMobileDevice: async (srcId: string, baseName: string, count: number) => {
    const src = previewMobileDevices.find((d) => d.id === srcId) ?? previewMobileDevices[0]
    const n = Math.max(1, Math.min(10, count || 1))
    const made = []
    for (let i = 0; i < n; i++) {
      const copy = {
        ...src,
        id: `clone-${Date.now()}-${i}`,
        name: n === 1 ? baseName || `${src.name} Copy` : `${baseName || src.name} #${i + 1}`,
        state: 'stopped',
        proxyId: '',
      }
      previewMobileDevices.push(copy)
      made.push(copy)
    }
    return made
  },
  ListAPKs: async () => previewAPKs,
  PickAPKFile: async () => '/Users/dobby/Downloads/TikTok-37.4.xapk',
  InspectAPK: async () => ({
    filePath: '/Users/dobby/Downloads/TikTok-37.4.xapk',
    sizeBytes: 148 * 1024 * 1024,
    package: 'com.zhiliaoapp.musically',
    label: 'TikTok',
    versionName: '37.4.3',
    versionCode: 2023704030,
    minSdk: 21,
    targetSdk: 35,
    launchActivity: 'com.ss.android.ugc.aweme.splash.SplashActivity',
    orientation: 'portrait',
    abis: ['arm64-v8a'],
    isSplitBundle: true,
    iconData: '',
    abiCompatible: true,
    abiWarning: '',
  }),
  AddAPK: async (input: Record<string, unknown>) => {
    const rec = {
      package: 'com.zhiliaoapp.musically',
      label: (input.label as string) || 'TikTok',
      versionName: '37.4.3',
      versionCode: 2023704030,
      launchActivity: 'com.ss.android.ugc.aweme.splash.SplashActivity',
      orientation: input.orientation || 'portrait',
      abis: ['arm64-v8a'],
      filePath: input.filePath || '',
      iconData: '',
      deviceId: input.deviceId || '',
      proxyId: input.proxyId || '',
      notes: input.notes || '',
      shortcutPath: input.createShortcut ? '/Users/dobby/Applications/AnyProfile Apps/TikTok.app' : '',
      installedAt: new Date().toISOString(),
      lastOpenAt: '',
    }
    previewAPKs = [rec, ...previewAPKs.filter((a) => a.package !== rec.package)]
    return rec
  },
  UpdateAPK: async (input: Record<string, unknown>) => {
    const pkg = String(input.package || '')
    let updated: Record<string, unknown> | undefined
    previewAPKs = previewAPKs.map((a) => {
      if (a.package !== pkg) return a
      updated = { ...a, label: input.label || a.label, orientation: input.orientation || a.orientation, proxyId: input.proxyId ?? '', notes: input.notes ?? '' }
      return updated
    })
    return updated ?? previewAPKs[0]
  },
  SetAPKOrientation: async (pkg: string, orientation: string) => {
    previewAPKs = previewAPKs.map((a) => (a.package === pkg ? { ...a, orientation } : a))
  },
  SetAPKDevice: async (pkg: string, deviceId: string) => {
    previewAPKs = previewAPKs.map((a) => (a.package === pkg ? { ...a, deviceId } : a))
  },
  CreateAPKShortcut: async (pkg: string) => {
    const sc = `/Users/dobby/Applications/AnyProfile Apps/${pkg}.app`
    previewAPKs = previewAPKs.map((a) => (a.package === pkg ? { ...a, shortcutPath: sc } : a))
    return sc
  },
  DeleteAPK: async (pkg: string) => {
    previewAPKs = previewAPKs.filter((a) => a.package !== pkg)
    previewTrashedAPKs = previewTrashedAPKs.filter((a) => a.package !== pkg)
  },
  ListTrashedAPKs: async () => previewTrashedAPKs,
  TrashAPK: async (pkg: string) => {
    const found = previewAPKs.find((a) => a.package === pkg)
    if (found) {
      previewAPKs = previewAPKs.filter((a) => a.package !== pkg)
      previewTrashedAPKs = [{ ...found, deletedAt: new Date().toISOString() }, ...previewTrashedAPKs]
    }
  },
  RestoreAPK: async (pkg: string) => {
    const found = previewTrashedAPKs.find((a) => a.package === pkg)
    if (found) {
      previewTrashedAPKs = previewTrashedAPKs.filter((a) => a.package !== pkg)
      previewAPKs = [{ ...found, deletedAt: '' }, ...previewAPKs]
    }
  },
  PurgeAPK: async (pkg: string) => {
    previewTrashedAPKs = previewTrashedAPKs.filter((a) => a.package !== pkg)
    previewAPKs = previewAPKs.filter((a) => a.package !== pkg)
  },
  OpenAPKStore: async () => {},
  InstallStoreAPK: async (input: Record<string, unknown>) => {
    const pkg = String(input.package || 'com.zhiliaoapp.musically')
    const rec = {
      package: pkg,
      label: String(input.label || pkg),
      versionName: '47.9.3',
      versionCode: 2024709030,
      launchActivity: '',
      orientation: String(input.orientation || 'auto'),
      abis: ['arm64-v8a'],
      filePath: `/tmp/${pkg}.apks`,
      iconData: '',
      deviceId: 'apk-runner',
      proxyId: String(input.proxyId || ''),
      notes: String(input.notes || ''),
      shortcutPath: input.createShortcut ? `/Users/dobby/Applications/AnyProfile Apps/${pkg}.app` : '',
      installedAt: new Date().toISOString(),
      lastOpenAt: new Date().toISOString(),
    }
    previewAPKs = [rec, ...previewAPKs.filter((a) => a.package !== pkg)]
    return rec
  },
  SearchAPKStore: async (query: string) => {
    const catalog = [
      { package: 'com.zhiliaoapp.musically', title: 'TikTok', developer: 'TikTok Pte. Ltd.', iconUrl: 'https://play-lh.googleusercontent.com/2o7iuqPe-0msP3DvNhzoOgNo4eZ6GkL_RtGVeKyBn5UBQAW5cw-GW5V3wDOHB1yTQuqWzrFLFOv2u4_5ea1uhg=s96', rating: '4.4', category: 'Social' },
      { package: 'com.instagram.android', title: 'Instagram', developer: 'Instagram', iconUrl: 'https://play-lh.googleusercontent.com/yHi59jmO_lVamcyJ1i3rM1_E8bAiAspShnGjjURq05ipQQSUksO3QVEsXTegRSqul038-4YNA7O644XAcx251Q=s96', rating: '4.4', category: 'Social' },
      { package: 'com.facebook.katana', title: 'Facebook', developer: 'Meta Platforms, Inc.', iconUrl: 'https://play-lh.googleusercontent.com/12KEJDhgk6oyE1VgmfCuFzFrQripZ_endElbvEhU1rZawQgV3RI-v3II8fDslI1sdC_WKBkmtxS3jxuIihk33Q=s96', rating: '4.3', category: 'Social' },
      { package: 'com.twitter.android', title: 'X', developer: 'X Corp.', iconUrl: 'https://play-lh.googleusercontent.com/IsLsCD4eLC2CYvlkgTI6Z5TROj0BJIBgUF7BZ5eliTzyyTjqG_mbofeG4kw2s7oG_JZMSi5ErLz_qsDi169C8w=s96', rating: '4.2', category: 'Social' },
      { package: 'com.whatsapp', title: 'WhatsApp Messenger', developer: 'WhatsApp LLC', iconUrl: 'https://play-lh.googleusercontent.com/Gqxk4T0uZsDwFp07DE-508hkyvcNmgFuRwPiwTEfF7D7OzGv1FdHDzEyMxNsSBZLOJlGpe3ULvVM2RgrRAlBqA=s96', rating: '4.3', category: 'Communication' },
      { package: 'org.telegram.messenger', title: 'Telegram', developer: 'Telegram FZ-LLC', iconUrl: 'https://play-lh.googleusercontent.com/PyZ3akMGXPV0tKKirKNwfO--PSQW3FHR6rD_H9mAaukZ8LiHyYFuBLeU8UZ2ok6r5SP79-3prkfybWKh98AZAD0=s96', rating: '4.5', category: 'Communication' },
      { package: 'com.lemon.lvoverseas', title: 'CapCut', developer: 'Bytedance Pte. Ltd.', iconUrl: 'https://play-lh.googleusercontent.com/M78HyakHaxKrjoeqYx41E9DXfVYYtx67nvc7Ks4G4zFQeaAJdGCi8gzzGSrHIwlrmnJS6zD9S4fAXqdEwfuHQAQ=s96', rating: '4.4', category: 'Video' },
      { package: 'com.shopee.vn', title: 'Shopee', developer: 'Shopee', iconUrl: 'https://play-lh.googleusercontent.com/mlS7AEDM9Ef-bEd_kc25xhtmJQN6hgpEEd3BQm20kIWMJNKWYfO93tuNJBT9WVcs8oZ9tpHdAPbEXI6FSsyw=s96', rating: '4.6', category: 'Shopping' },
    ]
    const q = (query || '').trim().toLowerCase()
    if (!q) return catalog
    return catalog.filter((a) =>
      a.title.toLowerCase().includes(q) || a.package.toLowerCase().includes(q) || a.developer.toLowerCase().includes(q),
    )
  },
  ListUncatalogedAPKs: async () => [
    { package: 'com.instagram.android', deviceId: 'apk-runner' },
  ],
  ImportInstalledAPK: async (input: Record<string, unknown>) => {
    const pkg = String(input.package || 'com.instagram.android')
    const rec = {
      package: pkg,
      label: String(input.label || (pkg === 'com.instagram.android' ? 'Instagram' : pkg)),
      versionName: '355.0',
      versionCode: 355000,
      launchActivity: '',
      orientation: String(input.orientation || 'portrait'),
      abis: ['arm64-v8a'],
      filePath: '',
      iconData: '',
      deviceId: 'apk-runner',
      proxyId: String(input.proxyId || ''),
      notes: String(input.notes || ''),
      shortcutPath: input.createShortcut ? '/Users/dobby/Applications/AnyProfile Apps/Instagram.app' : '',
      installedAt: new Date().toISOString(),
      lastOpenAt: '',
    }
    previewAPKs = [rec, ...previewAPKs.filter((a) => a.package !== rec.package)]
    return rec
  },
  DownloadAPKFromURL: async () => ({
    filePath: '/Users/dobby/Downloads/app-from-url.apk',
    sizeBytes: 92 * 1024 * 1024,
    package: 'org.telegram.messenger',
    label: 'Telegram',
    versionName: '11.4.2',
    versionCode: 54000,
    minSdk: 21,
    targetSdk: 35,
    launchActivity: '',
    orientation: 'portrait',
    abis: ['arm64-v8a'],
    isSplitBundle: false,
    iconData: '',
    abiCompatible: true,
    abiWarning: '',
  }),
  LaunchAPK: async () => {},
  CloseAPK: async () => {},
  StopAPKHost: async () => {},
  CompactAPKHostDisk: async () => ({ beforeMb: 4920, afterMb: 3580, freedMb: 1340 }),
  FixAPKHostPlayProtect: async () => {},
  ClearAPKCache: async () => {},
  ClearAPKData: async () => {},
  MobileFastStart: async () => true,
  MaxConcurrentLaunches: async () => 0,
  SetMaxConcurrentLaunches: async () => {},
  AgentProfiles: async () => [],
  ActiveHandoffs: async () => {
    const q = new URLSearchParams(location.search)
    if (q.get('handoff') !== '1') return []
    return [{
      profileId: 'p1',
      profileName: 'Affiliate Kinsta #1',
      reason: 'Solve the reCAPTCHA checkbox on Kinsta affiliate signup',
      url: 'https://kinsta.com/affiliates/',
      startedAt: Date.now() - 12_000,
    }]
  },
  CompleteHandoff: async () => {},
  CancelHandoff: async () => {},
  ListExtensions: async () => [],
  APIStatus: async () => ({ enabled: false, port: 0, running: false, agentManage: false, agentMuteAudio: true }),
  Storage: async () => ({
    profilesBytes: 3.9 * 1024 * 1024 * 1024,
    snapshotsBytes: 798 * 1024 * 1024,
    mobileBytes: 30 * 1024 * 1024 * 1024,
    mobileRuntimeBytes: 7.8 * 1024 * 1024 * 1024,
    enginesBytes: 1.0 * 1024 * 1024 * 1024,
    apkCacheBytes: 516 * 1024 * 1024,
    uploadsBytes: 1.2 * 1024 * 1024 * 1024,
    logsBytes: 45 * 1024 * 1024,
    totalBytes: 45.26 * 1024 * 1024 * 1024,
    orphans: [],
  }),
  SnapshotSettings: async () => ({ auto: true, keep: 1 }),
  SetSnapshotSettings: async () => {},
  ClearCache: async () => 580 * 1024 * 1024,
  ClearUploads: async () => 1.2 * 1024 * 1024 * 1024,
  MediaToolStatus: async () => ({
    installed: true,
    managed: true,
    path: '/Users/demo/Library/Application Support/AnyProfile/tools/yt-dlp',
    ffmpeg: true,
    defaultDir: '/Users/demo/Downloads',
  }),
  InstallMediaTool: async () => ({
    installed: true,
    managed: true,
    path: '/Users/demo/Library/Application Support/AnyProfile/tools/yt-dlp',
    ffmpeg: true,
    defaultDir: '/Users/demo/Downloads',
  }),
  ChooseMediaDir: async () => '/Users/demo/Downloads/Clips',
  RevealPath: async () => {},
  DownloadMedia: async (req: { url?: string; profile?: string; outDir?: string; format?: string }) => ({
    files: [`${req.outDir || '/Users/demo/Downloads'}/Sample Short [demo123].${req.format === 'audio' ? 'mp3' : 'mp4'}`],
    outDir: req.outDir || '/Users/demo/Downloads',
    title: 'How Jet Engines Actually Work',
    extractor: 'Youtube',
    usedProfile: req.profile ? 'Studio US' : '',
    usedCookies: !!req.profile,
    usedProxy: !!req.profile,
  }),
  MobileThumbnail: async (id: string, prev: string) => {
    const hash = `preview-${id}`
    if (prev === hash) return [hash, '']
    const svg = `<svg xmlns="http://www.w3.org/2000/svg" width="220" height="440"><rect width="220" height="440" rx="18" fill="#18202c"/><rect x="18" y="34" width="184" height="44" rx="10" fill="#263347"/><text x="110" y="61" fill="#e5edf7" font-family="sans-serif" font-size="14" text-anchor="middle">${id}</text><rect x="28" y="350" width="164" height="42" rx="12" fill="#2563eb"/><text x="110" y="376" fill="#fff" font-family="sans-serif" font-size="13" text-anchor="middle">Continue</text></svg>`
    return [hash, `data:image/svg+xml;utf8,${encodeURIComponent(svg)}`]
  },
  MobilePreviewFrame: async (id: string) => {
    const svg = `<svg xmlns="http://www.w3.org/2000/svg" width="390" height="844"><rect width="390" height="844" fill="#18202c"/><rect x="30" y="90" width="330" height="64" rx="12" fill="#263347"/><text x="195" y="130" fill="#e5edf7" font-family="sans-serif" font-size="22" text-anchor="middle">${id}</text><rect x="40" y="660" width="310" height="68" rx="16" fill="#2563eb"/><text x="195" y="702" fill="#fff" font-family="sans-serif" font-size="22" text-anchor="middle">Continue</text></svg>`
    return `data:image/svg+xml;utf8,${encodeURIComponent(svg)}`
  },
  MobilePresenceState: async () => ({
    manualHeld: [],
    agents: { 'm-1': { actor: 'mcp', tool: 'device_tap_and_observe', updatedAtMs: Date.now() } },
  }),
  SetMobileManualControl: async (id: string, held: boolean) => {
    emitEvent('mobile:realtime', { deviceId: id, seq: Date.now(), kind: 'manual_control', payload: { held } })
    return { manualHeld: held ? [id] : [], agents: {} }
  },
  InspectMobileUI: async () => ({
    tag: 's-demo0001',
    screenWidth: 780,
    screenHeight: 1688,
    nodes: [
      { ref: 'm1', role: 'text', label: 'Settings', id: 'title', bounds: [60, 180, 660, 128], actionable: false, enabled: true },
      { ref: 'm2', role: 'button', label: 'Continue', id: 'btn_continue', bounds: [80, 1320, 620, 136], actionable: true, enabled: true },
    ],
  }),
  InstallAPKBatch: async (ids: string[]) => ids.map((id, i) => ({
    deviceId: id,
    deviceName: previewMobileDevices.find((d) => d.id === id)?.name ?? id,
    status: i === 0 ? 'installed' : 'unchanged',
    error: '',
  })),
  ListMobileEvidence: async () => ([
    {
      id: 'run-demo-1',
      name: 'Hive-Mind: Login check',
      startedAtMs: Date.now() - 35_000,
      items: [
        {
          deviceId: 'm-1',
          deviceName: 'Pixel Farm #1',
          status: 'failed',
          errorCode: 'EXPECTATION_TIMEOUT',
          error: 'expectation visible timed out after 5000ms',
          screenshot: '',
          logcat: '12-30 22:10:01.102 W ActivityTaskManager: Launch timeout has expired',
          stepsRun: 2,
          elapsedMs: 5420,
        },
        {
          deviceId: 'm-2',
          deviceName: 'Pixel Farm #2',
          status: 'ok',
          stepsRun: 3,
          elapsedMs: 1180,
        },
      ],
    },
  ]),
  AppendMobileMacroStep: async (name: string, step: Record<string, unknown>) => ({
    id: 'macro-inspector',
    name: name || 'Inspector Macro',
    createdAt: new Date().toISOString(),
    steps: [step],
  }),
  SubmitFeedback: async () => ({ id: 'fb-preview-1' }),
}

const app = new Proxy(
  {},
  {
    get(_target, prop) {
      const name = String(prop)
      if (name in answers) return answers[name]
      return async () => (/^(List|Search|Find|Get)/.test(name) ? [] : null)
    },
  },
)

const runtime = new Proxy(
  {},
  {
    get(_target, prop) {
      const name = String(prop)
      if (name === 'EventsOn' || name === 'EventsOnMultiple') {
        return (event: string, fn: (...args: unknown[]) => void) => {
          let set = eventHandlers.get(event)
          if (!set) { set = new Set(); eventHandlers.set(event, set) }
          set.add(fn)
          return () => { set?.delete(fn) }
        }
      }
      if (name.startsWith('Events')) return () => unsubscribe
      if (name === 'ClipboardSetText') return async () => true
      if (/^(Get|Window|Browser)/.test(name)) return async () => ''
      return noop
    },
  },
)

;(window as unknown as Record<string, unknown>).go = {
  main: { App: app },
  service: {},
  store: {},
}
;(window as unknown as Record<string, unknown>).runtime = runtime
