// SPDX-License-Identifier: AGPL-3.0-or-later
// @vitest-environment jsdom
import { afterEach, describe, expect, it, vi } from 'vitest'
import { cleanup, fireEvent, render, screen, waitFor, within } from '@testing-library/react'
import { t } from '../i18n'
import { ConfirmProvider } from '../components/confirm'
import { ToastProvider } from '../components/toast'
import { ApkPage } from './apk-page'

const mockApi = vi.hoisted(() => ({
  ListAPKs: vi.fn(),
  ListAPKAccounts: vi.fn().mockResolvedValue([]),
  TrashAPKAccount: vi.fn().mockResolvedValue(undefined),
  RestoreAPKAccount: vi.fn().mockResolvedValue(undefined),
  DeleteAPKAccount: vi.fn().mockResolvedValue(undefined),
  CloneAPKToMobile: vi.fn().mockResolvedValue([]),
  StartMobileDevice: vi.fn().mockResolvedValue({ warning: '' }),
  ShowMobileDevice: vi.fn().mockResolvedValue(undefined),
  StopMobileDevice: vi.fn().mockResolvedValue(undefined),
  SendMobileToAFK: vi.fn().mockResolvedValue(undefined),
  UpdateMobileDevice: vi.fn().mockResolvedValue(undefined),
  ArrangeMobileWindows: vi.fn().mockResolvedValue(2),
  BulkStartMobileDevices: vi.fn().mockResolvedValue({ ok: 1, failed: 0, errors: [] }),
  BulkStopMobileDevices: vi.fn().mockResolvedValue({ ok: 1, failed: 0, errors: [] }),
  BulkSendMobileToAFK: vi.fn().mockResolvedValue({ ok: 1, failed: 0, errors: [] }),
  MobileWindowMuted: vi.fn().mockResolvedValue(false),
  SetMobileWindowMuted: vi.fn().mockResolvedValue(undefined),
  TrashAPK: vi.fn().mockResolvedValue(undefined),
  RestoreAPK: vi.fn().mockResolvedValue(undefined),
  ListProxies: vi.fn().mockResolvedValue([]),
  PickAPKFile: vi.fn(),
  InspectAPK: vi.fn(),
  AddAPK: vi.fn(),
  UpdateAPK: vi.fn(),
  CheckAPKUpdate: vi.fn().mockResolvedValue({
    package: 'com.zhiliaoapp.musically',
    currentVersion: '47.9.3',
    currentCode: 2024709030,
    latestVersion: '48.0.0',
    latestCode: 2024800000,
    updateAvailable: true,
    source: 'aptoide',
  }),
  UpgradeAPK: vi.fn().mockResolvedValue({
    package: 'com.zhiliaoapp.musically',
    label: 'TikTok',
    versionName: '48.0.0',
    versionCode: 2024800000,
    orientation: 'auto',
  }),
  LaunchAPK: vi.fn(),
  SetAPKOrientation: vi.fn(),
  SetAPKDevice: vi.fn(),
  CreateAPKShortcut: vi.fn(),
  DeleteAPK: vi.fn(),
  OpenAPKStore: vi.fn().mockResolvedValue(undefined),
  InstallStoreAPK: vi.fn().mockResolvedValue({
    package: 'com.zhiliaoapp.musically',
    label: 'TikTok',
    versionName: '47.9.3',
    versionCode: 2024709030,
    orientation: 'auto',
  }),
  SearchAPKStore: vi.fn().mockResolvedValue([
    { package: 'com.zhiliaoapp.musically', title: 'TikTok', developer: 'TikTok Pte. Ltd.', iconUrl: '', rating: '4.4', category: 'Social' },
    { package: 'com.shopee.vn', title: 'Shopee', developer: 'Shopee', iconUrl: '', rating: '4.6', category: 'Shopping' },
  ]),
  ListUncatalogedAPKs: vi.fn().mockResolvedValue([]),
  ImportInstalledAPK: vi.fn(),
  DownloadAPKFromURL: vi.fn(),
  MobileHostStats: vi.fn().mockResolvedValue(null),
  APKHostStatus: vi.fn().mockResolvedValue(null),
  UpdateAPKHostConfig: vi.fn().mockResolvedValue({}),
  SetMobileFocusAudio: vi.fn().mockResolvedValue(undefined),
  CompactAPKHostDisk: vi.fn().mockResolvedValue({ beforeMb: 3200, afterMb: 2100, freedMb: 1100 }),
  StopAPKHost: vi.fn().mockResolvedValue(undefined),
}))

