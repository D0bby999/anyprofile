// SPDX-License-Identifier: AGPL-3.0-or-later
import { useEffect, useState } from 'react'
import { Api, onUpdateProgress } from '../api'
import { t } from '../i18n'
import { errorText, formatDate, relativeTime } from '../lib/format'
import { parseReleaseNotes } from '../lib/release-notes'
import { scrollSettingsTo } from '../lib/scroll'
import { useUpdate } from '../hooks/use-update'
import { useConfirm } from './confirm'
import { Icon, LogoMark } from './icons'
import { UpdateDialog } from './update-dialog'

function previewLine(notes: string, version: string): string {
  const blocks = parseReleaseNotes(notes, version)
  for (const b of blocks) {
    if (b.kind === 'paragraph') return b.text
    if (b.kind === 'list' && b.items[0]) {
      return b.items[0].lead ? `${b.items[0].lead}: ${b.items[0].text}` : b.items[0].text
    }
  }
  return ''
}

/** Settings -> Version: running version, last check timestamp, and update controls.
 *  checkToken changes when the menu bar or command palette asks to check for updates. */
export function UpdateSettings({ openProfiles, checkToken = 0 }: { openProfiles: number; checkToken?: number }) {
  const [st, setSt] = useUpdate()
  const [busy, setBusy] = useState<'' | 'check' | 'install'>('')
  const [progress, setProgress] = useState<[number, number] | null>(null)
  const [error, setError] = useState('')
  const [checked, setChecked] = useState(false)
  const [notesOpen, setNotesOpen] = useState(false)
  const confirm = useConfirm()

  useEffect(() => onUpdateProgress((done, total) => setProgress([done, total])), [])
  useEffect(() => {
    if (!checkToken) return
    scrollSettingsTo('settings-update', 'center')
    check()
  }, [checkToken])
  if (!st) return null

  async function check() {
    setBusy('check'); setError('')
    try { setSt(await Api.CheckUpdate()); setChecked(true) } catch (e) { setError(errorText(e)) } finally { setBusy('') }
  }
  const install = async () => {
    if (!(await confirm(t.update.confirm(st.latest)))) return
    setBusy('install'); setError(''); setProgress(null)
    try { await Api.InstallUpdate() } catch (e) { setError(errorText(e)); setBusy('') }
  }
  const auto = async (on: boolean) => {
    try { await Api.SetUpdateAuto(on); setSt({ ...st, auto: on }) } catch (e) { setError(errorText(e)) }
  }
  const pct = progress && progress[1] > 0 ? Math.min(100, Math.round((progress[0] / progress[1]) * 100)) : null
  const summary = st.notes ? previewLine(st.notes, st.latest) : ''

  return (
    <div className="field">
      <div className="upd-head-row">
        <div className="upd-head-id">
          <span className="upd-mini-icon"><LogoMark /></span>
          <span className="upd-head-ver mono">{t.update.current(st.current)}</span>
          {!st.available && checked && (
            <span className="chip ok"><span className="dot" />{t.update.upToDate}</span>
          )}
        </div>
        <span className="row">
          {st.checkedAt && <span className="upd-checked">{t.update.lastChecked(relativeTime(st.checkedAt))}</span>}
          <button type="button" className="btn sm" disabled={busy !== ''} onClick={check}>
            <Icon name="refresh" className="icon xs" />
            {busy === 'check' ? t.update.checking : t.update.check}
          </button>
        </span>
      </div>

      {st.available && (
        <div className={`upd-card${st.ready ? ' ready' : ''}`} role="status">
          <div className="upd-card-top">
            <div className="upd-card-title">
              <span className={`upd-dot${st.ready ? ' ready' : ''}`} aria-hidden="true" />
              <b>{st.ready ? t.update.ready(st.latest) : t.update.available(st.latest)}</b>
              {st.date && <span className="upd-date">{formatDate(st.date)}</span>}
            </div>
            <button type="button" className="btn ghost sm" onClick={() => setNotesOpen(true)}>
              {t.update.viewNotes}
            </button>
          </div>
          {summary && <p className="upd-card-summary">{summary}</p>}
          {busy === 'install' && (
            <div className="upd-progress-wrap" role="progressbar" aria-valuenow={pct ?? undefined} aria-valuemin={0} aria-valuemax={100}>
              <div className="upd-progress-track">
                <div className={`upd-progress-bar${pct === null ? ' indet' : ''}`} style={pct !== null ? { width: `${pct}%` } : undefined} />
              </div>
              <span className="upd-progress-pct mono">{pct === null ? t.update.installing : `${pct}%`}</span>
            </div>
          )}
          <div className="upd-card-actions">
            <button type="button" className="btn sm primary" disabled={busy !== '' || openProfiles > 0} onClick={install}>
              {busy === 'install' ? (pct === null ? t.update.installing : t.update.downloading(pct)) : st.ready ? t.update.restart : t.update.install}
            </button>
            {openProfiles > 0 && <span className="hint">{t.update.closeFirst(openProfiles)}</span>}
          </div>
        </div>
      )}

      <div className="seg" role="group" aria-label={t.update.autoLabel}>
        <button type="button" aria-pressed={!st.auto} onClick={() => auto(false)}>{t.update.autoOff}</button>
        <button type="button" aria-pressed={st.auto} onClick={() => auto(true)}>{t.update.autoOn}</button>
      </div>
      <span className="hint">{t.update.hint}</span>
      {error && <div className="banner danger" role="alert"><Icon name="alert" /><span className="grow">{error}</span></div>}

      {notesOpen && st.available && (
        <UpdateDialog mode="available" status={st} openProfiles={openProfiles} onClose={() => setNotesOpen(false)} />
      )}
    </div>
  )
}
