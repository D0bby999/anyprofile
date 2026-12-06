// SPDX-License-Identifier: AGPL-3.0-or-later

package main

import (
	"context"
	"errors"
	"fmt"
	"io"
	"log/slog"
	"os"
	"path/filepath"
	goruntime "runtime"
	"sort"
	"sync"
	"time"

	"github.com/D0bby999/anyprofile/internal/agent"
	"github.com/D0bby999/anyprofile/internal/engine"
	"github.com/D0bby999/anyprofile/internal/engine/anybrowser"
	"github.com/D0bby999/anyprofile/internal/engine/apostate"
	"github.com/D0bby999/anyprofile/internal/engine/fury"
	"github.com/D0bby999/anyprofile/internal/launcher"
	"github.com/D0bby999/anyprofile/internal/mobile"
	"github.com/D0bby999/anyprofile/internal/netproxy"
	"github.com/D0bby999/anyprofile/internal/paths"
	"github.com/D0bby999/anyprofile/internal/secrets"
	"github.com/D0bby999/anyprofile/internal/service"
	"github.com/D0bby999/anyprofile/internal/store"
	"github.com/D0bby999/anyprofile/internal/update"
	"github.com/wailsapp/wails/v2/pkg/runtime"
)

// App owns the services and is the only struct bound to the frontend.
// Its methods are thin: logic lives in package service.
type App struct {
	ctx     context.Context
	svc     *service.Service
	engines map[string]engine.Engine
	// fury stays reachable on its own for LocaleFor and Personas: both use the
	// bundled fury-config helper and work before any engine is installed.
	fury         *fury.Fury
	startErr     error
	api          apiState
	shutdownOnce sync.Once
	// agent is what the MCP endpoint knows of each browser; it lives as long
	// as the app, across restarts of the API server.
	agent *agent.Hub
	// backupFile is the backup chosen for a restore; the path stays in Go.
	backupMu   sync.Mutex
	backupFile string
	// proWait stops the wait for a purchase started in Settings → Pro.
	proMu   sync.Mutex
	proWait *purchaseWait
}

func NewApp() *App { return &App{} }

func (a *App) startup(ctx context.Context) {
	a.ctx = ctx
	if err := a.init(); err != nil {
		a.startErr = err
		return
	}
	if pkg := launchAPKArg(os.Args); pkg != "" {
		go func() { _ = a.LaunchAPK(pkg, "") }()
	}
}

