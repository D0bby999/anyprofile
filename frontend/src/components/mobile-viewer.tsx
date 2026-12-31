// SPDX-License-Identifier: AGPL-3.0-or-later
import { useCallback, useEffect, useRef, useState, type PointerEvent, type WheelEvent } from 'react'
import { Api, copyText, onMobileRealtime, service } from '../api'
import type { AgentPresenceInfo, CompactUiNode, MobileUiSnapshotDoc } from '../api-methods'
import { t } from '../i18n'
import { errorText } from '../lib/format'
import { Dialog } from './dialog'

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
  row: service.MobileRow
  onClose: () => void
  onOpenGps?: () => void
}

function hitTestNode(nodes: CompactUiNode[], x: number, y: number): CompactUiNode | null {
  let best: CompactUiNode | null = null
  let bestArea = Number.POSITIVE_INFINITY
  for (const n of nodes) {
    const [bx, by, bw, bh] = n.bounds
    if (x >= bx && x <= bx + bw && y >= by && y <= by + bh) {
      const area = bw * bh
      if (area > 0 && area < bestArea) {
        best = n
        bestArea = area
      }
    }
  }
  return best
}

function selectorForNode(node: CompactUiNode): Record<string, unknown> {
  if (node.id) return { id: node.id }
  if (node.label) return { text: node.label, role: node.role }
  return { ref: node.ref }
}

