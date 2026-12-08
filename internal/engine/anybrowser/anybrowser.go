// SPDX-License-Identifier: AGPL-3.0-or-later

package anybrowser

import (
	"context"
	"errors"
	"fmt"
	"maps"
	"path/filepath"
	"regexp"
	"runtime"
	"strconv"
	"strings"
	"sync"

	"github.com/D0bby999/anyprofile/internal/engine"
	"github.com/D0bby999/anyprofile/internal/paths"
	"github.com/D0bby999/anyprofile/internal/store"
)

type AnyBrowser struct {
	dirs         paths.Dirs
	mu           sync.Mutex
	installMu    sync.Mutex
	pinned       engine.Release
	persona      string
	legacyKeys   bool
	MockKeychain bool
	host         func() (cores, memGiB int)
	cat          *engine.Catalog
	composeSeeds bool
}

func New(dirs paths.Dirs) *AnyBrowser {
	a := NewWithRelease(dirs, Builtin()[0], personaID, legacyGoogleKeyEnv)
	a.composeSeeds = true
	return a
}

func NewWithRelease(dirs paths.Dirs, pinned engine.Release, persona string, legacyKeys bool) *AnyBrowser {
	return &AnyBrowser{dirs: dirs, pinned: pinned, persona: persona, legacyKeys: legacyKeys,
		cat: engine.NewCatalog("", pinned)}
}

func (a *AnyBrowser) ID() string { return a.pinned.Engine }

func (a *AnyBrowser) UsesCookieKey() bool { return false }

func (a *AnyBrowser) ProbeSeesPrimaryLanguageOnly() bool { return true }

func (a *AnyBrowser) hostInfo() (int, int) {
	if a.host != nil {
		return a.host()
	}
	return runtime.NumCPU(), int(hostMemBytes() >> 30)
}

func (a *AnyBrowser) NewIdentity(ctx context.Context, roll uint64) (engine.Identity, error) {
	return a.ComposeIdentity(ctx, a.pinned.Version, roll)
}

func (a *AnyBrowser) PrepareProfile(p store.Profile, rt engine.Runtime) error {
	_, _, _, hasFix := a.geolocationFix(p)
	return engine.EditPrefs(filepath.Join(rt.UserDataDir, "Default", "Preferences"), func(m map[string]any) bool {
		geo := configureGeolocation(m, hasFix)
		return engine.StayOutOfChromeSignIn(m) || geo
	})
}

func configureGeolocation(m map[string]any, allow bool) bool {
	values := engine.PrefsDict(engine.PrefsDict(m, "profile"), "default_content_setting_values")
	want := float64(2)
	if allow {
		want = 1
	}
	if v, ok := values["geolocation"].(float64); ok && v == want {
		return false
	}
	values["geolocation"] = want
	return true
}

func HasGeolocation(p store.Profile) bool {
	if !supportsGeolocation || p.Lat == nil || p.Lon == nil {
		return false
	}
	lat, lon := *p.Lat, *p.Lon
	return lat >= -90 && lat <= 90 && lon >= -180 && lon <= 180
}

func (a *AnyBrowser) geolocationFix(p store.Profile) (lat, lon, accuracy float64, ok bool) {
	if !a.composeSeeds || !HasGeolocation(p) {
		return 0, 0, 0, false
	}
	return *p.Lat, *p.Lon, 25, true
}

var seedRe = regexp.MustCompile(`^[0-9a-f]{16}$`)

var ErrOtherOS = errors.New("this profile opens only on the operating system it was created on")

