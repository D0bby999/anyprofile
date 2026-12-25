// SPDX-License-Identifier: AGPL-3.0-or-later
import { useEffect, useState } from 'react'
import { Api, onUpdateProgress, openExternal, type service } from '../api'
import { catalogs, t, type Language } from '../i18n'
import { errorText, formatDate } from '../lib/format'
import { parseReleaseNotes, releaseTagUrl, splitInlineCode } from '../lib/release-notes'
import { Dialog } from './dialog'
import { Icon, LogoMark } from './icons'

function InlineText({ text }: { text: string }) {
  return (
    <>
      {splitInlineCode(text).map((tok, i) =>
        tok.kind === 'code' ? <code key={i} className="updcode">{tok.text}</code> : <span key={i}>{tok.text}</span>,
      )}
    </>
  )
}

export function ReleaseNotesBody({ notes, version, emptyText }: { notes: string; version?: string; emptyText: string }) {
  const blocks = parseReleaseNotes(notes, version)
  if (blocks.length === 0) {
    return <p className="updnotes-empty">{emptyText}</p>
  }
  return (
    <div className="updnotes-body selectable">
      {blocks.map((b, i) => {
        if (b.kind === 'heading') return <h3 key={i} className="updnotes-heading">{b.text}</h3>
        if (b.kind === 'paragraph') return <p key={i} className="updnotes-p"><InlineText text={b.text} /></p>
        return (
          <ul key={i} className="updnotes-list">
            {b.items.map((item, j) => (
              <li key={j}>
                {item.lead ? <><strong className="updnotes-lead">{item.lead}:</strong> <InlineText text={item.text} /></> : <InlineText text={item.text} />}
              </li>
            ))}
          </ul>
        )
      })}
    </div>
  )
}

type AvailableProps = {
  mode: 'available'
  status: service.UpdateStatus
  openProfiles: number
  onClose: () => void
}

type WhatsNewProps = {
  mode: 'whats-new'
  version: string
  notes: string
  date?: string
  lang?: Language
  status?: service.UpdateStatus | null
  openProfiles?: number
  onClose: () => void
}

export type UpdateDialogProps = AvailableProps | WhatsNewProps

