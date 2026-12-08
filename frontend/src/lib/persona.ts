// SPDX-License-Identifier: AGPL-3.0-or-later
import { t } from '../i18n'

export function personaLabel(id: string): string {
  const m = /^macos-(m\d)(-?pro|-?max)?-(\d+)x(\d+)$/.exec(id)
  if (!m) return id
  const tier = m[2] ? ` ${m[2].replace('-', '').replace(/^./, (c) => c.toUpperCase())}` : ''
  return `Mac ${m[1].toUpperCase()}${tier} · ${m[3]}×${m[4]}`
}

export function machineLabel(row: { engine: string; personaId: string; machine: string }): string {
  if (row.engine === 'fury') return personaLabel(row.personaId)
  return row.machine || t.engines.machinePending
}

export const machineKnown = (row: { engine: string; machine: string }) => row.engine === 'fury' || !!row.machine
