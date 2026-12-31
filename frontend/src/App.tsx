// SPDX-License-Identifier: AGPL-3.0-or-later
import { useEffect, useMemo, useRef, useState } from 'react'
import { Api, api, main, onDataChanged, onMenu, onProEvent, service } from './api'
import { catalogs, language, setLanguage, t, type Language } from './i18n'
import { applyTheme, readTheme, type ThemeChoice } from './lib/theme'
import { useProfiles } from './hooks/use-profiles'
import { useMobile } from './hooks/use-mobile'
import { countProfiles } from './lib/health'
import { nthRunning } from './lib/open-profiles'
import { tagCounts } from './lib/tags'
import { useSites } from './hooks/use-sites'
import { useUpdate } from './hooks/use-update'
import { Sidebar, type Page, type View } from './components/sidebar'
import { NewProfileDialog } from './components/new-profile-dialog'
import { Icon, LogoMark } from './components/icons'
import { ProfilesPage } from './pages/profiles-page'
import { ProxiesPage } from './pages/proxies-page'
import { MediaPage } from './pages/media-page'
import { MobilePage } from './pages/mobile-page'
import { ApkPage } from './pages/apk-page'
import { TrashPage } from './pages/trash-page'
import { ToolsDialog } from './components/tools-dialog'
import { FeedbackModal } from './components/feedback-modal'
import { SettingsPage } from './pages/settings-page'
import { scrollSettingsTo } from './lib/scroll'
import { WelcomePage } from './pages/welcome-page'
import { CommandPalette, type Command } from './components/command-palette'
import { ShortcutSheet } from './components/shortcut-sheet'
import { useToast } from './components/toast'
import { UpdateDialog } from './components/update-dialog'
import { HandoffBanner } from './components/handoff-banner'
import { registerShortcuts } from './lib/shortcuts'
import { errorText } from './lib/format'