func (a *App) init() error {
	dirs, err := paths.Default()
	if err != nil {
		return err
	}
	relativeOverride := os.Getenv(paths.EnvDataDir) != "" && !filepath.IsAbs(os.Getenv(paths.EnvDataDir))
	if err := dirs.Ensure(); err != nil {
		return err
	}
	log := openLog(dirs)
	if relativeOverride {
		log.Warn("ignoring a relative data directory override", "env", paths.EnvDataDir)
	}
	cfgBin, err := furyConfigPath()
	if err != nil {
		return err
	}
	st, err := store.Open(dirs.DB(), dirs.Backups())
	if err != nil {
		return fmt.Errorf("open database: %w", err)
	}
	if err := st.BackupDaily(dirs.Backups(), time.Now()); err != nil {
		log.Warn("daily database backup", "err", err)
	}
	a.fury = fury.New(dirs, cfgBin)
	if err := a.fury.CleanStale(); err != nil {
		log.Warn("clean stale engine files", "err", err)
	}
	ap := anybrowser.New(dirs)
	if err := ap.CleanStale(); err != nil {
		log.Warn("clean stale engine files", "engine", "anybrowser", "err", err)
	}
	upstream := apostate.New(dirs)
	if err := upstream.CleanStale(); err != nil {
		log.Warn("clean stale engine files", "engine", "apostate", "err", err)
	}
	// One catalog for all engines: compiled-in releases plus the signed list
	// from latest.json once LoadEngineList or an update check adds it.
	builtins := append(anybrowser.Builtin(), apostate.Builtin()...)
	builtins = append(builtins, fury.Builtin()...)
	cat := engine.NewCatalog(update.Current, append(builtins, mobileBuiltin()...)...)
	ap.SetCatalog(cat)
	upstream.SetCatalog(cat)
	a.fury.SetCatalog(cat)
	a.engines = map[string]engine.Engine{"anybrowser": ap, "apostate": upstream}
	if furyRuns {
		a.engines["fury"] = a.fury
	}
	// One Keychain item for every secret, read now: on macOS a new build
	// asks once, at launch, instead of per secret when a profile closes.
	// Secrets kept as their own items before move in now too.
	sec := secrets.NewVault(dirs.Vault(), secrets.Keychain{})
	go func() {
		if err := sec.Unlock(); err != nil {
			log.Warn("unlock secrets", "err", err)
		} else if err := sec.MoveIn(); err != nil {
			log.Warn("move secrets into the vault", "err", err)
		}
	}()
	l := launcher.New(st, sec, dirs, engineList(a.engines),
		func(in launcher.Info) {
			if a.ctx != nil {
				runtime.EventsEmit(a.ctx, "launch:changed", in)
			}
			if in.State == launcher.Stopped {
				a.releaseLease("profile:" + in.ProfileID)
			}
			a.updateTray()
		}, log)
	l.Capture = true
	l.Screen = launcher.WorkArea
	l.CheckExit = netproxy.Check
	l.OnData = func(kind string) { runtime.EventsEmit(a.ctx, "data:changed", kind) }
	a.svc = &service.Service{Dirs: dirs, Store: st, Secrets: sec, Launcher: l, Log: log,
		Engines: a.engines, Preferred: "anybrowser", Catalog: cat,
		OnChange: func(kind string) { runtime.EventsEmit(a.ctx, "data:changed", kind) },
		OnAPKProgress: func(pkg, phase string, done, total int64) {
			runtime.EventsEmit(a.ctx, "apk:progress", map[string]any{"package": pkg, "phase": phase, "done": done, "total": total})
		},
		CheckProxy:       netproxy.Check,
		BrowserCookieKey: browserCookieKey(),
		Locale: func(ctx context.Context, cc string) (string, []string, error) {
			loc, err := a.fury.LocaleFor(ctx, cc)
			return loc.UILocale, loc.Languages, err
		}}
	mobileUpdate := make(chan struct{}, 1)
	wakeMobileUpdate := func() {
		select {
		case mobileUpdate <- struct{}{}:
		default:
		}
	}
	if drv := mobileDriver(dirs, log, cat); drv != nil {
		a.svc.Mobile = mobile.NewManager(drv, st, log,
			func(in mobile.Info) {
				if a.ctx != nil {
					runtime.EventsEmit(a.ctx, "mobile:changed", in)
				}
				if in.State == mobile.Stopped {
					a.releaseLease("device:" + in.DeviceID)
				}
				a.updateTray()
				if in.State == mobile.Stopped && a.svc.Mobile.Running() == 0 {
					wakeMobileUpdate()
				}
			})
		a.svc.RestoreMobileEngineDefault()
		a.svc.OfferMobileRuntime()
		a.svc.InitMobileRuntimeHooks(a.ctx)
	}
	l.BeforeStart, l.AfterExit = a.svc.BeforeLaunch, a.svc.AfterExit
	a.svc.ApplyLaunchCeiling()
	a.svc.LoadEngineList()
	go a.svc.PruneEngines(context.Background())
	go func() {
		prune := func() {
			a.svc.PruneSnapshots()
			a.svc.PruneLogs(14 * 24 * time.Hour)
			a.svc.PruneUploads(14 * 24 * time.Hour)
		}
		prune()
		tick := time.NewTicker(24 * time.Hour)
		defer tick.Stop()
		for {
			select {
			case <-a.ctx.Done():
				return
			case <-tick.C:
				prune()
			}
		}
	}()
	l.Adopt()
	a.svc.AdoptMobileDevices(context.Background())
	a.agent = agent.NewHub(time.Minute)
	a.agent.Behind = l.Behind
	a.agent.OnActive = func(id string, on bool) {
		log.Info("agent", "profile", id, "driving", on)
		runtime.EventsEmit(a.ctx, "data:changed", "agent")
	}
	a.restartAPI()
	a.svc.CleanUpdates()
	a.setMenuLanguage(a.svc.Language())
	initTray(a, a.currentTrayState())
	go a.svc.WatchMobileProxies(a.ctx)
	if a.svc.Mobile != nil {
		go func() {
			for {
				select {
				case <-a.ctx.Done():
					return
				case <-mobileUpdate:
					ctx, cancel := context.WithTimeout(a.ctx, 45*time.Minute)
					err := a.svc.AutoUpdateMobile(ctx)
					cancel()
					if err != nil && !errors.Is(err, mobile.ErrBusy) {
						log.Warn("auto-update Mobile", "err", err)
					}
				}
			}
		}()
	}
	go func() {
		// Looked at every few hours, so an app left open for days still
		// learns of a release; CheckUpdate asks the server once a day at
		// most, and only when automatic checks are on. A release found is
		// downloaded and verified, so updating is only a restart. The Pro
		// pack is checked the same way, and only when a key is entered.
		tick := time.NewTicker(6 * time.Hour)
		defer tick.Stop()
		for {
			a.checkPro()
			wakeMobileUpdate()
			if st, _ := a.svc.CheckUpdate(a.ctx, false); st.Available {
				if st.Auto && !st.Ready {
					a.prefetchUpdate()
				}
				runtime.EventsEmit(a.ctx, "data:changed", "update")
			}
			ctx, cancel := context.WithTimeout(a.ctx, 30*time.Minute)
			if err := a.svc.AutoUpdateAnyBrowser(ctx); err != nil {
				log.Warn("auto-update AnyBrowser", "err", err)
			}
			cancel()
			select {
			case <-a.ctx.Done():
				return
			case <-tick.C:
			}
		}
	}()
	return nil
}

