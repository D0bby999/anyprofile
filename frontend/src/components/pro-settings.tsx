// SPDX-License-Identifier: AGPL-3.0-or-later
import { useEffect, useState } from 'react'
import { Api, copyText, onDataChanged, onProEvent, service } from '../api'
import { t } from '../i18n'
import { errorText, formatDate, formatDateTime } from '../lib/format'
import { useConfirm } from './confirm'
import { Icon } from './icons'
import { useToast } from './toast'

function GoogleMark() {
  return (
    <svg className="pro-google-mark" viewBox="0 0 18 18" width="14" height="14" aria-hidden="true">
      <path fill="#4285F4" d="M17.64 9.2c0-.64-.06-1.25-.16-1.84H9v3.48h4.84a4.14 4.14 0 0 1-1.8 2.72v2.26h2.92c1.7-1.57 2.68-3.88 2.68-6.62z" />
      <path fill="#34A853" d="M9 18c2.43 0 4.47-.8 5.96-2.18l-2.92-2.26c-.8.54-1.84.86-3.04.86-2.34 0-4.32-1.58-5.03-3.71H.96v2.33A9 9 0 0 0 9 18z" />
      <path fill="#FBBC05" d="M3.97 10.71A5.41 5.41 0 0 1 3.69 9c0-.59.1-1.17.28-1.71V4.96H.96A9 9 0 0 0 0 9c0 1.45.35 2.82.96 4.04l3.01-2.33z" />
      <path fill="#EA4335" d="M9 3.58c1.32 0 2.5.45 3.44 1.35l2.58-2.58C13.46.89 11.43 0 9 0A9 9 0 0 0 .96 4.96l3.01 2.33C4.68 5.16 6.66 3.58 9 3.58z" />
    </svg>
  )
}

function formatPlatform(raw: string): string {
  const p = (raw || '').toLowerCase()
  if (p === 'darwin-arm64') return 'macOS ARM64'
  if (p === 'darwin-amd64' || p === 'darwin-x64') return 'macOS x64'
  if (p === 'windows-amd64' || p === 'windows-x64' || p === 'win32-x64') return 'Windows x64'
  if (p === 'windows-arm64') return 'Windows ARM64'
  if (p === 'linux-amd64' || p === 'linux-x64') return 'Linux x64'
  if (p === 'linux-arm64') return 'Linux ARM64'
  return raw || 'Desktop'
}

