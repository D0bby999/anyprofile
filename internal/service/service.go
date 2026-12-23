// SPDX-License-Identifier: AGPL-3.0-or-later

// Package service is AnyProfile's application logic: what the UI can ask for,
// expressed over store, secrets, engine, netproxy and launcher. The Wails
// bindings in package main are a thin layer over it.
package service

import (
	"context"
	"crypto/rand"
	"encoding/binary"
	"encoding/hex"
	"log/slog"
	"os"
	"strings"
	"sync"
	"time"

	"github.com/D0bby999/anyprofile/internal/engine"
	"github.com/D0bby999/anyprofile/internal/launcher"
	"github.com/D0bby999/anyprofile/internal/mobile"
	"github.com/D0bby999/anyprofile/internal/mobile/control"
	"github.com/D0bby999/anyprofile/internal/mobile/macro"
	mobilesync "github.com/D0bby999/anyprofile/internal/mobile/sync"
	"github.com/D0bby999/anyprofile/internal/netproxy"
	"github.com/D0bby999/anyprofile/internal/paths"
	"github.com/D0bby999/anyprofile/internal/pro"
	"github.com/D0bby999/anyprofile/internal/secrets"
	"github.com/D0bby999/anyprofile/internal/store"
)

// LocaleFunc returns Chrome's UI locale and language list for an exit country.
type LocaleFunc func(ctx context.Context, country string) (uiLocale string, languages []string, err error)

type Service struct {
	Dirs    paths.Dirs
	Store   *store.Store
	Secrets secrets.Store
	// Engines are the installed-or-installable engines, by ID. Preferred is
	// the engine new profiles get when the user has not chosen one.
	Engines   map[string]engine.Engine
	Preferred string
	// Catalog holds the engines' releases; the signed list from latest.json
	// is added to it. Nil in tests that do not care.
	Catalog  *engine.Catalog
	Locale   LocaleFunc
	Launcher *launcher.Launcher
	// Mobile runs this OS's mobile devices; nil where there is no driver.
	Mobile *mobile.Manager
	Log    *slog.Logger
	// Clock is nil in production (time.Now); tests fix it.
	Clock func() time.Time
	// OnChange is told the kind of data a write changed: "profiles",
	// "proxies", "sites", "settings" or "mobile". Nil in tests that do not care.
	OnChange func(kind string)
	// OnAPKProgress reports live download/install/launch progress for InstallStoreAPK.
	OnAPKProgress func(pkg, phase string, done, total int64)
	// CheckProxy measures a proxy's exit; netproxy.Check outside tests.
	CheckProxy func(ctx context.Context, up netproxy.Upstream) (netproxy.Exit, error)
	// PingProxy opens one connection through up; nil means a real one.
	PingProxy func(ctx context.Context, up netproxy.Upstream) error
	// Running says whether a profile has a browser open or starting; nil asks
	// the launcher. Tests set it instead of launching a browser.
	Running func(profileID string) bool
	// Pro reaches the AnyProfile Pro server; the zero value means pro.NewClient().
	Pro pro.Client
	// BrowserCookieKey reads this computer's Chromium Safe Storage password on
	// macOS when backing up or restoring AnyBrowser cookie jars; nil in tests.
	BrowserCookieKey func() ([]byte, error)
	// RunMediaCmd runs yt-dlp; nil executes the real binary from PATH.
	RunMediaCmd func(ctx context.Context, bin string, args []string) (stdout, stderr string, err error)
	// MediaToolURL overrides the yt-dlp download URL in tests.
	MediaToolURL string

	accountMu    sync.Mutex
	accountLogin *proAccountLogin
	snapMu       sync.Mutex
	updMu        sync.Mutex // one update download at a time
	proMu        sync.Mutex // one Pro check or install at a time
	mediaToolMu  sync.Mutex // one yt-dlp binary install at a time
	ctlMu        sync.Mutex
	controls     map[string]*control.Device    // the agent's handle on each running mobile device
	mobileLocale map[string]string             // the proxy's language set at each device's last open
	snapLocks    map[string]profileLock        // one per profile: snapshots and launches take turns
	snapCancel   map[string]context.CancelFunc // cancels an in-progress close snapshot when reopening

	pauseMu        sync.Mutex
	pauseTimers    map[string]*time.Timer // freeze a headless device after a quiet period
	apkAccountMu   sync.RWMutex
	apkUninstallMu sync.Mutex // serializes deferred host uninstalls outside apkAccountMu
	apkIdleMu      sync.Mutex
	apkIdleTimer   *time.Timer   // power off paused APK host after idle timeout to reclaim RAM
	apkIdleTimeout time.Duration // 0 = default 3m; tests may override

	recMu      sync.Mutex
	recordings map[string]*mobileRecording

	mobileSync  *mobilesync.Hub
	mobileRec   macro.Recorder
	macroMu     sync.Mutex
	macroCancel context.CancelFunc

	smartMu         sync.Mutex
	hotkeyLayoutAlt bool
	syncGestures    map[string]followerGesture
	afkKeepAlive    map[string]bool
	afkBackground   map[string]bool
}

func (s *Service) notify(kind string) {
	if s.OnChange != nil {
		s.OnChange(kind)
	}
}

func (s *Service) now() time.Time {
	if s.Clock != nil {
		return s.Clock()
	}
	return time.Now()
}

func randomHex(n int) string {
	b := make([]byte, n)
	if _, err := rand.Read(b); err != nil {
		panic(err) // crypto/rand does not fail on macOS
	}
	return hex.EncodeToString(b)
}

func randomU64() uint64 {
	var b [8]byte
	if _, err := rand.Read(b[:]); err != nil {
		panic(err)
	}
	return binary.BigEndian.Uint64(b[:])
}

// localZone is the Mac's own IANA zone, canonicalized, for profiles without a proxy.
func localZone() string {
	if target, err := os.Readlink("/etc/localtime"); err == nil {
		if _, zone, ok := strings.Cut(target, "zoneinfo/"); ok {
			if z := netproxy.NormalizeTimezone("", zone); z != "" {
				return z
			}
		}
	}
	return "UTC"
}
