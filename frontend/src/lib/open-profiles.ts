// SPDX-License-Identifier: AGPL-3.0-or-later

type Running = { id: string; state: string; mode?: string }

export function nthRunning<T extends Running>(rows: T[], n: number): T | undefined {
  if (!Number.isInteger(n) || n < 1) return undefined
  return rows.filter((r) => r.state === 'running' && r.mode !== 'agent')[n - 1]
}
