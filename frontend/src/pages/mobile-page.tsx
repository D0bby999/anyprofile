// SPDX-License-Identifier: AGPL-3.0-or-later
import { useEffect, useMemo, useRef, useState } from 'react'
import { Api, copyText, mobile as mobileModels, onEngineProgress, openExternal, service, type EngineProgress } from '../api'
import { language, t } from '../i18n'
import { errorText, fold, relativeTime, sinceSpan } from '../lib/format'
import { countryFlag, countryName } from '../lib/flags'
import { groupOf, mergeOrder, moveTo, rank } from '../lib/profile-order'
import { rangeSelect } from '../lib/selection'
import { tagColor } from '../lib/tags'
import type { useMobile } from '../hooks/use-mobile'
import { EmptyState } from '../components/empty-state'
import { Icon } from '../components/icons'
import { InstallProgress } from '../components/install-progress'
import { MOBILE_APPS_GUIDE } from '../components/api-settings'
import { MobileCloneDialog } from '../components/mobile-clone-dialog'
import { MobileDialog } from '../components/mobile-dialog'
import { MobileDrawer } from '../components/mobile-drawer'
import { MobileGpsDialog } from '../components/mobile-gps-dialog'
import { MobileMacroPanel } from '../components/mobile-macro-panel'
import { MobileSyncDialog } from '../components/mobile-sync-dialog'
import { MobileViewer } from '../components/mobile-viewer'
import { MobileStudio } from '../components/mobile-studio'
import { PageHead } from '../components/page-head'
import { useToast } from '../components/toast'
import { useConfirm } from '../components/confirm'
import { useRowDrag } from '../components/use-row-drag'
import { PopMenu } from '../components/pop-menu'

type Props = { mobile: ReturnType<typeof useMobile>; createSeq?: number; onOpenPro: () => void; onOpenSettings: () => void }

const busyStates = ['provisioning', 'starting', 'stopping', 'working']
const installReasons = ['anymobile_runtime_missing', 'anymobile_image_missing', 'anymobile_runtime_mismatch']
const installEngines = ['anymobile-avo', 'anymobile-avo-image', 'anymobile-avo-google-play']
const CONTROLS = 'input, button, a, select, textarea, label, [role="menu"], [role="menuitem"]'
const MOBILE_ORDER_KEY = 'anyprofile.mobileOrder'
const MOBILE_VIEW_KEY = 'anyprofile.mobileView'
const mobileViews = ['cards', 'list'] as const
type MobileView = typeof mobileViews[number]

function readMobileView(): MobileView {
  try { return localStorage.getItem(MOBILE_VIEW_KEY) === 'list' ? 'list' : 'cards' } catch { return 'cards' }
}

function readMobileOrder(): Map<string, number> {
  try {
    const raw = localStorage.getItem(MOBILE_ORDER_KEY)
    if (!raw) return new Map()
    const list: string[] = JSON.parse(raw)
    return new Map(list.map((id, i) => [id, i + 1]))
  } catch {
    return new Map()
  }
}

function writeMobileOrder(order: string[]) {
  try {
    localStorage.setItem(MOBILE_ORDER_KEY, JSON.stringify(order))
  } catch {
  }
}

