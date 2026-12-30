// SPDX-License-Identifier: AGPL-3.0-or-later
import { Fragment, useCallback, useEffect, useMemo, useRef, useState } from 'react'
import { Api, mobile as mobileModels, onDataChanged, onMobileChanged, service, store } from '../api'
import { t } from '../i18n'
import { errorText, fold } from '../lib/format'
import { countryFlag, countryName } from '../lib/flags'
import type { useMobile } from '../hooks/use-mobile'
import { ApkDrawer } from '../components/apk-drawer'
import { Dialog } from '../components/dialog'
import { EmptyState } from '../components/empty-state'
import { Icon } from '../components/icons'
import { MobileStudio } from '../components/mobile-studio'
import { MobileSyncDialog } from '../components/mobile-sync-dialog'
import { MobileViewer } from '../components/mobile-viewer'
import { NewApkDialog, type PendingStoreConfig } from '../components/new-apk-dialog'
import { PageHead } from '../components/page-head'
import { PopMenu } from '../components/pop-menu'
import { useConfirm } from '../components/confirm'
import { useToast } from '../components/toast'

type Props = {
  mobile: ReturnType<typeof useMobile>
  createSeq?: number
  onOpenPro: () => void
  onOpenMobile: () => void
  onChanged?: () => void
}

