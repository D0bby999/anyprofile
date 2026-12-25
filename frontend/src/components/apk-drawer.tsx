// SPDX-License-Identifier: AGPL-3.0-or-later
import { useEffect, useRef, useState } from 'react'
import { Api, service, store } from '../api'
import { t } from '../i18n'
import { errorText, relativeTime } from '../lib/format'
import { MODELS, parseIdentity } from '../lib/mobile-presets'
import { Icon } from './icons'
import { InlineName } from './drawer/inline-name'
import { NotesGroup } from './drawer/notes-group'
import { ProxySelect, RealIpWarning } from './proxy-select'
import { useConfirm } from './confirm'
import { useToast } from './toast'

type Props = {
  app: store.MobileAPK
  proxies: service.ProxyRow[]
  accounts?: service.APKAccountRow[]
  busyAccountId?: string
  busyAccountIds?: Set<string>
  canUse: boolean
  working: boolean
  launching?: boolean
  hostRunning?: boolean
  onClose: () => void
  onOpen: (app: store.MobileAPK) => void
  onMultiAcc?: (app: store.MobileAPK) => void
  onStartAccount?: (acc: service.APKAccountRow) => void
  onStopAccount?: (acc: service.APKAccountRow) => void
  onAfkAccount?: (acc: service.APKAccountRow) => void
  onDeleteAccount?: (acc: service.APKAccountRow) => void
  onCloseApp?: (app: store.MobileAPK) => void
  onClearCache?: (app: store.MobileAPK) => void
  onClearData?: (app: store.MobileAPK) => void
  onCreateShortcut: (pkg: string) => void
  onRemove: (app: store.MobileAPK) => void
  onStoreOpened?: () => void
  onChanged: () => void
}

