// SPDX-License-Identifier: AGPL-3.0-or-later
import { useState } from 'react'
import { Api, type service } from '../api'
import type { BatchInstallItem } from '../api-methods'
import { t } from '../i18n'
import { errorText } from '../lib/format'
import { Dialog } from './dialog'

type Props = {
  rows: service.MobileRow[]
  onClose: () => void
}

export function MobileGroupInstallDialog({ rows, onClose }: Props) {
  const [selected, setSelected] = useState<Set<string>>(() => new Set(rows.map((r) => r.id)))
  const [busy, setBusy] = useState(false)
  const [results, setResults] = useState<BatchInstallItem[]>([])
  const [err, setErr] = useState('')

  const toggle = (id: string) => {
    setSelected((prev) => {
      const next = new Set(prev)
      if (next.has(id)) next.delete(id)
      else next.add(id)
      return next
    })
  }

  const pickFirst = (n: number) => {
    setSelected(new Set(rows.slice(0, n).map((r) => r.id)))
  }

  const runInstall = async () => {
    const ids = rows.filter((r) => selected.has(r.id)).map((r) => r.id)
    if (ids.length === 0) return
    setBusy(true)
    setErr('')
    try {
      const res = await Api.InstallAPKBatch(ids, '')
      setResults(res ?? [])
    } catch (e) {
      setErr(errorText(e))
    } finally {
      setBusy(false)
    }
  }

  const statusLabel = (st: string) => {
    if (st === 'installed') return t.mobile.groupInstallInstalled
    if (st === 'unchanged') return t.mobile.groupInstallUnchanged
    return t.mobile.groupInstallFailed
  }

  return (
    <Dialog
      icon="mobile"
      title={t.mobile.groupInstallTitle}
      className="mobile-group-install"
      onClose={onClose}
      footer={
        <>
          <button type="button" className="btn sm" onClick={onClose}>{t.common.close}</button>
          <button
            type="button"
            className="btn primary sm"
            disabled={busy || selected.size === 0}
            onClick={runInstall}
          >
            {busy ? `${t.common.loading}` : `${t.mobile.groupInstallPick} (${selected.size})`}
          </button>
        </>
      }
    >
      <p className="hint">{t.mobile.groupInstallHint}</p>
      <div className="row" style={{ gap: 6, flexWrap: 'wrap' }}>
        <button type="button" className="btn xs" onClick={() => setSelected(new Set(rows.map((r) => r.id)))}>
          {t.mobile.groupInstallAll}
        </button>
        {rows.length > 3 && (
          <button type="button" className="btn xs" onClick={() => pickFirst(3)}>
            {t.mobile.groupInstallFirst(3)}
          </button>
        )}
        {rows.length > 5 && (
          <button type="button" className="btn xs" onClick={() => pickFirst(5)}>
            {t.mobile.groupInstallFirst(5)}
          </button>
        )}
      </div>

      <div className="batch-install-list">
        {rows.map((row) => {
          const item = results.find((r) => r.deviceId === row.id)
          return (
            <label key={row.id} className="batch-install-row">
              <span className="row" style={{ gap: 8, alignItems: 'center' }}>
                <input
                  type="checkbox"
                  checked={selected.has(row.id)}
                  disabled={busy}
                  onChange={() => toggle(row.id)}
                />
                <span><small className="faint">#{row.serial}</small> {row.name}</span>
              </span>
              {item && (
                <span className={`pill sm ${item.status === 'failed' ? 'danger' : item.status === 'installed' ? 'ok' : ''}`} title={item.error || undefined}>
                  {statusLabel(item.status)}
                </span>
              )}
            </label>
          )
        })}
      </div>

      {results.some((r) => r.error) && (
        <div className="banner danger" role="alert">
          {results.filter((r) => r.error).map((r) => `${r.deviceName}: ${r.error}`).join(' | ')}
        </div>
      )}
      {err !== '' && <div className="banner danger" role="alert">{err}</div>}
    </Dialog>
  )
}