export function ApkPage({ mobile, createSeq = 0, onOpenPro, onOpenMobile, onChanged }: Props) {
  const { avail } = mobile
  const [apps, setApps] = useState<store.MobileAPK[]>([])
  const [loading, setLoading] = useState(true)
  const [accounts, setAccounts] = useState<service.APKAccountRow[]>([])
  const [busyAccIds, setBusyAccIds] = useState<Set<string>>(() => new Set())
  const [proxies, setProxies] = useState<service.ProxyRow[]>([])
  const [query, setQuery] = useState('')
  const [activePkg, setActivePkg] = useState<string | null>(null)
  const [selectedAccId, setSelectedAccId] = useState<string | null>(null)
  const [expandedPkgs, setExpandedPkgs] = useState<Set<string>>(() => new Set())
  const [studioOpen, setStudioOpen] = useState(false)
  const [syncOpen, setSyncOpen] = useState(false)
  const [viewing, setViewing] = useState<service.MobileRow | null>(null)
  const [editingPkg, setEditingPkg] = useState<string | null>(null)
  const [editingLabel, setEditingLabel] = useState('')
  const [busyPkgs, setBusyPkgs] = useState<Set<string>>(() => new Set())
  const [launchingPkgs, setLaunchingPkgs] = useState<Set<string>>(() => new Set())

  const addBusyPkg = (pkg: string) => setBusyPkgs((cur) => { const next = new Set(cur); next.add(pkg); return next })
  const delBusyPkg = (pkg: string) => setBusyPkgs((cur) => { if (!cur.has(pkg)) return cur; const next = new Set(cur); next.delete(pkg); return next })
  const addLaunchingPkg = (pkg: string) => setLaunchingPkgs((cur) => { const next = new Set(cur); next.add(pkg); return next })
  const delLaunchingPkg = (pkg: string) => setLaunchingPkgs((cur) => { if (!cur.has(pkg)) return cur; const next = new Set(cur); next.delete(pkg); return next })
  const addBusyAcc = (id: string) => setBusyAccIds((cur) => { const next = new Set(cur); next.add(id); return next })
  const delBusyAcc = (id: string) => setBusyAccIds((cur) => { if (!cur.has(id)) return cur; const next = new Set(cur); next.delete(id); return next })
  const [hostBusy, setHostBusy] = useState(false)
  const [hostStats, setHostStats] = useState<mobileModels.HostStats | null>(null)
  const [apkHost, setApkHost] = useState<service.APKHostInfo | null>(null)
  const [hostMenuOpen, setHostMenuOpen] = useState(false)
  const hostMenuBtn = useRef<HTMLButtonElement>(null)
  const [error, setError] = useState('')

  const [newOpen, setNewOpen] = useState(false)
  const [multiAccApp, setMultiAccApp] = useState<store.MobileAPK | null>(null)
  const [multiAccName, setMultiAccName] = useState('')
  const [multiAccCountText, setMultiAccCountText] = useState('3')
  const clampMultiAcc = (v: string) => Math.max(1, Math.min(10, Math.floor(Number(v)) || 1))
  const multiAccCount = clampMultiAcc(multiAccCountText)
  const [multiAccGms, setMultiAccGms] = useState(true)
  const [multiAccMode, setMultiAccMode] = useState<'clean' | 'clone'>('clean')
  const [multiAccAutoProxy, setMultiAccAutoProxy] = useState(true)
  const [multiAccBusy, setMultiAccBusy] = useState(false)
  const [storeWatching, setStoreWatching] = useState(false)
  const [syncing, setSyncing] = useState(false)
  const [detected, setDetected] = useState<service.UncatalogedAPK[]>([])
  const storeBaselineRef = useRef<Set<string>>(new Set())
  const storeBaselineReadyRef = useRef(true)
  const syncingRef = useRef(false)
  const importingRef = useRef<Set<string>>(new Set())
  const pendingStoreCfgRef = useRef<PendingStoreConfig | null>(null)

  const toast = useToast()
  const confirm = useConfirm()

  const canUse = !!avail?.pro && !!avail?.ready
  const runningMobile = useMemo(
    () => (mobile.rows ?? []).filter((r) => r.state === 'running'),
    [mobile.rows],
  )
  const existingPackages = useMemo(
    () => new Set(apps.map((a) => a.package)),
    [apps],
  )

  const reloadAccounts = useCallback(() => {
    Api.ListAPKAccounts?.('')
      .then((list) => setAccounts(list ?? []))
      .catch(() => {})
  }, [])

  const reload = useCallback(() => {
    Api.ListAPKs()
      .then((list) => {
        setApps(list ?? [])
        onChanged?.()
      })
      .catch((e) => setError(errorText(e)))
      .finally(() => setLoading(false))
    reloadAccounts()
  }, [onChanged, reloadAccounts])

  const reloadProxies = () => {
    Api.ListProxies()
      .then((list) => setProxies(list ?? []))
      .catch(() => {})
  }

  useEffect(reload, [reload])
  useEffect(reloadProxies, [])
  useEffect(() => onDataChanged(['apk', 'mobile'], reload), [reload])
  useEffect(() => onDataChanged(['proxies'], reloadProxies), [])
  useEffect(() => onMobileChanged((info) => {
    setApkHost((cur) => (cur && cur.hostId && cur.hostId === info.deviceId
      ? service.APKHostInfo.createFrom({ ...cur, state: info.state })
      : cur))
    setAccounts((cur) => {
      if (!cur.some((a) => a.id === info.deviceId)) return cur
      const afk = typeof (info as { afkBackground?: boolean }).afkBackground === 'boolean'
        ? (info as { afkBackground?: boolean }).afkBackground
        : info.state !== 'running'
          ? false
          : undefined
      return cur.map((a) => (a.id === info.deviceId ? service.APKAccountRow.createFrom({
        ...a,
        state: info.state,
        error: info.error ?? '',
        ...(afk !== undefined ? { afkBackground: afk } : {}),
      }) : a))
    })
  }), [])

  const refreshHost = useCallback(() => {
    Api.MobileHostStats?.().then((st) => { if (st && st.totalRamMb > 0) setHostStats(st) }).catch(() => {})
    Api.APKHostStatus?.().then((info) => { if (info) setApkHost(info) }).catch(() => {})
  }, [])
  useEffect(() => {
    refreshHost()
    const timer = window.setInterval(refreshHost, 4000)
    return () => window.clearInterval(timer)
  }, [refreshHost])

  const hostRunning = apkHost?.state === 'running' || apkHost?.state === 'paused'

  const setPerfMode = async (mode: 'normal' | 'eco' | 'afk') => {
    if (!hostStats) return
    const cur = (hostStats.perfMode || (hostStats.ecoMode ? 'eco' : 'normal')) as 'normal' | 'eco' | 'afk'
    if (cur === mode) return
    try {
      await Api.SetMobilePerfMode(mode)
      toast.success(t.mobile.govPerfChanged[mode])
      refreshHost()
    } catch (e) { toast.error(errorText(e)) }
  }

  const updateHostProfile = async (profile: 'light' | 'game') => {
    if (!apkHost || apkHost.profile === profile) return
    setHostBusy(true)
    try {
      await Api.UpdateAPKHostConfig(service.APKHostConfig.createFrom({
        profile,
        ramMb: profile === 'game' ? 4096 : 2048,
        cpus: profile === 'game' ? 4 : 2,
        withGms: profile === 'game',
        keepRunning: !!apkHost.keepRunning,
      }))
      toast.success(t.apk.hostConfigSaved(profile === 'game' ? t.apk.hostProfileGame : t.apk.hostProfileLight))
      refreshHost()
    } catch (e) { toast.error(errorText(e)) } finally { setHostBusy(false) }
  }

  const toggleHostKeepAlive = async () => {
    if (!apkHost) return
    const next = !apkHost.keepRunning
    setHostBusy(true)
    try {
      await Api.UpdateAPKHostConfig(service.APKHostConfig.createFrom({
        profile: apkHost.profile || 'light',
        ramMb: apkHost.ramMb || 2048,
        cpus: apkHost.cpus || 2,
        withGms: !!apkHost.withGms,
        keepRunning: next,
      }))
      toast.success(t.apk.hostConfigSaved(`${t.apk.hostKeepAlive}: ${next ? t.apk.stateOn : t.apk.stateOff}`))
      refreshHost()
    } catch (e) { toast.error(errorText(e)) } finally { setHostBusy(false) }
  }

  const openMultiAcc = (app: store.MobileAPK) => {
    setMultiAccName(app.label)
    setMultiAccCountText('3')
    setMultiAccGms(true)
    setMultiAccMode('clean')
    setMultiAccAutoProxy(true)
    setMultiAccApp(app)
  }

  const runMultiAcc = async () => {
    if (!multiAccApp || multiAccBusy) return
    setMultiAccBusy(true)
    const targetPkg = multiAccApp.package
    try {
      const base = multiAccName.trim() || multiAccApp.label
      const created = await Api.CloneAPKToMobile(targetPkg, base, multiAccCount, multiAccGms, multiAccMode, multiAccAutoProxy)
      toast.success(t.apk.multiAccDone(created?.length ?? multiAccCount))
      setMultiAccApp(null)
      reloadAccounts()
      setExpandedPkgs((cur) => { const next = new Set(cur); next.add(targetPkg); return next })
      setSelectedAccId(null)
      setActivePkg(targetPkg)
    } catch (e) {
      toast.error(errorText(e))
    } finally {
      setMultiAccBusy(false)
    }
  }

  const toggleExpanded = (pkg: string) => {
    setExpandedPkgs((cur) => {
      const next = new Set(cur)
      if (next.has(pkg)) next.delete(pkg)
      else next.add(pkg)
      return next
    })
  }

  const startAccount = async (acc: service.APKAccountRow) => {
    addBusyAcc(acc.id)
    try {
      const res = await Api.StartMobileDevice(acc.id)
      if (res?.warning === 'ram_tight') toast.info(t.mobile.ramTight)
      reloadAccounts()
    } catch (e) {
      toast.error(errorText(e))
    } finally {
      delBusyAcc(acc.id)
    }
  }

  const showAccount = async (acc: service.APKAccountRow) => {
    addBusyAcc(acc.id)
    try {
      await Api.ShowMobileDevice(acc.id)
      reloadAccounts()
    } catch (e) {
      toast.error(errorText(e))
    } finally {
      delBusyAcc(acc.id)
    }
  }

  const showHost = async () => {
    if (!apkHost?.hostId) return
    setHostBusy(true)
    try {
      await Api.ShowMobileDevice(apkHost.hostId)
      refreshHost()
    } catch (e) {
      toast.error(errorText(e))
    } finally {
      setHostBusy(false)
    }
  }

  const openAllAccounts = async (app: store.MobileAPK) => {
    const list = accountsByPkg.get(app.package) ?? []
    const stoppedIds = list.filter((a) => a.state !== 'running').map((a) => a.id)
    const needHost = !hostRunning || (apkHost?.activePackage || '') !== app.package
    if (stoppedIds.length === 0 && !needHost) {
      const firstRunning = list.find((a) => a.state === 'running')
      if (firstRunning) await showAccount(firstRunning)
      else if (hostRunning && apkHost?.hostId) await showHost()
      return
    }
    if (needHost) {
      await launch(app)
    }
    if (stoppedIds.length === 0) return
    stoppedIds.forEach(addBusyAcc)
    try {
      if (Api.BulkStartMobileDevices) {
        const res = await Api.BulkStartMobileDevices(stoppedIds)
        if (res?.failed > 0 && res.errors?.length) toast.error(res.errors[0])
      } else {
        for (const id of stoppedIds) await Api.StartMobileDevice(id)
      }
      reloadAccounts()
    } catch (e) {
      toast.error(errorText(e))
    } finally {
      stoppedIds.forEach(delBusyAcc)
    }
  }

  const arrangeWindows = async (layout: string) => {
    try {
      const n = await Api.ArrangeMobileWindows(layout)
      toast.success(t.mobile.arranged(n))
    } catch (e) {
      toast.error(errorText(e))
    }
  }

  const afkAllRunning = async () => {
    const ids = accounts.filter((a) => a.state === 'running' && !a.afkBackground).map((a) => a.id)
    if (ids.length === 0) return
    ids.forEach(addBusyAcc)
    try {
      if (Api.BulkSendMobileToAFK) {
        await Api.BulkSendMobileToAFK(ids)
      } else {
        for (const id of ids) await Api.SendMobileToAFK(id)
      }
      toast.success(t.mobile.afkBgDone)
      reloadAccounts()
    } catch (e) {
      toast.error(errorText(e))
    } finally {
      ids.forEach(delBusyAcc)
    }
  }

  const stopAllRunning = async () => {
    const runningIds = accounts.filter((a) => a.state === 'running').map((a) => a.id)
    if (runningIds.length === 0 && !hostRunning) return
    setHostBusy(true)
    runningIds.forEach(addBusyAcc)
    try {
      if (runningIds.length > 0) {
        if (Api.BulkStopMobileDevices) await Api.BulkStopMobileDevices(runningIds)
        else for (const id of runningIds) await Api.StopMobileDevice(id)
      }
      if (hostRunning) await Api.StopAPKHost()
      reloadAccounts()
      refreshHost()
    } catch (e) {
      toast.error(errorText(e))
    } finally {
      runningIds.forEach(delBusyAcc)
      setHostBusy(false)
    }
  }

  const stopAccount = async (acc: service.APKAccountRow) => {
    addBusyAcc(acc.id)
    try {
      await Api.StopMobileDevice(acc.id)
      reloadAccounts()
    } catch (e) {
      toast.error(errorText(e))
    } finally {
      delBusyAcc(acc.id)
    }
  }

  const afkAccount = async (acc: service.APKAccountRow) => {
    addBusyAcc(acc.id)
    try {
      await Api.SendMobileToAFK(acc.id)
      toast.success(t.mobile.afkBgDone)
      reloadAccounts()
    } catch (e) {
      toast.error(errorText(e))
    } finally {
      delBusyAcc(acc.id)
    }
  }

  const deleteAccount = async (acc: service.APKAccountRow) => {
    if (acc.state === 'running') return
    const ok = await confirm({
      title: t.apk.multiAccDeleteTitle(acc.name),
      body: t.apk.multiAccDeleteBody,
      confirm: t.common.delete,
      danger: true,
    })
    if (!ok) return
    setAccounts((cur) => cur.filter((x) => x.id !== acc.id))
    try {
      await Api.TrashAPKAccount(acc.id)
      toast.success(t.apk.multiAccTrashed(acc.name), {
        label: t.common.undo,
        run: () => {
          Api.RestoreAPKAccount(acc.id).then(reloadAccounts).catch((e) => toast.error(errorText(e)))
        },
      })
      reloadAccounts()
    } catch (e) {
      toast.error(errorText(e))
      reloadAccounts()
    }
  }

  const toggleFocusAudio = async () => {
    if (!hostStats) return
    const next = !hostStats.focusAudio
    try {
      await Api.SetMobileFocusAudio(next)
      toast.success(next ? t.mobile.govFocusAudioOn : t.mobile.govFocusAudioOff)
      refreshHost()
    } catch (e) { toast.error(errorText(e)) }
  }

  const toggleHotkeys = async () => {
    if (!hostStats) return
    const next = !hostStats.hotkeysEnabled
    try {
      await Api.SetMobileHotkeysEnabled(next)
      toast.success(next ? t.mobile.govHotkeysOn : t.mobile.govHotkeysOff)
      refreshHost()
    } catch (e) { toast.error(errorText(e)) }
  }

  const compactHost = async () => {
    setHostBusy(true)
    try {
      const res = await Api.CompactAPKHostDisk()
      toast.success(t.mobile.compactDone(res.freedMb, res.beforeMb, res.afterMb))
      refreshHost()
    } catch (e) { toast.error(errorText(e)) } finally { setHostBusy(false) }
  }

  const fixHostPlayProtect = async () => {
    setHostBusy(true)
    try {
      await Api.FixAPKHostPlayProtect()
      toast.success(t.mobile.fixPlayProtectDone)
    } catch (e) { toast.error(errorText(e)) } finally { setHostBusy(false) }
  }

  const hostActivePkg = hostRunning ? (apkHost?.activePackage || '') : ''

  const stopHost = async () => {
    if (hostRunning) {
      const ok = await confirm({
        title: t.apk.hostStopTitle,
        body: t.apk.hostStopBody,
        confirm: t.apk.hostStop,
        danger: true,
      })
      if (!ok) return
    }
    setHostBusy(true)
    try {
      await Api.StopAPKHost()
      toast.success(t.apk.hostStopped)
      refreshHost()
    } catch (e) { toast.error(errorText(e)) } finally { setHostBusy(false) }
  }

  const closeApp = async (app: store.MobileAPK) => {
    addBusyPkg(app.package)
    try {
      await Api.CloseAPK(app.package, false)
      toast.success(t.apk.appClosed(app.label))
      refreshHost()
    } catch (e) { toast.error(errorText(e)) } finally { delBusyPkg(app.package) }
  }

  const clearCache = async (app: store.MobileAPK) => {
    addBusyPkg(app.package)
    try {
      await Api.ClearAPKCache(app.package)
      toast.success(t.apk.cacheCleared(app.label))
      refreshHost()
    } catch (e) { toast.error(errorText(e)) } finally { delBusyPkg(app.package) }
  }

  const clearData = async (app: store.MobileAPK) => {
    const ok = await confirm({
      title: t.apk.clearDataTitle(app.label),
      body: t.apk.clearDataBody,
      confirm: t.apk.clearData,
      danger: true,
    })
    if (!ok) return
    addBusyPkg(app.package)
    try {
      await Api.ClearAPKData(app.package)
      toast.success(t.apk.dataCleared(app.label))
      reload()
    } catch (e) { toast.error(errorText(e)) } finally { delBusyPkg(app.package) }
  }

  const syncFromStore = useCallback(async (autoImportNew: boolean) => {
    if (!canUse || syncingRef.current) return
    syncingRef.current = true
    setSyncing(true)
    try {
      const list = (await Api.ListUncatalogedAPKs('')) ?? []
      setDetected(list)
      if (!storeBaselineReadyRef.current) {
        storeBaselineRef.current = new Set(list.map((x) => x.package))
        storeBaselineReadyRef.current = true
        return
      }
      if (!autoImportNew) return
      for (const item of list) {
        if (storeBaselineRef.current.has(item.package) || importingRef.current.has(item.package)) continue
        const cfg = pendingStoreCfgRef.current
        if (cfg?.package && cfg.package !== item.package) {
          storeBaselineRef.current.add(item.package)
          continue
        }
        importingRef.current.add(item.package)
        const matchesPkg = cfg && (!cfg.package || cfg.package === item.package)
        try {
          const rec = await Api.ImportInstalledAPK(service.APKImportInput.createFrom({
            package: item.package,
            deviceId: item.deviceId,
            label: matchesPkg ? cfg.label : '',
            proxyId: cfg?.proxyId ?? '',
            notes: matchesPkg ? cfg.notes : '',
            orientation: matchesPkg ? cfg.orientation : 'auto',
            identityTemplate: matchesPkg ? cfg.identityTemplate : '',
            createShortcut: cfg ? cfg.createShortcut : true,
          }))
          storeBaselineRef.current.add(item.package)
          setDetected((cur) => cur.filter((x) => x.package !== item.package))
          if (cfg?.package && cfg.package === item.package) {
            setStoreWatching(false)
          }
          toast.success(t.apk.autoImported(rec.label))
          reload()
        } catch (e) {
          toast.error(errorText(e))
        } finally {
          importingRef.current.delete(item.package)
        }
      }
    } catch {
    } finally {
      syncingRef.current = false
      setSyncing(false)
    }
  }, [canUse, reload, toast])

  useEffect(() => {
    if (!storeWatching) return
    const timer = window.setInterval(() => { void syncFromStore(true) }, 3000)
    const onFocus = () => { void syncFromStore(true) }
    window.addEventListener('focus', onFocus)
    return () => {
      window.clearInterval(timer)
      window.removeEventListener('focus', onFocus)
    }
  }, [storeWatching, syncFromStore])

  const openNewDialog = useCallback(() => {
    setError('')
    setNewOpen(true)
    void syncFromStore(false)
  }, [syncFromStore])

  const lastCreateSeq = useRef(createSeq)
  useEffect(() => {
    if (createSeq === lastCreateSeq.current) return
    lastCreateSeq.current = createSeq
    if (canUse) openNewDialog()
    else if (avail && !avail.pro) onOpenPro()
  }, [createSeq, canUse, avail, onOpenPro, openNewDialog])

  const handleStoreOpened = async (cfg: PendingStoreConfig | null) => {
    pendingStoreCfgRef.current = cfg
    try {
      const live = (await Api.ListUncatalogedAPKs('')) ?? []
      setDetected(live)
      storeBaselineRef.current = new Set(live.map((x) => x.package))
      storeBaselineReadyRef.current = true
    } catch {
      storeBaselineReadyRef.current = false
    }
    setStoreWatching(true)
    setNewOpen(false)
  }

  const active = activePkg ? apps.find((a) => a.package === activePkg) ?? null : null
  const proxyById = useMemo(() => new Map(proxies.map((p) => [p.id, p])), [proxies])
  const freeProxyCount = useMemo(
    () => proxies.filter((p) => p.assignable && (!p.usedBy || p.usedBy.length === 0)).length,
    [proxies],
  )
  const accountsByPkg = useMemo(() => {
    const m = new Map<string, service.APKAccountRow[]>()
    for (const acc of accounts) {
      const list = m.get(acc.package) ?? []
      list.push(acc)
      m.set(acc.package, list)
    }
    return m
  }, [accounts])
  const runningAccounts = useMemo(
    () => accounts.filter((a) => a.state === 'running'),
    [accounts],
  )
  const runningApkRows = useMemo<service.MobileRow[]>(() => {
    const list: service.MobileRow[] = [...runningAccounts]
    if (hostRunning && apkHost?.hostId) {
      list.unshift(service.MobileRow.createFrom({
        id: apkHost.hostId,
        name: t.apk.mainAccount,
        state: 'running',
        ramMb: apkHost.ramMb || 2048,
        cpus: apkHost.cpus || 2,
      }))
    }
    return list
  }, [runningAccounts, hostRunning, apkHost])
  const runningSessionCount = runningAccounts.length + (hostRunning ? 1 : 0)
  const nonAfkRunningAccounts = useMemo(
    () => runningAccounts.filter((a) => !a.afkBackground),
    [runningAccounts],
  )

  const visible = useMemo(() => {
    const q = fold(query.trim())
    return apps.filter((a) => {
      if (!q) return true
      const p = a.proxyId ? proxyById.get(a.proxyId) : undefined
      return (
        fold(a.label).includes(q) ||
        fold(a.package).includes(q) ||
        fold(a.notes || '').includes(q) ||
        fold(p?.label || '').includes(q) ||
        fold(p?.country || '').includes(q)
      )
    })
  }, [apps, query, proxyById])

  const renderProxy = (proxyId: string) => {
    if (!proxyId) {
      return (
        <span className="proxy-pill">
          <Icon name="direct" className="icon xs" />
          <span className="faint">{t.common.direct}</span>
        </span>
      )
    }
    const p = proxyById.get(proxyId)
    if (!p) {
      return (
        <span className="proxy-pill">
          <Icon name="proxy" className="icon xs" />
          <span className="faint">…</span>
        </span>
      )
    }
    const flag = countryFlag(p.country)
    return (
      <span className="proxy-pill" title={`${p.label}${p.country ? ` · ${countryName(p.country)}` : ''} (${p.scheme}://${p.host}:${p.port})`}>
        {flag ? <span className="cc-flag" aria-hidden="true">{flag}</span> : <Icon name="proxy" className="icon xs" />}
        <span>
          {p.label}
          {p.country && <span className="faint"> · {p.country}</span>}
        </span>
      </span>
    )
  }

  const launch = async (app: store.MobileAPK) => {
    addBusyPkg(app.package)
    addLaunchingPkg(app.package)
    try {
      await Api.LaunchAPK(app.package, '')
      reload()
    } catch (e) {
      toast.error(errorText(e))
    } finally {
      delLaunchingPkg(app.package)
      delBusyPkg(app.package)
    }
  }

  const saveInlineRename = async (app: store.MobileAPK) => {
    const next = editingLabel.trim()
    setEditingPkg(null)
    if (!next || next === app.label) return
    try {
      await Api.UpdateAPK(service.APKUpdate.createFrom({
        package: app.package,
        label: next,
        orientation: app.orientation || 'auto',
        proxyId: app.proxyId || '',
        notes: app.notes || '',
        identityTemplate: '',
      }))
      reload()
    } catch (e) {
      toast.error(errorText(e))
    }
  }

  const createShortcut = async (pkg: string) => {
    addBusyPkg(pkg)
    try {
      const path = await Api.CreateAPKShortcut(pkg)
      toast.success(t.apk.shortcutSaved(path))
      reload()
    } catch (e) {
      toast.error(errorText(e))
    } finally {
      delBusyPkg(pkg)
    }
  }

  const remove = async (app: store.MobileAPK) => {
    const linked = accountsByPkg.get(app.package) ?? []
    const runningLinked = linked.filter((a) => a.state === 'running').length
    if (runningLinked > 0) {
      toast.error(t.apk.stopRunningFirst(runningLinked))
      return
    }
    const ok = await confirm({
      title: t.apk.removeTitle(app.label),
      body: linked.length > 0 ? t.apk.removeBodyLinked(app.label, linked.length) : t.apk.removeBody,
      confirm: t.apk.remove,
      danger: true,
    })
    if (!ok) return
    setApps((cur) => cur.filter((x) => x.package !== app.package))
    setDetected((cur) => cur.filter((x) => x.package !== app.package))
    if (activePkg === app.package) {
      setActivePkg(null)
      setSelectedAccId(null)
    }
    try {
      await Api.TrashAPK(app.package)
      storeBaselineRef.current.add(app.package)
      toast.success(t.apk.trashed(app.label), {
        label: t.common.undo,
        run: () => {
          Api.RestoreAPK(app.package).then(reload).catch((e) => toast.error(errorText(e)))
        },
      })
      reload()
    } catch (e) {
      toast.error(errorText(e))
      reload()
    }
  }

  return (
    <>
      <PageHead title={t.apk.title} badge={t.apk.badge} sub={t.apk.total(apps.length)}>
        {runningSessionCount > 0 && (
          <>
            <button type="button" className="btn sm nodrag" onClick={() => arrangeWindows('row')} title={t.mobile.arrangeRow}>
              {t.mobile.arrangeRow}
            </button>
            <button type="button" className="btn sm nodrag" onClick={() => arrangeWindows('expose')} title={t.mobile.arrangeGrid}>
              {t.mobile.arrangeGrid}
            </button>
            {runningApkRows.length > 0 && (
              <button type="button" className="btn sm nodrag" onClick={() => setStudioOpen(true)}>
                Mobile Studio
              </button>
            )}
            {runningApkRows.length >= 2 && (
              <button type="button" className="btn sm nodrag" onClick={() => setSyncOpen(true)}>
                {t.mobile.sync}
              </button>
            )}
          </>
        )}
        <button type="button" className="btn nodrag" disabled={!canUse} onClick={openNewDialog}>
          <Icon name="plus" />{t.apk.addApk}
        </button>
      </PageHead>

      <div className="pagebody">
        {storeWatching && !newOpen && (
          <div className="banner" role="status">
            <Icon name="download" />
            <span className="grow">{t.apk.storeWatching}</span>
            <button type="button" className="btn sm" disabled={syncing} onClick={() => void syncFromStore(true)}>
              <Icon name="refresh" className="icon xs" />{syncing ? t.apk.syncing : t.apk.syncNow}
            </button>
            <button type="button" className="iconbtn sm" onClick={() => setStoreWatching(false)} aria-label={t.common.close}>
              <Icon name="x" />
            </button>
          </div>
        )}
        {avail && !avail.pro && (
          <section className="card pad">
            <h2>{t.apk.proTitle}</h2>
            <p className="desc">{apps.length ? t.apk.proLapsed : t.apk.proText}</p>
            <p className="desc">{t.apk.proHonest}</p>
            <div className="row">
              <button type="button" className="btn primary" onClick={onOpenPro}>
                <Icon name="spark" />{t.apk.getPro}
              </button>
            </div>
          </section>
        )}

        {avail?.pro && !avail.ready && (
          <section className="card pad">
            <h2>{t.apk.needRuntimeTitle}</h2>
            <p className="desc">{t.apk.needRuntimeText}</p>
            <div className="row">
              <button type="button" className="btn primary" onClick={onOpenMobile}>
                <Icon name="mobile" />{t.apk.goMobile}
              </button>
            </div>
          </section>
        )}

        {error && (
          <div className="banner danger" role="alert">
            <Icon name="alert" />
            <span className="grow">{error}</span>
            <button type="button" className="iconbtn sm" onClick={() => setError('')} aria-label={t.common.close}>
              <Icon name="x" />
            </button>
          </div>
        )}

        {canUse && hostStats && hostStats.totalRamMb > 0 && (() => {
          const ramPct = Math.min(100, Math.round((hostStats.usedRamMb / hostStats.totalRamMb) * 100))
          const meterCls = ramPct >= 88 ? ' is-tight' : ramPct >= 74 ? ' is-warn' : ''
          const usedGb = (hostStats.usedRamMb / 1024).toFixed(1)
          const totalGb = (hostStats.totalRamMb / 1024).toFixed(0)
          const hostLabel = runningAccounts.length > 0
            ? `${t.apk.runningSummary(runningSessionCount)}`
            : (t.apk.hostState[apkHost?.state || 'stopped'] || t.apk.hostState.stopped)
          const diskLabel = apkHost && apkHost.diskMb > 0 ? ` · ${(apkHost.diskMb / 1024).toFixed(1)} GB` : ''
          return (
            <div className="mobile-gov-bar" role="region" aria-label="APK Host capacity">
              <div className="mobile-gov-metrics">
                <span className="mobile-gov-stat">
                  <span>{t.mobile.govRam(usedGb, totalGb)}</span>
                  <span className={`mobile-gov-meter${meterCls}`} aria-hidden="true"><i style={{ width: `${ramPct}%` }} /></span>
                </span>
                <span className="mobile-gov-sep" aria-hidden="true" />
                <span className="mobile-gov-stat">{t.mobile.govCpu(Math.round(hostStats.cpuPercent))}</span>
                <span className="mobile-gov-sep" aria-hidden="true" />
                <span className="mobile-gov-hint">
                  <span className={`apk-acc-dot${runningSessionCount > 0 ? ' is-run' : ''}`} aria-hidden="true" />
                  {hostLabel}{diskLabel}
                </span>
              </div>
              <div className="mobile-gov-controls">
                <div className="seg mobile-perf-seg" role="group" aria-label="Performance mode">
                  {(['normal', 'eco', 'afk'] as const).map((m) => {
                    const activeMode = (hostStats.perfMode || (hostStats.ecoMode ? 'eco' : 'normal')) as 'normal' | 'eco' | 'afk'
                    const lbl = m === 'normal' ? t.mobile.govNormal : m === 'eco' ? t.mobile.govEco : t.mobile.govAfk
                    return (
                      <button key={m} type="button" aria-pressed={activeMode === m} title={t.mobile.govPerfTip[m]}
                        onClick={() => setPerfMode(m)}>{lbl}</button>
                    )
                  })}
                </div>
                <button type="button" className="mobile-gov-toggle" aria-pressed={hostStats.focusAudio}
                  title={t.mobile.govFocusAudioTip} onClick={toggleFocusAudio}>
                  <span className="mobile-gov-dot" aria-hidden="true" />{t.mobile.govFocusAudio}
                </button>
                <button
                  ref={hostMenuBtn}
                  type="button"
                  className="mobile-gov-toggle"
                  aria-haspopup="menu"
                  aria-expanded={hostMenuOpen}
                  onClick={() => setHostMenuOpen((v) => !v)}
                >
                  <Icon name="settings" className="icon xs" />
                  <span>{apkHost ? (apkHost.profile === 'game' ? t.apk.hostProfileGame : t.apk.hostProfileLight) : t.apk.hostOptions}</span>
                  <Icon name="sortDown" className="icon xs" />
                </button>
                <PopMenu anchor={hostMenuBtn} open={hostMenuOpen} onClose={() => setHostMenuOpen(false)} className="viewmenu">
                  {apkHost && (
                    <>
                      <span className="menulabel">{t.apk.hostProfileLabel}</span>
                      <button type="button" role="menuitemradio" disabled={hostBusy}
                        aria-checked={(apkHost.profile || 'light') === 'light'}
                        onClick={() => { setHostMenuOpen(false); updateHostProfile('light') }}>
                        <Icon name="check" className={`icon sm${(apkHost.profile || 'light') === 'light' ? '' : ' invisible'}`} />
                        {t.apk.hostProfileLight}
                      </button>
                      <button type="button" role="menuitemradio" disabled={hostBusy}
                        aria-checked={apkHost.profile === 'game'}
                        onClick={() => { setHostMenuOpen(false); updateHostProfile('game') }}>
                        <Icon name="check" className={`icon sm${apkHost.profile === 'game' ? '' : ' invisible'}`} />
                        {t.apk.hostProfileGame}
                      </button>
                      <hr />
                    </>
                  )}
                  <span className="menulabel">{t.apk.hostOptions}</span>
                  {apkHost && (
                    <button type="button" role="menuitemcheckbox" disabled={hostBusy}
                      aria-checked={!!apkHost.keepRunning} title={t.apk.hostKeepAliveTip}
                      onClick={toggleHostKeepAlive}>
                      <Icon name="check" className={`icon sm${apkHost.keepRunning ? '' : ' invisible'}`} />
                      {t.apk.hostKeepAlive}
                    </button>
                  )}
                  <button type="button" role="menuitemcheckbox"
                    aria-checked={hostStats.focusAudio} title={t.mobile.govFocusAudioTip}
                    onClick={toggleFocusAudio}>
                    <Icon name="check" className={`icon sm${hostStats.focusAudio ? '' : ' invisible'}`} />
                    {t.mobile.govFocusAudio}
                  </button>
                  <button type="button" role="menuitemcheckbox"
                    aria-checked={hostStats.hotkeysEnabled} title={t.mobile.govHotkeysTip}
                    onClick={toggleHotkeys}>
                    <Icon name="check" className={`icon sm${hostStats.hotkeysEnabled ? '' : ' invisible'}`} />
                    {t.mobile.govHotkeys}
                  </button>
                  <hr />
                  <span className="menulabel">{t.apk.hostMaintenance}</span>
                  <button type="button" role="menuitem" disabled={hostBusy}
                    onClick={() => { setHostMenuOpen(false); compactHost() }}>
                    {t.mobile.compactDisk}
                  </button>
                  {hostRunning && (
                    <button type="button" role="menuitem" disabled={hostBusy} title={t.mobile.fixPlayProtect}
                      onClick={() => { setHostMenuOpen(false); fixHostPlayProtect() }}>
                      Play Protect
                    </button>
                  )}
                </PopMenu>
                {hostRunning && apkHost?.hostId && (
                  <button type="button" className="mobile-gov-toggle" disabled={hostBusy} onClick={showHost} title={t.apk.showHost}>
                    <Icon name="monitor" className="icon xs" />
                    <span>{t.apk.showHost}</span>
                  </button>
                )}
                {nonAfkRunningAccounts.length > 0 && (
                  <button type="button" className="mobile-gov-toggle" disabled={hostBusy} onClick={afkAllRunning} title={t.apk.afkAll}>
                    <Icon name="moon" className="icon xs" />
                    <span>{t.apk.afkAll}</span>
                  </button>
                )}
                {runningAccounts.length > 0 ? (
                  <button type="button" className="mobile-gov-toggle is-danger" disabled={hostBusy} onClick={stopAllRunning}>
                    <Icon name="power" className="icon xs" />
                    <span>{t.apk.stopAll}</span>
                  </button>
                ) : hostRunning && (
                  <button type="button" className="mobile-gov-toggle is-danger" disabled={hostBusy} onClick={stopHost}>
                    <Icon name="power" className="icon xs" />
                    <span>{t.apk.hostStop}</span>
                  </button>
                )}
              </div>
            </div>
          )
        })()}

        <div className={`profiles-split${active ? ' open' : ''}`}>
          <section className="card fill">
            {apps.length > 0 && (
              <div className="toolbar">
                <div className="searchfield">
                  <Icon name="search" />
                  <input
                    id="apk-search"
                    className="input"
                    placeholder={t.apk.search}
                    value={query}
                    onChange={(e) => setQuery(e.target.value)}
                    aria-label={t.apk.search}
                  />
                </div>
                {query && (
                  <button type="button" className="btn sm ghost" onClick={() => setQuery('')}>
                    <Icon name="x" className="icon xs" />
                  </button>
                )}
              </div>
            )}

            <div className="tablewrap">
              {loading && apps.length === 0 ? (
                <div className="empty" role="status" aria-busy="true">
                  <Icon name="refresh" className="icon spin" />
                  <span>{t.common.loading}</span>
                </div>
              ) : apps.length === 0 ? (
                <EmptyState icon="apk" title={t.apk.emptyTitle} text={canUse ? t.apk.emptyText : undefined}>
                  {canUse && (
                    <button type="button" className="btn primary" onClick={openNewDialog}>
                      <Icon name="plus" />{t.apk.addApk}
                    </button>
                  )}
                </EmptyState>
              ) : visible.length === 0 ? (
                <EmptyState icon="search" title={t.profiles.noMatchTitle} />
              ) : (
                <table className="table apk-table" aria-label={t.apk.title}>
                  <thead>
                    <tr>
                      <th scope="col" className="col-no">{t.profiles.colNo}</th>
                      <th scope="col">{t.apk.colApp}</th>
                      <th scope="col" className="apk-col-proxy">{t.apk.colProxy}</th>
                      <th scope="col" className="col-actions" />
                    </tr>
                  </thead>
                  <tbody>
                    {visible.map((app, i) => {
                      const working = busyPkgs.has(app.package)
                      const isActive = activePkg === app.package
                      const appAccounts = accountsByPkg.get(app.package) ?? []
                      const hasMulti = appAccounts.length > 0
                      const totalAccs = appAccounts.length + 1
                      const isOnHost = hostRunning && hostActivePkg === app.package
                      const runningAccs = appAccounts.filter((a) => a.state === 'running').length + (isOnHost ? 1 : 0)
                      const proxiedCount = (app.proxyId ? 1 : 0) + appAccounts.filter((a) => !!a.proxyId).length
                      const expanded = hasMulti && expandedPkgs.has(app.package)
                      return (
                        <Fragment key={app.package}>
                          <tr
                            className={isActive ? 'active' : undefined}
                            aria-current={isActive ? 'true' : undefined}
                            onClick={(e) => {
                              if (e.detail <= 1 && !(e.target as HTMLElement).closest('button, select, input, a')) {
                                setSelectedAccId(null)
                                setActivePkg((cur) => (cur === app.package ? null : app.package))
                              }
                            }}
                            onDoubleClick={(e) => {
                              if (!canUse || working) return
                              if ((e.target as HTMLElement).closest('button, select, input, a')) return
                              if (hasMulti) toggleExpanded(app.package)
                              else void launch(app)
                            }}
                          >
                            <td className="col-no">{i + 1}</td>
                            <td>
                              <div className="apk-id">
                                <div className="apk-icon">
                                  {app.iconData ? (
                                    <img src={app.iconData} alt="" />
                                  ) : (
                                    <span>{app.label.slice(0, 2).toUpperCase()}</span>
                                  )}
                                </div>
                                <div className="min0">
                                  {editingPkg === app.package ? (
                                    <input
                                      className="input apk-name-input"
                                      autoFocus
                                      value={editingLabel}
                                      aria-label={`${t.apk.renameApp} ${app.label}`}
                                      onChange={(e) => setEditingLabel(e.target.value)}
                                      onBlur={() => { void saveInlineRename(app) }}
                                      onKeyDown={(e) => {
                                        if (e.key === 'Enter') { e.preventDefault(); void saveInlineRename(app) }
                                        if (e.key === 'Escape') { e.preventDefault(); setEditingPkg(null) }
                                      }}
                                    />
                                  ) : (
                                    <div className="apk-name-row">
                                      <div className="apk-name" title={app.label}>{app.label}</div>
                                      {hasMulti && (
                                        <button
                                          type="button"
                                          className={`chip${runningAccs > 0 ? ' ok' : ''} apk-acc-pill`}
                                          aria-expanded={expanded}
                                          title={expanded ? t.apk.collapseAccounts : t.apk.expandAccounts}
                                          onClick={() => toggleExpanded(app.package)}
                                        >
                                          {runningAccs > 0 && <span className="dot" aria-hidden="true" />}
                                          {runningAccs > 0
                                            ? t.apk.multiAccRunningBadge(runningAccs, totalAccs)
                                            : t.apk.multiAccBadge(totalAccs)}
                                          <Icon name="chevron" className={`icon xs apk-acc-chev${expanded ? ' is-open' : ''}`} />
                                        </button>
                                      )}
                                      <button
                                        type="button"
                                        className="iconbtn sm apk-rename-btn"
                                        aria-label={`${t.apk.renameApp} ${app.label}`}
                                        title={t.apk.renameApp}
                                        onClick={() => { setEditingPkg(app.package); setEditingLabel(app.label) }}
                                      >
                                        <Icon name="pencil" className="icon xs" />
                                      </button>
                                    </div>
                                  )}
                                  <div className="apk-meta" title={`${app.package} · v${app.versionName}${app.notes ? ` · ${app.notes}` : ''}`}>
                                    v{app.versionName}
                                    {app.notes ? ` · ${app.notes}` : ` · ${app.package}`}
                                  </div>
                                  <div className="apk-proxy-inline">
                                    {hasMulti ? (
                                      <span className="proxy-pill"><span className="faint">{t.apk.proxySummary(proxiedCount, totalAccs)}</span></span>
                                    ) : renderProxy(app.proxyId)}
                                  </div>
                                </div>
                              </div>
                            </td>
                            <td className="apk-col-proxy">
                              {hasMulti ? (
                                <span className="proxy-pill">
                                  <Icon name={proxiedCount > 0 ? 'proxy' : 'direct'} className="icon xs" />
                                  <span className={proxiedCount === 0 ? 'faint' : undefined}>
                                    {proxiedCount === 0 ? t.common.direct : t.apk.proxySummary(proxiedCount, totalAccs)}
                                  </span>
                                </span>
                              ) : renderProxy(app.proxyId)}
                            </td>
                            <td className="col-actions">
                              <div className="row">
                                {isOnHost && apkHost?.hostId && !hasMulti && (
                                  <button
                                    type="button"
                                    className="iconbtn sm"
                                    disabled={!canUse || working}
                                    aria-label={t.apk.showHost}
                                    title={t.apk.showHost}
                                    onClick={showHost}
                                  >
                                    <Icon name="monitor" className="icon sm" />
                                  </button>
                                )}
                                <button
                                  type="button"
                                  className={`iconbtn sm${isActive && !selectedAccId ? ' on' : ''}`}
                                  aria-pressed={isActive && !selectedAccId}
                                  disabled={working}
                                  aria-label={`${t.apk.settings} ${app.label}`}
                                  title={t.apk.settings}
                                  onClick={() => {
                                    setSelectedAccId(null)
                                    setActivePkg((cur) => (cur === app.package && !selectedAccId ? null : app.package))
                                  }}
                                >
                                  <Icon name="settings" className="icon sm" />
                                </button>
                                <button
                                  type="button"
                                  className="iconbtn sm"
                                  disabled={!canUse || working}
                                  aria-label={t.apk.multiAccTitle(app.label)}
                                  title={t.apk.multiAccTitle(app.label)}
                                  onClick={() => openMultiAcc(app)}
                                >
                                  <Icon name="copy" className="icon sm" />
                                </button>
                                {hasMulti ? (
                                  <button
                                    type="button"
                                    className="btn sm open"
                                    disabled={!canUse || working}
                                    onClick={() => { void openAllAccounts(app) }}
                                  >
                                    <Icon name="play" className="icon xs" />
                                    {t.apk.openAll}
                                  </button>
                                ) : (
                                  <button
                                    type="button"
                                    className="btn sm open"
                                    disabled={!canUse || working}
                                    onClick={() => launch(app)}
                                  >
                                    <Icon name="play" className="icon xs" />
                                    {launchingPkgs.has(app.package) ? t.apk.opening : t.apk.open}
                                  </button>
                                )}
                                <span className="apk-acc-sep" aria-hidden="true" />
                                <button
                                  type="button"
                                  className="iconbtn sm danger"
                                  disabled={working}
                                  aria-label={`${t.apk.remove} ${app.label}`}
                                  title={t.apk.remove}
                                  onClick={() => remove(app)}
                                >
                                  <Icon name="trash" className="icon sm" />
                                </button>
                              </div>
                            </td>
                          </tr>
                          {expanded && (
                            <>
                              <tr className="apk-subrow">
                                <td className="col-no" />
                                <td>
                                  <div className="apk-sub-id">
                                    <span className={`apk-acc-dot${isOnHost ? ' is-run' : ''}`} aria-hidden="true" />
                                    <span className="apk-acc-name">{t.apk.mainAccount}</span>
                                    <span className="apk-meta">{isOnHost ? t.mobile.state.running : t.apk.mainAccountSub}</span>
                                  </div>
                                </td>
                                <td className="apk-col-proxy">{renderProxy(app.proxyId)}</td>
                                <td className="col-actions">
                                  <div className="row">
                                    {isOnHost && apkHost?.hostId && (
                                      <button
                                        type="button"
                                        className="iconbtn sm"
                                        disabled={!canUse || working}
                                        aria-label={t.apk.showHost}
                                        title={t.apk.showHost}
                                        onClick={showHost}
                                      >
                                        <Icon name="monitor" className="icon sm" />
                                      </button>
                                    )}
                                    <button
                                      type="button"
                                      className="btn sm open"
                                      disabled={!canUse || working}
                                      onClick={() => launch(app)}
                                    >
                                      <Icon name="play" className="icon xs" />
                                      {launchingPkgs.has(app.package) ? t.apk.opening : t.apk.open}
                                    </button>
                                    {isOnHost && (
                                      <button
                                        type="button"
                                        className="iconbtn sm"
                                        disabled={!canUse || working}
                                        aria-label={`${t.apk.closeApp} ${t.apk.mainAccount}`}
                                        title={t.apk.closeApp}
                                        onClick={() => closeApp(app)}
                                      >
                                        <Icon name="stop" className="icon sm" />
                                      </button>
                                    )}
                                  </div>
                                </td>
                              </tr>
                              {appAccounts.map((acc) => {
                                const accBusy = busyAccIds.has(acc.id) || acc.state === 'starting' || acc.state === 'stopping' || acc.state === 'working'
                                const running = acc.state === 'running'
                                const afk = running && !!acc.afkBackground
                                const stateLabel = afk ? t.mobile.afkBgShort : (t.mobile.state[acc.state] || acc.state)
                                return (
                                  <tr
                                    key={acc.id}
                                    className={`apk-subrow${selectedAccId === acc.id && isActive ? ' active' : ''}`}
                                    onClick={(e) => {
                                      if (!(e.target as HTMLElement).closest('button, select, input, a')) {
                                        setActivePkg(app.package)
                                        setSelectedAccId(acc.id)
                                      }
                                    }}
                                  >
                                    <td className="col-no" />
                                    <td>
                                      <div className="apk-sub-id">
                                        <span className={`apk-acc-dot${afk ? ' is-afk' : running ? ' is-run' : ''}`} aria-hidden="true" />
                                        <span className="apk-acc-name" title={acc.name}>{acc.name}</span>
                                        <span className="apk-meta">{stateLabel}</span>
                                      </div>
                                    </td>
                                    <td className="apk-col-proxy">{renderProxy(acc.proxyId)}</td>
                                    <td className="col-actions">
                                      <div className="row">
                                        {running && (
                                          <button
                                            type="button"
                                            className="iconbtn sm"
                                            disabled={accBusy}
                                            aria-label={`${t.apk.multiAccShow} ${acc.name}`}
                                            title={t.apk.multiAccShow}
                                            onClick={() => showAccount(acc)}
                                          >
                                            <Icon name="monitor" className="icon sm" />
                                          </button>
                                        )}
                                        {running && !afk && (
                                          <button
                                            type="button"
                                            className="iconbtn sm"
                                            disabled={accBusy}
                                            aria-label={`${t.apk.multiAccAfk} ${acc.name}`}
                                            title={t.apk.multiAccAfk}
                                            onClick={() => afkAccount(acc)}
                                          >
                                            <Icon name="moon" className="icon sm" />
                                          </button>
                                        )}
                                        {!running ? (
                                          <button
                                            type="button"
                                            className="btn sm open"
                                            disabled={!canUse || accBusy}
                                            aria-label={`${t.apk.open} ${acc.name}`}
                                            onClick={() => startAccount(acc)}
                                          >
                                            <Icon name={accBusy ? 'refresh' : 'play'} className={accBusy ? 'icon xs spin' : 'icon xs'} />
                                            {t.apk.open}
                                          </button>
                                        ) : (
                                          <button
                                            type="button"
                                            className="btn sm"
                                            disabled={accBusy}
                                            aria-label={`${t.apk.closeApp} ${acc.name}`}
                                            onClick={() => stopAccount(acc)}
                                          >
                                            <Icon name="stop" className="icon xs" />
                                            {t.apk.closeApp}
                                          </button>
                                        )}
                                        <button
                                          type="button"
                                          className="iconbtn sm"
                                          disabled={accBusy}
                                          aria-label={`${t.apk.editAccount} ${acc.name}`}
                                          title={t.apk.editAccount}
                                          onClick={() => { setActivePkg(app.package); setSelectedAccId(acc.id) }}
                                        >
                                          <Icon name="settings" className="icon sm" />
                                        </button>
                                        <button
                                          type="button"
                                          className="iconbtn sm danger"
                                          disabled={accBusy || running}
                                          aria-label={`${t.common.delete} ${acc.name}`}
                                          title={running ? t.drawer.closeFirst : t.common.delete}
                                          onClick={() => deleteAccount(acc)}
                                        >
                                          <Icon name="trash" className="icon sm" />
                                        </button>
                                      </div>
                                    </td>
                                  </tr>
                                )
                              })}
                            </>
                          )}
                        </Fragment>
                      )
                    })}
                  </tbody>
                </table>
              )}
            </div>
          </section>
          {active && (
            <ApkDrawer
              key={active.package}
              app={active}
              proxies={proxies}
              accounts={accountsByPkg.get(active.package) ?? []}
              selectedAccountId={selectedAccId}
              onSelectAccount={setSelectedAccId}
              busyAccountIds={busyAccIds}
              canUse={canUse}
              working={busyPkgs.has(active.package)}
              launching={launchingPkgs.has(active.package)}
              hostRunning={hostRunning}
              onClose={() => { setActivePkg(null); setSelectedAccId(null) }}
              onOpen={launch}
              onShowHost={apkHost?.hostId ? showHost : undefined}
              onMultiAcc={openMultiAcc}
              onOpenAllAccounts={openAllAccounts}
              onStartAccount={startAccount}
              onShowAccount={showAccount}
              onStopAccount={stopAccount}
              onAfkAccount={afkAccount}
              onDeleteAccount={deleteAccount}
              onCloseApp={closeApp}
              onClearCache={clearCache}
              onClearData={clearData}
              onCreateShortcut={createShortcut}
              onRemove={remove}
              onStoreOpened={() => { void handleStoreOpened(null) }}
              onChanged={reload}
            />
          )}
        </div>
      </div>

      {studioOpen && !viewing && runningApkRows.length > 0 && (
        <MobileStudio rows={runningApkRows} onView={setViewing} onClose={() => setStudioOpen(false)} />
      )}
      {viewing && (
        <MobileViewer row={viewing} onClose={() => setViewing(null)} />
      )}
      {syncOpen && runningApkRows.length >= 2 && (
        <MobileSyncDialog
          running={runningApkRows}
          onClose={() => setSyncOpen(false)}
          onChanged={(msg) => toast.success(msg)}
        />
      )}

      {newOpen && (
        <NewApkDialog
          proxies={proxies}
          existingPackages={existingPackages}
          runningMobile={runningMobile}
          detected={detected}
          onClose={() => setNewOpen(false)}
          onAdded={() => {
            setNewOpen(false)
            reload()
          }}
          onStoreOpened={handleStoreOpened}
        />
      )}

      {multiAccApp && (
        <Dialog
          title={t.apk.multiAccTitle(multiAccApp.label)}
          icon="copy"
          onClose={() => { if (!multiAccBusy) setMultiAccApp(null) }}
          onSubmit={runMultiAcc}
          footer={
            <>
              <button type="button" className="btn ghost" disabled={multiAccBusy} onClick={() => setMultiAccApp(null)}>
                {t.common.cancel}
              </button>
              <button type="submit" className="btn primary" aria-busy={multiAccBusy} disabled={multiAccBusy}>
                <Icon name={multiAccBusy ? 'refresh' : 'plus'} className={multiAccBusy ? 'icon spin' : 'icon'} />
                {t.apk.multiAccRun(multiAccCount)}
              </button>
            </>
          }
        >
          <p className="desc">{multiAccMode === 'clone' ? t.apk.multiAccCloneHint : t.apk.multiAccHint}</p>
          <div className="field">
            <span className="label">{t.apk.multiAccModeLabel}</span>
            <div className="seg" role="group" aria-label={t.apk.multiAccModeLabel}>
              <button type="button" disabled={multiAccBusy} aria-pressed={multiAccMode === 'clean'} onClick={() => setMultiAccMode('clean')}>
                {t.apk.multiAccModeClean}
              </button>
              <button type="button" disabled={multiAccBusy} aria-pressed={multiAccMode === 'clone'} onClick={() => setMultiAccMode('clone')}>
                {t.apk.multiAccModeClone}
              </button>
            </div>
          </div>
          <label className="field">
            <span className="label">{t.apk.multiAccName}</span>
            <input
              type="text"
              className="input"
              disabled={multiAccBusy}
              placeholder={t.apk.multiAccNamePlaceholder}
              value={multiAccName}
              onChange={(e) => setMultiAccName(e.target.value)}
            />
          </label>
          <label className="field">
            <span className="label">{t.apk.multiAccCount}</span>
            <div className="row" style={{ gap: 6 }}>
              <input
                type="number"
                className="input"
                min={1}
                max={10}
                disabled={multiAccBusy}
                value={multiAccCountText}
                onChange={(e) => setMultiAccCountText(e.target.value)}
                onBlur={() => setMultiAccCountText(String(clampMultiAcc(multiAccCountText)))}
                style={{ width: 84 }}
              />
              {[2, 3, 5].map((n) => (
                <button key={n} type="button" className={`btn sm${multiAccCount === n ? ' primary' : ''}`}
                  disabled={multiAccBusy} onClick={() => setMultiAccCountText(String(n))}>{n}</button>
              ))}
            </div>
          </label>
          {multiAccMode === 'clean' && (
            <label className="row checkrow">
              <input type="checkbox" checked={multiAccGms} disabled={multiAccBusy} onChange={(e) => setMultiAccGms(e.target.checked)} />
              {t.apk.multiAccGms}
            </label>
          )}
          <label className="row checkrow">
            <input type="checkbox" checked={multiAccAutoProxy} disabled={multiAccBusy} onChange={(e) => setMultiAccAutoProxy(e.target.checked)} />
            {t.apk.multiAccAutoProxy}
          </label>
          {multiAccAutoProxy && (
            <span className="dfacts">{t.apk.freeProxyNote(freeProxyCount, multiAccCount)}</span>
          )}
        </Dialog>
      )}
    </>
  )
}
