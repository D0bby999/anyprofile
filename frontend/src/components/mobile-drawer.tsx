// SPDX-License-Identifier: AGPL-3.0-or-later
import { useEffect, useRef, useState, type KeyboardEvent } from 'react'
import { Api, copyText, openExternal, service, vm } from '../api'
import { t } from '../i18n'
import { errorText, relativeTime } from '../lib/format'
import { useConfirm } from './confirm'
import { useToast } from './toast'
import { Icon } from './icons'
import { InlineName } from './drawer/inline-name'
import { NotesGroup } from './drawer/notes-group'
import { TagsGroup } from './drawer/tags-group'
import { ProxySelect, RealIpWarning } from './proxy-select'
import { MOBILE_APPS_GUIDE } from './api-settings'

import { CPU_CHOICES, MODELS, parseIdentity, PRESETS, RAM_CHOICES, SCREEN_CHOICES, type Preset } from '../lib/mobile-presets'

type Tab = 'overview' | 'hardware' | 'activity'
const TABS: Tab[] = ['overview', 'hardware', 'activity']


const busyStates = ['provisioning', 'starting', 'stopping', 'working']

export function StateChip({ r }: { r: service.MobileRow }) {
  const label = t.mobile.state[r.state] ?? r.state
  if (r.state === 'running') return <span className="chip ok"><span className="dot" />{label}</span>
  if (busyStates.includes(r.state)) return <span className="chip warn"><span className="dot" />{label}</span>
  return <span className="chip">{label}</span>
}

type Props = {
  row: service.MobileRow
  proxies: service.ProxyRow[]
  knownTags: string[]
  onClose: () => void
  onStart: (id: string) => void
  onStop: (id: string) => void
  onShow: (id: string) => void
  onRotate?: (id: string) => void
  onAfk?: (id: string) => void
  onView: (row: service.MobileRow) => void
  onScreenshot: (id: string) => void
  onRecord: (id: string) => void
  onTop: (id: string) => void
  onBackup: (id: string) => void
  onRestore: (id: string) => void
  onInstallAurora: (id: string) => void
  onInstallApps: (id: string) => void
  onClone?: (row: service.MobileRow) => void
  onCompact?: (id: string) => void
  onFixPlayProtect?: (id: string) => void | Promise<void>
  onTrash: (row: service.MobileRow) => void
  recording?: boolean
  busy?: boolean
  onChanged?: () => void
}