vi.mock('../api', () => ({
  Api: mockApi,
  onDataChanged: () => () => {},
  onMobileChanged: () => () => {},
  onAPKProgress: () => () => {},
  service: {
    APKAccountRow: { createFrom: (x: unknown) => x },
    APKInput: { createFrom: (x: unknown) => x },
    APKUpdate: { createFrom: (x: unknown) => x },
    APKStoreApp: { createFrom: (x: unknown) => x },
    APKStoreRequest: { createFrom: (x: unknown) => x },
    APKStoreInstallInput: { createFrom: (x: unknown) => x },
    APKImportInput: { createFrom: (x: unknown) => x },
    APKHostConfig: { createFrom: (x: unknown) => x },
    APKHostInfo: { createFrom: (x: unknown) => x },
    MobileInput: { createFrom: (x: unknown) => x },
    MobileRow: { createFrom: (x: unknown) => x },
  },
  store: {},
}))

afterEach(() => {
  cleanup()
  vi.clearAllMocks()
})

const baseMobile = (pro: boolean, ready = true) => ({
  rows: [{ id: 'm1', name: 'TikTok — NL', state: 'stopped' }],
  avail: { supported: true, driver: 'avo', pro, ready, reason: '', message: '' },
  error: '',
  setError: vi.fn(),
  reload: vi.fn(),
  phases: {},
  fastStart: true,
  setFastStart: vi.fn(),
}) as never