func (a *AnyBrowser) BuildLaunch(ctx context.Context, p store.Profile, rt engine.Runtime) (engine.LaunchSpec, error) {
	if !seedRe.MatchString(p.SeedHex) {
		return engine.LaunchSpec{}, fmt.Errorf("profile %s has an invalid seed", p.ID)
	}
	if p.Platform != "" && p.Platform != platform {
		return engine.LaunchSpec{}, fmt.Errorf("%w: it was created on %s", ErrOtherOS, p.Platform)
	}
	r, err := a.release(p.EngineVersion)
	if err != nil {
		return engine.LaunchSpec{}, err
	}
	var env []string
	pin := a.pinned
	if a.legacyKeys && r.Version == pin.Version && r.Chromium == pin.Chromium &&
		r.URL == pin.URL && r.SHA256 == pin.SHA256 && r.Catalogue == pin.Catalogue &&
		r.Bin == pin.Bin && r.App == pin.App && r.TeamID == pin.TeamID && maps.Equal(r.Files, pin.Files) {
		env = append(env, "GOOGLE_API_KEY=no", "GOOGLE_DEFAULT_CLIENT_ID=no", "GOOGLE_DEFAULT_CLIENT_SECRET=no")
	}
	args := []string{
		"--user-data-dir=" + rt.UserDataDir,
		"--no-default-browser-check",
		"--no-first-run",
	}
	if !rt.FreshStart {
		args = append(args, "--restore-last-session")
	}
	args = append(args,
		"--disable-background-networking",
		"--disable-domain-reliability",
		"--disable-breakpad",
		"--safebrowsing-disable-auto-update",
		"--disable-field-trial-config",
		"--disk-cache-size=20971520",
		"--disable-backgrounding-occluded-windows",
		"--disable-features=KeychainKeyProviderUserDataDirProtection",
		"--window-name="+engine.WindowName(p),
		"--fingerprint="+p.SeedHex,
		"--fingerprint-platform="+platform,
	)
	if p.Timezone != "" {
		args = append(args, "--fingerprint-timezone="+p.Timezone)
		if setsTZ {
			env = append([]string{"TZ=" + p.Timezone}, env...)
		}
	}
	if p.Languages != "" {
		args = append(args, "--fingerprint-locale="+p.Languages)
	}
	cores, mem := a.hostInfo()
	var warn []string
	if p.EngineMeta.HWC > 0 {
		if p.EngineMeta.HWC > cores {
			warn = append(warn, fmt.Sprintf("%d cores pinned, this machine has %d", p.EngineMeta.HWC, cores))
		}
		args = append(args, "--fingerprint-hardware-concurrency="+strconv.Itoa(min(p.EngineMeta.HWC, cores)))
	}
	if p.EngineMeta.MemGiB > 0 {
		if p.EngineMeta.MemGiB > mem {
			warn = append(warn, fmt.Sprintf("%d GiB pinned, this machine has %d", p.EngineMeta.MemGiB, mem))
		}
		args = append(args, "--fingerprint-device-memory="+strconv.Itoa(min(p.EngineMeta.MemGiB, mem)))
	}
	if rt.RelayPort > 0 {
		args = append(args,
			"--proxy-server=http://127.0.0.1:"+strconv.Itoa(rt.RelayPort),
			"--proxy-bypass-list=<-loopback>",
			"--disable-quic",
			"--force-webrtc-ip-handling-policy=disable_non_proxied_udp",
			"--fingerprint-webrtc-udp=block",
		)
	}
	if lat, lon, _, ok := a.geolocationFix(p); ok {
		args = append(args, "--fingerprint-geolocation="+
			strconv.FormatFloat(lat, 'f', 6, 64)+","+strconv.FormatFloat(lon, 'f', 6, 64))
	}
	if p.EngineMeta.CanvasNoise {
		args = append(args, "--fingerprint-noise")
	}
	if a.MockKeychain {
		args = append(args, "--use-mock-keychain")
	}
	if rt.CDP {
		args = append(args, "--remote-debugging-port=0")
	}
	if rt.CDPPipe {
		args = append(args, "--remote-debugging-pipe")
	}
	if len(rt.Extensions) > 0 {
		args = append(args, "--load-extension="+strings.Join(rt.Extensions, ","))
	}
	args = append(args, rt.StartURLs...)
	bin := filepath.Join(a.dir(r.Version), filepath.FromSlash(r.Bin))
	return engine.LaunchSpec{Binary: bin, Args: args, Env: env, EnvUnset: []string{
		"GOOGLE_API_KEY", "GOOGLE_DEFAULT_CLIENT_ID", "GOOGLE_DEFAULT_CLIENT_SECRET",
	}, CDPPipe: rt.CDPPipe, Warning: strings.Join(warn, "; ")}, nil
}