export function MobilePage({ mobile, createSeq = 0, onOpenPro, onOpenSettings }: Props) {
  const { rows, avail, error, setError, reload } = mobile
  const [proxies, setProxies] = useState<service.ProxyRow[]>([])
  const [editing, setEditing] = useState<'new' | null>(null)
  const [activeId, setActiveId] = useState<string | null>(null)
  const [query, setQuery] = useState('')
  const [busyIds, setBusyIds] = useState<Set<string>>(() => new Set())
  const [bulkBusy, setBulkBusy] = useState(false)
  const anyBusy = bulkBusy || busyIds.size > 0
  const [installing, setInstalling] = useState<EngineProgress | null>(null)
  const [recording, setRecording] = useState<Set<string>>(new Set())
  const [viewing, setViewing] = useState<service.MobileRow | null>(null)
  const [gpsRow, setGpsRow] = useState<service.MobileRow | null>(null)
  const [cloneRow, setCloneRow] = useState<service.MobileRow | null>(null)
  const [hostStats, setHostStats] = useState<mobileModels.HostStats | null>(null)
  const [studioOpen, setStudioOpen] = useState(false)
  const [syncOpen, setSyncOpen] = useState(false)
  const [macroOpen, setMacroOpen] = useState(false)
  const [syncActive, setSyncActive] = useState(false)
  const [order, setOrder] = useState<Map<string, number>>(readMobileOrder)
  const [view, setView] = useState(readMobileView)
  const [draggedCard, setDraggedCard] = useState<service.MobileRow | null>(null)
  const [dropCard, setDropCard] = useState<string | null>(null)
  const changeView = (next: MobileView) => {
    setView(next)
    setDraggedCard(null)
    setDropCard(null)
    try { localStorage.setItem(MOBILE_VIEW_KEY, next) } catch {   }
  }
  const [selected, setSelected] = useState<Set<string>>(new Set())
  const [lastToggled, setLastToggled] = useState<string | null>(null)
  useEffect(() => onEngineProgress((p) => { if (installEngines.includes(p.engine)) setInstalling(p) }), [])

  const active = useMemo(() => rows.find((r) => r.id === activeId) ?? null, [rows, activeId])
  const allTags = useMemo(() => [...new Set(rows.flatMap((r) => r.tags))], [rows])

  const visibleRows = useMemo(() => {
    const q = fold(query.trim())
    const serial = /^#(\d+)$/.exec(q)?.[1]
    const list = rows.filter((r) => {
      if (!q) return true
      if (serial) return String(r.serial) === serial
      const p = proxies.find((x) => x.id === r.proxyId)
      return [r.name, r.notes, r.preset, p?.label, p?.exitIp, p?.country, ...r.tags].some((x) => fold(x ?? '').includes(q))
    })
    list.sort((a, b) => Number(b.pinned) - Number(a.pinned) || (rank(a, order) - rank(b, order)))
    return list
  }, [rows, query, proxies, order])

  const reorder = (shown: string[]) => {
    const whole = [...rows].sort((a, b) => Number(b.pinned) - Number(a.pinned) || (rank(a, order) - rank(b, order))).map((r) => r.id)
    const next = mergeOrder(whole, shown)
    setOrder(new Map(next.map((id, i) => [id, i + 1])))
    writeMobileOrder(next)
  }

  const collection = useRef<HTMLDivElement>(null)
  const body = useRef<HTMLTableSectionElement>(null)
  const { dragging, press } = useRowDrag(body, visibleRows, reorder)
  const regrip = useRef<string | null>(null)
  useEffect(() => {
    if (!regrip.current) return
    collection.current?.querySelector<HTMLElement>(`[data-grip="${regrip.current}"]`)?.focus()
    regrip.current = null
  })

  const keyMove = (e: React.KeyboardEvent, id: string) => {
    const step = e.key === 'ArrowUp' || (view === 'cards' && e.key === 'ArrowLeft') ? -1
      : e.key === 'ArrowDown' || (view === 'cards' && e.key === 'ArrowRight') ? 1 : 0
    if (!step) return
    e.preventDefault()
    e.stopPropagation()
    const ids = visibleRows.map((r) => r.id)
    const i = ids.indexOf(id)
    const [lo, hi] = groupOf(visibleRows, i)
    if (i + step < lo || i + step > hi) return
    regrip.current = id
    reorder(moveTo(ids, id, i + step))
  }

  const toggle = (id: string, shift = false) => {
    setSelected((cur) => {
      if (shift && lastToggled) {
        return rangeSelect(visibleRows.map((r) => r.id), lastToggled, id, cur)
      }
      const next = new Set(cur)
      if (next.has(id)) next.delete(id)
      else next.add(id)
      return next
    })
    setLastToggled(id)
  }
  const allSelected = visibleRows.length > 0 && visibleRows.every((r) => selected.has(r.id))
  const toggleAll = () => setSelected((cur) => (visibleRows.every((r) => cur.has(r.id)) ? new Set() : new Set(visibleRows.map((r) => r.id))))

  const trashSelected = async () => {
    const ids = [...selected]
    if (ids.length === 0 || bulkBusy) return
    if (rows.some((r) => selected.has(r.id) && r.state !== 'stopped')) return
    const ok = await confirm({
      title: language === 'vi'
        ? `Chuyển ${ids.length} thiết bị vào thùng rác?`
        : `Move ${ids.length} selected device${ids.length === 1 ? '' : 's'} to trash?`,
      body: language === 'vi'
        ? 'Bạn có thể khôi phục các thiết bị này trong mục Thùng rác.'
        : 'You can restore these devices from Trash.',
      confirm: t.common.delete,
      danger: true,
    })
    if (!ok) return
    setBulkBusy(true)
    try {
      for (const id of ids) {
        await Api.TrashMobileDevice(id)
      }
      setSelected(new Set())
      toast.success(t.profiles.trashed(ids.length), {
        label: t.common.undo,
        run: async () => {
          for (const id of ids) {
            await Api.RestoreMobileDevice(id).catch(() => {})
          }
          reload()
        },
      })
    } catch (e) {
      toast.error(errorText(e))
    } finally {
      setBulkBusy(false)
      reload()
    }
  }

  useEffect(() => {
    setSelected((cur) => {
      if (cur.size === 0) return cur
      const valid = new Set(rows.map((r) => r.id))
      const next = new Set([...cur].filter((id) => valid.has(id)))
      return next.size === cur.size ? cur : next
    })
  }, [rows])

  const install = async () => {
    setInstalling({ engine: 'anymobile', done: 0, total: 0 })
    try {
      await Api.InstallMobileRuntime()
      toast.success(t.mobile.installed)
    } catch (e) {
      toast.error(errorText(e))
    } finally {
      setInstalling(null)
      reload()
    }
  }
  const toast = useToast()
  const confirm = useConfirm()

  useEffect(() => { Api.ListProxies().then((p) => setProxies(p ?? [])).catch(() => {}) }, [rows])
  useEffect(() => { Api.MobileSyncStatus?.().then((st) => { if (st) setSyncActive(!!st.active) }).catch(() => {}) }, [])

  const canUse = !!avail?.pro && !!avail?.ready
  const lastCreateSeq = useRef(createSeq)
  useEffect(() => {
    if (createSeq === lastCreateSeq.current) return
    lastCreateSeq.current = createSeq
    if (canUse) setEditing('new')
    else if (avail && !avail.pro) onOpenPro()
  }, [createSeq, canUse, avail, onOpenPro])
  const canOpen = (_r: service.MobileRow) => canUse
  const repairRuntime = avail?.reason === 'anymobile_runtime_mismatch'
  const unpublished = !!avail?.install && !avail.install.runtime.installed && !avail.install.runtime.latest
  const update = avail?.engines?.find((st) => st.canUpdate) ?? (avail?.install?.canUpdate ? avail.install : undefined)
  const needsEngineUpdate = !!avail?.pro && avail.ready && !!update
  const proxyCell = (r: service.MobileRow) => {
    if (!r.proxyId) return <span className="cellproxy muted"><Icon name="direct" className="icon sm" />{t.common.direct}</span>
    const p = proxies.find((x) => x.id === r.proxyId)
    if (!p) return <span className="cellproxy muted"><Icon name="proxy" className="icon sm" />…</span>
    const flag = countryFlag(p.country)
    const errText = p.failedAt ? (r.state === 'running' ? t.mobile.proxyDown : t.proxies.failed) : ''
    return (
      <span className="cellproxy">
        <span className={`cc${p.failedAt ? ' danger' : ''}`} title={p.country ? countryName(p.country) : undefined}>
          {flag && <span className="cc-flag" aria-hidden="true">{flag}</span>}
          {p.country || '?'}
        </span>
        <span>
          {p.exitIp ? <span className="mono selectable">{p.exitIp}</span> : <span className="faint">{t.proxies.unchecked}</span>}
          <small className={errText ? 'danger' : undefined} title={p.label}>{errText || p.label}</small>
        </span>
      </span>
    )
  }

  const proxyLabel = (r: service.MobileRow) => {
    if (!r.proxyId) return <span className="proxy-pill"><Icon name="direct" className="icon xs" /><span className="faint">{t.common.direct}</span></span>
    const p = proxies.find((x) => x.id === r.proxyId)
    if (!p) return <span className="proxy-pill"><Icon name="proxy" className="icon xs" /><span className="faint">…</span></span>
    const flag = countryFlag(p.country)
    return (
      <span className="proxy-pill">
        {flag ? <span className="cc-flag" aria-hidden="true" title={countryName(p.country)}>{flag}</span> : <Icon name="proxy" className="icon xs" />}
        <span title={p.country ? `${p.label} · ${countryName(p.country)}` : p.label}>{p.label}{p.country && <span className="faint"> · {p.country}</span>}</span>
        {p.failedAt && <small className="danger">{r.state === 'running' ? t.mobile.proxyDown : t.proxies.failed}</small>}
      </span>
    )
  }

  const trash = (r: service.MobileRow) => run(r.id, async () => {
    await Api.TrashMobileDevice(r.id)
    toast.success(t.profiles.trashedOne(r.name), { label: t.common.undo,
      run: () => { Api.RestoreMobileDevice(r.id).then(reload).catch((e) => toast.error(errorText(e))) } })
  })

  const run = async (id: string, fn: () => Promise<unknown>, done?: string) => {
    setBusyIds((prev) => new Set(prev).add(id))
    try {
      await fn()
      if (done) toast.success(done)
    } catch (e) {
      toast.error(errorText(e))
    } finally {
      setBusyIds((prev) => {
        const next = new Set(prev)
        next.delete(id)
        return next
      })
      reload()
    }
  }

  const open = async (r: Pick<service.MobileRow, 'id'> & Partial<Pick<service.MobileRow, 'proxyId'>>, justCreated = false) => {
    const proxyId = r.proxyId ?? rows.find((x) => x.id === r.id)?.proxyId
    const proxy = proxyId ? proxies.find((x) => x.id === proxyId) : undefined
    if (proxy?.failedAt) {
      const ok = await confirm({
        title: language === 'vi'
          ? `Proxy "${proxy.label}" đang lỗi (${t.proxies.failed}). Vẫn mở thiết bị?`
          : `Proxy "${proxy.label}" failed (${t.proxies.failed}). Start device anyway?`,
        body: t.mobile.proxyDown,
        confirm: t.mobile.open,
        danger: true,
      })
      if (!ok) return
    }
    return run(r.id, async () => {
      const res = await Api.StartMobileDevice(r.id).catch((err) => {
        if (justCreated) throw new Error(t.mobile.createdButStopped(errorText(err)))
        throw err
      })
      if (res.warning === 'ram_tight') toast.info(t.mobile.ramTight)
    })
  }

  const screenshot = (id: string) => run(id, async () => {
    const path = await Api.ScreenshotMobileDevice(id)
    toast.success(t.mobile.screenshotSaved(path))
  })

  const toggleRecording = (id: string) => {
    if (recording.has(id)) {
      run(id, async () => {
        const path = await Api.StopMobileRecording(id)
        setRecording((prev) => { const next = new Set(prev); next.delete(id); return next })
        toast.success(t.mobile.recordingSaved(path))
      })
      return
    }
    run(id, async () => {
      await Api.StartMobileRecording(id)
      setRecording((prev) => new Set(prev).add(id))
      toast.success(t.mobile.recordingStarted)
    })
  }

  const toggleTop = (id: string) => run(id, async () => {
    const on = await Api.MobileWindowOnTop(id)
    await Api.SetMobileWindowOnTop(id, !on)
    toast.success(on ? t.mobile.topOff : t.mobile.topOn)
  })

  const toggleAudio = (id: string) => run(id, async () => {
    const muted = await Api.MobileWindowMuted(id)
    await Api.SetMobileWindowMuted(id, !muted)
    toast.success(muted ? t.mobile.audioOn : t.mobile.audioOff)
  })

  const pushMedia = (id: string) => run(id, async () => {
    const n = await Api.PushMobileMedia(id)
    if (n > 0) toast.success(t.mobile.mediaPushed(n))
  })

  const openShared = (id: string) => run(id, async () => {
    await Api.OpenMobileSharedFolder(id)
  })

  const arrange = async (layout: string) => {
    try {
      const n = await Api.ArrangeMobileWindows(layout)
      toast.success(t.mobile.arranged(n))
    } catch (e) {
      toast.error(errorText(e))
    }
  }

  const runBulk = async (fn: () => Promise<void>) => {
    if (bulkBusy) return
    setBulkBusy(true)
    try {
      await fn()
    } catch (e) {
      toast.error(errorText(e))
    } finally {
      setBulkBusy(false)
    }
  }

  const bulkStart = async () => {
    const ids = rows.filter((r) => selected.has(r.id) && r.state === 'stopped' && canOpen(r)).map((r) => r.id)
    if (!ids.length) return
    await runBulk(async () => {
      const res = await Api.BulkStartMobileDevices(ids)
      toast.success(t.mobile.bulkDone(res.ok, res.failed))
      setSelected(new Set())
      reload()
    })
  }

  const bulkStop = async () => {
    const ids = rows.filter((r) => selected.has(r.id) && r.state === 'running').map((r) => r.id)
    if (!ids.length) return
    await runBulk(async () => {
      const res = await Api.BulkStopMobileDevices(ids)
      toast.success(t.mobile.bulkDone(res.ok, res.failed))
      setSelected(new Set())
      reload()
    })
  }

  const bulkInstall = async () => {
    const ids = rows.filter((r) => selected.has(r.id) && r.state === 'running').map((r) => r.id)
    if (!ids.length) return
    await runBulk(async () => {
      const res = await Api.BulkInstallMobileApps(ids)
      if (res.ok + res.failed > 0) toast.success(t.mobile.bulkDone(res.ok, res.failed))
    })
  }

  const rotateDevice = (id: string) => run(id, () => Api.RotateMobileDevice(id), t.mobile.rotated)

  const sendToAfk = (id: string) => run(id, () => Api.SendMobileToAFK(id), t.mobile.afkBgDone)

  const bulkRotate = async () => {
    const ids = rows.filter((r) => selected.has(r.id) && r.state === 'running').map((r) => r.id)
    if (!ids.length) return
    await runBulk(async () => {
      const res = await Api.BulkRotateMobileDevices(ids, '')
      toast.success(t.mobile.bulkDone(res.ok, res.failed))
      reload()
    })
  }

  const bulkAfk = async () => {
    const ids = rows.filter((r) => selected.has(r.id) && r.state === 'running').map((r) => r.id)
    if (!ids.length) return
    await runBulk(async () => {
      const res = await Api.BulkSendMobileToAFK(ids)
      toast.success(t.mobile.bulkDone(res.ok, res.failed))
      setSelected(new Set())
      reload()
      refreshHostStats()
    })
  }

  const bulkCopyGsf = async () => {
    const picked = rows.filter((r) => selected.has(r.id) && r.playProtect?.gsfId)
    if (!picked.length) {
      toast.info(t.mobile.bulkCopyGsfNone)
      return
    }
    const text = picked.length === 1
      ? picked[0].playProtect!.gsfId
      : picked.map((r) => `${r.name}: ${r.playProtect!.gsfId}`).join('\n')
    try {
      await copyText(text)
      toast.success(t.mobile.bulkCopyGsfDone(picked.length))
    } catch (e) {
      toast.error(errorText(e))
    }
  }

  const runningRows = rows.filter((r) => r.state === 'running')
  const runningSig = rows.map((r) => `${r.id}:${r.state}:${r.afkBackground ? 1 : 0}:${r.landscape ? 1 : 0}`).join('|')

  const refreshHostStats = () => {
    Api.MobileHostStats?.().then((st) => { if (st && st.totalRamMb > 0) setHostStats(st) }).catch(() => {})
  }
  useEffect(() => {
    refreshHostStats()
    const timer = window.setInterval(refreshHostStats, 4000)
    return () => window.clearInterval(timer)
  }, [])
  useEffect(() => {
    refreshHostStats()
  }, [runningSig])

  const setPerfMode = async (mode: 'normal' | 'eco' | 'afk') => {
    if (!hostStats) return
    const cur = (hostStats.perfMode || (hostStats.ecoMode ? 'eco' : 'normal')) as 'normal' | 'eco' | 'afk'
    if (cur === mode) return
    try {
      await Api.SetMobilePerfMode(mode)
      toast.success(t.mobile.govPerfChanged[mode])
      refreshHostStats()
    } catch (e) { toast.error(errorText(e)) }
  }

  const toggleFocusAudio = async () => {
    if (!hostStats) return
    const next = !hostStats.focusAudio
    try {
      await Api.SetMobileFocusAudio(next)
      toast.success(next ? t.mobile.govFocusAudioOn : t.mobile.govFocusAudioOff)
      refreshHostStats()
    } catch (e) { toast.error(errorText(e)) }
  }

  const toggleHotkeys = async () => {
    if (!hostStats) return
    const next = !hostStats.hotkeysEnabled
    try {
      await Api.SetMobileHotkeysEnabled(next)
      toast.success(next ? t.mobile.govHotkeysOn : t.mobile.govHotkeysOff)
      refreshHostStats()
    } catch (e) { toast.error(errorText(e)) }
  }

  const fixPlayProtect = (id: string) => run(id, () => Api.FixMobilePlayProtect(id), t.mobile.fixPlayProtectDone)

  const compactDisk = (id: string) => run(id, async () => {
    const res = await Api.CompactMobileDisk(id)
    toast.success(t.mobile.compactDone(res.freedMb, res.beforeMb, res.afterMb))
  })

  const installApps = (id: string) => run(id, async () => {
    const n = await Api.InstallMobileApps(id)
    if (n > 0) toast.success(t.mobile.appsInstalled(n))
  })

  const installAurora = (id: string) => run(id, () => Api.InstallMobileAurora(id), t.mobile.auroraInstalled)

  const renderDevice = (r: service.MobileRow, i: number) => {
    const card = view === 'cards'
    const working = bulkBusy || busyIds.has(r.id) || busyStates.includes(r.state)
    const running = r.state === 'running'
    const stopping = running || r.state === 'stopping'
    const isActive = activeId === r.id
    const phase = r.state === 'starting' ? t.mobile.startPhase[mobile.phases?.[r.id] ?? ''] : undefined
    const model = modelOf(r.identityJson)
    const lastOpen = r.lastOpenAt ? relativeTime(r.lastOpenAt) : t.mobile.never
    const proxy = proxyLabel(r)
    const assignedProxy = r.proxyId ? proxies.find((x) => x.id === r.proxyId) : undefined
    const cls = [selected.has(r.id) && 'selected', isActive && 'active', running && 'running',
      (card ? draggedCard?.id === r.id : dragging === r.id) && 'dragging'].filter(Boolean).join(' ')
    const details = () => setActiveId((cur) => (cur === r.id ? null : r.id))
    const onClick = (e: React.MouseEvent) => {
      if (e.detail <= 1 && !(e.target as Element).closest(CONTROLS)) details()
    }
    const checkbox = <input type="checkbox" checked={selected.has(r.id)} aria-label={r.name}
      onClick={(e) => toggle(r.id, e.shiftKey)} onChange={() => {}} />
    const grip = <button type="button" className="grip" data-grip={r.id} aria-label={t.profiles.dragRow(r.name)}
      title={t.profiles.dragHint} onKeyDown={(e) => keyMove(e, r.id)} draggable={card || undefined}
      onDragStart={card ? (e) => {
        e.dataTransfer.setData('text/plain', r.id)
        e.dataTransfer.effectAllowed = 'move'
        setDraggedCard(r)
      } : undefined}
      onDragEnd={card ? () => { setDraggedCard(null); setDropCard(null) } : undefined}>
      <Icon name="grip" className="icon xs" />
    </button>
    const pin = r.pinned && <span className="pinmark" title={t.menu.pinned} aria-label={t.menu.pinned}><Icon name="pin" className="icon xs" /></span>
    const name = <button type="button" className="mobile-name" title={r.name} aria-expanded={isActive} onClick={details}>{r.name}</button>
    const tags = r.tags.map((tag) => <span key={tag} className={card ? 'chip mumu-tag' : 'tag'}>
      {card && <span className="tagdot" style={{ background: `var(--tag-${tagColor(tag)})` }} />}{tag}
    </span>)
    const statusChip = running ? (!r.lastOpenAt && <span className="chip ok"><span className="dot" />{t.mobile.state.running}</span>)
      : working ? <span role={phase ? 'status' : undefined} className="chip warn"><span className="dot" />{phase || t.mobile.state[r.state] || r.state}</span>
        : r.error ? <span className="chip danger" title={r.error}><span className="dot" />{t.mobile.state.error}</span>
          : <span className="chip">{t.mobile.state[r.state] || r.state}</span>
    const statusTime = running && r.lastOpenAt
      ? <span className="lastopen running"><span className="live on" />{t.profiles.runningFor(sinceSpan(r.lastOpenAt))}</span>
      : !running ? <span className="lastopen muted" title={r.lastOpenAt || undefined}>{lastOpen}</span> : null
    const error = r.error && <small className="danger mobile-device-error">{r.error}</small>
    const specs = t.mobile.deviceSpecs(r.cpus, r.ramMb / 1024)
    const actions = card ? <>
      {running && <>
        <button type="button" className="iconbtn sm mumu-quick-btn" aria-label={t.mobile.show}
          title={t.mobile.show} disabled={working}
          onClick={() => run(r.id, () => Api.ShowMobileDevice(r.id))}><Icon name="monitor" /></button>
        <button type="button" className={`iconbtn sm mumu-quick-btn${r.afkBackground ? ' on' : ''}`} aria-label={t.mobile.afkBg}
          title={t.mobile.afkBg} disabled={working}
          onClick={() => sendToAfk(r.id)}><Icon name="moon" /></button>
      </>}
      <button type="button" className={`mumu-power-btn ${stopping ? 'is-stop' : 'is-play'}${working ? ' busy' : ''}`}
        aria-label={stopping ? t.mobile.close : t.mobile.open} title={stopping ? t.mobile.close : t.mobile.open}
        aria-busy={working} disabled={working || (!stopping && !canOpen(r))}
        onClick={() => stopping ? run(r.id, () => Api.StopMobileDevice(r.id)) : open(r)}>
        <Icon name={working ? 'refresh' : stopping ? 'stop' : 'play'} className="icon sm" />
      </button>
      <MobileRowMenu row={r} running={running} busy={working} recording={recording.has(r.id)} vertical
        onRotate={() => rotateDevice(r.id)} onAfk={() => sendToAfk(r.id)}
        onAurora={() => installAurora(r.id)} onApps={() => installApps(r.id)}
        onPushMedia={() => pushMedia(r.id)} onSharedFolder={() => openShared(r.id)}
        onGps={() => setGpsRow(r)} onAudio={() => toggleAudio(r.id)} onView={() => setViewing(r)}
        onScreenshot={() => screenshot(r.id)} onRecord={() => toggleRecording(r.id)}
        onTop={() => toggleTop(r.id)} onEdit={() => setActiveId(r.id)}
        onClone={() => setCloneRow(r)} onCompact={() => compactDisk(r.id)} onFixPlayProtect={() => fixPlayProtect(r.id)}
        onBackup={() => run(r.id, () => Api.BackupMobileDevice(r.id), t.mobile.backupDone)}
        onRestore={async () => { if (await confirm({ ...t.confirm.restoreMobile(relativeTime(r.backedUpAt)), danger: true })) run(r.id, () => Api.RestoreMobileBackup(r.id), t.mobile.restoreDone) }}
        onTrash={() => trash(r)} />
    </> : <>
      <button type="button" className={`iconbtn sm${running ? '' : ' slot'}`} aria-label={t.mobile.show}
        title={running ? t.mobile.show : undefined} disabled={!running || working} aria-hidden={!running || undefined} tabIndex={running ? undefined : -1}
        onClick={() => run(r.id, () => Api.ShowMobileDevice(r.id))}><Icon name="monitor" /></button>
      <MobileRowMenu row={r} running={running} busy={working} recording={recording.has(r.id)}
        onRotate={() => rotateDevice(r.id)} onAfk={() => sendToAfk(r.id)}
        onAurora={() => installAurora(r.id)} onApps={() => installApps(r.id)}
        onPushMedia={() => pushMedia(r.id)} onSharedFolder={() => openShared(r.id)}
        onGps={() => setGpsRow(r)} onAudio={() => toggleAudio(r.id)} onView={() => setViewing(r)}
        onScreenshot={() => screenshot(r.id)} onRecord={() => toggleRecording(r.id)}
        onTop={() => toggleTop(r.id)} onEdit={() => setActiveId(r.id)}
        onClone={() => setCloneRow(r)} onCompact={() => compactDisk(r.id)} onFixPlayProtect={() => fixPlayProtect(r.id)}
        onBackup={() => run(r.id, () => Api.BackupMobileDevice(r.id), t.mobile.backupDone)}
        onRestore={async () => { if (await confirm({ ...t.confirm.restoreMobile(relativeTime(r.backedUpAt)), danger: true })) run(r.id, () => Api.RestoreMobileBackup(r.id), t.mobile.restoreDone) }}
        onTrash={() => trash(r)} />
      <button type="button" className={`btn sm actbtn ${stopping ? 'stop' : 'open'}${working ? ' busy' : ''}`}
        aria-busy={working} disabled={working || (!stopping && !canOpen(r))}
        onClick={() => stopping ? run(r.id, () => Api.StopMobileDevice(r.id)) : open(r)}>
        <Icon name={working ? 'refresh' : stopping ? 'stop' : 'play'} className="icon sm" />
        <span className="actlabel">
          <span className={stopping ? 'off' : undefined} aria-hidden={stopping || undefined}>{t.mobile.open}</span>
          <span className={stopping ? undefined : 'off'} aria-hidden={!stopping || undefined}>{t.mobile.close}</span>
        </span>
      </button>
    </>
    if (card) {
      const canDrop = draggedCard && draggedCard.id !== r.id && draggedCard.pinned === r.pinned
      const thumbLabel = phase || (t.mobile.state[r.state] || r.state)
      return <div key={r.id} role="listitem" data-id={r.id} className={`mumu-card ${cls}${dropCard === r.id ? ' drop-target' : ''}`}
        onClick={onClick}
        onDoubleClick={(e) => { if (!(e.target as Element).closest(CONTROLS)) (running ? run(r.id, () => Api.ShowMobileDevice(r.id)) : !working && canOpen(r) && open(r)) }}
        onDragOver={(e) => {
          if (!canDrop) return
          e.preventDefault()
          e.dataTransfer.dropEffect = 'move'
          setDropCard(r.id)
        }} onDragLeave={(e) => {
          if (!(e.relatedTarget instanceof Node) || !e.currentTarget.contains(e.relatedTarget)) setDropCard((cur) => cur === r.id ? null : cur)
        }} onDrop={(e) => {
          if (!canDrop) return
          e.preventDefault()
          reorder(moveTo(visibleRows.map((row) => row.id), draggedCard.id, i))
          setDraggedCard(null)
          setDropCard(null)
        }}>
        <div className={`mumu-thumb${running ? ' is-running' : working ? ' is-busy' : ''}`}>
          <div className="mumu-thumb-lead">{checkbox}{grip}<span className="mumu-card-idx">{i + 1}</span></div>
          <div className="mumu-thumb-phone" aria-hidden="true">
            <span className="mumu-thumb-statusbar" />
            <span className="mumu-thumb-app play" />
            <span className="mumu-thumb-app aurora" />
            <span className="mumu-thumb-beams"><i /><i /><i /></span>
            <span className="mumu-thumb-dock"><i /><i /><i /><i /><i /></span>
          </div>
          <div className="mumu-thumb-bar" role={phase ? 'status' : undefined}>
            {running ? <span className="mumu-thumb-dot is-running" /> : working ? <span className="mumu-thumb-dot is-busy" /> : <Icon name="power" className="icon xs mumu-power-glyph" />}
            <span className="mumu-thumb-status">{thumbLabel}</span>
          </div>
        </div>
        <div className="mumu-card-info">
          <div className="mumu-card-head">
            <div className="mumu-card-title-row">{name}{pin}</div>
          </div>
          <div className="mumu-card-pills">
            <span className="mumu-spec-pill">{r.cpus} Cores</span>
            <span className="mumu-spec-pill">{r.ramMb / 1024} GB</span>
            {r.landscape && <span className="mumu-spec-pill">{t.mobile.oriLandscape}</span>}
            {r.afkBackground && <span className="chip ok">{t.mobile.afkBgShort}</span>}
            <span className="sr-only">{specs}</span>
          </div>
          <div className="mumu-card-meta">
            <span className="mumu-res-line">{r.screenW || 780} × {r.screenH || 1688} | {r.density || 320} DPI</span>
          </div>
          {proxy}
          {tags.length > 0 && <div className="mumu-card-tags">{tags}</div>}
          {error}
        </div>
        <div className="row mobile-actions mumu-card-actions">{actions}</div>
      </div>
    }
    const specLine = [specs, model].filter(Boolean).join(' · ')
    return <tr key={r.id} data-id={r.id} className={cls || undefined} onClick={onClick} aria-current={isActive ? 'true' : undefined}
      onDoubleClick={(e) => { if (!(e.target as Element).closest(CONTROLS)) (running ? run(r.id, () => Api.ShowMobileDevice(r.id)) : !working && canOpen(r) && open(r)) }}
      onPointerDown={(e) => { if (!(e.target as Element).closest(CONTROLS) || (e.target as Element).closest('.grip')) press(e, r.id) }}>
      <td className="col-check">{checkbox}</td>
      <td className="col-no"><span className="serialcell">{grip}{i + 1}{pin}</span></td>
      <td className="cellname">
        <div className="mobile-list-title">{name}<span className="mobile-state-inline"><span className={`mobile-state-dot${running ? ' is-running' : working ? ' is-busy' : ''}`} /></span></div>
        <span className="sub">
          {assignedProxy && (
            <span className="proxy-inline" title={`${t.mobile.colProxy}: ${assignedProxy.label}`}>
              {assignedProxy.country && (
                <em className="cc" title={countryName(assignedProxy.country)}>
                  {countryFlag(assignedProxy.country) && <span className="cc-flag" aria-hidden="true">{countryFlag(assignedProxy.country)}</span>}
                  {assignedProxy.country}
                </em>
              )}{assignedProxy.label}
            </span>
          )}
          <span>{specLine}</span>
          {r.withGms && <span className="chip engine-tag">Play</span>}
          {tags}
        </span>
        {error}
      </td>
      <td className="col-proxy">{proxyCell(r)}</td>
      <td className="col-status">
        <span className="cellstatus">
          <span className="statuspills">
            {statusChip}
            {r.afkBackground && <span className="chip accent">{t.mobile.afkBgShort}</span>}
            {r.landscape && <span className="chip">{t.mobile.oriLandscape}</span>}
          </span>
          {statusTime}
        </span>
      </td>
      <td className="col-actions"><span className="row mobile-actions">{actions}</span></td>
    </tr>
  }

  return (
    <>
      <PageHead title={t.mobile.title} badge={t.mobile.beta} sub={t.mobile.total(rows.length)}>
        <button className="btn nodrag" disabled={!canUse} onClick={() => setEditing('new')}>
          <Icon name="plus" />{t.mobile.newDevice}
        </button>
      </PageHead>
      <div className="pagebody">
        {runningRows.length > 0 && (
          <div className="row" style={{ flexWrap: 'wrap' }}>
            <span className="mobile-deck-pill" role="status">
              <span className="mobile-state-dot is-running" />
              {runningRows.length}/{rows.length} {t.mobile.state.running}
            </span>
            <button className="btn sm nodrag" onClick={() => arrange('row')} title={t.mobile.arrangeRow}>{t.mobile.arrangeRow}</button>
            <button className="btn sm nodrag" onClick={() => arrange('expose')} title={t.mobile.arrangeGrid}>{t.mobile.arrangeGrid}</button>
            <button className={`btn sm nodrag${syncActive ? ' primary' : ''}`} disabled={runningRows.length < 2} onClick={() => setSyncOpen(true)}>
              {syncActive ? t.mobile.syncActive : t.mobile.sync}
            </button>
            <button className="btn sm nodrag" onClick={() => setMacroOpen(true)}>{t.mobile.macro}</button>
            <button className="btn sm nodrag" onClick={() => setStudioOpen(true)}>Mobile Studio</button>
          </div>
        )}
        {avail && !avail.pro && (
          <section className="card pad">
            <h2>{t.mobile.proTitle}</h2>
            <p className="desc">{rows.length ? t.mobile.proLapsed : t.mobile.proText}</p>
            <p className="desc">{t.mobile.proHonest}</p>
            <div className="row"><button className="btn primary" onClick={onOpenPro}><Icon name="spark" />{t.mobile.getPro}</button></div>
          </section>
        )}
        {avail?.pro && !avail.ready && installReasons.includes(avail.reason) && (
          <section className="card pad">
            <h2>{repairRuntime ? t.mobile.repairRuntimeTitle : t.mobile.installTitle}</h2>
            <p className="desc">{unpublished ? t.mobile.comingSoon : repairRuntime ? t.errors.anymobile_runtime_mismatch : t.mobile.installText}</p>
            {unpublished ? null : installing ? <InstallProgress progress={installing} /> : (
              <div className="row"><button className="btn primary" onClick={install}><Icon name="download" />{repairRuntime ? t.engines.reinstall : t.mobile.install}</button></div>
            )}
          </section>
        )}
        {avail?.pro && !avail.ready && avail.reason === 'ldplayer_missing' && (
          <section className="card pad">
            <h2>{t.mobile.ldplayerTitle}</h2>
            <p className="desc">{t.mobile.ldplayerText}</p>
            <p className="desc">{t.mobile.ldplayerLite}</p>
            <div className="row">
              <button className="btn primary" onClick={() => openExternal('https://www.ldplayer.net/')}><Icon name="external" />{t.mobile.ldplayerDownload}</button>
              <button className="btn" onClick={reload}><Icon name="refresh" />{t.mobile.ldplayerCheck}</button>
            </div>
          </section>
        )}
        {avail?.pro && !avail.ready && avail.reason !== 'ldplayer_missing' && !installReasons.includes(avail.reason) && (
          <div className="banner warn" role="status">
            <Icon name="alert" />
            <span className="grow">{t.mobile.notReady} {t.errors[avail.reason] ?? avail.message}</span>
            {avail.supported && <button className="btn sm" onClick={onOpenSettings}>{t.mobile.fix}</button>}
          </div>
        )}
        {needsEngineUpdate && update && (
          <div className="banner info" role="status">
            <Icon name="spark" />
            <div className="grow">
              {installing ? <InstallProgress progress={installing} /> : t.mobile.engineUpdateText(update.runtime.latest)}
            </div>
            {!installing && (
              <button type="button" className="btn sm primary" onClick={install}>
                <Icon name="download" />{t.mobile.engineUpdateBtn}
              </button>
            )}
          </div>
        )}
        {error && <div className="banner danger" role="alert"><Icon name="alert" /><span className="grow">{errorText(error)}</span>
          <button className="iconbtn sm" onClick={() => setError('')} aria-label={t.common.close}><Icon name="x" /></button></div>}

        {canUse && hostStats && hostStats.totalRamMb > 0 && (() => {
          const ramPct = Math.min(100, Math.round((hostStats.usedRamMb / hostStats.totalRamMb) * 100))
          const meterCls = ramPct >= 88 ? ' is-tight' : ramPct >= 74 ? ' is-warn' : ''
          const usedGb = (hostStats.usedRamMb / 1024).toFixed(1)
          const totalGb = (hostStats.totalRamMb / 1024).toFixed(0)
          return (
            <div className="mobile-gov-bar" role="region" aria-label="Host capacity">
              <div className="mobile-gov-metrics">
                <span className="mobile-gov-stat">
                  <span>{t.mobile.govRam(usedGb, totalGb)}</span>
                  <span className={`mobile-gov-meter${meterCls}`} aria-hidden="true"><i style={{ width: `${ramPct}%` }} /></span>
                </span>
                <span className="mobile-gov-sep" aria-hidden="true" />
                <span className="mobile-gov-stat">{t.mobile.govCpu(Math.round(hostStats.cpuPercent))}</span>
                <span className="mobile-gov-sep" aria-hidden="true" />
                <span className={`mobile-gov-hint${hostStats.recommendedExtra === 0 ? ' is-tight' : ''}`}>
                  {t.mobile.govExtra(hostStats.recommendedExtra)}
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
                <button type="button" className="mobile-gov-toggle" aria-pressed={hostStats.hotkeysEnabled}
                  title={t.mobile.govHotkeysTip} onClick={toggleHotkeys}>
                  <span className="mobile-gov-dot" aria-hidden="true" />{t.mobile.govHotkeys}
                </button>
              </div>
            </div>
          )
        })()}

        <div className={`profiles-split mobile-split${active ? ' open' : ''}`}>
          <section className="card fill">
            {rows.length > 0 && <div className={`toolbar mobile-toolbar${selected.size ? ' selecting' : ''}`}>
              {selected.size > 0 ? <div className="row mobile-bulk">
                <span className="selcount">{t.profiles.selected(selected.size)}</span>
                <button type="button" className="btn sm" disabled={anyBusy || !rows.some((r) => selected.has(r.id) && r.state === 'stopped' && canOpen(r))} onClick={bulkStart}>{t.mobile.bulkOpen}</button>
                <button type="button" className="btn sm" disabled={anyBusy || !rows.some((r) => selected.has(r.id) && r.state === 'running')} onClick={bulkStop}>{t.mobile.bulkClose}</button>
                <button type="button" className="btn sm" disabled={anyBusy || !rows.some((r) => selected.has(r.id) && r.state === 'running')} onClick={bulkRotate}>{t.mobile.bulkRotate}</button>
                <button type="button" className="btn sm" disabled={anyBusy || !rows.some((r) => selected.has(r.id) && r.state === 'running')} onClick={bulkAfk}>{t.mobile.bulkAfk}</button>
                <button type="button" className="btn sm" disabled={anyBusy || !rows.some((r) => selected.has(r.id) && r.state === 'running')} onClick={bulkInstall}>{t.mobile.bulkInstall}</button>
                {rows.some((r) => selected.has(r.id) && r.withGms) && (
                  <button type="button" className="btn sm" disabled={anyBusy} onClick={bulkCopyGsf}>
                    <Icon name="copy" className="icon sm" />{t.mobile.bulkCopyGsf}
                  </button>
                )}
                <button type="button" className="btn sm danger" disabled={anyBusy || rows.some((r) => selected.has(r.id) && r.state !== 'stopped')} onClick={trashSelected}>
                  <Icon name="trash" className="icon sm" />{t.common.delete}
                </button>
                <button type="button" className="btn sm" disabled={anyBusy} onClick={() => setSelected(new Set())}>
                  {t.common.cancel}
                </button>
              </div> : <>
                <div className="searchfield">
                  <Icon name="search" />
                  <input id="mobile-search" className="input" placeholder={t.mobile.search}
                    value={query} onChange={(e) => setQuery(e.target.value)} aria-label={t.mobile.search} />
                </div>
                {query && (
                  <button type="button" className="btn sm ghost" onClick={() => setQuery('')}>
                    <Icon name="x" className="icon xs" />
                  </button>
                )}
              </>}
              <div className="seg mobile-view-switch" role="group" aria-label={t.mobile.viewMode}>
                {mobileViews.map((mode) => <button key={mode} type="button" aria-pressed={view === mode} onClick={() => changeView(mode)}>{t.mobile.views[mode]}</button>)}
              </div>
            </div>}
            <div className="tablewrap" ref={collection}>
              {rows.length === 0 ? (
                <EmptyState icon="mobile" title={t.mobile.emptyTitle} text={canUse ? t.mobile.emptyText : undefined}>
                  {canUse && <button className="btn primary" onClick={() => setEditing('new')}><Icon name="plus" />{t.mobile.newDevice}</button>}
                </EmptyState>
              ) : visibleRows.length === 0 ? (
                <EmptyState icon="search" title={t.profiles.noMatchTitle} />
              ) : view === 'cards' ? <>
                <div className="mumu-listhead">
                  <label className="row checkrow">
                    <input type="checkbox" checked={allSelected} onChange={toggleAll} aria-label={t.profiles.selectAll(visibleRows.length)} />
                    <span className="faint">{t.mobile.total(visibleRows.length)}</span>
                  </label>
                </div>
                <div className="mumu-grid" role="list">{visibleRows.map(renderDevice)}</div>
              </> : (
                <table className={`table mobile-table${dragging ? ' reordering' : ''}`} aria-label={t.mobile.title}>
                  <thead><tr>
                    <th scope="col" className="col-check"><input type="checkbox" checked={allSelected} onChange={toggleAll} aria-label={t.profiles.selectAll(visibleRows.length)} /></th>
                    <th scope="col" className="col-no">{t.profiles.colNo}</th>
                    <th scope="col">{t.mobile.colName}</th>
                    <th scope="col" className="col-proxy">{t.mobile.colProxy}</th>
                    <th scope="col" className="col-status">{t.mobile.colState}</th>
                    <th scope="col" className="col-actions" />
                  </tr></thead>
                  <tbody ref={body}>{visibleRows.map(renderDevice)}</tbody>
                </table>
              )}
            </div>
          </section>
          {active && (
            <MobileDrawer
              key={active.id}
              row={active}
              proxies={proxies}
              knownTags={allTags}
              onClose={() => setActiveId(null)}
              onStart={(id) => open(rows.find((r) => r.id === id)!)}
              onStop={(id) => run(id, () => Api.StopMobileDevice(id))}
              onShow={(id) => run(id, () => Api.ShowMobileDevice(id))}
              onRotate={rotateDevice}
              onAfk={sendToAfk}
              onView={(row) => setViewing(row)}
              onScreenshot={screenshot}
              onRecord={toggleRecording}
              onTop={toggleTop}
              onBackup={(id) => run(id, () => Api.BackupMobileDevice(id), t.mobile.backupDone)}
              onRestore={(id) => run(id, () => Api.RestoreMobileBackup(id), t.mobile.restoreDone)}
              onInstallAurora={installAurora}
              onInstallApps={installApps}
              onClone={(row) => setCloneRow(row)}
              onCompact={compactDisk}
              onFixPlayProtect={fixPlayProtect}
              onTrash={trash}
              recording={recording.has(active.id)}
              busy={bulkBusy || busyIds.has(active.id)}
              onChanged={reload}
            />
          )}
        </div>
        {rows.length > 0 && canUse && (
          <footer className="mobile-foot">
            <section className="mobile-help" aria-label={t.mobile.apkHelp}>
              <strong>{t.mobile.apkHelp}:</strong> {t.mobile.apkHint} {avail?.driver === 'avo' && t.mobile.apkWhere}{' · '}
              <a href="https://f-droid.org/packages/com.aurora.store/" onClick={(e) => { e.preventDefault(); openExternal('https://f-droid.org/packages/com.aurora.store/') }}>Aurora Store</a>{' · '}
              <a href="https://f-droid.org/F-Droid.apk" onClick={(e) => { e.preventDefault(); openExternal('https://f-droid.org/F-Droid.apk') }}>F-Droid</a>{' · '}
              <a href={MOBILE_APPS_GUIDE} onClick={(e) => { e.preventDefault(); openExternal(MOBILE_APPS_GUIDE) }}>{t.mobile.apkGuide}</a>
            </section>
          </footer>
        )}
      </div>
      {studioOpen && !viewing && runningRows.length > 0 && <MobileStudio rows={runningRows} onView={setViewing} onClose={() => setStudioOpen(false)} />}
      {viewing && <MobileViewer row={viewing} onClose={() => setViewing(null)} onOpenGps={() => setGpsRow(viewing)} />}
      {gpsRow && <MobileGpsDialog row={gpsRow} onClose={() => setGpsRow(null)} onToast={(m) => toast.success(m)} />}
      {cloneRow && (
        <MobileCloneDialog source={cloneRow} onClose={() => setCloneRow(null)}
          onCloned={(n) => { toast.success(t.mobile.cloneDone(n)); reload() }} />
      )}
      {syncOpen && (
        <MobileSyncDialog running={runningRows} onClose={() => setSyncOpen(false)}
          onChanged={(m) => { toast.success(m); Api.MobileSyncStatus().then((st) => setSyncActive(st.active)).catch(() => {}) }} />
      )}
      {macroOpen && <MobileMacroPanel running={runningRows} onClose={() => setMacroOpen(false)} onToast={(m) => toast.success(m)} />}
      {editing === 'new' && (
        <MobileDialog existingNames={rows.map((r) => r.name)} onClose={() => setEditing(null)}
          onSaved={(id, proxyId) => { setEditing(null); reload(); if (proxyId !== '') void open({ id, proxyId }, true) }} />
      )}
    </>
  )
}


