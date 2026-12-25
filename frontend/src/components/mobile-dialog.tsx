// SPDX-License-Identifier: AGPL-3.0-or-later
import { useEffect, useState } from 'react'
import { Api, service } from '../api'
import { language, t } from '../i18n'
import { errorText } from '../lib/format'
import { CPU_CHOICES, MODELS, PRESETS, RAM_CHOICES, SCREEN_CHOICES, type Preset } from '../lib/mobile-presets'
import { Dialog } from './dialog'
import { Icon } from './icons'
import { freeProxies, ProxySelect, RealIpWarning } from './proxy-select'

type Props = { existingNames: string[]; onClose: () => void; onSaved: (id: string, proxyId?: string) => void }

function nextName(names: string[]) {
  const used = new Set(names.map((name) => name.trim().toLowerCase()))
  let n = 1
  while (used.has(t.mobile.defaultName(n).toLowerCase())) n++
  return t.mobile.defaultName(n)
}

export function MobileDialog({ existingNames, onClose, onSaved }: Props) {
  const [name, setName] = useState(() => nextName(existingNames))
  const [proxyId, setProxyId] = useState('auto')
  const [proxies, setProxies] = useState<service.ProxyRow[] | null>(null)
  const [proxyError, setProxyError] = useState('')
  const [proxySeq, setProxySeq] = useState(0)
  const [preset, setPreset] = useState<Preset>('balanced')
  const [hardware, setHardware] = useState({ ...PRESETS.balanced } as { ram: number; cpus: number; screenW: number; screenH: number; density: number; withGms: boolean })
  const [identityTemplate, setIdentityTemplate] = useState('')
  const [notes, setNotes] = useState('')
  const [tags, setTags] = useState('')
  const [busy, setBusy] = useState(false)
  const [error, setError] = useState('')
  const { ram, cpus, screenW, screenH, density, withGms } = hardware

  useEffect(() => {
    let active = true
    setProxyError('')
    Api.ListProxies().then((p) => {
      if (!active) return
      const available = p ?? []
      setProxies(available)
      if (!freeProxies(available)) setProxyId('')
    }).catch((e) => { if (active) setProxyError(errorText(e) || t.mobile.quickProxyError) })
    return () => { active = false }
  }, [proxySeq])

  const applyPreset = (p: Preset) => {
    const base = PRESETS[p]
    setPreset(p)
    setHardware((cur) => {
      const wasLand = cur.screenW > cur.screenH
      return {
        ...base,
        withGms: cur.withGms,
        screenW: wasLand ? Math.max(base.screenW, base.screenH) : Math.min(base.screenW, base.screenH),
        screenH: wasLand ? Math.min(base.screenW, base.screenH) : Math.max(base.screenW, base.screenH),
      }
    })
  }

  const close = () => { if (!busy) onClose() }
  const ready = !!name.trim() && (!!proxies || proxyId === '') && !busy
  const save = async () => {
    if (!ready) return
    setBusy(true)
    setError('')
    try {
      const input = service.MobileInput.createFrom({
        name: name.trim(), proxyId, ramMb: ram, cpus, preset, screenW, screenH, density, withGms,
        identityTemplate: withGms ? identityTemplate : '', notes, tags: tags.split(',').map((x) => x.trim()).filter(Boolean),
      })
      const device = await Api.CreateMobileDevice(input)
      onSaved(device.id, device.proxyId ?? proxyId)
    } catch (e) {
      setError(errorText(e))
      setBusy(false)
    }
  }

  return (
    <Dialog title={t.mobile.dialogNew} icon="mobile" onClose={close} onSubmit={save}
      footer={<>
        <button type="button" className="btn ghost" onClick={close} disabled={busy}>{t.common.cancel}</button>
        <button type="submit" className="btn primary" aria-busy={busy} disabled={!ready}>
          <Icon name={busy ? 'refresh' : 'plus'} className={busy ? 'icon spin' : 'icon'} />
          {busy ? t.mobile.creatingBtn : t.mobile.create}
        </button>
      </>}>
      <label className="field">
        <span className="label">{t.mobile.name}</span>
        <input className="input" autoFocus onFocus={(e) => e.currentTarget.select()} disabled={busy} value={name}
          placeholder={t.mobile.namePlaceholder} onChange={(e) => setName(e.target.value)} />
      </label>
      <div className="field">
        <span className="label">{t.mobile.proxy}</span>
        <ProxySelect value={proxyId} onChange={setProxyId} proxies={proxies ?? []} allowAuto disabled={busy || (!proxies && !proxyError)} />
        {proxyError && (
          <div className="row" role="status" style={{ gap: 8, alignItems: 'center', flexWrap: 'wrap' }}>
            <span className="hint danger">{t.mobile.quickProxyError}</span>
            <button type="button" className="btn sm ghost" disabled={busy} onClick={() => setProxySeq((n) => n + 1)}>
              <Icon name="refresh" className="icon xs" />{language === 'vi' ? 'Thử lại' : 'Retry'}
            </button>
            {proxyId !== '' && (
              <button type="button" className="btn sm ghost" disabled={busy} onClick={() => setProxyId('')}>
                {t.common.direct}
              </button>
            )}
          </div>
        )}
      </div>
      {proxyId === '' && <RealIpWarning text={t.mobile.realIpWarning} />}
      <div className="row" style={{ justifyContent: 'space-between', alignItems: 'center', flexWrap: 'wrap', gap: 8 }}>
        <div className="seg" role="group" aria-label={t.mobile.preset}>
          {(['balanced', 'afk', 'automation'] as const).map((p) => (
            <button key={p} type="button" disabled={busy} aria-pressed={preset === p} onClick={() => applyPreset(p)}>
              {p === 'balanced' ? t.mobile.presetBalanced : p === 'afk' ? t.mobile.presetAfk : t.mobile.presetAutomation}
            </button>
          ))}
        </div>
        <div className="seg" role="group" aria-label={t.mobile.orientationLabel}>
          <button type="button" disabled={busy} aria-pressed={screenW <= screenH} onClick={() => setHardware({ ...hardware, screenW: Math.min(screenW, screenH), screenH: Math.max(screenW, screenH) })}>
            {t.mobile.oriPortrait}
          </button>
          <button type="button" disabled={busy} aria-pressed={screenW > screenH} onClick={() => setHardware({ ...hardware, screenW: Math.max(screenW, screenH), screenH: Math.min(screenW, screenH) })}>
            {t.mobile.oriLandscape}
          </button>
        </div>
      </div>
      <div className="field">
        <span className="label">{t.mobile.storeModeLabel}</span>
        <div className="seg" role="group" aria-label={t.mobile.storeModeLabel}>
          <button type="button" disabled={busy} aria-pressed={withGms} onClick={() => setHardware({ ...hardware, withGms: true })}>
            {t.mobile.storeModeGms}
          </button>
          <button type="button" disabled={busy} aria-pressed={!withGms} onClick={() => setHardware({ ...hardware, withGms: false })}>
            {t.mobile.storeModeAurora}
          </button>
        </div>
        <span className="hint">{withGms ? t.mobile.storeModeGmsHint : t.mobile.storeModeAuroraHint}</span>
      </div>
      <div className="mobile-spec-strip" aria-label={t.mobile.preset}>
        <div className="mobile-spec-cell">
          <span className="mobile-spec-label">CPU · RAM</span>
          <span className="mobile-spec-val">{t.mobile.deviceSpecs(cpus, ram / 1024)}</span>
        </div>
        <div className="mobile-spec-cell">
          <span className="mobile-spec-label">{t.mobile.screenPreset}</span>
          <span className="mobile-spec-val">{screenW}×{screenH} <span className="mobile-spec-sub">{density} dpi</span></span>
        </div>
        <div className="mobile-spec-cell">
          <span className="mobile-spec-label">{t.mobile.storeModeLabel}</span>
          <span className="mobile-spec-val">{withGms ? 'GMS' : 'Aurora'}</span>
        </div>
      </div>
      <details className="mobile-create-advanced">
        <summary>{t.drawer.advanced}</summary>
        <div className="mobile-create-fields">
          <label className="field">
            <span className="label">{t.mobile.preset}</span>
            <select className="select" value={preset} disabled={busy} onChange={(e) => applyPreset(e.target.value as Preset)}>
              <option value="balanced">{t.mobile.presetBalanced}</option>
              <option value="afk">{t.mobile.presetAfk}</option>
              <option value="automation">{t.mobile.presetAutomation}</option>
              <option value="interactive">{t.mobile.presetInteractive}</option>
            </select>
          </label>
          <div className="row">
            <label className="field grow">
              <span className="label">{t.mobile.cpus}</span>
              <select className="select" value={cpus} disabled={busy} onChange={(e) => setHardware({ ...hardware, cpus: Number(e.target.value) })}>
                {CPU_CHOICES.map((n) => <option key={n} value={n}>{n}</option>)}
              </select>
            </label>
            <label className="field grow">
              <span className="label">{t.mobile.ram}</span>
              <select className="select" value={ram} disabled={busy} onChange={(e) => setHardware({ ...hardware, ram: Number(e.target.value) })}>
                {RAM_CHOICES.map((mb) => <option key={mb} value={mb}>{mb / 1024} GB</option>)}
              </select>
            </label>
          </div>
          <label className="field">
            <span className="label">{t.mobile.screenPreset}</span>
            <select className="select" value={SCREEN_CHOICES.find((x) => (x.w === screenW && x.h === screenH) || (x.w === screenH && x.h === screenW))?.key ?? 'iphone2x'} disabled={busy}
              onChange={(e) => {
                const screen = SCREEN_CHOICES.find((x) => x.key === e.target.value)
                if (screen) {
                  const wasLand = screenW > screenH
                  setHardware({
                    ...hardware,
                    screenW: wasLand ? Math.max(screen.w, screen.h) : Math.min(screen.w, screen.h),
                    screenH: wasLand ? Math.min(screen.w, screen.h) : Math.max(screen.w, screen.h),
                    density: screen.dpi,
                  })
                }
              }}>
              <option value="iphone2x">{t.mobile.screenIphone2x}</option>
              <option value="fhd">{t.mobile.screenFhd}</option>
              <option value="iphone3x">{t.mobile.screenIphone3x}</option>
              <option value="qhd">{t.mobile.screenQhd}</option>
              <option value="light">{t.mobile.screenLight}</option>
              <option value="game720">{t.mobile.screenGame720}</option>
              <option value="game900">{t.mobile.screenGame900}</option>
            </select>
          </label>
          {withGms && <label className="field">
            <span className="label">{t.mobile.deviceModel}</span>
            <select className="select" value={identityTemplate} disabled={busy} onChange={(e) => setIdentityTemplate(e.target.value)}>
              <option value="">{t.mobile.modelAuto}</option>
              {MODELS.map(([value, label]) => <option key={value} value={value}>{label}</option>)}
            </select>
          </label>}
          <label className="field">
            <span className="label">{t.mobile.notes}</span>
            <textarea className="textarea" rows={2} disabled={busy} value={notes} onChange={(e) => setNotes(e.target.value)} />
          </label>
          <label className="field">
            <span className="label">{t.mobile.tags}</span>
            <input className="input" disabled={busy} value={tags} onChange={(e) => setTags(e.target.value)} />
            <span className="hint">{t.mobile.tagsHint}</span>
          </label>
        </div>
      </details>
      {busy && <div className="mobile-creating-panel" role="status">
        <strong>{t.mobile.creatingTitle}</strong>
        <div className="mobile-creating-progress" role="progressbar" aria-label={t.mobile.creatingTitle}><div /></div>
        <span className="hint">{t.mobile.creatingNote}</span>
      </div>}
      {error && <div className="banner danger" role="alert">{error}</div>}
    </Dialog>
  )
}
