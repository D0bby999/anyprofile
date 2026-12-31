// SPDX-License-Identifier: AGPL-3.0-or-later
// @vitest-environment jsdom
import { afterEach, describe, expect, it, vi } from 'vitest'
import { cleanup, fireEvent, render, screen, waitFor, within } from '@testing-library/react'
import { t } from '../i18n'
import { ConfirmProvider } from '../components/confirm'
import { ToastProvider } from '../components/toast'

const api = {
  ListProxies: vi.fn(() => Promise.resolve([{ id: 'px', label: 'gw.example:1', country: 'JP', exitIp: '2.2.2.2', rotating: false, usedBy: [], assignable: true }])),
  StartMobileDevice: vi.fn(() => Promise.resolve({ warning: '' })),
  BackupMobileDevice: vi.fn(() => Promise.resolve()),
  InstallMobileApps: vi.fn(() => Promise.resolve(2)),
  InstallMobileAurora: vi.fn(() => Promise.resolve()),
  ShowMobileDevice: vi.fn(() => Promise.resolve()),
  InstallMobileRuntime: vi.fn(() => Promise.resolve()),
  CreateMobileDevice: vi.fn(() => Promise.resolve({ id: 'n' })),
  TrashMobileDevice: vi.fn(() => Promise.resolve()),
  RestoreMobileDevice: vi.fn(() => Promise.resolve()),
  OpenMobileRuntimeSource: vi.fn(() => Promise.resolve()),
  MobileFastStart: vi.fn(() => Promise.resolve(true)),
  SetMobileFastStart: vi.fn(() => Promise.resolve()),
  ScreenshotMobileDevice: vi.fn(() => Promise.resolve('/tmp/shot.jpg')),
  MobilePreviewFrame: vi.fn(() => Promise.resolve('data:image/png;base64,abc')),
  MobileThumbnail: vi.fn(() => Promise.resolve(['hash', 'data:image/jpeg;base64,preview'])),
  MobilePresenceState: vi.fn(() => Promise.resolve({ manualHeld: [], agents: {} })),
  SetMobileManualControl: vi.fn(() => Promise.resolve({ manualHeld: ['d1'], agents: {} })),
  InspectMobileUI: vi.fn(() => Promise.resolve({
    tag: 's-test1',
    screenWidth: 780,
    screenHeight: 1688,
    nodes: [{ ref: 'm1', role: 'button', label: 'Continue', id: 'btn_ok', bounds: [100, 200, 300, 120], actionable: true, enabled: true }],
  })),
  InstallAPKBatch: vi.fn(() => Promise.resolve([{ deviceId: 'd1', deviceName: 'Phone 1', status: 'unchanged', error: '' }])),
  ListMobileEvidence: vi.fn(() => Promise.resolve([
    {
      id: 'run-1',
      name: 'Matrix check',
      startedAtMs: 1,
      items: [
        { deviceId: 'd1', deviceName: 'Phone 1', status: 'failed', errorCode: 'EXPECTATION_TIMEOUT', error: 'timed out', logcat: 'W TestLog', stepsRun: 1, elapsedMs: 900 },
      ],
    },
  ])),
  AppendMobileMacroStep: vi.fn(() => Promise.resolve({ id: 'mac-1', name: 'Inspector Macro', createdAt: '', steps: [{}] })),
  TapMobileDevice: vi.fn(() => Promise.resolve()),
  SwipeMobileDevice: vi.fn(() => Promise.resolve()),
  PressMobileKey: vi.fn(() => Promise.resolve()),
  StartMobileRecording: vi.fn(() => Promise.resolve()),
  StopMobileRecording: vi.fn(() => Promise.resolve('/tmp/clip.mp4')),
  MobileWindowOnTop: vi.fn(() => Promise.resolve(false)),
  SetMobileWindowOnTop: vi.fn(() => Promise.resolve()),
  UpdateMobileDevice: vi.fn(() => Promise.resolve()),
}
const openExternal = vi.fn()
vi.mock('../api', async (orig) => ({
  ...(await orig<typeof import('../api')>()),
  openExternal: (u: string) => openExternal(u),
  onDataChanged: () => () => {},
  onEngineProgress: () => () => {},
  onMobileRealtime: () => () => {},
  Api: api,
}))
const { MobilePage } = await import('./mobile-page')