describe('ApkPage', () => {
  it('shows the Pro upgrade card and disables Add APK when Pro is inactive', async () => {
    mockApi.ListAPKs.mockResolvedValue([])
    const onOpenPro = vi.fn()
    render(
      <ToastProvider>
        <ConfirmProvider>
          <ApkPage mobile={baseMobile(false)} onOpenPro={onOpenPro} onOpenMobile={vi.fn()} />
        </ConfirmProvider>
      </ToastProvider>,
    )
    expect(await screen.findByText(t.apk.proTitle)).toBeTruthy()
    const addBtn = screen.getByRole('button', { name: t.apk.addApk }) as HTMLButtonElement
    expect(addBtn.disabled).toBe(true)
    fireEvent.click(screen.getByRole('button', { name: t.apk.getPro }))
    expect(onOpenPro).toHaveBeenCalledTimes(1)
  })

  it('lists APK apps, filters by orientation, launches an app, updates name/proxy settings, and blocks incompatible ABI in Add dialog', async () => {
    mockApi.ListProxies.mockResolvedValue([
      { id: 'px1', label: 'US Exit', country: 'US', exitIp: '1.2.3.4', scheme: 'socks5', host: '1.2.3.4', port: 1080, usedBy: [], assignable: true, rotating: false },
    ])
    mockApi.ListAPKs.mockResolvedValue([
      {
        package: 'com.zhiliaoapp.musically',
        label: 'TikTok',
        versionName: '37.4.3',
        versionCode: 1,
        launchActivity: '',
        orientation: 'portrait',
        abis: ['arm64-v8a'],
        filePath: '',
        iconData: '',
        deviceId: 'm1',
        proxyId: 'px1',
        notes: 'Shop US',
        shortcutPath: '/Users/demo/Applications/AnyProfile Apps/TikTok.app',
        installedAt: '',
        lastOpenAt: '',
      },
      {
        package: 'com.supercell.clashofclans',
        label: 'Clash of Clans',
        versionName: '16.5',
        versionCode: 1,
        launchActivity: '',
        orientation: 'landscape',
        abis: ['arm64-v8a'],
        filePath: '',
        iconData: '',
        deviceId: '',
        proxyId: '',
        notes: '',
        identityJson: JSON.stringify({ template: 'pixel8', model: 'Pixel 8', manufacturer: 'Google', imei: '353918110000001', serial: 'AABBCCDD112233', glVendor: 'ARM', glRenderer: 'Mali-G715' }),
        androidId: 'a1b2c3d4e5f60718',
        shortcutPath: '',
        installedAt: '',
        lastOpenAt: '',
      },
    ])
    mockApi.UpdateAPK.mockResolvedValue({
      package: 'com.supercell.clashofclans',
      label: 'Clash US',
      orientation: 'landscape',
      proxyId: 'px1',
      notes: 'Main',
    })
    mockApi.LaunchAPK.mockResolvedValue(undefined)
    mockApi.PickAPKFile.mockResolvedValue('/tmp/old-x86.apk')
    mockApi.InspectAPK.mockResolvedValue({
      filePath: '/tmp/old-x86.apk',
      sizeBytes: 20 * 1024 * 1024,
      package: 'com.old.x86',
      label: 'OldX86',
      versionName: '1.0',
      versionCode: 1,
      minSdk: 21,
      targetSdk: 33,
      launchActivity: '',
      orientation: 'landscape',
      abis: ['x86_64'],
      isSplitBundle: false,
      iconData: '',
      abiCompatible: false,
      abiWarning: 'incompatible ABI: package only includes x86_64',
    })

    render(
      <ToastProvider>
        <ConfirmProvider>
          <ApkPage mobile={baseMobile(true)} onOpenPro={vi.fn()} onOpenMobile={vi.fn()} />
        </ConfirmProvider>
      </ToastProvider>,
    )

    expect(await screen.findByText('TikTok')).toBeTruthy()
    expect(screen.getByText('Clash of Clans')).toBeTruthy()

    fireEvent.change(screen.getByLabelText(t.apk.search), { target: { value: 'Clash' } })
    expect(screen.queryByText('TikTok')).toBeNull()
    expect(screen.getByText('Clash of Clans')).toBeTruthy()

    fireEvent.click(screen.getByRole('button', { name: `${t.apk.renameApp} Clash of Clans` }))
    const renameInput = screen.getByLabelText(`${t.apk.renameApp} Clash of Clans`)
    fireEvent.change(renameInput, { target: { value: 'Clash Farm 1' } })
    fireEvent.keyDown(renameInput, { key: 'Enter' })
    await waitFor(() => {
      expect(mockApi.UpdateAPK).toHaveBeenCalledWith(expect.objectContaining({
        package: 'com.supercell.clashofclans',
        label: 'Clash Farm 1',
      }))
    })

    fireEvent.click(screen.getByRole('button', { name: t.apk.open }))
    await waitFor(() => {
      expect(mockApi.LaunchAPK).toHaveBeenCalledWith('com.supercell.clashofclans', '')
    })

    fireEvent.click(screen.getByRole('button', { name: `${t.apk.settings} Clash of Clans` }))
    fireEvent.change(screen.getByLabelText(t.create.proxy), { target: { value: 'px1' } })
    fireEvent.click(screen.getByRole('button', { name: t.drawer.apply }))
    await waitFor(() => {
      expect(mockApi.UpdateAPK).toHaveBeenCalledWith(expect.objectContaining({
        package: 'com.supercell.clashofclans',
        proxyId: 'px1',
      }))
    })

    fireEvent.click(screen.getByRole('button', { name: t.mobile.regenIdentity }))
    fireEvent.click(within(await screen.findByRole('dialog')).getByRole('button', { name: t.confirm.changeMobileIdentity.confirm }))
    await waitFor(() => {
      expect(mockApi.UpdateAPK).toHaveBeenCalledWith(expect.objectContaining({
        package: 'com.supercell.clashofclans',
        identityTemplate: 'regen:pixel8',
      }))
    })

    fireEvent.click(screen.getByRole('button', { name: t.apk.addApk }))
    fireEvent.click(screen.getByRole('tab', { name: t.apk.tabLocalFile }))
    fireEvent.click(screen.getByRole('button', { name: new RegExp(t.apk.chooseFileBtn) }))
    expect(await screen.findByText(/incompatible ABI/i)).toBeTruthy()
    const installBtn = screen.getByRole('button', { name: t.apk.installBtn }) as HTMLButtonElement
    const dialog = within(installBtn.closest('form')!)
    expect(dialog.getByRole('button', { name: t.apk.oriAuto, pressed: true })).toBeTruthy()
    expect(installBtn.disabled).toBe(true)
  })

  it('searches apps in dropdown, configures proxy, opens Aurora Store, and imports detected apps from unified New APK modal', async () => {
    mockApi.ListAPKs.mockResolvedValue([])
    mockApi.ListProxies.mockResolvedValue([
      { id: 'px1', label: 'US Exit', country: 'US', exitIp: '1.2.3.4', scheme: 'socks5', host: '1.2.3.4', port: 1080, usedBy: [], assignable: true, rotating: false },
      { id: 'px2', label: 'DE Exit', country: 'DE', exitIp: '5.6.7.8', scheme: 'socks5', host: '5.6.7.8', port: 1080, usedBy: [], assignable: true, rotating: false },
    ])
    mockApi.ListUncatalogedAPKs.mockResolvedValue([
      { package: 'com.instagram.android', deviceId: 'apk-runner' },
    ])
    mockApi.ImportInstalledAPK.mockResolvedValue({
      package: 'com.instagram.android',
      label: 'Instagram',
      versionName: '355.0',
      versionCode: 1,
      orientation: 'portrait',
    })

    render(
      <ToastProvider>
        <ConfirmProvider>
          <ApkPage mobile={baseMobile(true)} onOpenPro={vi.fn()} onOpenMobile={vi.fn()} />
        </ConfirmProvider>
      </ToastProvider>,
    )

    fireEvent.click((await screen.findAllByRole('button', { name: t.apk.addApk }))[0])
    expect(await screen.findByText('com.instagram.android')).toBeTruthy()

    const proxySelect = screen.getByLabelText(t.create.proxy) as HTMLSelectElement
    expect(proxySelect.value).toBe('px1')
    fireEvent.change(proxySelect, { target: { value: 'px2' } })
    fireEvent.change(screen.getByRole('combobox', { name: t.apk.storeSearchLabel }), { target: { value: 'tiktok' } })
    await waitFor(() => {
      expect(mockApi.SearchAPKStore).toHaveBeenCalledWith('tiktok', 'px2')
    })

    const shopeeOpt = await screen.findByRole('option', { name: /Shopee/i })
    fireEvent.click(shopeeOpt)
    fireEvent.click(screen.getByRole('button', { name: t.apk.downloadOpenBtn }))
    await waitFor(() => {
      expect(mockApi.InstallStoreAPK).toHaveBeenCalledWith(expect.objectContaining({
        package: 'com.shopee.vn',
        proxyId: 'px2',
        launchAfter: true,
      }))
    })

    fireEvent.click((await screen.findAllByRole('button', { name: t.apk.addApk }))[0])
    const detectedBtn = await screen.findByRole('button', { name: /com\.instagram\.android/i })
    fireEvent.click(detectedBtn)
    fireEvent.click(screen.getByRole('button', { name: t.apk.importBtn }))
    await waitFor(() => {
      expect(mockApi.ImportInstalledAPK).toHaveBeenCalledWith(expect.objectContaining({
        package: 'com.instagram.android',
        deviceId: 'apk-runner',
        proxyId: 'px1',
      }))
    })
  })

  it('houses host profile, options, and maintenance inside the compact host menu', async () => {
    mockApi.ListAPKs.mockResolvedValue([])
    mockApi.MobileHostStats.mockResolvedValue({
      totalRamMb: 16384, usedRamMb: 10752, cpuPercent: 15,
      perfMode: 'eco', ecoMode: true, focusAudio: false, hotkeysEnabled: false,
    })
    mockApi.APKHostStatus.mockResolvedValue({
      state: 'paused', profile: 'light', ramMb: 2048, cpus: 2,
      withGms: false, keepRunning: false, diskMb: 3174,
    })
    render(
      <ToastProvider>
        <ConfirmProvider>
          <ApkPage mobile={baseMobile(true)} onOpenPro={vi.fn()} onOpenMobile={vi.fn()} />
        </ConfirmProvider>
      </ToastProvider>,
    )

    const menuTrigger = await screen.findByRole('button', { name: t.apk.hostProfileLight })
    expect(screen.getByRole('button', { name: t.apk.hostStop })).toBeTruthy()
    expect(screen.queryByRole('menuitem', { name: t.mobile.compactDisk })).toBeNull()

    fireEvent.click(menuTrigger)
    expect(screen.getByRole('menuitemradio', { name: t.apk.hostProfileGame })).toBeTruthy()
    expect(screen.getByRole('menuitemcheckbox', { name: t.apk.hostKeepAlive })).toBeTruthy()
    fireEvent.click(screen.getByRole('menuitemcheckbox', { name: t.mobile.govFocusAudio }))
    await waitFor(() => expect(mockApi.SetMobileFocusAudio).toHaveBeenCalledWith(true))
  })

  async function openMultiAccountDrawer() {
    const onOpenMobile = vi.fn()
    mockApi.ListProxies.mockResolvedValue([
      { id: 'px1', label: 'US Exit', country: 'US', exitIp: '1.2.3.4', scheme: 'socks5', host: '1.2.3.4', port: 1080, usedBy: [], assignable: true, rotating: false },
    ])
    mockApi.ListAPKs.mockResolvedValue([
      {
        package: 'com.farm.game',
        label: 'Farm Game',
        versionName: '1.2',
        versionCode: 1,
        launchActivity: '',
        orientation: 'landscape',
        abis: ['arm64-v8a'],
        filePath: '',
        iconData: '',
        deviceId: '',
        proxyId: '',
        notes: '',
        shortcutPath: '',
        installedAt: '',
        lastOpenAt: '',
      },
    ])
    mockApi.ListAPKAccounts
      .mockResolvedValueOnce([])
      .mockResolvedValue([
        { id: 'acc-1', name: 'Farm #1', package: 'com.farm.game', proxyId: '', state: 'stopped', afkBackground: false },
        { id: 'acc-2', name: 'Farm #2', package: 'com.farm.game', proxyId: '', state: 'running', afkBackground: false },
      ])
    mockApi.CloneAPKToMobile.mockResolvedValue([
      { id: 'acc-1', name: 'Farm #1' },
      { id: 'acc-2', name: 'Farm #2' },
    ])

    render(
      <ToastProvider>
        <ConfirmProvider>
          <ApkPage mobile={baseMobile(true)} onOpenPro={vi.fn()} onOpenMobile={onOpenMobile} />
        </ConfirmProvider>
      </ToastProvider>,
    )

    expect(await screen.findByText('Farm Game')).toBeTruthy()
    fireEvent.click(screen.getByRole('button', { name: t.apk.multiAccTitle('Farm Game') }))
    fireEvent.click(screen.getByRole('button', { name: t.apk.multiAccRun(3) }))

    await waitFor(() => {
      expect(mockApi.CloneAPKToMobile).toHaveBeenCalledWith('com.farm.game', 'Farm Game', 3, true, 'clean', true)
    })
    expect(onOpenMobile).not.toHaveBeenCalled()
    expect(await screen.findByText(t.apk.multiAccRunningBadge(1, 3))).toBeTruthy()
    return screen.getByRole('complementary', { name: t.apk.settingsTitle('Farm Game') })
  }

  it('counts main and extra accounts, shows running windows and blocks removal of a running APK', async () => {
    const drawer = await openMultiAccountDrawer()
    expect(within(drawer).getByText(t.apk.mainAccount)).toBeTruthy()
    expect(within(drawer).getByText('Farm #1')).toBeTruthy()
    expect(within(drawer).getByText('Farm #2')).toBeTruthy()

    // Show button works for running non-AFK account via ShowMobileDevice (not StartMobileDevice).
    fireEvent.click(within(drawer).getByRole('button', { name: `${t.apk.multiAccShow} Farm #2` }))
    await waitFor(() => expect(mockApi.ShowMobileDevice).toHaveBeenCalledWith('acc-2'))
    expect(mockApi.StartMobileDevice).not.toHaveBeenCalled()

    // Running Deck arrange button is available in PageHead when an APK account is running.
    fireEvent.click(screen.getByRole('button', { name: t.mobile.arrangeRow }))
    await waitFor(() => expect(mockApi.ArrangeMobileWindows).toHaveBeenCalledWith('row'))

    // Removing the base APK while Farm #2 is still running is blocked.
    fireEvent.click(screen.getByRole('button', { name: `${t.apk.remove} Farm Game` }))
    expect(mockApi.TrashAPK).not.toHaveBeenCalled()
  })

  it('edits the individual APK account proxy and returns to the app drawer', async () => {
    const drawer = await openMultiAccountDrawer()
    fireEvent.click(within(drawer).getByRole('button', { name: `${t.apk.editAccount} Farm #1` }))
    const accDrawer = await screen.findByRole('complementary', { name: t.apk.settingsTitle('Farm #1') })
    fireEvent.change(within(accDrawer).getByLabelText(t.create.proxy), { target: { value: 'px1' } })
    fireEvent.click(within(accDrawer).getByRole('button', { name: t.drawer.apply }))
    await waitFor(() => {
      expect(mockApi.UpdateMobileDevice).toHaveBeenCalledWith('acc-1', expect.objectContaining({ proxyId: 'px1' }))
    })
    fireEvent.click(within(accDrawer).getByRole('button', { name: t.apk.backToApp }))

    expect(await screen.findByRole('complementary', { name: t.apk.settingsTitle('Farm Game') })).toBeTruthy()
  })

  it('starts, stops and trashes accounts without permanently deleting them', async () => {
    const appDrawer = await openMultiAccountDrawer()
    fireEvent.click(within(appDrawer).getByRole('button', { name: `${t.apk.open} Farm #1` }))
    await waitFor(() => expect(mockApi.StartMobileDevice).toHaveBeenCalledWith('acc-1'))

    fireEvent.click(within(appDrawer).getByRole('button', { name: `${t.apk.closeApp} Farm #2` }))
    await waitFor(() => expect(mockApi.StopMobileDevice).toHaveBeenCalledWith('acc-2'))

    fireEvent.click(within(appDrawer).getByRole('button', { name: `${t.common.delete} Farm #1` }))
    fireEvent.click(within(await screen.findByRole('dialog')).getByRole('button', { name: t.common.delete }))
    await waitFor(() => expect(mockApi.TrashAPKAccount).toHaveBeenCalledWith('acc-1'))
    expect(mockApi.DeleteAPKAccount).not.toHaveBeenCalled()
  })
})