function ProNotes({ notes }: { notes: string }) {
  const inline = (text: string) => text.split(/(`[^`]+`)/g).map((part, i) =>
    part.startsWith('`') && part.endsWith('`') && part.length > 2
      ? <code key={i}>{part.slice(1, -1)}</code>
      : part)
  const lines = notes.split(/\r?\n/).map((l) => l.trim()).filter(Boolean)
  const items = lines.every((l) => l.startsWith('- '))
    ? lines.map((l) => l.slice(2).trim())
    : null
  if (items) return <ul className="pro-notes-list">{items.map((item, i) => <li key={i}>{inline(item)}</li>)}</ul>
  return <p className="pro-note">{inline(notes)}</p>
}

export function ProSettings() {
  const [st, setSt] = useState<service.ProStatus | null>(null)
  const [account, setAccount] = useState<service.ProAccountStatus | null>(null)
  const [key, setKey] = useState('')
  const [gift, setGift] = useState('')
  const [cadence, setCadence] = useState<'year' | 'month'>('year')
  const [advanced, setAdvanced] = useState(false)
  const [copiedKey, setCopiedKey] = useState(false)
  type Device = { install_id: string; name: string; platform: string; last_seen: number; current: boolean }
  const [devices, setDevices] = useState<Device[]>([])
  const [busy, setBusy] = useState('')
  const [error, setError] = useState('')
  const confirm = useConfirm()
  const toast = useToast()

  const load = () => Api.ProStatus().then(setSt).catch((e) => setError(errorText(e)))
  const loadAccount = () => Api.ProAccountStatus().then(setAccount).catch(() => setAccount(null))
  const loadDevices = () => Api.ProDevices().then((d) => setDevices((d as Device[]) ?? [])).catch(() => setDevices([]))
  useEffect(() => { load(); loadAccount() }, [])
  useEffect(() => { if (st?.active) loadDevices() }, [st?.active])
  useEffect(() => onDataChanged(['pro'], load), [])
  useEffect(() => onProEvent((what, version) => {
    if (what === 'activated') toast.success(t.pro.activated(version))
    else toast.success(t.pro.updated(version))
    load()
  }), [])
  if (!st) return null

  async function run(what: string, fn: () => Promise<unknown>) {
    setBusy(what); setError('')
    try { await fn() } catch (e) { setError(errorText(e)) } finally { setBusy(''); load() }
  }
  const activate = () => run('activate', async () => { setSt(await Api.ProActivate(key)); setKey(''); toast.success(t.pro.activated('')) })
  const redeem = () => run('gift', async () => { setSt(await Api.ProRedeemGift(gift)); setGift(''); toast.success(t.pro.gifted) })
  const check = () => run('check', async () => {
    const before = st.version
    const now = await Api.ProCheck()
    setSt(now)
    if (now.version !== before) toast.success(t.pro.updated(now.version))
    else toast.info(t.pro.upToDate)
  })
  const signIn = () => run('account', async () => {
    const next = await Api.ProAccountLogin()
    setAccount(next)
    if (next.signedIn) toast.success(next.email ? t.pro.signedInAs(next.email) : t.pro.activated(''))
    else setError(t.pro.accountSignInFailed)
  })
  const signOut = () => run('signout', async () => {
    await Api.ProAccountSignOut()
    setAccount({ signedIn: false, email: '', name: '' } as service.ProAccountStatus)
  })
  const linkKey = () => run('link', async () => {
    const next = await Api.ProAccountLink(key)
    setAccount(next); setKey(''); toast.success(t.pro.linked)
  })
  const remove = async () => {
    if (!(await confirm({ ...t.pro.confirmRemove, danger: true }))) return
    run('remove', () => Api.ProDeactivate())
  }
  const copyLicenseKey = () => {
    if (!st.key) return
    copyText(st.key).then(() => {
      setCopiedKey(true)
      toast.success(t.pro.keyCopied)
      setTimeout(() => setCopiedKey(false), 1500)
    }).catch(() => {})
  }

  const accountRow = (title: string, subtitle: string) => (
    <div className="pro-section">
      <div className="pro-split-row">
        <div className="pro-split-copy">
          <h4 className="pro-sec-title">{title}</h4>
          <p className="pro-sec-desc">{subtitle}</p>
        </div>
        <div className="pro-split-ctl">
          {account?.signedIn ? (
            <button type="button" className="btn sm pro-btn" disabled={busy !== ''} onClick={signOut}>{t.pro.signOut}</button>
          ) : (
            <button type="button" className="btn sm pro-btn" disabled={busy !== ''} onClick={signIn}>
              <GoogleMark />
              <span>{busy === 'account' ? t.pro.signingIn : t.pro.signIn}</span>
            </button>
          )}
        </div>
      </div>
      {account?.signedIn && (
        <div className="pro-account-line">
          <span className="pro-account-email"><Icon name="check" className="icon sm" />{account.email}</span>
          {account.license?.status && <span className="pro-tag">{account.license.status}</span>}
          {account.license && (
            <button
              type="button"
              className="btn sm pro-btn"
              disabled={busy !== ''}
              onClick={() => run('account-activate', async () => { setSt(await Api.ProAccountActivate()); toast.success(t.pro.accountActivated) })}
            >
              {t.pro.useAccount}
            </button>
          )}
        </div>
      )}
      {account?.signedIn && !account.license && <p className="pro-sec-desc">{t.pro.accountNoEntitlement}</p>}
    </div>
  )

  const giftForm = (
    <form className="pro-form" onSubmit={(e) => { e.preventDefault(); if (gift.trim()) redeem() }}>
      <input
        className="input mono pro-input"
        value={gift}
        onChange={(e) => setGift(e.target.value)}
        placeholder="APRO-GIFT-XXXX-XXXX-XXXX-XXXX"
        aria-label={t.pro.giftLabel}
        autoComplete="off"
        spellCheck={false}
      />
      <button
        type="submit"
        className={`btn sm ${gift.trim() ? 'pro-btn-ink' : 'pro-btn-idle'}`}
        disabled={busy !== '' || !gift.trim()}
      >
        {busy === 'gift' ? t.pro.redeeming : t.pro.redeem}
      </button>
    </form>
  )

  const disclosureSection = (
    <div className="pro-section pro-disclosure-sec">
      <button
        type="button"
        className="pro-disclosure-btn"
        onClick={() => setAdvanced((v) => !v)}
        aria-expanded={advanced}
      >
        <Icon name="chevron" className={`icon sm pro-chev${advanced ? ' is-open' : ''}`} />
        <span>{advanced ? t.pro.hideAdvanced : t.pro.haveKey}</span>
      </button>
      {advanced && (
        <div className="pro-disclosure-body">
          <p className="pro-sec-desc">{t.pro.advancedHint}</p>
          <form className="pro-form" onSubmit={(e) => { e.preventDefault(); if (key.trim()) (account?.signedIn ? linkKey() : activate()) }}>
            <input
              className="input mono pro-input"
              value={key}
              onChange={(e) => setKey(e.target.value)}
              placeholder="APRO-XXXXX-XXXXX-XXXXX-XXXXX"
              aria-label={t.pro.keyLabel}
              autoComplete="off"
              spellCheck={false}
            />
            <button
              type="submit"
              className={`btn sm ${key.trim() ? 'pro-btn-ink' : 'pro-btn-idle'}`}
              disabled={busy !== '' || !key.trim()}
            >
              {busy === 'activate' ? t.pro.activating : account?.signedIn ? t.pro.linkKey : t.pro.activate}
            </button>
          </form>
          {st.active && giftForm}
          <p className="pro-sec-desc">{t.pro.privacy}</p>
        </div>
      )}
    </div>
  )

  if (!st.active) {
    const isYear = cadence === 'year'
    return (
      <div className="pro-surface">
        <div className="pro-head">
          <div className="pro-head-left">
            <h3 className="pro-h1">{t.pro.title}</h3>
            <span className="pro-tag">{t.pro.planFreeBadge}</span>
          </div>
        </div>

        <div className="pro-free-split">
          <div className="pro-free-pitch">
            <p className="pro-lead">{t.pro.pitch}</p>
            <ul className="pro-checks">
              {t.pro.items.map((item) => (
                <li key={item}>
                  <Icon name="check" className="icon sm pro-check-ico" />
                  <span>{item}</span>
                </li>
              ))}
            </ul>
          </div>

          <div className="pro-plan-col">
            {st.waiting ? (
              <div className="banner" role="status">
                <Icon name="refresh" />
                <span className="grow">{t.pro.waiting}</span>
                <button type="button" className="btn sm ghost" onClick={() => run('cancel', () => Api.ProCancelBuy())}>{t.pro.stopWaiting}</button>
              </div>
            ) : (
              <>
                <div className="pro-cadence" role="group" aria-label={t.pro.title}>
                  <button type="button" aria-pressed={isYear} onClick={() => setCadence('year')}>{`${t.pro.priceYear}${t.pro.priceYearUnit.replace(/\s+/g, '')} · -33%`}</button>
                  <button type="button" aria-pressed={!isYear} onClick={() => setCadence('month')}>{`${t.pro.priceMonth}${t.pro.priceMonthUnit.replace(/\s+/g, '')}`}</button>
                </div>
                <div className="pro-price-hero">
                  <div className="pro-price-line">
                    <span className="pro-price-num">{isYear ? t.pro.priceYear : t.pro.priceMonth}</span>
                    <span className="pro-price-unit">{isYear ? t.pro.priceYearUnit : t.pro.priceMonthUnit}</span>
                    {isYear && <s className="pro-price-strike">$96</s>}
                  </div>
                  <p className="pro-price-sub">{isYear ? t.pro.priceYearSub : t.pro.priceMonthSub}</p>
                </div>
                <button
                  type="button"
                  className="btn primary pro-cta-full"
                  disabled={busy !== ''}
                  onClick={() => run('buy', () => Api.ProBuy(isYear ? 'year' : 'month'))}
                >
                  {isYear ? t.pro.buyYear : t.pro.buyMonth}
                </button>
                <p className="pro-trust">{t.pro.buyHint}</p>
                <div className="pro-alt-links">
                  <button
                    type="button"
                    className="pro-link-btn"
                    disabled={busy !== ''}
                    onClick={() => run('buy-gift', () => Api.ProBuyGift())}
                  >
                    {t.pro.buyGift}
                  </button>
                </div>
              </>
            )}
          </div>
        </div>

        <div className="pro-section">
          <div className="pro-compare-head">
            <h4 className="pro-sec-title">{t.pro.compareTitle}</h4>
            <span className="pro-compare-col">{t.pro.compareColFree}</span>
            <span className="pro-compare-col is-right">{t.pro.compareColPro}</span>
          </div>
          <div className="pro-compare">
            {t.pro.compareRows.map(([feat, freeVal, proVal]) => (
              <div className="pro-compare-row" key={feat}>
                <span className="pro-compare-feat">{feat}</span>
                <span className="pro-compare-free">{freeVal}</span>
                <span className="pro-compare-pro">{proVal}</span>
              </div>
            ))}
          </div>
        </div>

        {accountRow(t.pro.alreadySubscribed, t.pro.alreadySubscribedHint)}

        <div className="pro-section">
          <div className="pro-sec-head">
            <div>
              <h4 className="pro-sec-title">{t.pro.giftLabel}</h4>
              <p className="pro-sec-desc">{t.pro.giftHint}</p>
            </div>
          </div>
          {giftForm}
        </div>

        {disclosureSection}
        {error && <div className="banner danger" role="alert"><Icon name="alert" /><span className="grow">{error}</span></div>}
      </div>
    )
  }

  const until = st.paidThrough || st.licenseExpiresAt ? formatDate(st.paidThrough || st.licenseExpiresAt) : ''
  const kindLabel = st.kind === 'lifetime' ? t.pro.kindLifetime
    : st.kind === 'gift' ? t.pro.kindGift
    : st.kind === 'test' ? t.pro.kindTest
    : ''
  const needsInstall = st.state === 'active' && !st.version
  const [statusTone, statusText] = needsInstall
    ? ['warn', t.pro.stateSetupRequired]
    : st.state === 'active'
      ? ['ok', kindLabel ? `${t.pro.stateActive(until)} · ${kindLabel}` : t.pro.stateActive(until)]
      : st.state === 'past_due' ? ['warn', t.pro.statePastDue]
      : st.state === 'expired' ? ['warn', t.pro.stateExpired(until)]
      : st.state === 'revoked' ? ['danger', t.pro.stateRevoked]
      : ['', t.pro.statePending]

  const maxSeats = 3
  const usedSeats = Math.min(maxSeats, Math.max(devices.length, 0))

  return (
    <div className="pro-surface">
      <div className="pro-head">
        <h3 className="pro-h1">{t.pro.title}</h3>
        <span className={`pro-status ${statusTone}`}>
          <span className="pro-status-dot" aria-hidden="true" />
          <span>{statusText}</span>
        </span>
      </div>

      {st.offline && st.graceUntil && (
        <div className="banner" role="status">
          <Icon name="refresh" />
          <span className="grow">{t.pro.offlineUntil(formatDate(st.graceUntil))}</span>
        </div>
      )}

      <div className="pro-strip">
        <div className="pro-strip-main">
          {st.key && (
            <div className="pro-key-row">
              <code className="pro-key-text">{st.key}</code>
              <button
                type="button"
                className="pro-copy-btn"
                onClick={copyLicenseKey}
                aria-label={t.pro.copyKey}
                title={t.pro.copyKey}
              >
                <Icon name={copiedKey ? 'check' : 'copy'} className="icon xs" />
              </button>
            </div>
          )}
          <p className="pro-strip-meta">
            <span>{st.version ? t.pro.pack(st.version) : t.pro.noPack}</span>
            {st.checkedAt && <span className="pro-meta-sep"> · {t.pro.checkedAt(formatDateTime(st.checkedAt))}</span>}
          </p>
          <div className="pro-caps">
            {t.pro.capabilities.split(' · ').map((cap) => <span key={cap}>{cap}</span>)}
          </div>
          {st.notes && <ProNotes notes={st.notes} />}
        </div>

        <div className="pro-strip-actions">
          <button
            type="button"
            className={`btn sm ${needsInstall ? 'primary' : 'pro-btn'}`}
            disabled={busy !== ''}
            onClick={check}
          >
            <Icon name={needsInstall ? 'download' : 'refresh'} className="icon xs" />
            <span>{busy === 'check' ? t.pro.checking : needsInstall ? t.pro.installPack : t.pro.check}</span>
          </button>
          {st.version && (
            <button
              type="button"
              className="btn sm pro-btn"
              disabled={busy !== ''}
              onClick={() => run('scripts', () => Api.ProOpenScripts())}
            >
              <Icon name="folder" className="icon xs" />
              <span>{t.pro.openScripts}</span>
            </button>
          )}
          {(!st.source || st.source === 'stripe') && (
            <button
              type="button"
              className="btn sm pro-btn"
              disabled={busy !== ''}
              onClick={() => run('portal', () => Api.ProOpenPortal())}
            >
              {t.pro.manage}
            </button>
          )}
        </div>
      </div>

      <div className="pro-section">
        <div className="pro-sec-head">
          <div className="pro-sec-head-left">
            <h4 className="pro-sec-title">{t.pro.devices}</h4>
            <div className="pro-seats" aria-label={t.pro.seatsUsed(usedSeats, maxSeats)}>
              <span className="pro-seat-bars" aria-hidden="true">
                {Array.from({ length: maxSeats }, (_, idx) => (
                  <span key={idx} className={`pro-seat-bar${idx < usedSeats ? ' is-used' : ''}`} />
                ))}
              </span>
              <span className="pro-seat-label">{t.pro.seatsUsed(usedSeats, maxSeats)}</span>
            </div>
          </div>
          <button type="button" className="pro-ghost-btn" disabled={busy !== ''} onClick={loadDevices}>
            <Icon name="refresh" className="icon xs" />
            <span>{t.pro.refreshDevices}</span>
          </button>
        </div>

        {devices.length === 0 ? (
          <p className="pro-empty-ledger">{t.pro.noDevices}</p>
        ) : (
          <div className="pro-ledger">
            {devices.map((d) => {
              const isWinOrDesktop = /win|linux/i.test(d.platform || '')
              return (
                <div className="pro-device-row" key={d.install_id}>
                  <Icon name={isWinOrDesktop ? 'monitor' : 'laptop'} className="icon sm pro-row-ico" />
                  <div className="pro-device-name">
                    <span className={d.name ? '' : 'mono'}>{d.name || d.install_id}</span>
                    {d.current && <span className="pro-tag">{t.pro.currentDevice}</span>}
                  </div>
                  <span className="pro-device-meta">
                    {formatPlatform(d.platform)}
                    {d.last_seen > 0 ? ` · ${formatDate(new Date(d.last_seen * 1000).toISOString())}` : ''}
                  </span>
                  <div className="pro-device-act">
                    {!d.current && (
                      <button
                        type="button"
                        className="pro-danger-link"
                        disabled={busy !== ''}
                        onClick={() => run('device', async () => { await Api.ProRemoveDevice(d.install_id); loadDevices() })}
                      >
                        {t.pro.removeDevice}
                      </button>
                    )}
                  </div>
                </div>
              )
            })}
          </div>
        )}
      </div>

      {accountRow(t.pro.accountTitle, t.pro.accountHint)}
      {disclosureSection}

      <div className="pro-section pro-danger-row">
        <div className="pro-split-row">
          <div className="pro-split-copy">
            <h4 className="pro-sec-title">{t.pro.deactivateTitle}</h4>
            <p className="pro-sec-desc">{st.state === 'expired' ? t.pro.expiredHint : t.pro.deactivateHint}</p>
          </div>
          <div className="pro-split-ctl">
            <button type="button" className="btn sm pro-btn-danger" disabled={busy !== ''} onClick={remove}>
              {t.pro.remove}
            </button>
          </div>
        </div>
      </div>

      {(error || st.error) && (
        <div className="banner danger" role="alert">
          <Icon name="alert" />
          <span className="grow">{error || errorText(st.error)}</span>
        </div>
      )}
    </div>
  )
}