export default function App() {
  const [page, setPage] = useState<Page>('profiles')
  const pageRef = useRef<Page>(page)
  pageRef.current = page
  const [view, setView] = useState<View>('all')
  const [creating, setCreating] = useState<number | false>(false)
  const [mobileCreateSeq, setMobileCreateSeq] = useState(0)
  const [apkCreateSeq, setApkCreateSeq] = useState(0)
  const [activeId, setActiveId] = useState<string | null>(null)
  const [onboarded, setOnboarded] = useState<boolean | null>(null)
  const [palette, setPalette] = useState(false)
  const [sheet, setSheet] = useState(false)
  const [toolsOpen, setToolsOpen] = useState(false)
  const [feedbackOpen, setFeedbackOpen] = useState(false)
  const [whatsNew, setWhatsNew] = useState<service.WhatsNew | null>(null)
  const [updateDialogOpen, setUpdateDialogOpen] = useState(false)
  const [checkUpdate, setCheckUpdate] = useState(0)
  const [update] = useUpdate()
  const toast = useToast()
  const [startupError, setStartupError] = useState('')
  const [fileVaultOn, setFileVaultOn] = useState(true)
  const [engines, setEngines] = useState<main.EngineInfo[] | null>(null)
  const [proxyCount, setProxyCount] = useState(0)
  const [apkCount, setApkCount] = useState(0)
  const [pro, setPro] = useState<service.ProStatus | null>(null)
  const [handoffs, setHandoffs] = useState<api.Handoff[]>([])
  const [theme, setTheme] = useState<ThemeChoice>(readTheme())
  const [lang, setLang] = useState<Language>(language)
  const [defaults, setDefaults] = useState<service.Defaults>(service.Defaults.createFrom({ site: 'other', proxy: 'auto', onOpen: 'start' }))
  const profiles = useProfiles()
  const openRows = useRef(profiles.rows)
  openRows.current = profiles.rows
  const mobile = useMobile()
  const { sites } = useSites()

  useEffect(() => applyTheme(theme), [theme])
  useEffect(() => toast.clearErrors(), [page, onboarded, toast])
  useEffect(() => {
    Api.StartupError().then(setStartupError)
    Api.Onboarded().then(setOnboarded).catch(() => setOnboarded(true))
    Api.FileVaultOn().then(setFileVaultOn)
  }, [])
  useEffect(() => {
    if (onboarded === null) return
    let cancelled = false
    let timer: ReturnType<typeof setTimeout> | undefined
    Promise.resolve(Api.SmokeMode?.()).then(async (isSmoke) => {
      if (!isSmoke || cancelled) return
      const target = await Promise.resolve((Api as unknown as { SmokePage?: () => Promise<string> }).SmokePage?.()).catch(() => '')
      if (cancelled) return
      if (target && ['profiles', 'mobile', 'apk', 'proxies', 'media', 'trash', 'settings'].includes(target)) {
        setPage(target as Page)
      }
      timer = setTimeout(() => {
        if (cancelled || typeof requestAnimationFrame !== 'function') return
        requestAnimationFrame(() => requestAnimationFrame(() => {
          if (!cancelled) {
            void Api.ReportSmokeResult?.(true, `mounted onboarded=${String(onboarded)} page=${pageRef.current}`)
          }
        }))
      }, target ? 250 : 0)
    }).catch(() => {})
    return () => {
      cancelled = true
      if (timer !== undefined) clearTimeout(timer)
    }
  }, [onboarded])
  const refreshEngines = () => {
    Api.Defaults().then(setDefaults).catch(() => {})
    Api.Engines().then(setEngines).catch(() => {})
  }
  const refreshSettings = () => {
    refreshEngines()
    Api.Language().then((l) => {
      const next = (l === 'vi' || l === 'en') ? (l as Language) : 'en'
      setLanguage(next)
      setLang(next)
    }).catch(() => {})
  }
  useEffect(refreshSettings, [])
  useEffect(() => onDataChanged(['settings'], refreshSettings), [])
  useEffect(() => onDataChanged(['engines'], refreshEngines), [])
  const refreshProxies = () => { Api.ListProxies().then((p) => setProxyCount((p ?? []).length)).catch(() => {}) }
  useEffect(refreshProxies, [])
  useEffect(() => onDataChanged(['proxies'], refreshProxies), [])
  const refreshAPKs = () => { Api.ListAPKs().then((a) => setApkCount((a ?? []).length)).catch(() => {}) }
  useEffect(refreshAPKs, [])
  useEffect(() => onDataChanged(['apk'], refreshAPKs), [])
  useEffect(() => { Api.ProStatus().then(setPro).catch(() => {}) }, [])
  useEffect(() => onDataChanged(['pro'], () => { Api.ProStatus().then(setPro).catch(() => {}) }), [])
  useEffect(() => onProEvent(() => { Api.ProStatus().then(setPro).catch(() => {}) }), [])
  const refreshHandoffs = () => { Api.ActiveHandoffs().then((h) => setHandoffs(h ?? [])).catch(() => {}) }
  useEffect(refreshHandoffs, [])
  useEffect(() => onDataChanged(['handoff'], refreshHandoffs), [])

  const counts = useMemo(() => countProfiles(profiles.rows), [profiles.rows])

  const focusSearch = () => {
    setPage('profiles')
    setTimeout(() => document.getElementById('profile-search')?.focus(), 0)
  }
  useEffect(() => { Api.TakeWhatsNew().then((w) => { if (w.version) setWhatsNew(w) }).catch(() => {}) }, [])
  useEffect(() => onMenu((what) => {
    setPage('settings')
    if (what === 'check-update') setCheckUpdate((n) => n + 1)
  }), [])
  const createForCurrentTab = () => {
    if (pageRef.current === 'mobile') setMobileCreateSeq((n) => n + 1)
    else if (pageRef.current === 'apk') setApkCreateSeq((n) => n + 1)
    else setCreating(1)
  }
  useEffect(() => registerShortcuts([
    { combo: 'mod+k', global: true, run: () => setPalette(true) },
    { combo: 'mod+n', run: createForCurrentTab },
    { combo: 'mod+f', run: focusSearch },
    { combo: '/', run: focusSearch },
    { combo: '?', run: () => setSheet(true) },
    ...Array.from({ length: 9 }, (_, i) => ({
      combo: `mod+${i + 1}`,
      run: () => {
        const row = nthRunning(openRows.current, i + 1)
        if (row) Api.FocusProfile(row.id)
      },
    })),
  ]), [])
  const tags = useMemo(() => tagCounts(profiles.rows), [profiles.rows])

  const engineCounts = useMemo(() => {
    const c: Record<string, number> = {}
    for (const r of profiles.rows) c[r.engine] = (c[r.engine] ?? 0) + 1
    return c
  }, [profiles.rows])

  const siteCounts = useMemo(() => {
    const m = new Map<string, number>()
    for (const r of profiles.rows) for (const id of r.sites) m.set(id, (m.get(id) ?? 0) + 1)
    return m
  }, [profiles.rows])

  if (startupError) {
    return (
      <main className="app" style={{ alignItems: 'center', justifyContent: 'center' }}>
        <section className="card pad drag" style={{ width: 520 }}>
          <span className="row"><LogoMark /><b>{t.appName}</b></span>
          <h2>{t.system.startupFailed}</h2>
          <div className="banner danger"><Icon name="alert" /><span className="grow selectable">{startupError}</span></div>
        </section>
      </main>
    )
  }

  const changeLanguage = async (l: Language) => {
    try {
      await Api.SetLanguage(l)
      setLanguage(l)
      setLang(l)
    } catch {
    }
  }

  if (onboarded === null) return null
  if (!onboarded) {
    return (
      <div className="app">
        <WelcomePage sites={sites} fileVaultOn={fileVaultOn} lang={lang} onLanguage={changeLanguage}
          onDone={(id) => { setOnboarded(true); setPage('profiles'); setView('all'); setActiveId(id); profiles.reload(); refreshEngines(); refreshProxies() }} />
      </div>
    )
  }

  const defaultEngine = engines?.find((e) => e.default)
  const engineReady = !!defaultEngine?.installed
  const engineName = defaultEngine ? (t.engines.names[defaultEngine.engine] ?? defaultEngine.engine) : ''
  const navigate = (p: Page, v?: View) => { setPage(p); if (v) setView(v) }
  const newProfile = () => setCreating(1)
  const cycleTheme = () => setTheme(theme === 'system' ? 'light' : theme === 'light' ? 'dark' : 'system')
  const actions: Command[] = [
    { id: 'new', label: t.palette.newProfile, icon: 'plus', run: newProfile },
    { id: 'several', label: t.palette.createSeveral, icon: 'plus', run: () => setCreating(5) },
    { id: 'proxies', label: t.palette.addProxies, icon: 'proxy', run: () => { setPage('proxies'); setTimeout(() => document.getElementById('proxy-paste')?.focus(), 0) } },
    { id: 'check', label: t.palette.checkProxies, icon: 'refresh', run: () => { toast.info(t.palette.checking); Api.CheckAllProxies().then((n) => n > 0 ? toast.error(t.proxies.failedCount(n)) : toast.success(t.proxies.allOk)).catch((e) => toast.error(errorText(e))) } },
    { id: 'settings', label: t.palette.openSettings, icon: 'settings', run: () => setPage('settings') },
    { id: 'check-update', label: t.palette.checkUpdates, icon: 'download', run: () => { setPage('settings'); setCheckUpdate((n) => n + 1) } },
    { id: 'arrange', label: t.palette.arrange, icon: 'monitor', run: () => { Api.ArrangeWindows().then((n) => toast.success(t.profiles.arranged(n))).catch((e) => toast.error(errorText(e))) } },
    { id: 'theme', label: t.palette.switchTheme, icon: 'moon', run: cycleTheme },
    { id: 'language', label: t.palette.switchLanguage, icon: 'settings', run: () => changeLanguage(lang === 'en' ? 'vi' : 'en') },
    { id: 'keys', label: t.palette.shortcuts, icon: 'settings', run: () => setSheet(true) },
  ]
  const places: Command[] = [
    { id: 'all', label: t.nav.all, icon: 'profiles', run: () => navigate('profiles', 'all') },
    { id: 'mobile', label: t.nav.mobile, icon: 'mobile', run: () => setPage('mobile') },
    { id: 'apk', label: t.nav.apk, icon: 'apk', run: () => setPage('apk') },
    { id: 'running', label: t.nav.running, icon: 'running', run: () => navigate('profiles', 'running') },
    { id: 'attention', label: t.nav.attention, icon: 'alert', run: () => navigate('profiles', 'attention') },
    { id: 'proxies', label: t.nav.proxies, icon: 'proxy', run: () => setPage('proxies') },
    { id: 'media', label: t.nav.media, icon: 'download', run: () => setPage('media') },
    { id: 'trash', label: t.nav.trash, icon: 'trash', run: () => setPage('trash') },
    { id: 'tools', label: t.nav.tools, icon: 'spark', run: () => setToolsOpen(true) },
    { id: 'settings', label: t.nav.settings, icon: 'settings', run: () => setPage('settings') },
  ]
  const openProfile = (id: string) => { setPage('profiles'); setActiveId(id) }
  const openSettings = (id?: string) => { setPage('settings'); if (id) setTimeout(() => scrollSettingsTo(id), 50) }
  const launchProfile = (row: service.ProfileRow) => {
    if (row.state !== 'running' && row.state !== 'stopped') return
    const go = row.state === 'running' ? Api.FocusProfile(row.id) : Api.StartProfile(row.id)
    Promise.resolve(go).catch((e: unknown) => toast.error(errorText(e)))
  }
  return (
    <div className={`app${pro?.active ? ' is-pro' : ''}`} key={lang}>
      <Sidebar page={page} view={view} counts={counts} tags={tags} sites={sites} siteCounts={siteCounts} proxyCount={proxyCount} mobileCount={mobile.rows.length} apkCount={apkCount}
        pro={pro}
        update={update}
        engineReady={engineReady}
        engineLabel={defaultEngine ? (engineReady ? t.engines.ready(engineName, defaultEngine.version) : t.engines.missing(engineName)) : ''}
        onNavigate={navigate} onNewProfile={createForCurrentTab} onOpenUpdate={() => setUpdateDialogOpen(true)} onOpenFeedback={() => setFeedbackOpen(true)} />
      <main className="main">
        <HandoffBanner handoffs={handoffs} onChanged={refreshHandoffs} onError={(e) => toast.error(errorText(e))} />
        {page === 'profiles' && (
          <ProfilesPage rows={profiles.rows} sites={sites} view={view} engineReady={engines === null || engineReady}
            fileVaultOn={fileVaultOn} error={profiles.error} setError={profiles.setError} reload={profiles.reload}
            onNew={newProfile} onNeedEngine={() => setPage('settings')} onOpenSettings={openSettings} onClearView={() => setView('all')} onView={setView}
            activeId={activeId} setActiveId={setActiveId} />
        )}
        {page === 'mobile' && <MobilePage mobile={mobile} createSeq={mobileCreateSeq} onOpenPro={() => openSettings('settings-pro')} onOpenSettings={() => openSettings()} />}
        {page === 'apk' && <ApkPage mobile={mobile} createSeq={apkCreateSeq} onOpenPro={() => openSettings('settings-pro')} onOpenMobile={() => setPage('mobile')} onChanged={refreshAPKs} />}
        {page === 'proxies' && <ProxiesPage onChanged={() => { refreshProxies(); profiles.reload(); mobile.reload() }} />}
        {page === 'media' && <MediaPage profiles={profiles.rows} />}
        {page === 'trash' && <TrashPage onChanged={() => { profiles.reload(); mobile.reload(); refreshAPKs() }} />}
        {page === 'settings' && (
          <SettingsPage mobile={mobile} engines={engines ?? []} engineCounts={engineCounts} defaults={defaults} onEnginesChanged={refreshEngines} theme={theme} onTheme={setTheme} fileVaultOn={fileVaultOn}
            lang={lang} onLanguage={changeLanguage} openProfiles={profiles.rows.filter((r) => r.state === 'running').length} checkUpdate={checkUpdate}
            onOpenTools={() => setToolsOpen(true)} />
        )}
      </main>
      {toolsOpen && <ToolsDialog onClose={() => setToolsOpen(false)}
        onOpenPro={pro && !pro.active ? () => { setToolsOpen(false); openSettings('settings-pro') } : undefined} />}
      {feedbackOpen && <FeedbackModal page={page} onClose={() => setFeedbackOpen(false)} />}
      {updateDialogOpen && update?.available && (
        <UpdateDialog mode="available" status={update}
          openProfiles={profiles.rows.filter((r) => r.state === 'running').length}
          onClose={() => setUpdateDialogOpen(false)} />
      )}
      {whatsNew && (
        <UpdateDialog mode="whats-new" version={whatsNew.version} notes={whatsNew.notes} lang="en"
          status={update}
          openProfiles={profiles.rows.filter((r) => r.state === 'running').length}
          onClose={() => setWhatsNew(null)} />
      )}
      {palette && (
        <CommandPalette profiles={profiles.rows} actions={actions} places={places} onOpenProfile={openProfile}
          onLaunchProfile={launchProfile} onClose={() => setPalette(false)} />
      )}
      {sheet && <ShortcutSheet onClose={() => setSheet(false)} />}
      {creating !== false && (
        <NewProfileDialog initialCount={creating} defaultSite={view.startsWith('site:') ? view.slice(5) : defaults.site} defaults={defaults} sites={sites}
          onClose={() => setCreating(false)}
          onCreated={() => { setCreating(false); setPage('profiles'); profiles.reload(); refreshProxies() }} />
      )}
    </div>
  )
}