// engineList returns the engines sorted by ID.
func engineList(m map[string]engine.Engine) []engine.Engine {
	ids := make([]string, 0, len(m))
	for id := range m {
		ids = append(ids, id)
	}
	sort.Strings(ids)
	out := make([]engine.Engine, 0, len(ids))
	for _, id := range ids {
		out = append(out, m[id])
	}
	return out
}

// quitText is the native quit dialog; the web UI has its own catalogs.
var quitText = map[string]struct{ Title, Message, Confirm, Cancel string }{
	"en": {"Quit AnyProfile?", "%d browsers or mobile devices are open. Quitting closes all of them.", "Close all and quit", "Cancel"},
	"vi": {"Thoát AnyProfile?", "Đang có %d trình duyệt hoặc máy mobile mở. Thoát app sẽ đóng tất cả.", "Đóng tất cả và thoát", "Huỷ"},
}

// beforeClose closes every browser before quitting: proxy relays live in this
// process, so a browser left running would lose its network (it fails closed).
func (a *App) beforeClose(ctx context.Context) (prevent bool) {
	defer func() {
		if !prevent {
			launcher.PassFocus() // stay on this desktop as the app quits
			if goruntime.GOOS == "darwin" {
				stopTray()
				if a.ctx != nil {
					runtime.Hide(a.ctx)
				}
				// Wake Cocoa runloop in case Quit came from the menu bar while hidden.
				time.AfterFunc(25*time.Millisecond, wakeTrayRunLoop)
			}
		}
	}()
	if a.svc == nil {
		return false
	}
	browsers, mobileCount := a.runningCounts()
	n := browsers + mobileCount
	if n == 0 {
		return false
	}
	if a.ctx != nil {
		a.showMainWindow()
	}
	q, ok := quitText[a.svc.Language()]
	if !ok {
		q = quitText["en"]
	}
	choice, err := runtime.MessageDialog(ctx, runtime.MessageDialogOptions{
		Type:          runtime.QuestionDialog,
		Title:         q.Title,
		Message:       fmt.Sprintf(q.Message, n),
		Buttons:       []string{q.Confirm, q.Cancel},
		DefaultButton: q.Cancel,
		CancelButton:  q.Cancel,
	})
	if err != nil || choice != q.Confirm {
		return true
	}
	if a.svc.Launcher != nil {
		a.svc.Launcher.StopAll()
	}
	a.svc.ShutdownMobileRuntimeHooks()
	a.svc.StopAllMobile(ctx)
	return false
}

