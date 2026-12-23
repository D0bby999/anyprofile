// SPDX-License-Identifier: AGPL-3.0-or-later
import { useCallback, useEffect, useRef, useState } from 'react'
import { Api, service, store } from '../api'
import { t } from '../i18n'
import { errorText, relativeTime } from '../lib/format'
import { machineLabel } from '../lib/persona'
import { useSites } from '../hooks/use-sites'
import { EmptyState } from '../components/empty-state'
import { Icon } from '../components/icons'
import { SiteBadges } from '../components/site-glyph'
import { PageHead } from '../components/page-head'
import { useToast } from '../components/toast'
import { useConfirm } from '../components/confirm'

export function TrashPage({ onChanged }: { onChanged: () => void }) {
  const [rows, setRows] = useState<service.ProfileRow[]>([])
  const [devices, setDevices] = useState<service.MobileRow[]>([])
  const [apks, setApks] = useState<store.MobileAPK[]>([])
  const [apkAccounts, setApkAccounts] = useState<service.APKAccountRow[]>([])
  const [error, setError] = useState('')
  const pendingRef = useRef<Set<string>>(new Set())
  const { sites } = useSites()
  const toast = useToast()
  const confirm = useConfirm()

  const load = useCallback(() => {
    const trashed = store.ProfileFilter.createFrom({ query: '', tag: '', trashed: true })
    Api.ListProfiles(trashed)
      .then((r) => setRows((r ?? []).filter((x) => !pendingRef.current.has(`profile:${x.id}`))))
      .catch((e) => setError(errorText(e)))
    Api.ListMobileDevices(trashed)
      .then((r) => setDevices((r ?? []).filter((x) => !pendingRef.current.has(`mobile:${x.id}`))))
      .catch((e) => setError(errorText(e)))
    Api.ListTrashedAPKs?.()
      .then((r) => setApks((r ?? []).filter((x) => !pendingRef.current.has(`apk:${x.package}`))))
      .catch((e) => setError(errorText(e)))
    Api.ListTrashedAPKAccounts?.()
      .then((r) => setApkAccounts((r ?? []).filter((x) => !pendingRef.current.has(`apk-acc:${x.id}`))))
      .catch((e) => setError(errorText(e)))
  }, [])
  useEffect(load, [load])

  const removeOptimistic = (key: string) => {
    const [kind, id] = key.split(/:(.+)/)
    if (kind === 'profile') setRows((cur) => cur.filter((x) => x.id !== id))
    else if (kind === 'mobile') setDevices((cur) => cur.filter((x) => x.id !== id))
    else if (kind === 'apk') setApks((cur) => cur.filter((x) => x.package !== id))
    else if (kind === 'apk-acc') setApkAccounts((cur) => cur.filter((x) => x.id !== id))
  }

  const run = async (key: string, fn: () => Promise<unknown>) => {
    if (pendingRef.current.has(key)) return
    pendingRef.current.add(key)
    removeOptimistic(key)
    let failed = false
    try {
      await fn()
    } catch (e) {
      failed = true
      toast.error(errorText(e))
    } finally {
      pendingRef.current.delete(key)
      if (failed || pendingRef.current.size === 0) {
        load()
      }
      onChanged()
    }
  }

  const isEmpty = rows.length === 0 && devices.length === 0 && apks.length === 0 && apkAccounts.length === 0
  const multiSection = [rows.length > 0, devices.length > 0, apks.length > 0, apkAccounts.length > 0].filter(Boolean).length > 1

  return (
    <>
      <PageHead title={t.trash.title} sub={t.trash.total(rows.length, devices.length, apks.length, apkAccounts.length)} />
      <div className="pagebody">
        {error && <div className="banner danger" role="alert"><Icon name="alert" /><span className="grow">{error}</span></div>}
        <section className="card fill">
          <div className="tablewrap">
            {isEmpty ? <EmptyState icon="trash" title={t.trash.emptyTitle} text={t.trash.emptyText} /> : rows.length > 0 && (
              <table className="table">
                {multiSection && <caption className="tablecap">{t.trash.profilesTitle}</caption>}
                <tbody>
                  {rows.map((r) => (
                    <tr key={r.id}>
                      <td className="cellname"><b>{r.name}</b><span className="sub">{machineLabel(r)}</span></td>
                      <td><SiteBadges ids={r.sites} sites={sites} /></td>
                      <td className="muted">{t.trash.deletedAgo(relativeTime(r.deletedAt))}</td>
                      <td className="col-actions"><span className="row">
                        <button className="btn sm" onClick={() => run(`profile:${r.id}`, () => Api.RestoreProfile(r.id))}><Icon name="restore" className="icon sm" />{t.trash.restore}</button>
                        <button className="btn sm danger" onClick={async () => { if (await confirm({ ...t.confirm.purge(r.name), danger: true })) run(`profile:${r.id}`, () => Api.PurgeProfile(r.id)) }}>
                          <Icon name="trash" className="icon sm" />{t.trash.purge}
                        </button>
                      </span></td>
                    </tr>
                  ))}
                </tbody>
              </table>
            )}
            {devices.length > 0 && (
              <table className="table">
                <caption className="tablecap">{t.trash.mobileTitle}</caption>
                <tbody>
                  {devices.map((d) => (
                    <tr key={d.id}>
                      <td className="cellname"><b>{d.name}</b><span className="sub">#{d.serial} · {d.ramMb / 1024} GB</span></td>
                      <td className="muted">{t.trash.deletedAgo(relativeTime(d.deletedAt))}</td>
                      <td className="col-actions"><span className="row">
                        <button className="btn sm" onClick={() => run(`mobile:${d.id}`, () => Api.RestoreMobileDevice(d.id))}><Icon name="restore" className="icon sm" />{t.trash.restore}</button>
                        <button className="btn sm danger" onClick={async () => { if (await confirm({ ...t.confirm.purgeMobile(d.name), danger: true })) run(`mobile:${d.id}`, () => Api.PurgeMobileDevice(d.id)) }}>
                          <Icon name="trash" className="icon sm" />{t.trash.purge}
                        </button>
                      </span></td>
                    </tr>
                  ))}
                </tbody>
              </table>
            )}
            {apks.length > 0 && (
              <table className="table">
                <caption className="tablecap">{t.trash.apksTitle}</caption>
                <tbody>
                  {apks.map((a) => (
                    <tr key={a.package}>
                      <td className="cellname">
                        <b>{a.label}</b>
                        <span className="sub">{a.package}{a.versionName ? ` · v${a.versionName}` : ''}</span>
                      </td>
                      <td className="muted">{t.trash.deletedAgo(relativeTime(a.deletedAt))}</td>
                      <td className="col-actions"><span className="row">
                        <button className="btn sm" onClick={() => run(`apk:${a.package}`, () => Api.RestoreAPK(a.package))}><Icon name="restore" className="icon sm" />{t.trash.restore}</button>
                        <button className="btn sm danger" onClick={async () => { if (await confirm({ ...t.confirm.purgeApk(a.label), danger: true })) run(`apk:${a.package}`, () => Api.PurgeAPK(a.package)) }}>
                          <Icon name="trash" className="icon sm" />{t.trash.purge}
                        </button>
                      </span></td>
                    </tr>
                  ))}
                </tbody>
              </table>
            )}
            {apkAccounts.length > 0 && (
              <table className="table">
                <caption className="tablecap">{t.trash.apkAccountsTitle}</caption>
                <tbody>
                  {apkAccounts.map((acc) => (
                    <tr key={acc.id}>
                      <td className="cellname">
                        <b>{acc.name}</b>
                        <span className="sub">{acc.package}</span>
                      </td>
                      <td className="muted">{t.trash.deletedAgo(relativeTime(acc.deletedAt))}</td>
                      <td className="col-actions"><span className="row">
                        <button className="btn sm" onClick={() => run(`apk-acc:${acc.id}`, () => Api.RestoreAPKAccount(acc.id))}><Icon name="restore" className="icon sm" />{t.trash.restore}</button>
                        <button className="btn sm danger" onClick={async () => { if (await confirm({ ...t.confirm.purgeApkAccount(acc.name), danger: true })) run(`apk-acc:${acc.id}`, () => Api.PurgeAPKAccount(acc.id)) }}>
                          <Icon name="trash" className="icon sm" />{t.trash.purge}
                        </button>
                      </span></td>
                    </tr>
                  ))}
                </tbody>
              </table>
            )}
          </div>
        </section>
      </div>
    </>
  )
}
