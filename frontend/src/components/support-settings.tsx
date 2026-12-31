// SPDX-License-Identifier: AGPL-3.0-or-later
import { useState } from 'react'
import { Api } from '../api'
import { t } from '../i18n'
import { errorText } from '../lib/format'
import { FeedbackModal } from './feedback-modal'
import { Icon } from './icons'
import { useToast } from './toast'

export function SupportSettings() {
  const [error, setError] = useState('')
  const [feedbackOpen, setFeedbackOpen] = useState(false)
  const toast = useToast()
  const copy = async () => {
    setError('')
    try { await Api.CopyDiagnostics(); toast.success(t.support.copied) } catch (e) { setError(errorText(e)) }
  }
  return (
    <div className="field">
      <span className="row" style={{ gap: 8, flexWrap: 'wrap' }}>
        <button type="button" className="btn primary sm" onClick={() => setFeedbackOpen(true)}>
          <Icon name="feedback" className="icon sm" />{t.support.sendFeedback}
        </button>
        <button type="button" className="btn sm" onClick={copy}>
          <Icon name="copy" className="icon sm" />{t.support.copy}
        </button>
      </span>
      <span className="hint">{t.support.hint}</span>
      {error && <div className="banner danger" role="alert"><Icon name="alert" /><span className="grow">{error}</span></div>}
      {feedbackOpen && <FeedbackModal page="settings" onClose={() => setFeedbackOpen(false)} />}
    </div>
  )
}
