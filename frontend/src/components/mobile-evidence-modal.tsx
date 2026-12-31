// SPDX-License-Identifier: AGPL-3.0-or-later
import { useEffect, useMemo, useState } from 'react'
import { Api } from '../api'
import type { EvidenceItem, EvidenceRun } from '../api-methods'
import { t } from '../i18n'
import { errorText } from '../lib/format'
import { Dialog } from './dialog'

type Props = {
  onClose: () => void
}

function sortItemsFailedFirst(items: EvidenceItem[]): EvidenceItem[] {
  return [...items].sort((a, b) => {
    const af = a.status === 'failed' || a.status === 'blocked' ? 0 : 1
    const bf = b.status === 'failed' || b.status === 'blocked' ? 0 : 1
    return af - bf
  })
}

export function MobileEvidenceModal({ onClose }: Props) {
  const [runs, setRuns] = useState<EvidenceRun[]>([])
  const [runIdx, setRunIdx] = useState(0)
  const [itemIdx, setItemIdx] = useState(0)
  const [err, setErr] = useState('')

  useEffect(() => {
    let alive = true
    Api.ListMobileEvidence?.()
      .then((list) => {
        if (alive) setRuns(list ?? [])
      })
      .catch((e) => {
        if (alive) setErr(errorText(e))
      })
    return () => { alive = false }
  }, [])

  const currentRun = runs[runIdx]
  const sortedItems = useMemo(
    () => (currentRun ? sortItemsFailedFirst(currentRun.items) : []),
    [currentRun],
  )
  const currentItem = sortedItems[itemIdx]

  useEffect(() => {
    setItemIdx(0)
  }, [runIdx])

  useEffect(() => {
    if (sortedItems.length <= 1) return
    const onKey = (e: KeyboardEvent) => {
      if (e.key === 'ArrowLeft') {
        e.preventDefault()
        setItemIdx((i) => (i - 1 + sortedItems.length) % sortedItems.length)
      } else if (e.key === 'ArrowRight') {
        e.preventDefault()
        setItemIdx((i) => (i + 1) % sortedItems.length)
      }
    }
    window.addEventListener('keydown', onKey)
    return () => window.removeEventListener('keydown', onKey)
  }, [sortedItems.length])

  return (
    <Dialog
      icon="mobile"
      title={t.mobile.evidenceTitle}
      className="mobile-evidence"
      onClose={onClose}
      footer={
        <button type="button" className="btn primary sm" onClick={onClose}>
          {t.common.close}
        </button>
      }
    >
      {err !== '' && <div className="banner danger" role="alert">{err}</div>}
      {runs.length === 0 ? (
        <p className="hint">{t.mobile.evidenceEmpty}</p>
      ) : (
        <div className="evidence-layout">
          <aside className="evidence-runs">
            {runs.map((r, i) => {
              const failed = r.items.filter((x) => x.status !== 'ok').length
              return (
                <button
                  key={r.id}
                  type="button"
                  className={`evidence-run-btn${i === runIdx ? ' active' : ''}`}
                  onClick={() => setRunIdx(i)}
                >
                  <span className="evidence-run-name">{r.name}</span>
                  <span className={`pill sm ${failed > 0 ? 'danger' : 'ok'}`}>
                    {failed > 0 ? `${failed}/${r.items.length} err` : `${r.items.length} ok`}
                  </span>
                </button>
              )
            })}
          </aside>

          <section className="evidence-detail">
            {currentRun && (
              <>
                <div className="evidence-chips">
                  {sortedItems.map((it, i) => (
                    <button
                      key={`${it.deviceId}-${i}`}
                      type="button"
                      className={`btn xs${i === itemIdx ? ' primary' : ''}`}
                      onClick={() => setItemIdx(i)}
                    >
                      {it.deviceName} · {it.status}
                    </button>
                  ))}
                </div>

                {currentItem && (
                  <div className="evidence-body">
                    <div className="evidence-meta">
                      <strong>{currentItem.deviceName}</strong>
                      <span className={`pill sm ${currentItem.status === 'ok' ? 'ok' : 'danger'}`}>
                        {currentItem.errorCode || currentItem.status}
                      </span>
                      <span className="faint">
                        {currentItem.stepsRun} steps · {currentItem.elapsedMs} ms
                      </span>
                    </div>
                    {currentItem.error && (
                      <div className="banner danger">{currentItem.error}</div>
                    )}
                    <div className="evidence-split">
                      <div className="evidence-shot">
                        {currentItem.screenshot ? (
                          <img src={currentItem.screenshot} alt={currentItem.deviceName} />
                        ) : (
                          <p className="hint">{t.mobile.evidenceNoScreenshot}</p>
                        )}
                      </div>
                      <pre className="evidence-log">
                        {currentItem.logcat || t.mobile.evidenceNoLogcat}
                      </pre>
                    </div>
                  </div>
                )}
              </>
            )}
          </section>
        </div>
      )}
    </Dialog>
  )
}
