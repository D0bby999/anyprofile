// SPDX-License-Identifier: AGPL-3.0-or-later
import { useEffect, useState } from 'react'
import { Api, onEngineProgress, openExternal, type EngineProgress } from '../api'
import type { useMobile } from '../hooks/use-mobile'
import { t } from '../i18n'
import { errorText } from '../lib/format'
import { Icon } from './icons'
import { InstallProgress } from './install-progress'
import { useToast } from './toast'

export function MobileEngineSettings({ mobile: { avail, reload, rows } }: { mobile: ReturnType<typeof useMobile> }) {
  const copy = t.mobile.engineSettings
  const toast = useToast()
  const [busy, setBusy] = useState<'check' | 'install' | 'select' | ''>('')
  const [progress, setProgress] = useState<EngineProgress | null>(null)
  const [error, setError] = useState('')
  const [message, setMessage] = useState('')
  useEffect(() => onEngineProgress((p) => {
    if (p.engine === 'anymobile' || p.engine.startsWith('anymobile-')) setProgress(p)
  }), [])

  const act = async (action: 'check' | 'install') => {
    setBusy(action)
    setError('')
    setMessage('')
    try {
      if (action === 'install') {
        await Api.InstallMobileRuntime()
        setMessage(copy.updated)
      } else {
        await Api.ProCheck()
        setMessage(copy.checked)
      }
    } catch (e) {
      setError(errorText(e))
    } finally {
      setBusy('')
      setProgress(null)
      reload()
    }
  }

  if (!avail) return <p className="hint">{copy.loading}</p>
  if (!avail.supported) return <p className="hint">{copy.unsupported}</p>

  const choices = avail.choices ?? []
  const inUse = rows.some((r) => r.state !== 'stopped')
  const installedLabel = (v: string) => v === 'dev' ? copy.development : v || copy.notInstalled

  if (choices.length > 1) {
    const choiceName = (drv: string) => drv === 'avo' ? copy.whpxName : drv === 'ldplayer' ? copy.ldplayerName : drv
    const choiceDesc = (drv: string) => drv === 'avo' ? copy.whpxDesc : drv === 'ldplayer' ? copy.ldplayerDesc : ''
    const select = async (driver: string) => {
      setBusy('select')
      setError('')
      try {
        await Api.SetMobileEngine(driver)
        const keep = choices
          .filter((c) => c.driver !== driver && c.deviceCount > 0)
          .map((c) => `${choiceName(c.driver)} (${c.deviceCount})`)
          .join(', ')
        toast.success(keep ? copy.defaultSavedOthers(choiceName(driver), keep) : copy.defaultSaved(choiceName(driver)))
        reload()
      } catch (e) {
        setError(errorText(e))
      } finally {
        setBusy('')
      }
    }

    return (
      <div className="engines">
        <p className="hint">{copy.defaultHint}</p>
        {!avail.pro && <p className="desc">{copy.proRequired}</p>}
        {choices.map((ch) => {
          const isBuiltin = ch.kind === 'builtin'
          const st = ch.install
          const first = isBuiltin && !st?.runtime.installed
          const canUpdate = !!st?.canUpdate
          return (
            <div key={ch.driver} className="engine" aria-busy={busy === 'install' && isBuiltin}>
              <div className="engine-head">
                <b>{choiceName(ch.driver)}</b>
                {ch.driver === 'avo' && <span className="chip accent">{t.engines.recommended}</span>}
                <span className="grow" />
                {ch.ready
                  ? <span className="chip ok"><span className="dot" />{copy.ready}</span>
                  : <span className="chip">{copy.notInstalled}</span>}
              </div>
              {choiceDesc(ch.driver) && <p className="desc">{choiceDesc(ch.driver)}</p>}
              <div className="engine-facts">
                {isBuiltin && st && (
                  <>
                    <span>{copy.installed(installedLabel(st.runtime.installed))}</span>
                    <span>{copy.latest(avail.pro ? st.runtime.latest || copy.notOffered : copy.notOffered)}</span>
                    <span>{copy.android(installedLabel(st.image.installed))}</span>
                  </>
                )}
                <span>{copy.usedBy(ch.deviceCount)}</span>
              </div>
              {!ch.ready && ch.message && (
                <div className="banner"><Icon name="info" /><span className="grow">{ch.message}</span></div>
              )}
              {isBuiltin && busy === 'install' && (
                <InstallProgress progress={progress ?? { engine: 'anymobile-avo', done: 0, total: 0 }} />
              )}
              <div className="row">
                {isBuiltin && avail.pro && (
                  <>
                    <button type="button" className="btn sm" onClick={() => act('check')} disabled={!!busy}>
                      {busy === 'check' ? t.update.checking : t.update.check}
                    </button>
                    {canUpdate && (
                      <button type="button" className="btn sm primary" onClick={() => act('install')} disabled={!!busy || inUse}>
                        {first ? t.mobile.install : t.mobile.engineUpdateBtn}
                      </button>
                    )}
                  </>
                )}
                {!isBuiltin && !ch.ready && (
                  <button type="button" className="btn sm" onClick={() => openExternal('https://www.ldplayer.net/')}>
                    {t.mobile.ldplayerDownload}
                  </button>
                )}
                <span className="grow" />
                {ch.default ? (
                  <span className="chip ok"><span className="dot" />{copy.defaultForNew}</span>
                ) : (
                  <button type="button" className="btn sm" disabled={!!busy} onClick={() => select(ch.driver)}>
                    {copy.useForNew}
                  </button>
                )}
              </div>
              {isBuiltin && avail.pro && canUpdate && inUse && <p className="hint">{copy.closeFirst}</p>}
            </div>
          )
        })}
        {message && <p className="hint" role="status">{message}</p>}
        {error && <div className="banner danger" role="alert">{error}</div>}
      </div>
    )
  }

  if (!avail.install) return <>
    <p className="desc">{copy.external}</p>
    <div className="row"><button type="button" className="btn" onClick={() => openExternal('https://www.ldplayer.net/')}>{t.mobile.ldplayerDownload}</button></div>
  </>

  const engines = avail.engines?.length ? avail.engines : [avail.install]
  const pending = engines.some((st) => st.canUpdate)
  const first = !engines.some((st) => st.runtime.installed)
  return <>
    {!avail.pro && <p className="desc">{copy.proRequired}</p>}
    <div className="engines">
      {engines.map(({ runtime, image, canUpdate }) => <div key={runtime.engine} className="engine">
        <div className="engine-head">
          <b>AnyMobile Metal</b>
          {avail.pro && canUpdate && <span className="chip accent">{copy.available}</span>}
        </div>
        <div className="engine-facts">
          <span>{copy.installed(installedLabel(runtime.installed))}</span>
          <span>{copy.latest(avail.pro ? runtime.latest || copy.notOffered : copy.notOffered)}</span>
          <span>{copy.android(installedLabel(image.installed))}</span>
        </div>
      </div>)}
    </div>
    {avail.pro && <>
      {pending && inUse && <p className="hint">{copy.closeFirst}</p>}
      <div className="row">
        <button type="button" className="btn" onClick={() => act('check')} disabled={!!busy}>{busy === 'check' ? t.update.checking : t.update.check}</button>
        {pending && <button type="button" className="btn primary" onClick={() => act('install')} disabled={!!busy || inUse}>
          {first ? t.mobile.install : t.mobile.engineUpdateBtn}
        </button>}
      </div>
    </>}
    {busy === 'install' && <InstallProgress progress={progress ?? { engine: 'anymobile-avo', done: 0, total: 0 }} />}
    {message && <p className="hint" role="status">{message}</p>}
    {error && <div className="banner danger" role="alert">{error}</div>}
  </>
}
