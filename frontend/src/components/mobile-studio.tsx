// SPDX-License-Identifier: AGPL-3.0-or-later
import { useEffect, useRef, useState } from 'react'
import { Api, type service } from '../api'
import { t } from '../i18n'
import { Dialog } from './dialog'

type Props = {
  rows: service.MobileRow[]
  onView: (row: service.MobileRow) => void
  onClose: () => void
}

export function MobileStudio({ rows, onView, onClose }: Props) {
  const grid = useRef<HTMLDivElement>(null)
  const [frames, setFrames] = useState<Map<string, string>>(new Map())
  const ids = JSON.stringify(rows.map(row => row.id))

  useEffect(() => {
    const cards = grid.current!.querySelectorAll<HTMLButtonElement>('button')
    const visible = new Set<Element>()
    const hashes = new Map<string, string>()
    const observer = typeof IntersectionObserver !== 'undefined' && new IntersectionObserver(entries => {
      for (const entry of entries) {
        if (entry.isIntersecting) visible.add(entry.target)
        else visible.delete(entry.target)
      }
    })
    cards.forEach(card => observer ? observer.observe(card) : visible.add(card))
    let stopped = false
    let timer = 0
    setFrames(new Map())
    const refresh = async () => {
      const queue = Array.from(cards).filter(card => visible.has(card))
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
              setFrames(prev => new Map(prev).set(id, src))
            }
          } catch {
            hashes.delete(id)
            if (!stopped) setFrames(prev => new Map(prev).set(id, ''))
          }
        }
      }
      await Promise.all([worker(), worker()])
      if (!stopped) timer = window.setTimeout(refresh, 1200)
    }
    timer = window.setTimeout(refresh, 100)
    return () => {
      stopped = true
      window.clearTimeout(timer)
      if (observer) observer.disconnect()
    }
  }, [ids])

  return (
    <Dialog icon="mobile" title={`Mobile Studio · ${rows.length}`} className="mobile-studio" onClose={onClose}
      footer={<button type="button" className="btn primary sm" onClick={onClose}>{t.common.close}</button>}>
      <div className="studio-grid" ref={grid}>
        {rows.map(row => {
          const src = frames.get(row.id)
          return (
            <button key={row.id} type="button" data-id={row.id} onClick={() => onView(row)}
              aria-label={`${t.mobile.viewInApp}: ${row.name}`} title={row.name}>
              <span className="studio-screen">{src ? <img src={src} alt="" /> :
                src === '' ? t.mobile.previewUnavailable : t.mobile.previewLoading}</span>
              <span className="studio-label"><small>#{row.serial}</small> {row.name}</span>
            </button>
          )
        })}
      </div>
    </Dialog>
  )
}
