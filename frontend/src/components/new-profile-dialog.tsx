// SPDX-License-Identifier: AGPL-3.0-or-later
import { useEffect, useState } from 'react'
import { Api, service } from '../api'
import { t } from '../i18n'
import { errorText, nameSeries, parseTags } from '../lib/format'
import { readLastProxy, usableLastProxy, writeLastProxy } from '../lib/last-proxy'
import { guessSite, regionStartUrls, syncStartUrls, type Site } from '../lib/sites'
import { Dialog } from './dialog'
import { freeProxies, ProxySelect, RealIpWarning } from './proxy-select'
import { SitesPicker } from './site-picker'
import { EngineAdvanced } from './engine-advanced'

type Props = {
  defaultSite: string
  defaults: service.Defaults
  sites: Site[]
  onClose: () => void
  onCreated: () => void
  initialCount?: number
}

export function NewProfileDialog({ defaultSite, defaults, sites, onClose, onCreated, initialCount = 1 }: Props) {
  const [name, setName] = useState('')
  const several = initialCount > 1
  const clampCount = (v: string) => Math.max(2, Math.min(100, Math.floor(Number(v)) || 2))
  const [countText, setCountText] = useState(() => String(initialCount))
  const count = several ? clampCount(countText) : 1
  const [platforms, setPlatforms] = useState<string[]>(defaultSite && defaultSite !== 'other' ? [defaultSite] : [])
  const [proxyId, setProxyId] = useState<string | null>(null)
  const [lastProxy] = useState(() => readLastProxy())
  const [bulkPick, setBulkPick] = useState<'auto' | 'none' | null>(null)
  const [startUrl, setStartUrl] = useState(() => syncStartUrls('', [], platforms, sites))
  const [tags, setTags] = useState('')
  const [engine, setEngine] = useState('')
  const [proxies, setProxies] = useState<service.ProxyRow[] | null>(null)
  const [busy, setBusy] = useState(false)
  const [error, setError] = useState('')

  useEffect(() => {
    let cancelled = false
    Api.ListProxies()
      .then((p) => { if (!cancelled) setProxies(p ?? []) })
      .catch((e) => { if (!cancelled) setError(errorText(e)) })
    return () => { cancelled = true }
  }, [])
  const chosen = proxyId ?? usableLastProxy(lastProxy, proxies, defaults.proxy === 'auto' ? 'auto' : '')
  const free = proxies === null ? null : freeProxies(proxies)
  const pick = chosen === 'auto' && free === 0 ? '' : chosen
  const country = proxies?.find((p) => p.id === pick)?.country ?? ''
  useEffect(() => setStartUrl((u) => regionStartUrls(u, platforms, sites, country)), [country])

  const pickSites = (ids: string[]) => {
    setStartUrl(syncStartUrls(startUrl, platforms, ids, sites, country))
    setPlatforms(ids)
  }

  const guessFromUrl = () => {
    if (platforms.length) return
    const id = guessSite(startUrl.split('\n')[0], sites)
    if (id) setPlatforms([id])
  }

  const bulk = count > 1
  const bulkProxy = bulkPick ?? (defaults.proxy === 'auto' && (free === null || free >= count) ? 'auto' : 'none')
  const direct = bulk ? bulkProxy === 'none' : pick === ''

  const submit = async () => {
    if (!name.trim() || busy) return
    const finalCount = several ? clampCount(countText) : 1
    if (several) setCountText(String(finalCount))
    setBusy(true)
    setError('')
    try {
      if (bulk) {
        await Api.CreateProfiles(service.BulkCreate.createFrom({
          engine, baseName: name.trim(), count: finalCount, proxy: bulkProxy, sites: platforms, startUrl: startUrl.trim(), notes: '', tags: parseTags(tags),
        }))
      } else {
        await Api.CreateProfile(service.NewProfile.createFrom({
          engine, name: name.trim(), proxyId: pick, sites: platforms, startUrl: startUrl.trim(), notes: '', tags: parseTags(tags),
        }))
        writeLastProxy(chosen)
      }
      onCreated()
    } catch (e) {
      setError(errorText(e))
      setBusy(false)
    }
  }

  const preview = nameSeries(name.trim(), count)

  return (
    <Dialog title={several ? t.palette.createSeveral : t.create.title} icon="plus" onClose={() => { if (!busy) onClose() }} onSubmit={submit}
      footer={<>
        <button type="button" className="btn ghost" disabled={busy} onClick={onClose}>{t.common.cancel}</button>
        <button type="submit" className="btn primary" disabled={!name.trim() || busy}>{busy ? t.create.creating : t.create.submit}</button>
      </>}>
      <div className={several ? 'grid2' : undefined}>
        <label className="field">
          <span className="label">{bulk ? t.create.namePrefix : t.create.name}</span>
          <input className="input" autoFocus value={name} placeholder={t.create.namePlaceholder} onChange={(e) => setName(e.target.value)} />
        </label>
        {several && (
          <label className="field">
            <span className="label">{t.create.count}</span>
            <input className="input" type="number" min={2} max={100} value={countText}
              onChange={(e) => setCountText(e.target.value)}
              onBlur={() => setCountText(String(clampCount(countText)))} />
          </label>
        )}
      </div>
      <div className="field">
        <span className="label">{t.create.site}</span>
        <SitesPicker value={platforms} onChange={pickSites} sites={sites} />
      </div>
      {bulk ? (
        <div className="field">
          <span className="label">{t.create.proxy}</span>
          <div className="seg" role="group" aria-label={t.create.proxy}>
            <button type="button" aria-pressed={bulkProxy === 'auto'} onClick={() => setBulkPick('auto')}>{t.duplicate.proxyAuto}</button>
            <button type="button" aria-pressed={bulkProxy === 'none'} onClick={() => setBulkPick('none')}>{t.duplicate.proxyNone}</button>
          </div>
        </div>
      ) : (
        <label className="field">
          <span className="label">{t.create.proxy}</span>
          <ProxySelect value={pick} onChange={setProxyId} proxies={proxies ?? []} allowAuto />
          {!direct && <span className="hint">{t.create.proxyHint}</span>}
        </label>
      )}
      {direct && <RealIpWarning />}
      <label className="field">
        <span className="label">{t.create.startUrl}</span>
        <textarea className="textarea" rows={Math.min(5, Math.max(2, startUrl.split('\n').length))} value={startUrl} placeholder={t.create.startUrlHint}
          onChange={(e) => setStartUrl(e.target.value)} onBlur={guessFromUrl} />
      </label>
      <label className="field">
        <span className="label">{t.create.tags}</span>
        <input className="input" value={tags} placeholder={t.create.tagsPlaceholder} onChange={(e) => setTags(e.target.value)} />
      </label>
      <EngineAdvanced value={engine} onChange={setEngine} />
      {bulk && <div className="hint">{t.create.preview} {preview.slice(0, 3).join(', ')}{preview.length > 3 ? ' …' : ''}</div>}
      <span className="hint muted" style={{ fontSize: 'var(--t-xs)' }}>{t.create.identityNote}</span>
      {error && <div className="banner danger" role="alert">{error}</div>}
    </Dialog>
  )
}
