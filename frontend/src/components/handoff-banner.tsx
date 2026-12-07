// SPDX-License-Identifier: AGPL-3.0-or-later
import { useState } from 'react'
import { Api, api } from '../api'
import { t } from '../i18n'
import { Icon } from './icons'

function hostOf(raw?: string): string {
  if (!raw) return ''
  try {
    return new URL(raw).hostname
  } catch {
    return ''
  }
}

export function HandoffBanner({
  handoffs,
  onChanged,
  onError,
}: {
  handoffs: api.Handoff[]
  onChanged: () => void
  onError: (err: unknown) => void
}) {
  const [busyId, setBusyId] = useState<string | null>(null)
  if (!handoffs.length) return null

  const run = async (id: string, fn: () => Promise<unknown>, refresh = true) => {
    setBusyId(id)
    try {
      await fn()
      if (refresh) onChanged()
    } catch (e) {
      onError(e)
    } finally {
      setBusyId(null)
    }
  }

  return (
    <div className="handoff-stack" role="region" aria-label={t.handoff.region}>
      {handoffs.map((h) => {
        const host = hostOf(h.url)
        const busy = busyId === h.profileId
        return (
          <div className="handoff-bar" key={h.profileId} role="status" aria-live="polite">
            <span className="handoff-icon" aria-hidden="true">
              <Icon name="alert" />
            </span>
            <div className="handoff-copy">
              <div className="handoff-title">
                <strong>{t.handoff.title(h.profileName)}</strong>
                {host && <span className="handoff-host">{host}</span>}
              </div>
              <div className="handoff-reason">{h.reason}</div>
            </div>
            <div className="handoff-actions">
              <button
                type="button"
                className="btn sm"
                disabled={busy}
                onClick={() => run(h.profileId, () => Api.FocusProfile(h.profileId), false)}
              >
                {t.handoff.focus}
              </button>
              <button
                type="button"
                className="btn primary sm"
                disabled={busy}
                onClick={() => run(h.profileId, () => Api.CompleteHandoff(h.profileId))}
              >
                {t.handoff.done}
              </button>
              <button
                type="button"
                className="iconbtn sm"
                disabled={busy}
                aria-label={t.handoff.cancel}
                title={t.handoff.cancel}
                onClick={() => run(h.profileId, () => Api.CancelHandoff(h.profileId))}
              >
                <Icon name="x" />
              </button>
            </div>
          </div>
        )
      })}
    </div>
  )
}
