// SPDX-License-Identifier: AGPL-3.0-or-later
import { useEffect, useRef, useState } from 'react'
import { Api, onMobileRealtime, type service } from '../api'
import type { AgentPresenceInfo } from '../api-methods'
import { t } from '../i18n'
import { Dialog } from './dialog'
import { MobileEvidenceModal } from './mobile-evidence-modal'
import { MobileGroupInstallDialog } from './mobile-group-install-dialog'

type LayoutMode = 'grid' | 'compact' | 'focus'

type GhostGesture = {
  id: number
  kind: 'tap' | 'swipe'
  actor: string
  x?: number
  y?: number
  x1?: number
  y1?: number
  x2?: number
  y2?: number
}

type Props = {
  rows: service.MobileRow[]
  onView: (row: service.MobileRow) => void
  onClose: () => void
}

export function MobileStudio({ rows, onView, onClose }: Props) {
  const grid = useRef<HTMLDivElement>(null)
  const [frames, setFrames] = useState<Map<string, string>>(new Map())
  const [layout, setLayout] = useState<LayoutMode>('grid')
  const [focusId, setFocusId] = useState<string>(() => rows[0]?.id ?? '')
  const [manualHeld, setManualHeld] = useState<Set<string>>(new Set())
  const [agents, setAgents] = useState<Record<string, AgentPresenceInfo>>({})
  const [ghosts, setGhosts] = useState<Record<string, GhostGesture>>({})
  const [showGroupInstall, setShowGroupInstall] = useState(false)
  const [showEvidence, setShowEvidence] = useState(false)
  const ghostSeq = useRef(0)
  const focusRef = useRef(focusId)
  const layoutRef = useRef(layout)
  focusRef.current = focusId
  layoutRef.current = layout
  const ids = JSON.stringify(rows.map((row) => row.id))

  useEffect(() => {
    if (rows.length > 0 && !rows.some((r) => r.id === focusId)) {
      setFocusId(rows[0].id)
    }
  }, [ids, focusId, rows])

  useEffect(() => {
    let alive = true
    Api.MobilePresenceState?.()
      .then((snap) => {
        if (!alive || !snap) return
        setManualHeld(new Set(snap.manualHeld ?? []))
        setAgents(snap.agents ?? {})
      })
      .catch(() => {})

    const off = onMobileRealtime((ev) => {
      if (!alive || !ev) return
      if (ev.kind === 'manual_control' && ev.deviceId) {
        const held = Boolean(ev.payload?.held)
        setManualHeld((prev) => {
          const next = new Set(prev)
          if (held) next.add(ev.deviceId)
          else next.delete(ev.deviceId)
          return next
        })
      } else if (ev.kind === 'agent_presence' && ev.deviceId) {
        const p = ev.payload as AgentPresenceInfo | null
        setAgents((prev) => {
          const next = { ...prev }
          if (p && p.tool) next[ev.deviceId] = p
          else delete next[ev.deviceId]
          return next
        })
      } else if (ev.kind === 'agent_gesture' && ev.deviceId) {
        const g = ev.payload?.gesture as Record<string, unknown> | undefined
        const actor = String(ev.payload?.actor ?? 'AI')
        if (!g) return
        const seq = ++ghostSeq.current
        const entry: GhostGesture = {
          id: seq,
          kind: g.kind === 'swipe' ? 'swipe' : 'tap',
          actor,
          x: typeof g.x === 'number' ? g.x : undefined,
          y: typeof g.y === 'number' ? g.y : undefined,
          x1: typeof g.x1 === 'number' ? g.x1 : undefined,
          y1: typeof g.y1 === 'number' ? g.y1 : undefined,
          x2: typeof g.x2 === 'number' ? g.x2 : undefined,
          y2: typeof g.y2 === 'number' ? g.y2 : undefined,
        }
        setGhosts((prev) => ({ ...prev, [ev.deviceId]: entry }))
        window.setTimeout(() => {
          setGhosts((prev) => (prev[ev.deviceId]?.id === seq ? (({ [ev.deviceId]: _, ...rest }) => rest)(prev) : prev))
        }, 1100)
      }
    })
    return () => {
      alive = false
      off()
    }
  }, [])

  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (e.target instanceof HTMLInputElement || e.target instanceof HTMLTextAreaElement || e.target instanceof HTMLSelectElement) return
      if (e.key === 'f' || e.key === 'F') {
        setLayout((m) => (m === 'focus' ? 'grid' : 'focus'))
      } else if (e.key >= '1' && e.key <= '9') {
        const idx = Number(e.key) - 1
        if (rows[idx]) setFocusId(rows[idx].id)
      }
    }
    window.addEventListener('keydown', onKey)
    return () => window.removeEventListener('keydown', onKey)
  }, [rows])

  useEffect(() => {
    const root = grid.current
    if (!root) return
    const cards = root.querySelectorAll<HTMLElement>('[data-studio-card]')
    const visible = new Set<Element>()
    const hashes = new Map<string, string>()
    const observer = typeof IntersectionObserver !== 'undefined' && new IntersectionObserver((entries) => {
      for (const entry of entries) {
        if (entry.isIntersecting) visible.add(entry.target)
        else visible.delete(entry.target)
      }
    })
    cards.forEach((card) => (observer ? observer.observe(card) : visible.add(card)))
    let stopped = false
    let timer = 0
    let cycle = 0
    setFrames(new Map())
    const refresh = async () => {
      cycle += 1
      const inFocus = layoutRef.current === 'focus'
      const curFocus = focusRef.current
      const queue = Array.from(cards).filter((card) => {
        if (!visible.has(card)) return false
        if (inFocus && card.dataset.id !== curFocus && cycle % 2 === 0) return false
        return true
      })
      // Selected-first priority so the focused device always refreshes first.
      queue.sort((a, b) => (a.dataset.id === curFocus ? -1 : b.dataset.id === curFocus ? 1 : 0))
      const worker = async () => {
        while (!stopped && !document.hidden && queue.length) {
          const card = queue.shift()!
          if (!visible.has(card)) continue
          const id = card.dataset.id!
          try {
            const [hash, src] = await Api.MobileThumbnail(id, hashes.get(id) ?? '')
            if (stopped) return
            if (src) {
              hashes.set(id, hash)
              setFrames((prev) => new Map(prev).set(id, src))
            }
          } catch {
            hashes.delete(id)
            if (!stopped) setFrames((prev) => new Map(prev).set(id, ''))
          }
        }
      }
      await Promise.all([worker(), worker()])
      if (!stopped) timer = window.setTimeout(refresh, inFocus ? 550 : 1200)
    }
    timer = window.setTimeout(refresh, 100)
    return () => {
      stopped = true
      window.clearTimeout(timer)
      if (observer) observer.disconnect()
    }
  }, [ids])

  const toggleTakeOver = async (id: string) => {
    const next = !manualHeld.has(id)
    setManualHeld((prev) => {
      const s = new Set(prev)
      if (next) s.add(id)
      else s.delete(id)
      return s
    })
    try {
      await Api.SetMobileManualControl?.(id, next)
    } catch {
      // Revert on failure
      setManualHeld((prev) => {
        const s = new Set(prev)
        if (next) s.delete(id)
        else s.add(id)
        return s
      })
    }
  }

  const renderGhost = (row: service.MobileRow) => {
    const g = ghosts[row.id]
    if (!g) return null
    const w = row.screenW || 780
    const h = row.screenH || 1688
    if (g.kind === 'swipe' && g.x1 != null && g.y1 != null && g.x2 != null && g.y2 != null) {
      return (
        <svg className="ghost-overlay" viewBox={`0 0 ${w} ${h}`} preserveAspectRatio="xMidYMid meet" aria-hidden="true">
          <line x1={g.x1} y1={g.y1} x2={g.x2} y2={g.y2} className="ghost-trail" />
          <circle cx={g.x2} cy={g.y2} r={Math.max(14, w * 0.025)} className="ghost-ring" />
        </svg>
      )
    }
    if (g.x != null && g.y != null) {
      return (
        <svg className="ghost-overlay" viewBox={`0 0 ${w} ${h}`} preserveAspectRatio="xMidYMid meet" aria-hidden="true">
          <circle cx={g.x} cy={g.y} r={Math.max(18, w * 0.032)} className="ghost-ring" />
        </svg>
      )
    }
    return null
  }

  const orderedRows = layout === 'focus'
    ? [...rows].sort((a, b) => (a.id === focusId ? -1 : b.id === focusId ? 1 : 0))
    : rows

  return (
    <>
      <Dialog
        icon="mobile"
        title={`Mobile Studio · ${rows.length}`}
        className="mobile-studio"
        onClose={onClose}
        footer={<button type="button" className="btn primary sm" onClick={onClose}>{t.common.close}</button>}
      >
        <div className="studio-toolbar">
          <div className="studio-modes" role="group" aria-label="Studio layout">
            {(['grid', 'compact', 'focus'] as LayoutMode[]).map((mode) => (
              <button
                key={mode}
                type="button"
                className={`btn xs${layout === mode ? ' primary' : ''}`}
                onClick={() => setLayout(mode)}
              >
                {mode === 'grid' ? t.mobile.studioGrid : mode === 'compact' ? t.mobile.studioCompact : t.mobile.studioFocus}
              </button>
            ))}
          </div>
          <div className="row" style={{ gap: 6 }}>
            <button type="button" className="btn xs" disabled={rows.length === 0} onClick={() => setShowGroupInstall(true)}>
              {t.mobile.studioGroupInstall}
            </button>
            <button type="button" className="btn xs" onClick={() => setShowEvidence(true)}>
              {t.mobile.studioEvidence}
            </button>
          </div>
        </div>

        <div className={`studio-grid ${layout}`} ref={grid}>
          {orderedRows.map((row) => {
            const src = frames.get(row.id)
            const held = manualHeld.has(row.id)
            const agent = agents[row.id]
            const isFocused = layout === 'focus' && row.id === focusId
            return (
              <div
                key={row.id}
                data-studio-card="1"
                data-id={row.id}
                className={`studio-card${isFocused ? ' focused' : ''}${held ? ' held' : ''}${agent ? ' agent-live' : ''}`}
              >
                <button
                  type="button"
                  className="studio-card-main"
                  onClick={() => {
                    if (layout === 'focus' && row.id !== focusId) {
                      setFocusId(row.id)
                    } else {
                      onView(row)
                    }
                  }}
                  aria-label={`${t.mobile.viewInApp}: ${row.name}`}
                  title={row.name}
                >
                  <span className="studio-screen">
                    {src ? <img src={src} alt="" /> : src === '' ? t.mobile.previewUnavailable : t.mobile.previewLoading}
                    {renderGhost(row)}
                  </span>
                  <span className="studio-label">
                    <small>#{row.serial}</small> {row.name}
                  </span>
                </button>
                <div className="studio-card-foot">
                  <span className="studio-presence">
                    {held ? (
                      <span className="pill sm warn">{t.mobile.studioTakeOver}</span>
                    ) : agent ? (
                      <span className="pill sm ok">{t.mobile.studioAgentLive(agent.actor, agent.tool)}</span>
                    ) : (
                      <span className="faint">AI ready</span>
                    )}
                  </span>
                  <button
                    type="button"
                    className={`btn xs${held ? ' primary' : ' ghost'}`}
                    onClick={() => toggleTakeOver(row.id)}
                  >
                    {held ? t.mobile.studioHandBack : t.mobile.studioTakeOver}
                  </button>
                </div>
              </div>
            )
          })}
        </div>
      </Dialog>

      {showGroupInstall && (
        <MobileGroupInstallDialog rows={rows} onClose={() => setShowGroupInstall(false)} />
      )}
      {showEvidence && (
        <MobileEvidenceModal onClose={() => setShowEvidence(false)} />
      )}
    </>
  )
}
