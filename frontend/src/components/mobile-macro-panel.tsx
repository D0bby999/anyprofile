// SPDX-License-Identifier: AGPL-3.0-or-later
import { useEffect, useState } from 'react'
import { Api, service } from '../api'
import type { EvidenceRun } from '../api-methods'
import { t } from '../i18n'
import { errorText } from '../lib/format'
import { Dialog } from './dialog'
import { MobileEvidenceModal } from './mobile-evidence-modal'

type MacroScript = { id: string; name: string; createdAt: string; steps?: unknown[] }

type Props = {
  running: service.MobileRow[]
  onClose: () => void
  onToast: (msg: string) => void
}

export function MobileMacroPanel({ running, onClose, onToast }: Props) {
  const [macros, setMacros] = useState<MacroScript[]>([])
  const [recDev, setRecDev] = useState(running[0]?.id ?? '')
  const [selectedTargets, setSelectedTargets] = useState<Set<string>>(() => new Set(running.map((r) => r.id)))
  const [activeRec, setActiveRec] = useState('')
  const [name, setName] = useState('')
  const [loops, setLoops] = useState(1)
  const [speed, setSpeed] = useState(1)
  const [parallelism, setParallelism] = useState(2)
  const [lastRun, setLastRun] = useState<{ macroId: string; run: EvidenceRun } | null>(null)
  const [showEvidence, setShowEvidence] = useState(false)
  const [err, setErr] = useState('')

  const reload = async () => {
    try {
      const [list, rec] = await Promise.all([Api.ListMobileMacros(), Api.MobileMacroRecording()])
      setMacros((list ?? []) as MacroScript[])
      setActiveRec(rec ?? '')
    } catch (e) {
      setErr(errorText(e))
    }
  }

  useEffect(() => { reload() }, [])

  const toggleTarget = (id: string) => {
    setSelectedTargets((prev) => {
      const next = new Set(prev)
      if (next.has(id)) next.delete(id)
      else next.add(id)
      return next
    })
  }

  const startRec = async () => {
    setErr('')
    try {
      await Api.StartMacroRecord(recDev, name)
      setActiveRec(recDev)
    } catch (e) {
      setErr(errorText(e))
    }
  }

  const stopRec = async () => {
    setErr('')
    try {
      const sc = await Api.StopMacroRecord()
      setActiveRec('')
      setName('')
      onToast(t.mobile.macroSaved(sc.name, (sc.steps ?? []).length))
      reload()
    } catch (e) {
      setErr(errorText(e))
    }
  }

  const play = async (id: string, overrideTargets?: string[]) => {
    setErr('')
    const targets = overrideTargets ?? running.filter((r) => selectedTargets.has(r.id)).map((r) => r.id)
    if (targets.length === 0) return
    try {
      const run = (await Api.RunMobileMacro(id, targets, { loops, speed, parallelism } as never)) as unknown as EvidenceRun | undefined
      if (run && Array.isArray(run.items)) {
        setLastRun({ macroId: id, run })
      }
      onToast(t.mobile.macroPlay)
    } catch (e) {
      setErr(errorText(e))
    }
  }

  const remove = async (id: string) => {
    await Api.DeleteMobileMacro(id)
    reload()
  }

  const failedIds = lastRun
    ? lastRun.run.items.filter((i) => i.status !== 'ok').map((i) => i.deviceId)
    : []

  return (
    <>
      <Dialog
        title={t.mobile.macro}
        icon="mobile"
        onClose={onClose}
        footer={
          <>
            <button type="button" className="btn" onClick={() => setShowEvidence(true)}>{t.mobile.studioEvidence}</button>
            <button type="button" className="btn" onClick={() => Api.StopMobileMacro()}>{t.mobile.macroStopPlay}</button>
            <button type="button" className="btn primary" onClick={onClose}>{t.common.close}</button>
          </>
        }
      >
        <div className="row">
          <select className="select grow" value={recDev} disabled={!!activeRec} onChange={(e) => setRecDev(e.target.value)}>
            {running.map((r) => <option key={r.id} value={r.id}>{r.name}</option>)}
          </select>
          <input className="input grow" placeholder={t.mobile.macroName} value={name} disabled={!!activeRec} onChange={(e) => setName(e.target.value)} />
          {activeRec ? (
            <button type="button" className="btn danger" onClick={stopRec}>{t.mobile.macroStopRecord}</button>
          ) : (
            <button type="button" className="btn primary" disabled={!recDev} onClick={startRec}>{t.mobile.macroRecord}</button>
          )}
        </div>
        <div className="row">
          <label className="field grow">
            <span className="label">{t.mobile.macroLoops}</span>
            <input className="input" type="number" min={1} max={100} value={loops} onChange={(e) => setLoops(Number(e.target.value))} />
          </label>
          <label className="field grow">
            <span className="label">{t.mobile.macroSpeed}</span>
            <select className="select" value={speed} onChange={(e) => setSpeed(Number(e.target.value))}>
              <option value={0.5}>0.5×</option>
              <option value={1}>1×</option>
              <option value={1.5}>1.5×</option>
              <option value={2}>2×</option>
            </select>
          </label>
          <label className="field grow">
            <span className="label">{t.mobile.macroParallelism}</span>
            <select className="select" value={parallelism} onChange={(e) => setParallelism(Number(e.target.value))}>
              {[1, 2, 4, 8].map((n) => <option key={n} value={n}>{n}</option>)}
            </select>
          </label>
        </div>

        {running.length > 0 && (
          <div className="macro-targets">
            <span className="label">{t.mobile.macroTargets}</span>
            <div className="macro-target-chips">
              {running.map((r) => (
                <label key={r.id} className="checkrow">
                  <input type="checkbox" checked={selectedTargets.has(r.id)} onChange={() => toggleTarget(r.id)} />
                  <span>{r.name}</span>
                </label>
              ))}
            </div>
          </div>
        )}

        <div className="stack" style={{ gap: 6, marginTop: 8 }}>
          {macros.length === 0 ? (
            <p className="hint">{t.mobile.macroEmpty}</p>
          ) : macros.map((m) => (
            <div key={m.id} className="row" style={{ justifyContent: 'space-between', alignItems: 'center' }}>
              <span><strong>{m.name}</strong> <small className="faint">({(m.steps ?? []).length} steps)</small></span>
              <span className="row" style={{ gap: 6 }}>
                <button type="button" className="btn sm primary" disabled={selectedTargets.size === 0} onClick={() => play(m.id)}>{t.mobile.macroPlay}</button>
                <button type="button" className="btn sm ghost" onClick={() => remove(m.id)}>{t.common.delete}</button>
              </span>
            </div>
          ))}
        </div>

        {lastRun && failedIds.length > 0 && (
          <div className="row" style={{ justifyContent: 'space-between', alignItems: 'center', marginTop: 8 }}>
            <span className="faint">{lastRun.run.name}: {failedIds.length} failed</span>
            <span className="row" style={{ gap: 6 }}>
              <button type="button" className="btn xs" onClick={() => setShowEvidence(true)}>{t.mobile.studioEvidence}</button>
              <button type="button" className="btn xs primary" onClick={() => play(lastRun.macroId, failedIds)}>
                {t.mobile.macroRerunFailed(failedIds.length)}
              </button>
            </span>
          </div>
        )}

        {err && <div className="banner danger" role="alert">{err}</div>}
      </Dialog>

      {showEvidence && <MobileEvidenceModal onClose={() => setShowEvidence(false)} />}
    </>
  )
}
