// SPDX-License-Identifier: AGPL-3.0-or-later
import { useCallback, useEffect, useState, type FormEvent } from 'react'
import { Api, copyText, service } from '../api'
import { t } from '../i18n'
import { errorText, relativeTime } from '../lib/format'
import { EmptyState } from '../components/empty-state'
import { Icon } from '../components/icons'
import { PageHead } from '../components/page-head'
import { useToast } from '../components/toast'

type FormatChoice = 'mp4' | 'best' | 'audio'

type HistoryItem = {
  id: string
  url: string
  title: string
  extractor: string
  format: FormatChoice
  files: string[]
  outDir: string
  usedProfile: string
  usedCookies: boolean
  usedProxy: boolean
  at: string
}

const HISTORY_KEY = 'anyprofile.media.history'
const OUTDIR_KEY = 'anyprofile.media.outDir'
const MAX_HISTORY = 30

function loadHistory(): HistoryItem[] {
  try {
    const raw = localStorage.getItem(HISTORY_KEY)
    const parsed = raw ? JSON.parse(raw) : []
    return Array.isArray(parsed) ? parsed : []
  } catch {
    return []
  }
}

function saveHistory(items: HistoryItem[]) {
  try {
    localStorage.setItem(HISTORY_KEY, JSON.stringify(items.slice(0, MAX_HISTORY)))
  } catch {
  }
}

function fileNameOf(path: string): string {
  const parts = path.split(/[/\\]/)
  return parts[parts.length - 1] || path
}