export function ApkDrawer({
  app, proxies, accounts = [], busyAccountId = '', busyAccountIds, canUse, working, launching = false, hostRunning = false, onClose, onOpen, onMultiAcc, onStartAccount, onStopAccount, onAfkAccount, onDeleteAccount, onCloseApp, onClearCache, onClearData, onCreateShortcut, onRemove, onStoreOpened, onChanged,
}: Props) {
  const toast = useToast()
  const confirm = useConfirm()
  const [proxyId, setProxyId] = useState(app.proxyId || '')
  const [applyingProxy, setApplyingProxy] = useState(false)
  const [openingStore, setOpeningStore] = useState(false)
  const [advanced, setAdvanced] = useState(false)
  const [checkingPkg, setCheckingPkg] = useState<string | null>(null)
  const [upgradingPkg, setUpgradingPkg] = useState<string | null>(null)
  const [updateInfo, setUpdateInfo] = useState<service.APKUpdateCheck | null>(null)
  const activePkgRef = useRef(app.package)
  const checkingUpdate = checkingPkg === app.package
  const upgrading = upgradingPkg === app.package

  useEffect(() => {
    activePkgRef.current = app.package
    setUpdateInfo(null)
  }, [app.package])

  useEffect(() => {
    setProxyId(app.proxyId || '')
  }, [app.package, app.proxyId])

  const checkUpdate = async () => {
    const pkg = app.package
    setCheckingPkg(pkg)
    try {
      const res = await Api.CheckAPKUpdate(pkg)
      if (activePkgRef.current !== pkg) return
      setUpdateInfo(res)
      if (!res.updateAvailable && res.source !== 'unavailable' && res.source !== 'direct') {
        toast.info(t.apk.upToDate)
      }
    } catch (e) {
      if (activePkgRef.current === pkg) toast.error(errorText(e))
    } finally {
      setCheckingPkg((cur) => (cur === pkg ? null : cur))
    }
  }

  const upgrade = async (filePath = '', targetPkg = app.package, targetLabel = app.label) => {
    setUpgradingPkg(targetPkg)
    try {
      const updated = await Api.UpgradeAPK(targetPkg, filePath)
      if (activePkgRef.current === targetPkg) {
        setUpdateInfo(null)
      }
      toast.success(t.apk.updated(updated.label || targetLabel, updated.versionName || ''))
      onChanged()
    } catch (e) {
      toast.error(errorText(e))
    } finally {
      setUpgradingPkg((cur) => (cur === targetPkg ? null : cur))
    }
  }

  const openInStore = async () => {
    if (openingStore) return
    setOpeningStore(true)
    try {
      await Api.OpenAPKStore(service.APKStoreRequest.createFrom({
        query: app.package,
        proxyId: app.proxyId || '',
      }))
      onStoreOpened?.()
    } catch (e) {
      toast.error(errorText(e))
    } finally {
      setOpeningStore(false)
    }
  }

  const upgradeFromFile = async () => {
    const pkg = app.package
    const label = app.label
    try {
      const fp = await Api.PickAPKFile()
      if (!fp) return
      await upgrade(fp, pkg, label)
    } catch (e) {
      toast.error(errorText(e))
    }
  }

  const update = async (patch: Partial<{ label: string; orientation: string; proxyId: string; notes: string; identityTemplate: string }>) => {
    try {
      await Api.UpdateAPK(service.APKUpdate.createFrom({
        package: app.package,
        label: patch.label ?? app.label,
        orientation: patch.orientation ?? (app.orientation || 'auto'),
        proxyId: patch.proxyId ?? (app.proxyId || ''),
        notes: patch.notes ?? (app.notes || ''),
        identityTemplate: patch.identityTemplate ?? '',
      }))
      onChanged()
      return true
    } catch (e) {
      toast.error(errorText(e))
      return false
    }
  }

  const proxyChanged = proxyId !== (app.proxyId || '')
  const currentProxy = app.proxyId ? proxies.find((p) => p.id === app.proxyId) : undefined
  const proxyFacts = currentProxy
    ? [currentProxy.country, currentProxy.exitIp || `${currentProxy.host}:${currentProxy.port}`, currentProxy.timezone].filter(Boolean).join(' · ')
    : t.common.direct

  return (
    <aside className="drawer card" aria-label={t.apk.settingsTitle(app.label)}>
      <header className="drawer-head">
        <div className="drawer-title">
          <div className="apk-icon sm">
            {app.iconData ? <img src={app.iconData} alt="" /> : <span>{app.label.slice(0, 2).toUpperCase()}</span>}
          </div>
          <InlineName value={app.label} onSave={(label) => update({ label })} />
          <span className="spacer" />
          <button type="button" className="iconbtn sm" onClick={onClose} aria-label={t.drawer.close} title={t.drawer.close}>
            <Icon name="x" />
          </button>
        </div>
        <div className="drawer-sub">
          <span>{app.package} · v{app.versionName}</span>
          <span className="chip">{app.abis?.length ? app.abis[0] : t.apk.universalAbi}</span>
        </div>
        <div className="drawer-actions">
          <button
            type="button"
            className={`btn sm primary actbtn${launching ? ' busy' : ''}`}
            aria-busy={launching}
            disabled={!canUse || working}
            onClick={() => onOpen(app)}
          >
            <Icon name={launching ? 'refresh' : 'play'} className="icon sm" />
            {launching ? t.apk.opening : t.apk.open}
          </button>
          {hostRunning && onCloseApp && (
            <button
              type="button"
              className="btn sm"
              disabled={!canUse || working}
              onClick={() => onCloseApp(app)}
            >
              <Icon name="stop" className="icon sm" />
              {t.apk.closeApp}
            </button>
          )}
          <span className="spacer" />
          {onMultiAcc && (
            <button
              type="button"
              className="btn sm"
              disabled={!canUse || working}
              onClick={() => onMultiAcc(app)}
            >
              <Icon name="copy" className="icon sm" />
              {t.apk.multiAccBtn}
            </button>
          )}
        </div>
      </header>

      <div className="drawer-body">
        {accounts.length > 0 && (
          <section className="dgroup" aria-label={t.apk.multiAccSection}>
            <div className="apk-acc-head">
              <h3>
                {t.apk.multiAccSection}
                <span className="chip">{accounts.length}</span>
              </h3>
              {onMultiAcc && (
                <button
                  type="button"
                  className="btn sm"
                  disabled={!canUse || working}
                  onClick={() => onMultiAcc(app)}
                >
                  <Icon name="plus" className="icon xs" />{t.apk.multiAccAdd}
                </button>
              )}
            </div>
            <div className="apk-acc-list">
              {accounts.map((acc) => {
                const accBusy = busyAccountId === acc.id || !!busyAccountIds?.has(acc.id) || acc.state === 'starting' || acc.state === 'stopping' || acc.state === 'working'
                const running = acc.state === 'running'
                const afk = running && !!acc.afkBackground
                const px = acc.proxyId ? proxies.find((p) => p.id === acc.proxyId) : undefined
                const proxyLabel = px ? `${px.label}${px.country ? ` · ${px.country}` : ''}` : t.common.direct
                const stateLabel = afk ? t.mobile.afkBgShort : (t.mobile.state[acc.state] || acc.state)
                return (
                  <div key={acc.id} className="apk-acc-row">
                    <div className="apk-acc-info">
                      <div className="apk-acc-title">
                        <span className={`apk-acc-dot${afk ? ' is-afk' : running ? ' is-run' : ''}`} aria-hidden="true" />
                        <span className="apk-acc-name" title={acc.name}>{acc.name}</span>
                      </div>
                      <span className="apk-meta" title={`${stateLabel} · ${proxyLabel}`}>
                        {stateLabel} · {proxyLabel}
                      </span>
                      {acc.error && (
                        <span className="apk-meta textdanger" role="alert" title={acc.error}>
                          {acc.error}
                        </span>
                      )}
                    </div>
                    <div className="apk-acc-actions">
                      {!running && onStartAccount && (
                        <button
                          type="button"
                          className="btn sm open"
                          disabled={!canUse || accBusy}
                          aria-busy={accBusy}
                          aria-label={`${t.apk.open} ${acc.name}`}
                          onClick={() => onStartAccount(acc)}
                        >
                          <Icon name={accBusy ? 'refresh' : 'play'} className={accBusy ? 'icon xs spin' : 'icon xs'} />
                          {t.apk.open}
                        </button>
                      )}
                      {running && afk && onStartAccount && (
                        <button
                          type="button"
                          className="iconbtn sm"
                          disabled={accBusy}
                          aria-label={`${t.apk.multiAccShow} ${acc.name}`}
                          title={t.apk.multiAccShow}
                          onClick={() => onStartAccount(acc)}
                        >
                          <Icon name="mobile" className="icon sm" />
                        </button>
                      )}
                      {running && !afk && onAfkAccount && (
                        <button
                          type="button"
                          className="iconbtn sm"
                          disabled={accBusy}
                          aria-label={`${t.apk.multiAccAfk} ${acc.name}`}
                          title={t.apk.multiAccAfk}
                          onClick={() => onAfkAccount(acc)}
                        >
                          <Icon name="moon" className="icon sm" />
                        </button>
                      )}
                      {running && onStopAccount && (
                        <button
                          type="button"
                          className="btn sm"
                          disabled={accBusy}
                          aria-label={`${t.apk.closeApp} ${acc.name}`}
                          title={t.apk.closeApp}
                          onClick={() => onStopAccount(acc)}
                        >
                          <Icon name="stop" className="icon xs" />
                          {t.apk.closeApp}
                        </button>
                      )}
                      {onDeleteAccount && (
                        <>
                          <span className="apk-acc-sep" aria-hidden="true" />
                          <button
                            type="button"
                            className="iconbtn sm danger"
                            disabled={accBusy || running}
                            aria-label={`${t.common.delete} ${acc.name}`}
                            title={running ? t.drawer.closeFirst : t.common.delete}
                            onClick={() => onDeleteAccount(acc)}
                          >
                            <Icon name="trash" className="icon sm" />
                          </button>
                        </>
                      )}
                    </div>
                  </div>
                )
              })}
            </div>
          </section>
        )}
        <section className="dgroup" aria-label={t.apk.updateSection}>
          <h3>
            {t.apk.updateSection}
            <span className="chip">v{app.versionName || '-'}</span>
          </h3>
          <div className="row" style={{ flexWrap: 'wrap' }}>
            {updateInfo?.updateAvailable ? (
              <button
                type="button"
                className={`btn sm primary${upgrading ? ' busy' : ''}`}
                aria-busy={upgrading}
                disabled={!canUse || working || upgrading}
                onClick={() => { void upgrade('') }}
              >
                <Icon name="refresh" className={upgrading ? 'icon sm spin' : 'icon sm'} />
                {upgrading
                  ? t.apk.updating
                  : updateInfo.source === 'device'
                    ? t.apk.syncFromDevice(updateInfo.latestVersion || String(updateInfo.latestCode))
                    : t.apk.updateNow(updateInfo.latestVersion || String(updateInfo.latestCode))}
              </button>
            ) : updateInfo?.source === 'direct' ? (
              <button
                type="button"
                className={`btn sm primary${upgrading ? ' busy' : ''}`}
                aria-busy={upgrading}
                disabled={!canUse || working || upgrading}
                onClick={() => { void upgrade('') }}
              >
                <Icon name="refresh" className={upgrading ? 'icon sm spin' : 'icon sm'} />
                {upgrading ? t.apk.updating : t.apk.updateLatest}
              </button>
            ) : (
              <button
                type="button"
                className={`btn sm${checkingUpdate ? ' busy' : ''}`}
                aria-busy={checkingUpdate}
                disabled={!canUse || working || checkingUpdate || upgrading}
                onClick={() => { void checkUpdate() }}
              >
                <Icon name="refresh" className={checkingUpdate ? 'icon sm spin' : 'icon sm'} />
                {checkingUpdate ? t.apk.checkingUpdate : t.apk.checkUpdate}
              </button>
            )}
            <button
              type="button"
              className="btn sm"
              disabled={!canUse || working || upgrading}
              onClick={() => { void upgradeFromFile() }}
            >
              <Icon name="apk" className="icon xs" />
              {t.apk.updateFromFile}
            </button>
          </div>
          {updateInfo?.updateAvailable && updateInfo.source === 'play' && updateInfo.latestVersion && (
            <span className="dfacts">
              {t.apk.playUpdateNote(updateInfo.latestVersion)}{' '}
              <button
                type="button"
                className="btn xs ghost"
                aria-busy={openingStore}
                disabled={!canUse || working || upgrading || openingStore}
                onClick={() => { void openInStore() }}
              >
                {t.apk.openStoreBtn}
              </button>
            </span>
          )}
          {updateInfo && !updateInfo.updateAvailable && updateInfo.source !== 'direct' && (
            <span className="dfacts">
              {updateInfo.source === 'unavailable'
                ? t.apk.updateUnavailable
                : `${t.apk.upToDate}${updateInfo.latestVersion ? ` (v${updateInfo.latestVersion})` : ''}`}
            </span>
          )}
        </section>

        <section className="dgroup" aria-label={t.drawer.network}>
          <h3>{t.drawer.network}</h3>
          <div className="row nowrap-row">
            <ProxySelect
              value={proxyId}
              onChange={setProxyId}
              proxies={proxies}
              currentProfile={app.label}
              disabled={!canUse}
            />
            {proxyChanged && (
              <button
                type="button"
                className={`btn sm primary${applyingProxy ? ' busy' : ''}`}
                aria-busy={applyingProxy}
                disabled={applyingProxy || !canUse}
                onClick={async () => {
                  setApplyingProxy(true)
                  if (!(await update({ proxyId }))) setProxyId(app.proxyId || '')
                  setApplyingProxy(false)
                }}
              >
                {t.drawer.apply}
              </button>
            )}
          </div>
          <span className="dfacts">{proxyFacts}</span>
          {proxyId === '' && <RealIpWarning />}
        </section>

        <section className="dgroup" aria-label={t.mobile.deviceModel}>
          <h3>{t.mobile.deviceModel}</h3>
          {(() => {
            const idn = parseIdentity(app.identityJson)
            const curTpl = idn?.template ?? ''
            return (
              <>
                <label className="field">
                  <select
                    className="select"
                    aria-label={t.mobile.deviceModel}
                    value={curTpl}
                    disabled={!canUse || working}
                    onChange={async (e) => {
                      const nextTpl = e.target.value || 'auto'
                      if (app.lastOpenAt) {
                        const ok = await confirm({ ...t.confirm.changeMobileIdentity, danger: true })
                        if (!ok) return
                      }
                      void update({ identityTemplate: nextTpl })
                    }}
                  >
                    <option value="">{t.mobile.modelAuto}</option>
                    {curTpl && !MODELS.some(([value]) => value === curTpl) && (
                      <option value={curTpl}>{idn?.model ? `${idn.manufacturer || idn.brand || ''} ${idn.model}`.trim() : curTpl}</option>
                    )}
                    {MODELS.map(([value, label]) => <option key={value} value={value}>{label}</option>)}
                  </select>
                </label>
                {(idn || app.androidId) && (
                  <>
                    <dl className="facts" style={{ marginTop: 8 }}>
                      {idn?.model && <><dt>Model</dt><dd>{idn.manufacturer || idn.brand} {idn.model}</dd></>}
                      {idn?.glRenderer && <><dt>{t.mobile.gpuLabel}</dt><dd>{idn.glVendor ? `${idn.glVendor} ` : ''}{idn.glRenderer}</dd></>}
                      {idn?.imei && <><dt>{t.mobile.imeiLabel}</dt><dd className="mono">{idn.imei}</dd></>}
                      {idn?.serial && <><dt>{t.mobile.serialNum}</dt><dd className="mono">{idn.serial}</dd></>}
                      {app.androidId && <><dt>Android ID</dt><dd className="mono">{app.androidId}</dd></>}
                    </dl>
                    <div className="row" style={{ marginTop: 8 }}>
                      <button
                        type="button"
                        className="btn sm"
                        disabled={!canUse || working}
                        onClick={async () => {
                          const ok = await confirm({ ...t.confirm.changeMobileIdentity, danger: true })
                          if (!ok) return
                          if (await update({ identityTemplate: curTpl ? `regen:${curTpl}` : 'regen' })) {
                            toast.success(t.mobile.identityRegenerated)
                          }
                        }}
                      >
                        <Icon name="refresh" className="icon sm" />{t.mobile.regenIdentity}
                      </button>
                    </div>
                  </>
                )}
              </>
            )
          })()}
        </section>

        <section className="dgroup" aria-label={t.apk.orientationField}>
          <h3>{t.apk.orientationField}</h3>
          <div className="seg" role="group" aria-label={t.apk.orientationField}>
            {(['auto', 'portrait', 'landscape'] as const).map((ori) => (
              <button
                key={ori}
                type="button"
                disabled={!canUse || working}
                aria-pressed={(app.orientation || 'auto') === ori}
                onClick={() => { void update({ orientation: ori }) }}
              >
                {ori === 'auto' ? t.apk.oriAuto : ori === 'portrait' ? t.apk.oriPortrait : t.apk.oriLandscape}
              </button>
            ))}
          </div>
        </section>

        <section className="dgroup" aria-label={t.apk.colShortcut}>
          <h3>{t.apk.colShortcut}</h3>
          <div className="row">
            <button
              type="button"
              className="btn sm"
              disabled={!canUse || working}
              onClick={() => onCreateShortcut(app.package)}
            >
              <Icon name="apk" className="icon xs" />
              {app.shortcutPath ? t.apk.shortcutCreated : t.apk.createShortcut}
            </button>
          </div>
          {app.shortcutPath && <span className="dfacts">{app.shortcutPath}</span>}
        </section>

        <NotesGroup value={app.notes || ''} onSave={(notes) => update({ notes })} />

        <section className="dgroup">
          <button type="button" className="disclosure" aria-expanded={advanced} onClick={() => setAdvanced(!advanced)}>
            <Icon name="chevron" className="icon sm" />{t.drawer.advanced}
          </button>
          {advanced && (
            <>
              <span className="dfacts">
                {t.apk.colAbi}: {app.abis?.length ? app.abis.join(', ') : t.apk.universalAbi}
              </span>
              {app.lastOpenAt && (
                <span className="dfacts">{relativeTime(app.lastOpenAt)}</span>
              )}
              {(onClearCache || onClearData) && (
                <div className="row" style={{ flexWrap: 'wrap' }}>
                  {onClearCache && (
                    <button
                      type="button"
                      className="btn sm"
                      disabled={!hostRunning || working}
                      title={!hostRunning ? t.apk.hostStopped : undefined}
                      onClick={() => onClearCache(app)}
                    >
                      <Icon name="layers" className="icon sm" />{t.apk.clearCache}
                    </button>
                  )}
                  {onClearData && (
                    <button
                      type="button"
                      className="btn sm"
                      disabled={!hostRunning || working}
                      title={!hostRunning ? t.apk.hostStopped : undefined}
                      onClick={() => onClearData(app)}
                    >
                      <Icon name="refresh" className="icon sm" />{t.apk.clearData}
                    </button>
                  )}
                </div>
              )}
              <div className="apk-danger-zone">
                <button
                  type="button"
                  className="btn sm danger textdanger"
                  disabled={working}
                  onClick={() => onRemove(app)}
                >
                  <Icon name="trash" className="icon sm" />{t.apk.remove}
                </button>
              </div>
            </>
          )}
        </section>
      </div>
    </aside>
  )
}