export function UpdateDialog(props: UpdateDialogProps) {
  const [busy, setBusy] = useState(false)
  const [checking, setChecking] = useState(false)
  const [checkedUpToDate, setCheckedUpToDate] = useState(false)
  const [liveStatus, setLiveStatus] = useState<service.UpdateStatus | null>(
    props.mode === 'available' ? props.status : (props.status ?? null),
  )
  const [progress, setProgress] = useState<[number, number] | null>(null)
  const [error, setError] = useState('')

  useEffect(() => {
    if (props.mode === 'available') {
      setLiveStatus(props.status)
    } else if (props.status) {
      setLiveStatus((cur) => cur ?? props.status ?? null)
    }
  }, [props.mode, props.status])

  const activeUpdate = props.mode === 'available' ? props.status : (liveStatus?.available ? liveStatus : null)

  useEffect(() => {
    if (!activeUpdate) return
    return onUpdateProgress((done, total) => setProgress([done, total]))
  }, [activeUpdate])

  const checkNow = async () => {
    if (checking || busy) return
    setChecking(true)
    setError('')
    setCheckedUpToDate(false)
    try {
      const res = await Api.CheckUpdate()
      setLiveStatus(res)
      if (!res?.available) setCheckedUpToDate(true)
    } catch (e) {
      setError(errorText(e))
    } finally {
      setChecking(false)
    }
  }

  if (props.mode === 'whats-new' && !activeUpdate) {
    const cat = props.lang ? catalogs[props.lang] : t
    const title = cat.update.whatsNew(props.version)
    return (
      <Dialog
        lang={props.lang}
        className="update-dialog"
        title={title}
        icon="spark"
        onClose={checking ? () => {} : props.onClose}
        footer={
          <>
            <button type="button" className="btn ghost sm upd-ghlink" onClick={() => openExternal(releaseTagUrl(props.version))}>
              {cat.update.githubRelease}
              <Icon name="external" className="icon xs" />
            </button>
            <span className="spacer" />
            <button type="button" className="btn" disabled={checking} onClick={checkNow}>
              <Icon name="refresh" className={checking ? 'icon xs spin' : 'icon xs'} />
              {checking ? cat.update.checking : cat.update.check}
            </button>
            <button type="button" className="btn primary" autoFocus disabled={checking} onClick={props.onClose}>{cat.update.gotIt}</button>
          </>
        }
      >
        <div className="upd-hero">
          <div className="upd-appicon"><LogoMark /></div>
          <div className="upd-meta">
            <div className="upd-ver-row">
              <span className="upd-ver mono">v{props.version}</span>
              {props.date && <span className="upd-date">{formatDate(props.date)}</span>}
              {checkedUpToDate && (
                <span className="chip ok"><span className="dot" />{cat.update.upToDate}</span>
              )}
            </div>
            <span className="upd-safe">{cat.update.upToDate}</span>
          </div>
        </div>
        <ReleaseNotesBody notes={props.notes} version={props.version} emptyText={cat.update.noNotes} />
        {error && (
          <div className="banner danger" role="alert">
            <Icon name="alert" />
            <span className="grow">{error}</span>
          </div>
        )}
      </Dialog>
    )
  }

  const status = activeUpdate!
  const openProfiles = props.openProfiles ?? 0
  const onClose = props.onClose
  const cat = props.mode === 'whats-new' && props.lang ? catalogs[props.lang] : t
  const pct = progress && progress[1] > 0 ? Math.min(100, Math.round((progress[0] / progress[1]) * 100)) : null

  const install = async () => {
    setBusy(true)
    setError('')
    setProgress(null)
    try {
      await Api.InstallUpdate()
    } catch (e) {
      setError(errorText(e))
      setBusy(false)
    }
  }

  const primaryLabel = busy
    ? (pct === null ? cat.update.installing : cat.update.downloading(pct))
    : status.ready ? cat.update.restart : cat.update.install

  return (
    <Dialog
      lang={props.mode === 'whats-new' ? props.lang : undefined}
      className="update-dialog"
      title={cat.update.available(status.latest)}
      icon="download"
      onClose={busy ? () => {} : onClose}
      footer={
        <>
          <button type="button" className="btn ghost sm upd-ghlink" onClick={() => openExternal(releaseTagUrl(status.latest))}>
            {cat.update.githubRelease}
            <Icon name="external" className="icon xs" />
          </button>
          <span className="spacer" />
          <button type="button" className="btn" disabled={busy} onClick={onClose}>{cat.update.later}</button>
          <button type="button" className="btn primary" disabled={busy || openProfiles > 0} autoFocus onClick={install}>
            {primaryLabel}
          </button>
        </>
      }
    >
      <div className="upd-hero">
        <div className="upd-appicon"><LogoMark /></div>
        <div className="upd-meta">
          <div className="upd-ver-row">
            <span className="upd-ver mono">v{status.current} &rarr; v{status.latest}</span>
            {status.date && <span className="upd-date">{formatDate(status.date)}</span>}
            <span className={`chip ${status.ready ? 'ok' : 'upd-avail'}`}>
              <span className="dot" />
              {status.ready ? cat.update.verifiedReady : cat.update.badgeAvailable}
            </span>
          </div>
          <span className="upd-safe">
            <Icon name="shield" className="icon xs" />
            {cat.update.safeNote}
          </span>
        </div>
      </div>

      <ReleaseNotesBody notes={status.notes} version={status.latest} emptyText={cat.update.noNotes} />

      {busy && (
        <div className="upd-progress-wrap" role="progressbar" aria-valuenow={pct ?? undefined} aria-valuemin={0} aria-valuemax={100}>
          <div className="upd-progress-track">
            <div className={`upd-progress-bar${pct === null ? ' indet' : ''}`} style={pct !== null ? { width: `${pct}%` } : undefined} />
          </div>
          <span className="upd-progress-pct mono">{pct === null ? cat.update.installing : `${pct}%`}</span>
        </div>
      )}

      {openProfiles > 0 && (
        <div className="upd-warn-inline" role="status">
          <Icon name="alert" className="icon sm" />
          <span>{cat.update.closeFirst(openProfiles)}</span>
        </div>
      )}

      {error && (
        <div className="banner danger" role="alert">
          <Icon name="alert" />
          <span className="grow">{error}</span>
        </div>
      )}
    </Dialog>
  )
}
