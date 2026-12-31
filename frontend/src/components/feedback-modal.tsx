// SPDX-License-Identifier: AGPL-3.0-or-later
import { useEffect, useState } from 'react'
import { Api } from '../api'
import { t } from '../i18n'
import { errorText } from '../lib/format'
import { Dialog } from './dialog'
import { Icon } from './icons'
import { useToast } from './toast'

type Kind = 'bug' | 'feature' | 'question' | 'praise'
const KINDS: Kind[] = ['bug', 'feature', 'question', 'praise']

type Props = {
  page?: string
  defaultEmail?: string
  onClose: () => void
}

export function FeedbackModal({ page = 'app', defaultEmail = '', onClose }: Props) {
  const [kind, setKind] = useState<Kind>('bug')
  const [rating, setRating] = useState(0)
  const [message, setMessage] = useState('')
  const [email, setEmail] = useState(defaultEmail)
  const [includeDiagnostics, setIncludeDiagnostics] = useState(false)
  const [busy, setBusy] = useState(false)
  const [error, setError] = useState('')
  const toast = useToast()

  useEffect(() => {
    if (defaultEmail) return
    let alive = true
    Api.ProAccountStatus?.()
      .then((acct) => {
        if (!alive || !acct?.signedIn || !acct.email) return
        setEmail((cur) => (cur ? cur : acct.email))
      })
      .catch(() => {})
    return () => { alive = false }
  }, [defaultEmail])

  const submit = async () => {
    if (busy) return
    const trimmed = message.trim()
    if (trimmed.length < 5) {
      setError(t.feedback.tooShort)
      return
    }
    setBusy(true)
    setError('')
    try {
      await Api.SubmitFeedback({
        kind,
        rating,
        message: trimmed,
        email: email.trim(),
        includeDiagnostics,
        page,
      })
      toast.success(t.feedback.sent)
      onClose()
    } catch (e) {
      setError(errorText(e))
    } finally {
      setBusy(false)
    }
  }

  return (
    <Dialog
      icon="feedback"
      title={t.feedback.title}
      onClose={onClose}
      footer={
        <>
          <button type="button" className="btn sm" onClick={onClose} disabled={busy}>{t.common.cancel}</button>
          <button type="button" className="btn primary sm" onClick={submit} disabled={busy || message.trim().length < 5}>
            {busy ? t.feedback.sending : t.feedback.submit}
          </button>
        </>
      }
    >
      <p className="hint" style={{ marginTop: 0 }}>{t.feedback.sub}</p>

      <div className="field">
        <label>{t.feedback.kindLabel}</label>
        <div className="row" style={{ gap: 6, flexWrap: 'wrap' }}>
          {KINDS.map((k) => (
            <button
              key={k}
              type="button"
              className={`btn sm${kind === k ? ' primary' : ''}`}
              aria-pressed={kind === k}
              onClick={() => setKind(k)}
            >
              {t.feedback.kinds[k]}
            </button>
          ))}
        </div>
      </div>

      <div className="field">
        <label>{t.feedback.ratingLabel}</label>
        <div className="row" style={{ gap: 6 }}>
          {[1, 2, 3, 4, 5].map((n) => (
            <button
              key={n}
              type="button"
              className={`btn sm${rating === n ? ' primary' : ''}`}
              aria-pressed={rating === n}
              onClick={() => setRating(rating === n ? 0 : n)}
            >
              {n}★
            </button>
          ))}
        </div>
      </div>

      <div className="field">
        <label htmlFor="fb-message">{t.feedback.messageLabel}</label>
        <textarea
          id="fb-message"
          className="input"
          rows={5}
          maxLength={4000}
          value={message}
          onChange={(e) => setMessage(e.target.value)}
          placeholder={t.feedback.messagePlaceholder}
          style={{ resize: 'vertical', minHeight: 100 }}
        />
        <span className="hint" style={{ textAlign: 'right' }}>{message.length} / 4000</span>
      </div>

      <div className="field">
        <label htmlFor="fb-email">{t.feedback.emailLabel}</label>
        <input
          id="fb-email"
          type="email"
          className="input"
          value={email}
          onChange={(e) => setEmail(e.target.value)}
          placeholder={t.feedback.emailPlaceholder}
        />
      </div>

      <label className="row" style={{ gap: 8, alignItems: 'flex-start', cursor: 'pointer', fontSize: 12.5 }}>
        <input
          type="checkbox"
          checked={includeDiagnostics}
          onChange={(e) => setIncludeDiagnostics(e.target.checked)}
          style={{ marginTop: 2 }}
        />
        <span className="hint" style={{ margin: 0 }}>{t.feedback.includeDiag}</span>
      </label>

      {error && (
        <div className="banner danger" role="alert">
          <Icon name="alert" />
          <span className="grow">{error}</span>
        </div>
      )}
    </Dialog>
  )
}
