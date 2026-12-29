// SPDX-License-Identifier: AGPL-3.0-or-later
import type { ReactNode } from 'react'

export function PageHead({ title, badge, sub, narrow, wide, children }: { title: string; badge?: string; sub?: string; narrow?: boolean; wide?: boolean; children?: ReactNode }) {
  return (
    <header className={`pagehead drag${narrow ? ' narrow' : ''}${wide ? ' wide' : ''}`} data-tauri-drag-region="deep">
      <h1>{title}</h1>
      {badge && <span className="chip warn">{badge}</span>}
      {sub && <span className="sub" title={sub}>{sub}</span>}
      <span className="spacer" />
      {children}
    </header>
  )
}
