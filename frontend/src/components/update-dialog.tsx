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
  onClose: () => void
}

export type UpdateDialogProps = AvailableProps | WhatsNewProps

export function UpdateDialog(props: UpdateDialogProps) {
  const [busy, setBusy] = useState(false)
  const [progress, setProgress] = useState<[number, number] | null>(null)
  const [error, setError] = useState('')

  useEffect(() => {
    if (props.mode !== 'available') return
    return onUpdateProgress((done, total) => setProgress([done, total]))
  }, [props.mode])

  if (props.mode === 'whats-new') {
    const cat = props.lang ? catalogs[props.lang] : t
    const title = cat.update.whatsNew(props.version)
    return (
      <Dialog
        lang={props.lang}
        className="update-dialog"
        title={title}
        icon="spark"
        onClose={props.onClose}
        footer={
          <>
            <button type="button" className="btn ghost sm upd-ghlink" onClick={() => openExternal(releaseTagUrl(props.version))}>
              {cat.update.githubRelease}
              <Icon name="external" className="icon xs" />
            </button>
            <span className="spacer" />
            <button type="button" className="btn primary" autoFocus onClick={props.onClose}>{cat.update.gotIt}</button>
          </>
        }
      >
        <div className="upd-hero">
          <div className="upd-appicon"><LogoMark /></div>
          <div className="upd-meta">
            <div className="upd-ver-row">
              <span className="upd-ver mono">v{props.version}</span>
              {props.date && <span className="upd-date">{formatDate(props.date)}</span>}
            </div>
            <span className="upd-safe">{cat.update.upToDate}</span>
          </div>
        </div>
        <ReleaseNotesBody notes={props.notes} version={props.version} emptyText={cat.update.noNotes} />
      </Dialog>
    )
  }

  const { status, openProfiles, onClose } = props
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
    ? (pct === null ? t.update.installing : t.update.downloading(pct))
    : status.ready ? t.update.restart : t.update.install

  return (
    <Dialog
      className="update-dialog"
      title={t.update.available(status.latest)}
      icon="download"
      onClose={busy ? () => {} : onClose}
      footer={
        <>
          <button type="button" className="btn ghost sm upd-ghlink" onClick={() => openExternal(releaseTagUrl(status.latest))}>
            {t.update.githubRelease}
            <Icon name="external" className="icon xs" />
          </button>
          <span className="spacer" />
          <button type="button" className="btn" disabled={busy} onClick={onClose}>{t.update.later}</button>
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
              {status.ready ? t.update.verifiedReady : t.update.badgeAvailable}
            </span>
          </div>
          <span className="upd-safe">
            <Icon name="shield" className="icon xs" />
            {t.update.safeNote}
          </span>
        </div>
      </div>

      <ReleaseNotesBody notes={status.notes} version={status.latest} emptyText={t.update.noNotes} />

      {busy && (
        <div className="upd-progress-wrap" role="progressbar" aria-valuenow={pct ?? undefined} aria-valuemin={0} aria-valuemax={100}>
          <div className="upd-progress-track">
            <div className={`upd-progress-bar${pct === null ? ' indet' : ''}`} style={pct !== null ? { width: `${pct}%` } : undefined} />
          </div>
          <span className="upd-progress-pct mono">{pct === null ? t.update.installing : `${pct}%`}</span>
        </div>
      )}

      {openProfiles > 0 && (
        <div className="upd-warn-inline" role="status">
          <Icon name="alert" className="icon sm" />
          <span>{t.update.closeFirst(openProfiles)}</span>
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