export function MobileViewer({ row, onClose, onOpenGps }: Props) {
  const [src, setSrc] = useState('')
  const [aspect, setAspect] = useState((row.screenW || 780) / (row.screenH || 1688))
  const [nativeSize, setNativeSize] = useState<[number, number]>([row.screenW || 780, row.screenH || 1688])
  const [err, setErr] = useState('')
  const [status, setStatus] = useState('')
  const [held, setHeld] = useState(false)
  const [agent, setAgent] = useState<AgentPresenceInfo | null>(null)
  const [ghost, setGhost] = useState<GhostGesture | null>(null)
  const [inspectOn, setInspectOn] = useState(false)
  const [inspectDoc, setInspectDoc] = useState<MobileUiSnapshotDoc | null>(null)
  const [selectedNode, setSelectedNode] = useState<CompactUiNode | null>(null)
  const alive = useRef(true)
  const timer = useRef(0)
  const ghostSeq = useRef(0)
  const downPt = useRef<{ x: number; y: number; ts: number } | null>(null)

  const refresh = useCallback(async () => {
    try {
      const b64 = await Api.MobilePreviewFrame(row.id)
      if (alive.current) {
        if (!b64) {
          setSrc('')
          setErr(t.mobile.previewUnavailable)
          return
        }
        setSrc(b64.startsWith('data:image/') ? b64 : `data:image/jpeg;base64,${b64}`)
        setErr('')
      }
    } catch (e) {
      if (alive.current) setErr(errorText(e))
    }
  }, [row.id])

  useEffect(() => {
    alive.current = true
    const tick = async () => {
      await refresh()
      if (alive.current) timer.current = window.setTimeout(tick, 250)
    }
    tick()
    return () => {
      alive.current = false
      window.clearTimeout(timer.current)
    }
  }, [refresh])

  useEffect(() => {
    let active = true
    Api.MobilePresenceState?.()
      .then((snap) => {
        if (!active || !snap) return
        setHeld((snap.manualHeld ?? []).includes(row.id))
        setAgent(snap.agents?.[row.id] ?? null)
      })
      .catch(() => {})

    const off = onMobileRealtime((ev) => {
      if (!active || !ev || ev.deviceId !== row.id) return
      if (ev.kind === 'manual_control') {
        setHeld(Boolean(ev.payload?.held))
      } else if (ev.kind === 'agent_presence') {
        const p = ev.payload as AgentPresenceInfo | null
        setAgent(p && p.tool ? p : null)
      } else if (ev.kind === 'agent_blocked') {
        const tool = String(ev.payload?.tool ?? ev.payload?.op ?? 'agent')
        setStatus(t.mobile.studioAgentBlocked(tool))
      } else if (ev.kind === 'agent_gesture') {
        const g = ev.payload?.gesture as Record<string, unknown> | undefined
        if (!g) return
        const seq = ++ghostSeq.current
        setGhost({
          id: seq,
          kind: g.kind === 'swipe' ? 'swipe' : 'tap',
          actor: String(ev.payload?.actor ?? 'AI'),
          x: typeof g.x === 'number' ? g.x : undefined,
          y: typeof g.y === 'number' ? g.y : undefined,
          x1: typeof g.x1 === 'number' ? g.x1 : undefined,
          y1: typeof g.y1 === 'number' ? g.y1 : undefined,
          x2: typeof g.x2 === 'number' ? g.x2 : undefined,
          y2: typeof g.y2 === 'number' ? g.y2 : undefined,
        })
        window.setTimeout(() => {
          setGhost((prev) => (prev?.id === seq ? null : prev))
        }, 1100)
      }
    })
    return () => {
      active = false
      off()
    }
  }, [row.id])

  const loadInspector = useCallback(async () => {
    setErr('')
    try {
      const doc = await Api.InspectMobileUI?.(row.id)
      if (doc) {
        setInspectDoc(doc)
        setSelectedNode(null)
      }
    } catch (e) {
      setErr(errorText(e))
    }
  }, [row.id])

  const toggleInspect = useCallback(() => {
    setInspectOn((prev) => {
      const next = !prev
      if (next) {
        void loadInspector()
      } else {
        setSelectedNode(null)
      }
      return next
    })
  }, [loadInspector])

  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (e.target instanceof HTMLInputElement || e.target instanceof HTMLTextAreaElement) return
      if (e.key === 'i' || e.key === 'I') {
        e.preventDefault()
        toggleInspect()
      }
    }
    window.addEventListener('keydown', onKey)
    return () => window.removeEventListener('keydown', onKey)
  }, [toggleInspect])

  const toggleTakeOver = async () => {
    const next = !held
    setHeld(next)
    try {
      await Api.SetMobileManualControl?.(row.id, next)
    } catch (e) {
      setHeld(!next)
      setErr(errorText(e))
    }
  }

  const screenPt = (e: PointerEvent<HTMLImageElement>) => {
    const r = e.currentTarget.getBoundingClientRect()
    const { naturalWidth: w, naturalHeight: h } = e.currentTarget
    return {
      x: Math.round(((e.clientX - r.left) / r.width) * w),
      y: Math.round(((e.clientY - r.top) / r.height) * h),
    }
  }

  const onPointerDown = (e: PointerEvent<HTMLImageElement>) => {
    const pt = screenPt(e)
    if (inspectOn && inspectDoc) {
      const scaleX = inspectDoc.screenWidth > 0 ? inspectDoc.screenWidth / (e.currentTarget.naturalWidth || inspectDoc.screenWidth) : 1
      const scaleY = inspectDoc.screenHeight > 0 ? inspectDoc.screenHeight / (e.currentTarget.naturalHeight || inspectDoc.screenHeight) : 1
      const hit = hitTestNode(inspectDoc.nodes, Math.round(pt.x * scaleX), Math.round(pt.y * scaleY))
      setSelectedNode(hit)
      return
    }
    downPt.current = { ...pt, ts: Date.now() }
  }

  const onPointerUp = (e: PointerEvent<HTMLImageElement>) => {
    if (inspectOn) return
    const start = downPt.current
    downPt.current = null
    if (!start) return
    const end = screenPt(e)
    const dist = Math.hypot(end.x - start.x, end.y - start.y)
    if (dist > 18) {
      const ms = Math.min(Math.max(Date.now() - start.ts, 120), 600)
      Api.SwipeMobileDevice(row.id, start.x, start.y, end.x, end.y, ms).catch((e2) => setErr(errorText(e2)))
    } else {
      Api.TapMobileDevice(row.id, end.x, end.y).catch((e2) => setErr(errorText(e2)))
    }
  }

  const onWheel = (e: WheelEvent<HTMLImageElement>) => {
    if (inspectOn) return
    const { naturalWidth: w, naturalHeight: h } = e.currentTarget
    const cx = Math.round(w / 2)
    const dir = e.deltaY > 0 ? 1 : -1
    const y1 = Math.round(h * (dir > 0 ? 0.72 : 0.28))
    const y2 = Math.round(h * (dir > 0 ? 0.28 : 0.72))
    Api.SwipeMobileDevice(row.id, cx, y1, cx, y2, 220).catch((e2) => setErr(errorText(e2)))
  }

  const key = (k: string) => Api.PressMobileKey(row.id, k).catch((e) => setErr(errorText(e)))

  const runTool = async (fn: () => Promise<string | void>) => {
    setErr('')
    try {
      const msg = await fn()
      if (msg) setStatus(msg)
    } catch (e) {
      setErr(errorText(e))
    }
  }

  const copySelectedSelector = async () => {
    if (!selectedNode) return
    const sel = selectorForNode(selectedNode)
    await copyText(JSON.stringify(sel))
    setStatus(t.mobile.inspectCopied)
  }

  const addSelectedToMacro = async () => {
    if (!selectedNode) return
    const sel = selectorForNode(selectedNode)
    await runTool(async () => {
      const script = await Api.AppendMobileMacroStep?.('Inspector Macro', {
        kind: 'tap',
        delayMs: 300,
        selector: sel,
      })
      if (script) return t.mobile.inspectAddedStep(script.name, (script.steps ?? []).length)
    })
  }

  const [viewW, viewH] = inspectDoc && inspectDoc.screenWidth > 0
    ? [inspectDoc.screenWidth, inspectDoc.screenHeight]
    : nativeSize

  return (
    <Dialog
      title={row.name}
      icon="mobile"
      onClose={onClose}
      className={aspect > 1 ? 'mobileviewer landscape' : 'mobileviewer'}
      footer={
        <>
          <button type="button" className="btn sm" onClick={() => key('back')}>{t.mobile.back}</button>
          <button type="button" className="btn sm" onClick={() => key('home')}>{t.mobile.home}</button>
          <button type="button" className="btn sm" onClick={() => key('recents')}>{t.mobile.recents}</button>
          <button type="button" className="btn primary sm" onClick={onClose}>{t.common.close}</button>
        </>
      }
    >
      <div className="viewer-presence-bar">
        <span className="row" style={{ gap: 6, alignItems: 'center' }}>
          {held ? (
            <span className="pill sm warn">{t.mobile.studioHeldByHuman}</span>
          ) : agent ? (
            <span className="pill sm ok">{t.mobile.studioAgentLive(agent.actor, agent.tool)}</span>
          ) : (
            <span className="faint">#{row.serial} · {row.name}</span>
          )}
        </span>
        <button type="button" className={`btn xs${held ? ' primary' : ''}`} onClick={toggleTakeOver}>
          {held ? t.mobile.studioHandBack : t.mobile.studioTakeOver}
        </button>
      </div>

      {err !== '' && <div className="banner danger" role="alert">{err}</div>}
      {status !== '' && <div className="banner" role="status">{status}</div>}

      <div className="mobileviewer-stage">
        <div
          className="mobileviewer-bezel"
          style={{
            aspectRatio: aspect,
            width: `min(calc(min(${inspectOn ? '52vh, 460px' : '58vh, 540px'}) * ${aspect}), 100% - 178px)`,
          }}
        >
          {aspect <= 1 && <div className="mobileviewer-notch" aria-hidden="true" />}
          {src !== '' ? (
            <>
              <img
                className="mobileviewer-image"
                src={src}
                onLoad={({ currentTarget: img }) => {
                  if (img.naturalHeight) {
                    setNativeSize([img.naturalWidth, img.naturalHeight])
                    if (img.naturalWidth / img.naturalHeight !== aspect) {
                      downPt.current = null
                      setAspect(img.naturalWidth / img.naturalHeight)
                    }
                  }
                }}
                alt={row.name}
                draggable={false}
                onPointerDown={onPointerDown}
                onPointerUp={onPointerUp}
                onWheel={onWheel}
              />
              {ghost && (
                <svg className="ghost-overlay" viewBox={`0 0 ${nativeSize[0]} ${nativeSize[1]}`} preserveAspectRatio="xMidYMid meet" aria-hidden="true">
                  {ghost.kind === 'swipe' && ghost.x1 != null && ghost.y1 != null && ghost.x2 != null && ghost.y2 != null ? (
                    <>
                      <line x1={ghost.x1} y1={ghost.y1} x2={ghost.x2} y2={ghost.y2} className="ghost-trail" />
                      <circle cx={ghost.x2} cy={ghost.y2} r={Math.max(14, nativeSize[0] * 0.028)} className="ghost-ring" />
                    </>
                  ) : ghost.x != null && ghost.y != null ? (
                    <circle cx={ghost.x} cy={ghost.y} r={Math.max(18, nativeSize[0] * 0.032)} className="ghost-ring" />
                  ) : null}
                </svg>
              )}
              {inspectOn && inspectDoc && (
                <svg className="inspector-overlay" viewBox={`0 0 ${viewW} ${viewH}`} preserveAspectRatio="xMidYMid meet" aria-hidden="true">
                  {inspectDoc.nodes.map((n) => (
                    <rect
                      key={n.ref}
                      x={n.bounds[0]}
                      y={n.bounds[1]}
                      width={n.bounds[2]}
                      height={n.bounds[3]}
                      className={`inspector-box${selectedNode?.ref === n.ref ? ' selected' : ''}`}
                    />
                  ))}
                </svg>
              )}
            </>
          ) : (
            <p className="hint">{t.mobile.previewLoading}</p>
          )}
        </div>
        <aside className="mobileviewer-sidebar" aria-label="Phone controls">
          <button type="button" className={`btn sm${inspectOn ? ' primary' : ''}`} title={t.mobile.inspectHint} onClick={toggleInspect}>
            {inspectOn ? t.mobile.inspectExit : t.mobile.inspectUi}
          </button>
          <button type="button" className="btn sm" title={t.mobile.volUp} onClick={() => key('volume_up')}>{t.mobile.volUp}</button>
          <button type="button" className="btn sm" title={t.mobile.volDown} onClick={() => key('volume_down')}>{t.mobile.volDown}</button>
          <button type="button" className="btn sm" title={t.mobile.rotate} onClick={() => runTool(() => Api.RotateMobileDevice(row.id))}>{t.mobile.rotate}</button>
          <button type="button" className="btn sm" title={t.mobile.screenshot} onClick={() => runTool(async () => t.mobile.screenshotSaved(await Api.ScreenshotMobileDevice(row.id)))}>{t.mobile.screenshot}</button>
          <button type="button" className="btn sm" title={t.mobile.pushMedia} onClick={() => runTool(async () => { const n = await Api.PushMobileMedia(row.id); if (n > 0) return t.mobile.mediaPushed(n) })}>{t.mobile.pushMedia}</button>
          <button type="button" className="btn sm" title={t.mobile.sharedFolder} onClick={() => runTool(async () => { await Api.OpenMobileSharedFolder(row.id) })}>{t.mobile.sharedFolder}</button>
          {onOpenGps && <button type="button" className="btn sm" title={t.mobile.gps} onClick={onOpenGps}>{t.mobile.gps}</button>}
        </aside>
      </div>

      {inspectOn && (
        <div className="inspector-panel">
          {selectedNode ? (
            <>
              <div className="row" style={{ justifyContent: 'space-between', alignItems: 'center', gap: 8, flexWrap: 'wrap' }}>
                <span>
                  <strong>{selectedNode.ref}</strong> · <code>{selectedNode.role}</code>
                  {selectedNode.id && <> · <code>{selectedNode.id}</code></>}
                  {selectedNode.label && <> · "{selectedNode.label}"</>}
                </span>
                <span className="row" style={{ gap: 6 }}>
                  <button type="button" className="btn xs" onClick={copySelectedSelector}>{t.mobile.inspectCopySelector}</button>
                  <button type="button" className="btn xs primary" onClick={addSelectedToMacro}>{t.mobile.inspectAddStep}</button>
                </span>
              </div>
              {selectedNode.secure && <p className="hint">{t.mobile.inspectSecure}</p>}
              {selectedNode.clipped && <p className="hint">{t.mobile.inspectClipped}</p>}
            </>
          ) : (
            <p className="hint">{t.mobile.inspectHint}</p>
          )}
        </div>
      )}

      {!inspectOn && <p className="hint">{t.mobile.previewHint}</p>}
    </Dialog>
  )
}