func (a *App) shutdown(ctx context.Context) {
	a.shutdownOnce.Do(func() {
		stopTray()
		a.api.mu.Lock()
		srv := a.api.srv
		a.api.srv = nil
		a.api.mu.Unlock()
		if srv != nil {
			srv.Close()
		}
		if a.svc != nil {
			if a.svc.Launcher != nil {
				a.svc.Launcher.StopAll()
			}
			a.svc.ShutdownMobileRuntimeHooks()
			a.svc.StopAllMobile(ctx)
		}
	})
}

func (a *App) runningCounts() (browsers, mobileCount int) {
	if a.svc == nil {
		return 0, 0
	}
	if a.svc.Launcher != nil {
		browsers = len(a.svc.Launcher.List())
	}
	if a.svc.Mobile != nil {
		mobileCount = a.svc.Mobile.Running()
	}
	return browsers, mobileCount
}

func (a *App) apiRunning() bool {
	a.api.mu.Lock()
	defer a.api.mu.Unlock()
	return a.api.srv != nil
}

func (a *App) currentTrayState() trayState {
	lang := "en"
	if a.svc != nil {
		lang = a.svc.Language()
	}
	browsers, mobileCount := a.runningCounts()
	return formatTrayState(lang, browsers, mobileCount, a.apiRunning())
}

func (a *App) updateTray() {
	updateTrayState(a.currentTrayState())
}

func (a *App) showMainWindow() {
	if a.ctx == nil {
		return
	}
	runtime.Show(a.ctx)
	runtime.WindowUnminimise(a.ctx)
	runtime.WindowShow(a.ctx)
}

func (a *App) hideMainWindow() {
	if a.ctx == nil {
		return
	}
	runtime.Hide(a.ctx)
}

func (a *App) openMenuDestination(what string) {
	a.showMainWindow()
	if a.ctx != nil {
		runtime.EventsEmit(a.ctx, "menu", what)
	}
}

func (a *App) stopAllFromTray() {
	if a.svc == nil {
		return
	}
	ctx := a.ctx
	if ctx == nil {
		ctx = context.Background()
	}
	if a.svc.Launcher != nil {
		a.svc.Launcher.StopAll()
	}
	a.svc.ShutdownMobileRuntimeHooks()
	a.svc.StopAllMobile(ctx)
	a.updateTray()
}

func (a *App) requestQuit() {
	if a.ctx == nil {
		return
	}
	runtime.Quit(a.ctx)
}

// furyConfigPath finds the helper by absolute path inside the app bundle
// (Contents/Resources); dev builds also look in the repo. Never via PATH.
func furyConfigPath() (string, error) {
	exe, err := os.Executable()
	if err != nil {
		return "", err
	}
	exe, _ = filepath.EvalSymlinks(exe)
	dir := filepath.Dir(exe)
	for _, p := range append([]string{filepath.Join(dir, bundledConfigRel)}, devConfigCandidates(dir)...) {
		if fi, err := os.Stat(p); err == nil && fi.Mode().IsRegular() {
			return filepath.Clean(p), nil
		}
	}
	return "", errors.New("fury-config helper is missing from the app bundle; rebuild with make build")
}

// openLog writes to logs/anyprofile.log, keeping one previous file past 5 MB.
// Nothing secret is ever logged; proxies appear as user@host:port.
func openLog(dirs paths.Dirs) *slog.Logger {
	path := filepath.Join(dirs.Logs(), "anyprofile.log")
	if fi, err := os.Stat(path); err == nil && fi.Size() > 5<<20 {
		os.Rename(path, path+".1")
	}
	var w io.Writer = io.Discard
	if f, err := os.OpenFile(path, os.O_CREATE|os.O_APPEND|os.O_WRONLY, 0o600); err == nil {
		w = f
	}
	return slog.New(slog.NewTextHandler(w, nil))
}

// StartupError is shown instead of the app when initialization failed.
func (a *App) StartupError() string {
	if a.startErr == nil {
		return ""
	}
	return a.startErr.Error()
}

func (a *App) ready() error {
	if a.svc == nil {
		return errors.New("AnyProfile failed to start")
	}
	return nil
}