export function MediaPage({ profiles }: { profiles: service.ProfileRow[] }) {
  const [status, setStatus] = useState<service.MediaToolStatus | null>(null)
  const [url, setUrl] = useState('')
  const [format, setFormat] = useState<FormatChoice>('mp4')
  const [profileId, setProfileId] = useState('')
  const [outDir, setOutDir] = useState(() => {
    try { return localStorage.getItem(OUTDIR_KEY) || '' } catch { return '' }
  })
  const [playlist, setPlaylist] = useState(false)
  const [busy, setBusy] = useState<'download' | 'install' | ''>('')
  const [error, setError] = useState('')
  const [history, setHistory] = useState<HistoryItem[]>(loadHistory)
  const toast = useToast()

  const loadStatus = useCallback(() => {
    Api.MediaToolStatus()
      .then((st) => {
        setStatus(st)
        if (st.defaultDir) setOutDir(current => current || st.defaultDir)
      })
      .catch(() => {})
  }, [])

  useEffect(loadStatus, [loadStatus])

  const effectiveOutDir = outDir || status?.defaultDir || ''

  const installTool = async () => {
    setBusy('install')
    setError('')
    try {
      const st = await Api.InstallMediaTool()
      setStatus(st)
      toast.success(t.media.toolInstalled)
    } catch (e) {
      const msg = errorText(e)
      setError(msg)
      toast.error(msg)
    } finally {
      setBusy('')
    }
  }

  const pickFolder = async () => {
    try {
      const chosen = await Api.ChooseMediaDir()
      if (chosen) {
        setOutDir(chosen)
        try { localStorage.setItem(OUTDIR_KEY, chosen) } catch {}
      }
    } catch (e) {
      toast.error(errorText(e))
    }
  }

  const startDownload = async (e: FormEvent) => {
    e.preventDefault()
    const cleanURL = url.trim()
    if (!cleanURL || busy) return
    setBusy('download')
    setError('')
    try {
      const req = service.MediaDownloadRequest.createFrom({
        url: cleanURL,
        profile: profileId,
        outDir: effectiveOutDir,
        format,
        playlist,
      })
      const res = await Api.DownloadMedia(req)
      const item: HistoryItem = {
        id: `${Date.now()}-${Math.random().toString(36).slice(2, 7)}`,
        url: cleanURL,
        title: res.title || fileNameOf(res.files?.[0] ?? cleanURL),
        extractor: res.extractor || '',
        format,
        files: res.files ?? [],
        outDir: res.outDir || effectiveOutDir,
        usedProfile: res.usedProfile || '',
        usedCookies: !!res.usedCookies,
        usedProxy: !!res.usedProxy,
        at: new Date().toISOString(),
      }
      setHistory((prev) => {
        const next = [item, ...prev].slice(0, MAX_HISTORY)
        saveHistory(next)
        return next
      })
      setUrl('')
      loadStatus()
      toast.success(t.media.downloadedCount(item.files.length))
    } catch (err) {
      const msg = errorText(err)
      setError(msg)
      toast.error(msg)
    } finally {
      setBusy('')
    }
  }

  const reveal = async (path: string) => {
    try {
      await Api.RevealPath(path)
    } catch (e) {
      toast.error(errorText(e))
    }
  }

  const copyFilePath = async (path: string) => {
    try {
      await copyText(path)
      toast.success(t.media.pathCopied)
    } catch (e) {
      toast.error(errorText(e))
    }
  }

  const removeItem = (id: string) => {
    setHistory((prev) => {
      const next = prev.filter((item) => item.id !== id)
      saveHistory(next)
      return next
    })
  }

  const clearHistory = () => {
    setHistory([])
    saveHistory([])
  }

  return (
    <>
      <PageHead title={t.media.title} sub={t.media.sub}>
        {status && (
          status.installed ? (
            <span className="chip ok nodrag" title={status.path}>
              <span className="dot" />
              <span className="chiptext">{status.managed ? t.media.engineManaged : t.media.engineReady}</span>
            </span>
          ) : (
            <button type="button" className={`btn sm nodrag${busy === 'install' ? ' busy' : ''}`}
              aria-busy={busy === 'install'} disabled={!!busy} onClick={installTool}>
              <Icon name="download" className="icon sm" />
              {busy === 'install' ? t.media.installingEngine : t.media.installEngine}
            </button>
          )
        )}
        {effectiveOutDir && (
          <button type="button" className="btn nodrag" onClick={() => reveal(effectiveOutDir)}>
            <Icon name="external" className="icon sm" />
            {t.media.openFolder}
          </button>
        )}
      </PageHead>

      <div className="pagebody">
        <section className="card pad">
          <form className="media-form" onSubmit={startDownload}>
            <div className="media-url-row">
              <div className="field grow">
                <label className="label" htmlFor="media-url">{t.media.urlLabel}</label>
                <input
                  id="media-url"
                  type="url"
                  className="input"
                  value={url}
                  onChange={(e) => setUrl(e.target.value)}
                  placeholder={t.media.urlPlaceholder}
                  spellCheck={false}
                  autoComplete="off"
                  disabled={busy === 'download'}
                />
              </div>
              <button type="submit" className={`btn primary media-go${busy === 'download' ? ' busy' : ''}`}
                aria-busy={busy === 'download'} disabled={!!busy || !url.trim()}>
                <Icon name="download" />
                {busy === 'download' ? t.media.downloading : t.media.downloadBtn}
              </button>
            </div>

            <div className="media-controls">
              <div className="field">
                <span className="label">{t.media.formatLabel}</span>
                <div className="seg" role="group" aria-label={t.media.formatLabel}>
                  {(['mp4', 'best', 'audio'] as const).map((f) => (
                    <button key={f} type="button" aria-pressed={format === f} disabled={busy === 'download'} onClick={() => setFormat(f)}>
                      {t.media.formats[f]}
                    </button>
                  ))}
                </div>
              </div>

              <div className="field media-profile-field">
                <label className="label" htmlFor="media-profile">{t.media.profileLabel}</label>
                <select id="media-profile" className="select" value={profileId} disabled={busy === 'download'}
                  onChange={(e) => setProfileId(e.target.value)}>
                  <option value="">{t.media.noProfile}</option>
                  {profiles.map((p) => (
                    <option key={p.id} value={p.id}>
                      #{p.serial} {p.name}{p.state === 'running' ? ` (${t.media.runningTag})` : ''}
                    </option>
                  ))}
                </select>
              </div>

              <div className="field media-dir-field">
                <span className="label">{t.media.folderLabel}</span>
                <div className="media-dir-row">
                  <span className="media-path mono" title={effectiveOutDir}>{effectiveOutDir || '~/Downloads'}</span>
                  <button type="button" className="btn sm" disabled={busy === 'download'} onClick={pickFolder}>
                    {t.media.changeFolder}
                  </button>
                </div>
              </div>
            </div>

            <div className="media-foot">
              <label className="media-check">
                <input type="checkbox" checked={playlist} disabled={busy === 'download'} onChange={(e) => setPlaylist(e.target.checked)} />
                <span>{t.media.playlistLabel}</span>
              </label>
              <span className="muted media-hint">
                {profileId ? t.media.profileActiveHint : t.media.profileTip}
              </span>
            </div>

            {error && (
              <div className="banner danger" role="alert">
                <Icon name="alert" />
                <span className="grow selectable">{error}</span>
              </div>
            )}
          </form>
        </section>

        <section className="card fill">
          <div className="toolbar">
            <span className="media-hist-title">{t.media.recentTitle}</span>
            <span className="cnt">{history.length}</span>
            {history.length > 0 && (
              <button type="button" className="btn sm media-clear" onClick={clearHistory}>{t.media.clearHistory}</button>
            )}
          </div>
          <div className="tablewrap">
            {history.length === 0 ? (
              <EmptyState icon="download" title={t.media.emptyTitle} text={t.media.emptyText} />
            ) : (
              <table className="table media-table">
                <thead>
                  <tr>
                    <th>{t.media.colMedia}</th>
                    <th>{t.media.colSession}</th>
                    <th>{t.media.colFile}</th>
                    <th className="col-actions" />
                  </tr>
                </thead>
                <tbody>
                  {history.map((item) => {
                    const primaryFile = item.files[0] ?? item.outDir
                    return (
                      <tr key={item.id}>
                        <td className="cellname">
                          <b>{item.title}</b>
                          <span className="sub">
                            {[item.extractor, t.media.formats[item.format], relativeTime(item.at)].filter(Boolean).join(' · ')}
                          </span>
                        </td>
                        <td>
                          <div className="row" style={{ flexWrap: 'wrap', gap: 6 }}>
                            {item.usedProfile ? (
                              <span className="chip accent"><span className="chiptext">{item.usedProfile}</span></span>
                            ) : (
                              <span className="chip"><span className="chiptext">{t.media.directSession}</span></span>
                            )}
                            {item.usedCookies && <span className="chip ok"><span className="chiptext">{t.media.cookiesTag}</span></span>}
                            {item.usedProxy && <span className="chip"><span className="chiptext">{t.media.proxyTag}</span></span>}
                          </div>
                        </td>
                        <td className="mono media-file-cell" title={primaryFile}>
                          {fileNameOf(primaryFile)}
                          {item.files.length > 1 && <span className="muted"> (+{item.files.length - 1})</span>}
                        </td>
                        <td className="col-actions">
                          <span className="row">
                            <button type="button" className="btn sm" onClick={() => reveal(primaryFile)}>
                              <Icon name="external" className="icon sm" />{t.media.reveal}
                            </button>
                            <button type="button" className="btn sm" onClick={() => copyFilePath(primaryFile)} title={t.media.copyPath}>
                              <Icon name="copy" className="icon sm" />
                            </button>
                            <button type="button" className="chipx" aria-label={t.common.delete} onClick={() => removeItem(item.id)}>
                              <Icon name="x" />
                            </button>
                          </span>
                        </td>
                      </tr>
                    )
                  })}
                </tbody>
              </table>
            )}
          </div>
        </section>
      </div>
    </>
  )
}
