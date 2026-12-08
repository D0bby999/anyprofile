// SPDX-License-Identifier: AGPL-3.0-or-later
import { service } from '../api'
import { t } from '../i18n'
import { countryFlag } from '../lib/flags'
import { Icon } from './icons'
import { BuyProxiesButton } from './partner-grid'

type Props = { value: string; onChange: (v: string) => void; proxies: service.ProxyRow[]; allowAuto?: boolean; currentProfile?: string; disabled?: boolean }

export const freeProxies = (proxies: service.ProxyRow[]) => proxies.filter((p) => p.assignable).length

export function ProxySelect({ value, onChange, proxies, allowAuto, currentProfile, disabled }: Props) {
  const free = freeProxies(proxies)
  return (
    <select className="select" disabled={disabled} value={value} onChange={(e) => onChange(e.target.value)} aria-label={t.create.proxy}>
      {allowAuto && <option value="auto" disabled={free === 0}>{free ? t.create.proxyAutoFree(free) : t.create.proxyAutoEmpty}</option>}
      <option value="">{t.create.proxyDirect}</option>
      {proxies.map((p) => {
        const others = p.usedBy.filter((n) => n !== currentProfile)
        const where = [countryFlag(p.country), p.country, p.exitIp].filter(Boolean).join(' ')
        const note = p.rotating ? t.proxies.rotating : p.failedAt ? t.proxies.failed : others.length ? others.join(', ') : ''
        return (
          <option key={p.id} value={p.id} disabled={p.rotating}>
            {p.label}{where ? ` · ${where}` : ''}{note ? ` (${note})` : ''}
          </option>
        )
      })}
    </select>
  )
}

export function RealIpWarning({ text = t.create.realIpWarning }: { text?: string }) {
  return (
    <div className="realip" role="note">
      <Icon name="alert" className="icon sm" /><span className="grow">{text}</span>
      <BuyProxiesButton className="btn sm buy" />
    </div>
  )
}