export function MobileDrawer({
  row, proxies, knownTags, onClose, onStart, onStop, onShow, onRotate, onAfk, onView, onScreenshot,
  onRecord, onTop, onBackup, onRestore, onInstallAurora, onInstallApps,
  onClone, onCompact, onFixPlayProtect, onTrash,
  recording = false, busy = false, onChanged,
}: Props) {
  const toast = useToast()
  const confirm = useConfirm()
  const [tab, setTab] = useState<Tab>('overview')
  const [advanced, setAdvanced] = useState(false)
  const [oriMode, setOriMode] = useState<'auto' | 'portrait' | 'landscape'>(() =>
    (row.state === 'running' && row.landscape != null ? row.landscape : row.screenW > row.screenH) ? 'landscape' : 'portrait'
  )
  useEffect(() => {
    setOriMode((row.state === 'running' && row.landscape != null ? row.landscape : row.screenW > row.screenH) ? 'landscape' : 'portrait')
  }, [row.id])
  useEffect(() => {
    setOriMode((cur) => {
      if (cur === 'auto' && row.state === 'running') return cur
      return (row.state === 'running' && row.landscape != null ? row.landscape : row.screenW > row.screenH) ? 'landscape' : 'portrait'
    })
  }, [row.landscape, row.screenW, row.screenH, row.state])
  const [ppInfo, setPpInfo] = useState<vm.PlayProtectInfo | null>(row.playProtect ?? null)
  const [ppLoading, setPpLoading] = useState(false)
  const [ppVerifying, setPpVerifying] = useState(false)
  const ppRequest = useRef(0)
  const [ppCopied, setPpCopied] = useState(false)
  const tabRefs = useRef<Record<Tab, HTMLButtonElement | null>>({ overview: null, hardware: null, activity: null })

  const running = row.state === 'running'
  const isBusy = busy || busyStates.includes(row.state)

  useEffect(() => {
    setPpInfo(row.playProtect ?? null)
  }, [row.id, row.playProtect])

  useEffect(() => {
    if (!ppInfo?.expiresAt || ppInfo.kind === 'expired') return
    const expires = ppInfo.expiresAt * 1000
    let timer: number
    const check = () => {
      const delay = expires - Date.now()
      if (delay > 0) timer = window.setTimeout(check, Math.min(delay, 2147483647))
      else setPpInfo(prev => prev === ppInfo ? { ...prev, status: 'unknown', kind: 'expired' } : prev)
    }
    check()
    return () => window.clearTimeout(timer)
  }, [ppInfo])

  useEffect(() => {
    setPpVerifying(false)
    setPpCopied(false)
    if (!running || !row.withGms) {
      setPpLoading(false)
      return
    }
    let alive = true
    setPpLoading(true)
    Api.MobilePlayProtectInfo(row.id)
      .then((info) => { if (alive) setPpInfo(info) })
      .catch(() => {})
      .finally(() => { if (alive) setPpLoading(false) })
    return () => { alive = false; ppRequest.current++ }
  }, [running, row.id, row.withGms])

  const copyGsfId = async () => {
    if (!ppInfo?.gsfId) return
    try {
      await copyText(ppInfo.gsfId)
      setPpCopied(true)
      toast.success(t.mobile.playProtectCopied)
      window.setTimeout(() => setPpCopied(false), 1800)
    } catch (e) {
      toast.error(errorText(e))
    }
  }

  const copyAndOpenRegister = async () => {
    const url = ppInfo?.registrationUrl || 'https://www.google.com/android/uncertified/'
    if (ppInfo?.gsfId) {
      try {
        await copyText(ppInfo.gsfId)
        setPpCopied(true)
        toast.success(t.mobile.playProtectCopied)
        window.setTimeout(() => setPpCopied(false), 1800)
      } catch (e) {
        toast.error(errorText(e))
      }
    }
    openExternal(url)
  }

  const verifyPlayProtect = async () => {
    if (!running || !row.withGms || ppVerifying) return
    const request = ++ppRequest.current
    setPpVerifying(true)
    try {
      const info = await Api.VerifyMobilePlayProtect(row.id)
      if (request !== ppRequest.current) return
      setPpInfo(info)
      onChanged?.()
      if (info.status === 'certified') {
        toast.success(t.mobile.playProtectVerified)
      } else {
        toast.info(t.mobile.playProtectStillUncertified)
      }
    } catch (e) {
      if (request === ppRequest.current) toast.error(errorText(e))
    } finally {
      if (request === ppRequest.current) setPpVerifying(false)
    }
  }

  const refreshPlayProtect = async () => {
    if (!onFixPlayProtect || ppVerifying || ppLoading) return
    const request = ++ppRequest.current
    await onFixPlayProtect(row.id)
    if (request !== ppRequest.current || !running || !row.withGms) return
    setPpLoading(true)
    Api.MobilePlayProtectInfo(row.id)
      .then(info => { if (request === ppRequest.current) setPpInfo(info) })
      .catch(() => {})
      .finally(() => { if (request === ppRequest.current) setPpLoading(false) })
  }

  const confirmIdentityChange = async () => {
    if (!row.lastOpenAt) return true
    return confirm({ ...t.confirm.changeMobileIdentity, danger: true })
  }

  const confirmRestore = async () => {
    if (await confirm({ ...t.confirm.restoreMobile(relativeTime(row.backedUpAt)), danger: true })) {
      onRestore(row.id)
    }
  }

  const pendingRef = useRef<{ id: string; patch: Partial<service.MobileInput> }>({ id: row.id, patch: {} })
  const updateQueue = useRef<Promise<unknown>>(Promise.resolve())
  const inFlightUpdates = useRef(0)
  const latestRow = useRef(row)
  latestRow.current = row
  if (pendingRef.current.id !== row.id) {
    pendingRef.current = { id: row.id, patch: {} }
  }
  useEffect(() => {
    if (inFlightUpdates.current === 0) pendingRef.current = { id: row.id, patch: {} }
  }, [row])

  const update = (patch: Partial<service.MobileInput>): Promise<boolean> => {
    const targetId = row.id
    const runUpdate = async () => {
      try {
        const cur = latestRow.current
        if (cur.id !== targetId) return false
        const basePatch = pendingRef.current.id === targetId ? pendingRef.current.patch : {}
        const input = service.MobileInput.createFrom({
          name: cur.name,
          proxyId: cur.proxyId,
          ramMb: cur.ramMb,
          cpus: cur.cpus,
          preset: cur.preset,
          screenW: cur.screenW,
          screenH: cur.screenH,
          density: cur.density,
          notes: cur.notes,
          tags: cur.tags,
          pinned: cur.pinned,
          ...basePatch,
          ...patch,
        })
        await Api.UpdateMobileDevice(targetId, input)
        if (pendingRef.current.id === targetId) {
          const persisted = { ...patch }
          delete persisted.identityTemplate
          pendingRef.current = { id: targetId, patch: { ...pendingRef.current.patch, ...persisted } }
        }
        onChanged?.()
        return true
      } catch (e) {
        toast.error(errorText(e))
        return false
      } finally {
        inFlightUpdates.current--
      }
    }
    const idle = inFlightUpdates.current === 0
    inFlightUpdates.current++
    const task = idle ? runUpdate() : updateQueue.current.then(runUpdate, runUpdate)
    updateQueue.current = task
    return task
  }

  const choosePreset = (name: Preset) => {
    const p = PRESETS[name]
    const wasLand = row.screenW > row.screenH
    update({
      preset: name,
      ramMb: p.ram,
      cpus: p.cpus,
      screenW: wasLand ? Math.max(p.screenW, p.screenH) : Math.min(p.screenW, p.screenH),
      screenH: wasLand ? Math.min(p.screenW, p.screenH) : Math.max(p.screenW, p.screenH),
      density: p.density,
    })
  }

  const onTabKey = (e: KeyboardEvent) => {
    if (e.key !== 'ArrowLeft' && e.key !== 'ArrowRight') return
    const next = TABS[(TABS.indexOf(tab) + (e.key === 'ArrowRight' ? 1 : TABS.length - 1)) % TABS.length]
    setTab(next)
    tabRefs.current[next]?.focus()
  }

  const presetLabel = (p?: string) => {
    if (!p) return t.mobile.presetBalanced
    const key = ('preset' + p.charAt(0).toUpperCase() + p.slice(1)) as keyof typeof t.mobile
    return (t.mobile[key] as string) ?? p
  }

  return (
    <aside className="drawer card" aria-label={t.mobile.drawerLabel(row.name)}>
      <header className="drawer-head">
        <div className="drawer-title">
          <span className="mobile-device-avatar" style={{ display: 'inline-flex', alignItems: 'center', justifyContent: 'center', width: 28, height: 28, borderRadius: 'var(--r-sm)', background: 'var(--accent-soft)', color: 'var(--accent)' }}>
            <Icon name="mobile" className="icon sm" />
          </span>
          <InlineName value={row.name} onSave={(name) => update({ name })} />
          <span className="serial">#{row.serial}</span>
          <span className="spacer" />
          <button type="button" className={`iconbtn sm${row.pinned ? ' on' : ''}`} aria-pressed={row.pinned}
            onClick={() => update({ pinned: !row.pinned })}
            aria-label={row.pinned ? t.menu.unpin : t.menu.pin} title={row.pinned ? t.menu.unpin : t.menu.pin}>
            <Icon name="pin" />
          </button>
          <button type="button" className="iconbtn sm" onClick={onClose} aria-label={t.drawer.close} title={t.drawer.close}>
            <Icon name="x" />
          </button>
        </div>

        <div className="drawer-sub">
          <span>{row.driver === 'avo' ? 'Anymobile Metal (Avo)' : row.driver === 'vm' ? 'Anymobile VM' : 'LDPlayer'} · {presetLabel(row.preset)} · {row.ramMb / 1024} GB RAM · {row.cpus} CPU</span>
        </div>

        <div className="drawer-actions">
          <StateChip r={row} />
          {running && (
            <>
              <button type="button" className="iconbtn sm" disabled={isBusy} onClick={() => onShow(row.id)} title={t.mobile.show} aria-label={t.mobile.show}>
                <Icon name="monitor" />
              </button>
              {onRotate && (
                <button type="button" className="iconbtn sm" disabled={isBusy} onClick={() => onRotate(row.id)} title={t.mobile.rotate} aria-label={t.mobile.rotate}>
                  <Icon name="rotate" />
                </button>
              )}
              {onAfk && (
                <button type="button" className={`iconbtn sm${row.afkBackground ? ' on' : ''}`} disabled={isBusy} onClick={() => onAfk(row.id)} title={t.mobile.afkBg} aria-label={t.mobile.afkBg}>
                  <Icon name="moon" />
                </button>
              )}
              <button type="button" className="iconbtn sm" disabled={isBusy} onClick={() => onView(row)} title={t.mobile.viewInApp} aria-label={t.mobile.viewInApp}>
                <Icon name="eye" />
              </button>
              <button type="button" className="iconbtn sm" disabled={isBusy} onClick={() => onScreenshot(row.id)} title={t.mobile.screenshot} aria-label={t.mobile.screenshot}>
                <Icon name="camera" />
              </button>
              <button type="button" className={`iconbtn sm${recording ? ' on' : ''}`} disabled={isBusy} onClick={() => onRecord(row.id)}
                title={recording ? t.mobile.stopRecording : t.mobile.recordScreen} aria-label={recording ? t.mobile.stopRecording : t.mobile.recordScreen}>
                <Icon name="record" />
              </button>
              <button type="button" className="iconbtn sm" disabled={isBusy} onClick={() => onTop(row.id)} title={t.mobile.alwaysOnTop} aria-label={t.mobile.alwaysOnTop}>
                <Icon name="layers" />
              </button>
            </>
          )}
          <span className="spacer" />
          {running || row.state === 'stopping' ? (
            <button type="button" className={`btn sm stop actbtn${isBusy ? ' busy' : ''}`} aria-busy={isBusy} disabled={isBusy} onClick={() => onStop(row.id)}>
              <Icon name={isBusy ? 'refresh' : 'stop'} className="icon sm" />{t.mobile.close}
            </button>
          ) : (
            <button type="button" className={`btn sm primary actbtn${isBusy ? ' busy' : ''}`} aria-busy={isBusy} disabled={isBusy} onClick={() => onStart(row.id)}>
              <Icon name={isBusy ? 'refresh' : 'play'} className="icon sm" />{t.mobile.open}
            </button>
          )}
        </div>

        <div className="tabs" role="tablist" aria-label={t.mobile.drawerLabel(row.name)} onKeyDown={onTabKey}>
          <button type="button" role="tab" ref={(el) => { tabRefs.current.overview = el }} id="mdtab-overview"
            aria-selected={tab === 'overview'} aria-controls="mdpanel-overview" tabIndex={tab === 'overview' ? 0 : -1} onClick={() => setTab('overview')}>
            {t.drawer.tabs.overview}
          </button>
          <button type="button" role="tab" ref={(el) => { tabRefs.current.hardware = el }} id="mdtab-hardware"
            aria-selected={tab === 'hardware'} aria-controls="mdpanel-hardware" tabIndex={tab === 'hardware' ? 0 : -1} onClick={() => setTab('hardware')}>
            {t.mobile.hardware}
          </button>
          <button type="button" role="tab" ref={(el) => { tabRefs.current.activity = el }} id="mdtab-activity"
            aria-selected={tab === 'activity'} aria-controls="mdpanel-activity" tabIndex={tab === 'activity' ? 0 : -1} onClick={() => setTab('activity')}>
            {t.mobile.activity}
          </button>
        </div>
      </header>

      <div className="drawer-body" role="tabpanel" id={`mdpanel-${tab}`} aria-labelledby={`mdtab-${tab}`}>
        {tab === 'overview' ? (
          <>
            <section className="dgroup" aria-label={t.mobile.proxy}>
              <h3>{t.mobile.proxy}</h3>
              {row.state !== 'stopped' ? (
                <div className="row muted">
                  <Icon name="proxy" className="icon sm" />
                  <span>{proxies.find((p) => p.id === row.proxyId)?.label ?? t.common.direct}</span>
                </div>
              ) : (
                <ProxySelect value={row.proxyId} onChange={(proxyId) => update({ proxyId })} proxies={proxies} currentProfile={row.name} disabled={isBusy} />
              )}
              {row.proxyId === '' && row.state === 'stopped' && <RealIpWarning text={t.mobile.realIpWarning} />}
              {row.state !== 'stopped' && <span className="hint">{t.mobile.closedOnly}</span>}
            </section>

            <TagsGroup tags={row.tags} known={knownTags} onChange={(tags) => update({ tags })} />
            <NotesGroup value={row.notes} onSave={async (notes) => update({ notes })} />

            <section className="dgroup" aria-label={t.mobile.apkHelp}>
              <h3>{t.mobile.apkHelp}</h3>
              <div className="row">
                <button type="button" className="btn sm" disabled={!running || isBusy} onClick={() => onInstallAurora(row.id)} title={t.mobile.installAurora}>
                  <Icon name="cart" className="icon sm" />{t.mobile.installAurora}
                </button>
                <button type="button" className="btn sm" disabled={!running || isBusy} onClick={() => onInstallApps(row.id)} title={t.mobile.installApps}>
                  <Icon name="download" className="icon sm" />{t.mobile.installApps}
                </button>
              </div>
              <span className="hint">
                {t.mobile.apkHint}{' '}
                <a href={MOBILE_APPS_GUIDE} onClick={(e) => { e.preventDefault(); openExternal(MOBILE_APPS_GUIDE) }} style={{ textDecoration: 'underline' }}>{t.mobile.apkGuide}</a>
              </span>
            </section>

            {row.withGms && (
              <section className="dgroup" aria-label={t.mobile.playProtectLabel}>
                <div className="row" style={{ justifyContent: 'space-between', alignItems: 'center', marginBottom: 6 }}>
                  <h3 style={{ margin: 0 }}>{t.mobile.playProtectLabel}</h3>
                  {ppLoading && !ppInfo ? (
                    <span className="chip">{t.mobile.playProtectUnknown}</span>
                  ) : ppInfo?.kind === 'expired' ? (
                    <span className="chip">{t.mobile.playProtectExpired}</span>
                  ) : ppInfo?.status === 'certified' ? (
                    <span className="chip">{t.mobile.playProtectCertified}</span>
                  ) : ppInfo?.status === 'uncertified' ? (
                    <span className="chip warn"><span className="dot" />{t.mobile.playProtectUncertified}</span>
                  ) : (
                    <span className="chip">{t.mobile.playProtectUnknown}</span>
                  )}
                </div>
                {ppInfo?.gsfId && (
                  <dl className="facts">
                    <dt>{t.mobile.playProtectGsfId}</dt>
                    <dd style={{ display: 'inline-flex', alignItems: 'center', gap: 6 }}>
                      <span className="mono">{ppInfo.gsfId}</span>
                      <button type="button" className="iconbtn sm" onClick={copyGsfId}
                        aria-label={t.mobile.playProtectCopyGsf} title={t.mobile.playProtectCopyGsf}>
                        <Icon name={ppCopied ? 'check' : 'copy'} className="icon xs" />
                      </button>
                    </dd>
                  </dl>
                )}
                {ppInfo && (!running || !!ppInfo.checkedAt) && (
                  <span className="hint" style={{ display: 'block', marginTop: 4 }}>
                    {!running && t.mobile.playProtectCached}
                    {!!ppInfo.checkedAt && <>{!running && ' · '}{t.mobile.playProtectChecked}: {new Date(ppInfo.checkedAt * 1000).toLocaleString()}</>}
                  </span>
                )}
                {ppInfo?.gsfId && (
                  <span className="hint" style={{ display: 'block', marginTop: 6 }}>{t.mobile.playProtectRegisterHint}</span>
                )}
                <div className="row" style={{ marginTop: 8, flexWrap: 'wrap' }}>
                  {ppInfo?.gsfId && (
                    <button type="button" className={ppInfo.status === 'uncertified' ? 'btn sm primary' : 'btn sm'} disabled={isBusy} onClick={copyAndOpenRegister}>
                      <Icon name={ppCopied ? 'check' : 'external'} className="icon sm" />{t.mobile.playProtectCopyAndOpen}
                    </button>
                  )}
                  <button type="button" className="btn sm" disabled={!running || isBusy || ppLoading || ppVerifying} aria-busy={ppVerifying} onClick={verifyPlayProtect}>
                    <Icon name="refresh" className={ppVerifying ? 'icon sm spin' : 'icon sm'} />
                    {ppVerifying ? t.mobile.playProtectVerifying : t.mobile.playProtectVerify}
                  </button>
                  {onFixPlayProtect && (
                    <button type="button" className="btn sm" disabled={!running || isBusy || ppLoading || ppVerifying} onClick={refreshPlayProtect} title={t.mobile.clearPlayStoreCacheTip}>
                      <Icon name="refresh" className="icon sm" />{t.mobile.clearPlayStoreCache}
                    </button>
                  )}
                  {!running && <span className="hint">{t.mobile.playProtectNeedOpen}</span>}
                </div>
              </section>
            )}

            <section className="dgroup">
              <button type="button" className="disclosure" aria-expanded={advanced} onClick={() => setAdvanced(!advanced)}>
                <Icon name="chevron" className="icon sm" />{t.drawer.advanced}
              </button>
              {advanced && (
                <>
                  <dl className="facts">
                    <dt>Device ID</dt>
                    <dd className="mono">{row.id}</dd>
                    <dt>{t.mobile.driver}</dt>
                    <dd>{row.driver} ({row.platform})</dd>
                    <dt>{t.mobile.adbPort}</dt>
                    <dd className="mono">{row.adbPort ? `127.0.0.1:${row.adbPort}` : '-'}</dd>
                  </dl>
                  <div className="row" style={{ marginTop: 8, flexWrap: 'wrap' }}>
                    {onClone && (
                      <button type="button" className="btn sm" disabled={row.state !== 'stopped' || isBusy} onClick={() => onClone(row)}>
                        <Icon name="copy" className="icon sm" />{t.mobile.clone}
                      </button>
                    )}
                    {onCompact && (
                      <button type="button" className="btn sm" disabled={running || isBusy} onClick={() => onCompact(row.id)}>
                        <Icon name="layers" className="icon sm" />{t.mobile.compactDisk}
                      </button>
                    )}
                    <button type="button" className="btn sm" disabled={row.state !== 'stopped' || isBusy} onClick={() => onBackup(row.id)}>
                      <Icon name="download" className="icon sm" />{t.mobile.backup}
                    </button>
                    {row.backedUpAt && (
                      <button type="button" className="btn sm" disabled={row.state !== 'stopped' || isBusy} onClick={confirmRestore}>
                        <Icon name="refresh" className="icon sm" />{t.mobile.restoreBackup}
                      </button>
                    )}
                  </div>
                  <button type="button" className="btn sm danger textdanger" style={{ marginTop: 8 }} disabled={running || isBusy} onClick={() => onTrash(row)}>
                    <Icon name="trash" className="icon sm" />{t.drawer.moveToTrash}
                  </button>
                </>
              )}
            </section>
          </>
        ) : tab === 'hardware' ? (
          <>
            <section className="dgroup" aria-label={t.mobile.hardware}>
              <h3>{t.mobile.preset}</h3>
              <label className="field">
                <select className="select" value={row.preset || 'balanced'} disabled={row.state !== 'stopped' || isBusy} onChange={(e) => choosePreset(e.target.value as Preset)}>
                  <option value="afk">{t.mobile.presetAfk} ({PRESETS.afk.cpus} CPU · {PRESETS.afk.ram / 1024} GB{row.withGms ? ' · Google Play' : ''})</option>
                  <option value="automation">{t.mobile.presetAutomation} ({PRESETS.automation.cpus} CPU · {PRESETS.automation.ram / 1024} GB · {t.mobile.fps60})</option>
                  <option value="balanced">{t.mobile.presetBalanced} ({PRESETS.balanced.cpus} CPU · {PRESETS.balanced.ram / 1024} GB · {t.mobile.fps60})</option>
                  <option value="interactive">{t.mobile.presetInteractive} ({PRESETS.interactive.cpus} CPU · {PRESETS.interactive.ram / 1024} GB · {t.mobile.fps120})</option>
                </select>
                <span className="hint">{t.mobile.presetHint}</span>
              </label>
            </section>

            <section className="dgroup" aria-label={t.mobile.orientationLabel}>
              <h3>{t.mobile.orientationLabel}</h3>
              <div className="seg" role="group" aria-label={t.mobile.orientationLabel}>
                {(['auto', 'portrait', 'landscape'] as const).map((ori) => {
                  const isLand = row.state === 'running' ? !!row.landscape : (row.screenW > row.screenH)
                  const active = ori === 'auto'
                    ? (row.state === 'running' && oriMode === 'auto')
                    : (oriMode !== 'auto' ? oriMode === ori : (row.state !== 'running' && (ori === 'landscape') === isLand))
                  return (
                    <button key={ori} type="button" disabled={isBusy || (ori === 'auto' && row.state !== 'running')} aria-pressed={active} onClick={() => {
                      setOriMode(ori)
                      if (row.state === 'running') {
                        void Api.SetMobileOrientation(row.id, ori).then(() => { toast.success(t.mobile.rotated); onChanged?.() }).catch((e) => toast.error(errorText(e)))
                      } else if (ori !== 'auto') {
                        const sw = row.screenW || 780
                        const sh = row.screenH || 1688
                        const nextW = ori === 'landscape' ? Math.max(sw, sh) : Math.min(sw, sh)
                        const nextH = ori === 'landscape' ? Math.min(sw, sh) : Math.max(sw, sh)
                        void update({ screenW: nextW, screenH: nextH })
                      }
                    }}>
                      {ori === 'auto' ? t.apk.oriAuto : ori === 'portrait' ? t.mobile.oriPortrait : t.mobile.oriLandscape}
                    </button>
                  )
                })}
              </div>
            </section>

            <section className="dgroup" aria-label={t.mobile.ram}>
              <h3>{t.mobile.ram} & {t.mobile.cpus}</h3>
              <div className="row">
                <label className="field grow">
                  <span className="label">{t.mobile.ram}</span>
                  <select className="select" value={row.ramMb} disabled={row.state !== 'stopped' || isBusy} onChange={(e) => update({ ramMb: Number(e.target.value) })}>
                    {RAM_CHOICES.map((mb) => <option key={mb} value={mb}>{mb / 1024} GB</option>)}
                  </select>
                </label>
                <label className="field grow">
                  <span className="label">{t.mobile.cpus}</span>
                  <select className="select" value={row.cpus} disabled={row.state !== 'stopped' || isBusy} onChange={(e) => update({ cpus: Number(e.target.value) })}>
                    {CPU_CHOICES.map((n) => <option key={n} value={n}>{n} CPU</option>)}
                  </select>
                </label>
              </div>
              <label className="field" style={{ marginTop: 8 }}>
                <span className="label">{t.mobile.screenPreset}</span>
                <select className="select"
                  value={SCREEN_CHOICES.find((x) => (x.w === row.screenW && x.h === row.screenH) || (x.w === row.screenH && x.h === row.screenW))?.key ?? 'iphone2x'}
                  disabled={row.state !== 'stopped' || isBusy}
                  onChange={(e) => {
                    const screen = SCREEN_CHOICES.find((x) => x.key === e.target.value)
                    if (screen) {
                      const wasLand = row.screenW > row.screenH
                      update({
                        screenW: wasLand ? Math.max(screen.w, screen.h) : Math.min(screen.w, screen.h),
                        screenH: wasLand ? Math.min(screen.w, screen.h) : Math.max(screen.w, screen.h),
                        density: screen.dpi,
                      })
                    }
                  }}>
                  <option value="iphone2x">{t.mobile.screenIphone2x}</option>
                  <option value="fhd">{t.mobile.screenFhd}</option>
                  <option value="iphone3x">{t.mobile.screenIphone3x}</option>
                  <option value="qhd">{t.mobile.screenQhd}</option>
                  <option value="light">{t.mobile.screenLight}</option>
                  <option value="game720">{t.mobile.screenGame720}</option>
                  <option value="game900">{t.mobile.screenGame900}</option>
                </select>
              </label>
            </section>

            <section className="dgroup" aria-label={t.mobile.deviceModel}>
              <h3>{t.mobile.deviceModel}</h3>
              {(() => {
                const idn = parseIdentity(row.identityJson)
                const curTpl = idn?.template ?? ''
                return (
                  <>
                    <label className="field">
                      <select className="select" value={curTpl} disabled={row.state !== 'stopped' || isBusy}
                        onChange={async (e) => {
                          const next = e.target.value || 'auto'
                          if (!(await confirmIdentityChange())) return
                          void update({ identityTemplate: next })
                        }}>
                        <option value="">{t.mobile.modelAuto}</option>
                        {curTpl && !MODELS.some(([value]) => value === curTpl) && (
                          <option value={curTpl}>{idn?.model ? `${idn.manufacturer || idn.brand || ''} ${idn.model}`.trim() : curTpl}</option>
                        )}
                        {MODELS.map(([value, label]) => <option key={value} value={value}>{label}</option>)}
                      </select>
                    </label>
                    {idn && (
                      <>
                        <dl className="facts" style={{ marginTop: 8 }}>
                          {idn.model && <><dt>Model</dt><dd>{idn.manufacturer || idn.brand} {idn.model}</dd></>}
                          {idn.glRenderer && <><dt>{t.mobile.gpuLabel}</dt><dd>{idn.glVendor ? `${idn.glVendor} ` : ''}{idn.glRenderer}</dd></>}
                          {idn.imei && <><dt>{t.mobile.imeiLabel}</dt><dd className="mono">{idn.imei}</dd></>}
                          {idn.serial && <><dt>{t.mobile.serialNum}</dt><dd className="mono">{idn.serial}</dd></>}
                        </dl>
                        <div className="row" style={{ marginTop: 8 }}>
                          <button type="button" className="btn sm" disabled={row.state !== 'stopped' || isBusy}
                            onClick={async () => {
                              if (!(await confirmIdentityChange())) return
                              if (await update({ identityTemplate: curTpl ? `regen:${curTpl}` : 'regen' })) {
                                toast.success(t.mobile.identityRegenerated)
                              }
                            }}>
                            <Icon name="refresh" className="icon sm" />{t.mobile.regenIdentity}
                          </button>
                        </div>
                      </>
                    )}
                  </>
                )
              })()}
            </section>

            <section className="dgroup">
              <h3>{t.mobile.deviceInfo}</h3>
              <dl className="facts">
                <dt>{t.mobile.screenPreset}</dt>
                <dd>{row.screenW} × {row.screenH} px ({row.density} DPI)</dd>
                <dt>{t.mobile.driver}</dt>
                <dd>{row.driver === 'avo' ? 'Anymobile Metal (Avo)' : row.driver === 'vm' ? 'Anymobile VM (QEMU)' : 'LDPlayer 9'}</dd>
                <dt>{t.mobile.imageVersion}</dt>
                <dd>{row.driver === 'avo' && (!row.imageVersion || row.imageVersion.startsWith('23.')) ? 'Android 16 (Cuttlefish)' : (row.imageVersion || 'LineageOS Android 16')}</dd>
              </dl>
              {row.state !== 'stopped' && (
                <div className="banner warn" style={{ marginTop: 12 }}>
                  <Icon name="alert" />
                  <span className="grow">{t.mobile.hardwareLockedNotice}</span>
                </div>
              )}
            </section>
          </>
        ) : (
          <>
            <section className="dgroup" aria-label={t.mobile.activity}>
              <h3>{t.mobile.activity}</h3>
              <dl className="facts">
                <dt>{t.mobile.serialNum}</dt>
                <dd className="mono">#{row.serial}</dd>
                <dt>{t.mobile.colState}</dt>
                <dd><StateChip r={row} /></dd>
                <dt>{t.mobile.createdAt}</dt>
                <dd>{row.createdAt ? relativeTime(row.createdAt) : '—'}</dd>
                <dt>{t.mobile.updatedAt}</dt>
                <dd>{row.updatedAt ? relativeTime(row.updatedAt) : '—'}</dd>
                <dt>{t.mobile.colLastOpen}</dt>
                <dd>{row.lastOpenAt ? relativeTime(row.lastOpenAt) : t.mobile.never}</dd>
                <dt>{t.mobile.backedUp('')}</dt>
                <dd>{row.backedUpAt ? relativeTime(row.backedUpAt) : t.mobile.noBackupYet}</dd>
                <dt>{t.mobile.adbPort}</dt>
                <dd className="mono">{row.adbPort ? `127.0.0.1:${row.adbPort}` : '—'}</dd>
              </dl>
            </section>

            <section className="dgroup">
              <h3>{t.mobile.backup}</h3>
              <div className="row">
                <button type="button" className="btn sm" disabled={row.state !== 'stopped' || isBusy} onClick={() => onBackup(row.id)}>
                  <Icon name="download" className="icon sm" />{t.mobile.backupNow}
                </button>
                {row.backedUpAt && (
                  <button type="button" className="btn sm" disabled={row.state !== 'stopped' || isBusy} onClick={confirmRestore}>
                    <Icon name="refresh" className="icon sm" />{t.mobile.restoreFromBackup}
                  </button>
                )}
              </div>
            </section>

            {row.error && (
              <div className="banner danger" role="alert">
                <Icon name="alert" />
                <span className="grow">{row.error}</span>
              </div>
            )}
          </>
        )}
      </div>
    </aside>
  )
}