function MobileRowMenu({ row, running, busy, recording, vertical, onRotate, onAfk, onAurora, onApps, onPushMedia, onSharedFolder, onGps, onAudio, onView, onScreenshot, onRecord, onTop, onEdit, onClone, onCompact, onFixPlayProtect, onBackup, onRestore, onTrash }: {
  row: service.MobileRow; running: boolean; busy: boolean; recording: boolean; vertical?: boolean
  onRotate: () => void; onAfk: () => void; onAurora: () => void; onApps: () => void; onPushMedia: () => void; onSharedFolder: () => void; onGps: () => void; onAudio: () => void; onView: () => void; onScreenshot: () => void; onRecord: () => void; onTop: () => void
  onEdit: () => void; onClone: () => void; onCompact: () => void; onFixPlayProtect: () => void; onBackup: () => void; onRestore: () => void; onTrash: () => void
}) {
  const [open, setOpen] = useState(false)
  const ref = useRef<HTMLDivElement>(null)
  const act = (fn: () => void) => { setOpen(false); fn() }
  return (
    <div className="rowmenu-wrap" ref={ref}>
      <button type="button" className="iconbtn sm" aria-haspopup="menu" aria-expanded={open} aria-label={t.menu.more}
        disabled={busy} onClick={() => setOpen(!open)}><Icon name={vertical ? 'moreVert' : 'more'} /></button>
      <PopMenu anchor={ref} open={open} onClose={() => setOpen(false)}>
          {running && <button role="menuitem" onClick={() => act(onRotate)}>{t.mobile.rotate}</button>}
          {running && <button role="menuitem" onClick={() => act(onAfk)}>{t.mobile.afkBg}</button>}
          {running && <button role="menuitem" onClick={() => act(onAurora)}>{t.mobile.installAurora}</button>}
          {running && <button role="menuitem" onClick={() => act(onApps)}>{t.mobile.installApps}</button>}
          {running && <button role="menuitem" onClick={() => act(onPushMedia)}>{t.mobile.pushMedia}</button>}
          <button role="menuitem" onClick={() => act(onSharedFolder)}>{t.mobile.sharedFolder}</button>
          {running && <button role="menuitem" onClick={() => act(onGps)}>{t.mobile.gps}</button>}
          {running && <button role="menuitem" onClick={() => act(onAudio)}>{t.mobile.toggleAudio}</button>}
          {running && <button role="menuitem" onClick={() => act(onView)}>{t.mobile.viewInApp}</button>}
          {running && <button role="menuitem" onClick={() => act(onScreenshot)}>{t.mobile.screenshot}</button>}
          {running && <button role="menuitem" onClick={() => act(onRecord)}>{recording ? t.mobile.stopRecording : t.mobile.recordScreen}</button>}
          {running && <button role="menuitem" onClick={() => act(onTop)}>{t.mobile.alwaysOnTop}</button>}
          {running && row.withGms && <button role="menuitem" onClick={() => act(onFixPlayProtect)}>{t.mobile.fixPlayProtect}</button>}
          <button role="menuitem" onClick={() => act(onEdit)}>{t.mobile.edit}</button>
          <button role="menuitem" disabled={running} onClick={() => act(onClone)}>{t.mobile.clone}</button>
          <button role="menuitem" disabled={running} onClick={() => act(onCompact)}>{t.mobile.compactDisk}</button>
          <button role="menuitem" disabled={running} onClick={() => act(onBackup)}>{t.mobile.backup}</button>
          {row.backedUpAt && <button role="menuitem" disabled={running} onClick={() => act(onRestore)}>{t.mobile.restoreBackup}</button>}
          <hr />
          <button role="menuitem" disabled={running} onClick={() => act(onTrash)}>{t.mobile.trash}</button>
      </PopMenu>
    </div>
  )
}

const modelOf = (idJson?: string): string => {
  if (!idJson) return ''
  try {
    const parsed = JSON.parse(idJson) as { model?: string; brand?: string }
    return parsed.model || ''
  } catch {
    return ''
  }
}