afterEach(() => { cleanup(); vi.clearAllMocks(); localStorage.clear() })

const device = (extra = {}) => ({
  id: 'd1', name: 'Phone 1', driver: 'avo', platform: 'darwin', driverRef: 'd1', proxyId: 'px', ramMb: 4096, cpus: 3,
  imageVersion: '16968706', notes: '', tags: ['jp'], pinned: false, serial: 1, createdAt: '', updatedAt: '', lastOpenAt: '',
  backedUpAt: '', deletedAt: '', state: 'stopped', error: '', ...extra,
})
const openRowMenu = async (index = 0) => fireEvent.click(screen.getAllByRole('button', { name: t.menu.more })[index])
const avail = (extra = {}) => ({ supported: true, driver: 'avo', pro: true, ready: true, reason: '', message: '', ...extra })

function page(rows: object[], a: object, onOpenPro = vi.fn()) {
  const mobile = { rows, avail: a, error: '', setError: vi.fn(), reload: vi.fn() } as never
  render(<ConfirmProvider><ToastProvider><MobilePage mobile={mobile} onOpenPro={onOpenPro} onOpenSettings={vi.fn()} /></ToastProvider></ConfirmProvider>)
  return onOpenPro
}

describe('MobilePage', () => {
  it('explains Pro, honestly, and cannot create without it', () => {
    const onOpenPro = page([], avail({ pro: false }))
    expect(screen.getByText(t.mobile.proText)).toBeTruthy()
    expect(screen.getByText(t.mobile.proHonest)).toBeTruthy()
    expect((screen.getByRole('button', { name: t.mobile.newDevice }) as HTMLButtonElement).disabled).toBe(true)
    fireEvent.click(screen.getByRole('button', { name: t.mobile.getPro }))
    expect(onOpenPro).toHaveBeenCalled()
  })

  it('keeps a lapsed subscription\u2019s devices: no opening, backing up still works', async () => {
    page([device()], avail({ pro: false }))
    expect(screen.getByText(t.mobile.proLapsed)).toBeTruthy()
    expect((screen.getByRole('button', { name: t.mobile.open }) as HTMLButtonElement).disabled).toBe(true)
    await openRowMenu()
    fireEvent.click(screen.getByRole('menuitem', { name: t.mobile.backup }))
    await waitFor(() => expect(api.BackupMobileDevice).toHaveBeenCalledWith('d1'))
  })

  it('shows running devices in Studio and opens the correct viewer', async () => {
    page([device({ state: 'running' }), device({ id: 'd2', name: 'Phone 2', state: 'stopped' })], avail())
    fireEvent.click(screen.getByRole('button', { name: 'Mobile Studio' }))
    const studio = await screen.findByRole('dialog', { name: 'Mobile Studio · 1' })
    await waitFor(() => expect(api.MobileThumbnail).toHaveBeenCalledWith('d1', ''))
    expect(within(studio).queryByText('Phone 2')).toBeNull()
    fireEvent.click(within(studio).getByRole('button', { name: /Phone 1/ }))
    const img = await screen.findByRole('img', { name: 'Phone 1' })
    expect(img.getAttribute('src')).toBe('data:image/png;base64,abc')
  })

  it('supports Take over, Group APK Install, Evidence modal, and Visual UI Inspector', async () => {
    page([device({ state: 'running' })], avail())
    fireEvent.click(screen.getByRole('button', { name: 'Mobile Studio' }))
    const studio = await screen.findByRole('dialog', { name: 'Mobile Studio · 1' })

    // Human Take over toggles manual control via RPC
    fireEvent.click(within(studio).getByRole('button', { name: t.mobile.studioTakeOver }))
    await waitFor(() => expect(api.SetMobileManualControl).toHaveBeenCalledWith('d1', true))

    // Group APK Install calls InstallAPKBatch and renders unchanged badge
    fireEvent.click(within(studio).getByRole('button', { name: t.mobile.studioGroupInstall }))
    const gi = await screen.findByRole('dialog', { name: t.mobile.groupInstallTitle })
    fireEvent.click(within(gi).getByRole('button', { name: new RegExp(t.mobile.groupInstallPick) }))
    await waitFor(() => expect(api.InstallAPKBatch).toHaveBeenCalledWith(['d1'], ''))
    expect(await within(gi).findByText(t.mobile.groupInstallUnchanged)).toBeTruthy()
    fireEvent.click(within(gi).getAllByRole('button', { name: t.common.close })[0])

    // Evidence modal renders failed runs & logcat
    fireEvent.click(within(studio).getByRole('button', { name: t.mobile.studioEvidence }))
    const ev = await screen.findByRole('dialog', { name: t.mobile.evidenceTitle })
    expect(await within(ev).findByText('W TestLog')).toBeTruthy()
    fireEvent.click(within(ev).getAllByRole('button', { name: t.common.close })[0])

    // Viewer Visual UI Inspector (key I) loads nodes and adds step to Macro
    fireEvent.click(within(studio).getByRole('button', { name: /Phone 1/ }))
    const viewer = await screen.findByRole('dialog', { name: 'Phone 1' })
    fireEvent.click(within(viewer).getByRole('button', { name: t.mobile.inspectUi }))
    await waitFor(() => expect(api.InspectMobileUI).toHaveBeenCalledWith('d1'))
  })

  it('stops Studio polling on close, including late frames', async () => {
    api.MobileThumbnail.mockClear()
    let finish!: (frame: string[]) => void
    api.MobileThumbnail.mockImplementationOnce(() => new Promise<string[]>(resolve => { finish = resolve }))
    page([device({ state: 'running' })], avail())
    fireEvent.click(screen.getByRole('button', { name: 'Mobile Studio' }))
    await waitFor(() => expect(api.MobileThumbnail).toHaveBeenCalledTimes(1))
    fireEvent.keyDown(window, { key: 'Escape' })
    expect(screen.queryByRole('dialog', { name: 'Mobile Studio · 1' })).toBeNull()
    vi.useFakeTimers()
    try {
      finish(['etag', 'data:image/jpeg;base64,a'])
      await vi.advanceTimersByTimeAsync(2500)
      expect(api.MobileThumbnail).toHaveBeenCalledTimes(1)
    } finally {
      vi.useRealTimers()
    }
  })

  it('fits the in-app viewer and its input coordinates to the live frame', async () => {
    page([device({ state: 'running' })], avail())
    await openRowMenu()
    fireEvent.click(screen.getByRole('menuitem', { name: t.mobile.viewInApp }))
    await waitFor(() => expect(api.MobilePreviewFrame).toHaveBeenCalledWith('d1'))
    const dialog = await screen.findByRole('dialog')
    const img = await within(dialog).findByRole('img', { name: 'Phone 1' })
    for (const [w, h] of [[1688, 780], [780, 1688]]) {
      Object.defineProperties(img, { naturalWidth: { value: w, configurable: true }, naturalHeight: { value: h, configurable: true } })
      fireEvent.load(img)
      expect(dialog.classList.contains('landscape')).toBe(w > h)
      fireEvent.wheel(img, { deltaY: 1 })
      expect(api.SwipeMobileDevice).toHaveBeenLastCalledWith('d1', w / 2, Math.round(h * 0.72), w / 2, Math.round(h * 0.28), 220)
    }
  })

  it('takes a screenshot from the row menu', async () => {
    page([device({ state: 'running' })], avail())
    await openRowMenu()
    fireEvent.click(screen.getByRole('menuitem', { name: t.mobile.screenshot }))
    await waitFor(() => expect(api.ScreenshotMobileDevice).toHaveBeenCalledWith('d1'))
  })

  it('downloads Android when the runtime is missing', async () => {
    page([], avail({ ready: false, reason: 'anymobile_runtime_missing', message: '' }))
    fireEvent.click(screen.getByRole('button', { name: t.mobile.install }))
    await waitFor(() => expect(api.InstallMobileRuntime).toHaveBeenCalled())
  })

  it('offers a runtime repair instead of an Android download for a checksum mismatch', async () => {
    page([device()], avail({ ready: false, reason: 'anymobile_runtime_mismatch' }))
    expect(screen.getByText(t.mobile.repairRuntimeTitle)).toBeTruthy()
    expect(screen.queryByText(t.mobile.installTitle)).toBeNull()
    fireEvent.click(screen.getByRole('button', { name: t.engines.reinstall }))
    await waitFor(() => expect(api.InstallMobileRuntime).toHaveBeenCalledTimes(1))
  })

  it('keeps certification out of device cards and list rows', () => {
    page([device({ withGms: true, playProtect: { status: 'uncertified' } })], avail())
    expect(screen.queryByText(t.mobile.playProtectUncertified)).toBeNull()
    fireEvent.click(screen.getByRole('button', { name: t.mobile.views.list }))
    expect(screen.queryByText(t.mobile.playProtectUncertified)).toBeNull()
  })

  it('allows opening migrated legacy QEMU devices on Metal', () => {
    page([device({ driver: 'vm' })], avail({ driver: 'avo', ready: true }))
    expect((screen.getByRole('button', { name: t.mobile.open }) as HTMLButtonElement).disabled).toBe(false)
  })

  it('offers the official LDPlayer download and checks again when missing', () => {
    const reload = vi.fn()
    const mobile = { rows: [], avail: avail({ driver: 'ldplayer', ready: false, reason: 'ldplayer_missing' }), error: '', setError: vi.fn(), reload } as never
    render(<ConfirmProvider><ToastProvider><MobilePage mobile={mobile} onOpenPro={vi.fn()} onOpenSettings={vi.fn()} /></ToastProvider></ConfirmProvider>)
    expect(screen.getByText(t.mobile.ldplayerLite)).toBeTruthy()
    fireEvent.click(screen.getByRole('button', { name: t.mobile.ldplayerDownload }))
    expect(openExternal).toHaveBeenCalledWith('https://www.ldplayer.net/')
    fireEvent.click(screen.getByRole('button', { name: t.mobile.ldplayerCheck }))
    expect(reload).toHaveBeenCalled()
    expect((screen.getByRole('button', { name: t.mobile.newDevice }) as HTMLButtonElement).disabled).toBe(true)
  })

  it('opens a device and warns when memory is tight', async () => {
    api.StartMobileDevice.mockResolvedValueOnce({ warning: 'ram_tight' })
    page([device()], avail())
    const proxy = await screen.findByText('gw.example:1')
    expect(proxy.closest('.sr-only')).toBeNull()
    fireEvent.click(screen.getByRole('button', { name: t.mobile.open }))
    await waitFor(() => expect(api.StartMobileDevice).toHaveBeenCalledWith('d1'))
    expect(await screen.findByText(t.mobile.ramTight)).toBeTruthy()
  })

  it('shows direct connection visibly on a device card when no proxy is assigned', async () => {
    page([device({ proxyId: '' })], avail())
    const direct = await screen.findByText(t.common.direct)
    expect(direct.closest('.sr-only')).toBeNull()
  })

  it('says a running device has no network when its proxy stopped answering', async () => {
    api.ListProxies.mockImplementationOnce(() => Promise.resolve([{ id: 'px', label: 'gw.example:1', country: 'JP', exitIp: '2.2.2.2',
      rotating: false, usedBy: [], assignable: false, failedAt: '2026-10-24T08:00:00Z' }]))
    page([device({ proxyId: 'px', state: 'running' })], avail())
    expect(await screen.findByText(t.mobile.proxyDown)).toBeTruthy()
  })

  it('moves a device to the trash with Undo', async () => {
    page([device()], avail())
    await openRowMenu()
    fireEvent.click(screen.getByRole('menuitem', { name: t.mobile.trash }))
    await waitFor(() => expect(api.TrashMobileDevice).toHaveBeenCalledWith('d1'))
    fireEvent.click(await screen.findByRole('button', { name: t.common.undo }))
    await waitFor(() => expect(api.RestoreMobileDevice).toHaveBeenCalledWith('d1'))
  })

  it('says Beta, and Coming soon instead of a Download that can only fail while the runtime is not out', () => {
    const missing = { ready: false, reason: 'anymobile_runtime_missing' }
    const comp = (latest: string) => ({ runtime: { engine: 'anymobile-avo', installed: '', latest }, image: { engine: 'anymobile-avo-image', installed: '', latest: '' } })
    page([], avail({ ...missing, install: comp('') }))
    expect(screen.getByText(t.mobile.beta)).toBeTruthy()
    expect(screen.getByText(t.mobile.comingSoon)).toBeTruthy()
    expect(screen.queryByRole('button', { name: t.mobile.install })).toBeNull()
    cleanup()
    page([], avail({ ...missing, install: comp('1.0.0') }))
    expect(screen.getByText(t.mobile.installText)).toBeTruthy()
    expect(screen.getByRole('button', { name: t.mobile.install })).toBeTruthy()
  })

  it('does not publish the runtime source link', () => {
    const comp = { runtime: { engine: 'anymobile-avo', installed: '1.0.0', latest: '1.0.0' }, image: { engine: 'anymobile-avo-image', installed: '16968706', latest: '' } }
    page([device()], avail({ install: comp }))
    expect(screen.queryByRole('link', { name: t.mobile.runtimeSource })).toBeNull()
  })

  it('links to the guide for installing apps', () => {
    page([device()], avail())
    fireEvent.click(screen.getByRole('link', { name: 'Aurora Store' }))
    expect(openExternal).toHaveBeenCalledWith('https://f-droid.org/packages/com.aurora.store/')
    fireEvent.click(screen.getByRole('link', { name: t.mobile.apkGuide }))
    expect(openExternal).toHaveBeenCalledWith('https://github.com/D0bby999/anyprofile/blob/master/docs/mobile-apps.md')
  })

  it('installs apps on a running device only', async () => {
    page([device({ state: 'running' })], avail())
    await openRowMenu()
    fireEvent.click(screen.getByRole('menuitem', { name: t.mobile.installApps }))
    await waitFor(() => expect(api.InstallMobileApps).toHaveBeenCalledWith('d1'))
    expect(await screen.findByText(t.mobile.appsInstalled(2))).toBeTruthy()
    await openRowMenu()
    fireEvent.click(screen.getByRole('menuitem', { name: t.mobile.installAurora }))
    await waitFor(() => expect(api.InstallMobileAurora).toHaveBeenCalledWith('d1'))
    expect(await screen.findByText(t.mobile.auroraInstalled)).toBeTruthy()
    cleanup()
    page([device()], avail())
    await openRowMenu()
    expect(screen.queryByRole('menuitem', { name: t.mobile.installApps })).toBeNull()
  })

  it('shows the current startup phase', () => {
    const mobile = { rows: [device({ state: 'starting' })], avail: avail(), error: '', setError: vi.fn(), reload: vi.fn(), phases: { d1: 'boot' } } as never
    render(<ConfirmProvider><ToastProvider><MobilePage mobile={mobile} onOpenPro={vi.fn()} onOpenSettings={vi.fn()} /></ToastProvider></ConfirmProvider>)
    expect(screen.getByRole('status').textContent).toBe(t.mobile.startPhase.boot)
  })

  it('shows Close and Show window for a running device and locks backup', async () => {
    page([device({ state: 'running' })], avail())
    expect(screen.getByRole('button', { name: t.mobile.close })).toBeTruthy()
    await openRowMenu()
    expect((screen.getByRole('menuitem', { name: t.mobile.backup }) as HTMLButtonElement).disabled).toBe(true)
    fireEvent.click(screen.getByRole('button', { name: t.mobile.show }))
    await waitFor(() => expect(api.ShowMobileDevice).toHaveBeenCalledWith('d1'))
  })

  it('creates a device with the default memory and an automatic proxy', async () => {
    page([], avail())
    fireEvent.click(screen.getAllByRole('button', { name: t.mobile.newDevice })[0])
    fireEvent.change(screen.getByPlaceholderText(t.mobile.namePlaceholder), { target: { value: 'Phone 2' } })
    const create = screen.getByRole('button', { name: t.mobile.create }) as HTMLButtonElement
    await waitFor(() => expect(create.disabled).toBe(false))
    fireEvent.click(create)
    await waitFor(() => expect(api.StartMobileDevice).toHaveBeenCalledWith('n'))
    expect(api.CreateMobileDevice).toHaveBeenCalledTimes(1)
    const input = (api.CreateMobileDevice.mock.calls[0] as unknown[])[0] as { name: string; ramMb: number; proxyId: string }
    expect(input).toMatchObject({ name: 'Phone 2', cpus: 3, ramMb: 4096, proxyId: 'auto', screenW: 780, screenH: 1688, withGms: true })
  })

  it('keeps the new device when its first launch fails', async () => {
    api.StartMobileDevice.mockRejectedValueOnce(new Error('launch failed'))
    page([], avail())
    fireEvent.click(screen.getAllByRole('button', { name: t.mobile.newDevice })[0])
    const create = screen.getByRole('button', { name: t.mobile.create }) as HTMLButtonElement
    await waitFor(() => expect(create.disabled).toBe(false))
    fireEvent.click(create)
    expect(await screen.findByText(t.mobile.createdButStopped('launch failed'))).toBeTruthy()
    expect(screen.queryByRole('dialog')).toBeNull()
    expect(api.CreateMobileDevice).toHaveBeenCalledTimes(1)
  })

  it('opens the rightbar drawer when clicking a row or selecting Edit in row menu', async () => {
    page([device({ id: 'd1', name: 'Phone 1' }), device({ id: 'd2', name: 'Phone 2' })], avail())
    expect(screen.queryByRole('complementary')).toBeNull()

    fireEvent.click(screen.getByText('Phone 1'))
    const drawer = await screen.findByRole('complementary', { name: t.mobile.drawerLabel('Phone 1') })
    expect(drawer).toBeTruthy()
    expect(screen.queryByRole('dialog')).toBeNull()

    fireEvent.click(screen.getByRole('button', { name: t.drawer.close }))
    expect(screen.queryByRole('complementary')).toBeNull()

    await openRowMenu()
    fireEvent.click(screen.getByRole('menuitem', { name: t.mobile.edit }))
    expect(await screen.findByRole('complementary', { name: t.mobile.drawerLabel('Phone 1') })).toBeTruthy()
  })

  it('filters mobile devices via search field', () => {
    page([device({ id: 'd1', name: 'TikTok US', serial: 101 }), device({ id: 'd2', name: 'Shopee VN', serial: 202 })], avail())
    expect(screen.getByText('TikTok US')).toBeTruthy()
    expect(screen.getByText('Shopee VN')).toBeTruthy()

    const searchInput = screen.getByLabelText(t.mobile.search)
    fireEvent.change(searchInput, { target: { value: 'tiktok' } })
    expect(screen.getByText('TikTok US')).toBeTruthy()
    expect(screen.queryByText('Shopee VN')).toBeNull()

    fireEvent.change(searchInput, { target: { value: '#202' } })
    expect(screen.queryByText('TikTok US')).toBeNull()
    expect(screen.getByText('Shopee VN')).toBeTruthy()
  })

  it('switches tabs in the mobile rightbar drawer and updates device configuration', async () => {
    page([device({ id: 'd1', name: 'Phone 1', ramMb: 3072, cpus: 4, preset: 'balanced', identityJson: '{"template":"s24ultra","model":"SM-S928B","manufacturer":"samsung","imei":"350894121234568","serial":"A1B2C3D4E5F607","glVendor":"Qualcomm","glRenderer":"Adreno (TM) 750"}' })], avail())
    fireEvent.click(screen.getByText('Phone 1'))
    const drawer = await screen.findByRole('complementary')

    fireEvent.click(screen.getByRole('tab', { name: t.mobile.hardware }))
    expect(within(drawer).getByText(`${t.mobile.presetAutomation} (2 CPU · 2 GB · ${t.mobile.fps60})`)).toBeTruthy()
    expect(within(drawer).getByText(`${t.mobile.presetInteractive} (6 CPU · 4 GB · ${t.mobile.fps120})`)).toBeTruthy()
    expect(within(drawer).getByText('350894121234568')).toBeTruthy()
    expect(within(drawer).getByRole('button', { name: t.mobile.regenIdentity })).toBeTruthy()

    fireEvent.click(screen.getByRole('tab', { name: t.mobile.activity }))
    expect(within(drawer).getAllByText('#1').length).toBeGreaterThanOrEqual(1)
    expect(within(drawer).getByRole('button', { name: t.mobile.backupNow })).toBeTruthy()
  })

  it('renders order numbering and drag grip for each mobile device', () => {
    page([
      device({ id: 'd1', name: 'Phone 1', serial: 1 }),
      device({ id: 'd2', name: 'Phone 2', serial: 2 }),
    ], avail())

    expect(screen.getByRole('list')).toBeTruthy()
    expect(screen.getAllByRole('listitem').length).toBe(2)
    expect(screen.getAllByText(t.mobile.deviceSpecs(3, 4)).length).toBe(2)
    const grips = screen.getAllByLabelText(/Move Phone/)
    expect(grips.length).toBe(2)
    expect(screen.getByText('1')).toBeTruthy()
    expect(screen.getByText('2')).toBeTruthy()
  })

  it('switches between cards and the Web-style table without losing order or selection', () => {
    const rows = [device(), device({ id: 'd2', name: 'Phone 2', serial: 2 })]
    page(rows, avail())
    const cards = screen.getByRole('list')
    fireEvent.keyDown(within(cards).getByRole('button', { name: t.profiles.dragRow('Phone 1') }), { key: 'ArrowRight' })
    expect(within(cards).getAllByRole('listitem')[0].textContent).toContain('Phone 2')
    fireEvent.click(screen.getByRole('checkbox', { name: 'Phone 1' }))
    fireEvent.click(screen.getByRole('button', { name: t.mobile.views.list }))
    const table = screen.getByRole('table', { name: t.mobile.title })
    expect(screen.queryByRole('list')).toBeNull()
    expect(within(table).getByRole('columnheader', { name: t.mobile.colState })).toBeTruthy()
    expect(within(table).getAllByRole('row')[1].textContent).toContain('Phone 2')
    expect((within(table).getByRole('checkbox', { name: 'Phone 1' }) as HTMLInputElement).checked).toBe(true)
    cleanup()
    page(rows, avail())
    expect(screen.getByRole('button', { name: t.mobile.views.list }).getAttribute('aria-pressed')).toBe('true')
    expect(screen.getByRole('table')).toBeTruthy()
  })

  it('drags cards into a shared order without moving them across the pinned group', () => {
    page([device({ pinned: true }), device({ id: 'd2', name: 'Phone 2', serial: 2 }), device({ id: 'd3', name: 'Phone 3', serial: 3 })], avail())
    const cards = screen.getAllByRole('listitem')
    const dataTransfer = { setData: vi.fn(), effectAllowed: '', dropEffect: '' }
    fireEvent.dragStart(within(cards[1]).getByRole('button', { name: t.profiles.dragRow('Phone 2') }), { dataTransfer })
    fireEvent.drop(cards[0], { dataTransfer })
    expect(cards[0].textContent).toContain('Phone 1')
    fireEvent.dragOver(cards[2], { dataTransfer })
    fireEvent.drop(cards[2], { dataTransfer })
    expect(screen.getAllByRole('listitem').map((item) => item.getAttribute('data-id'))).toEqual(['d1', 'd3', 'd2'])
  })

  it('keeps search and the running-device actions available in list mode', async () => {
    page([device({ state: 'running' }), device({ id: 'd2', name: 'Phone 2', serial: 2 })], avail())
    fireEvent.change(screen.getByLabelText(t.mobile.search), { target: { value: '#1' } })
    fireEvent.click(screen.getByRole('button', { name: t.mobile.views.list }))
    const table = screen.getByRole('table')
    expect(within(table).getAllByRole('row')).toHaveLength(2)
    await openRowMenu()
    fireEvent.click(screen.getByRole('menuitem', { name: t.mobile.installApps }))
    await waitFor(() => expect(api.InstallMobileApps).toHaveBeenCalledWith('d1'))
  })

  it('supports selecting individual rows and bulk deletion', async () => {
    page([
      device({ id: 'd1', name: 'Phone 1' }),
      device({ id: 'd2', name: 'Phone 2' }),
    ], avail())

    const box1 = screen.getByRole('checkbox', { name: 'Phone 1' })
    fireEvent.click(box1)

    expect(screen.getByText(t.profiles.selected(1))).toBeTruthy()
    const delBtn = screen.getByRole('button', { name: t.common.delete })
    fireEvent.click(delBtn)
    fireEvent.click(within(await screen.findByRole('dialog')).getByRole('button', { name: t.common.delete }))

    await waitFor(() => expect(api.TrashMobileDevice).toHaveBeenCalledWith('d1'))
  })

  it('toggles all devices via the header checkbox', () => {
    page([
      device({ id: 'd1', name: 'Phone 1' }),
      device({ id: 'd2', name: 'Phone 2' }),
    ], avail())

    const selectAll = screen.getByRole('checkbox', { name: t.profiles.selectAll(2) }) as HTMLInputElement
    expect(selectAll.checked).toBe(false)

    fireEvent.click(selectAll)
    expect(screen.getByText(t.profiles.selected(2))).toBeTruthy()

    fireEvent.click(screen.getByRole('button', { name: t.common.cancel }))
    expect(screen.queryByText(t.profiles.selected(2))).toBeNull()
  })
})
