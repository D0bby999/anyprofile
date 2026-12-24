// SPDX-License-Identifier: AGPL-3.0-or-later

package service

import (
	"context"
	"encoding/base64"
	"encoding/json"
	"errors"
	"os"
	"os/exec"
	"path/filepath"
	"runtime"
	"sort"
	"strings"
	"sync"
	"time"

	"github.com/D0bby999/anyprofile/internal/apperr"
	"github.com/D0bby999/anyprofile/internal/engine"
	"github.com/D0bby999/anyprofile/internal/mobile"
	"github.com/D0bby999/anyprofile/internal/mobile/control"
	"github.com/D0bby999/anyprofile/internal/mobile/vm"
	"github.com/D0bby999/anyprofile/internal/store"
)

const (
	defaultMobileRAMMB = 4096
	defaultMobileCPUs  = 3
	minMobileRAMMB     = 1536
	maxMobileRAMMB     = 8192
	maxMobileCPUs      = 8
	minScreenW         = 360
	maxScreenW         = 1600
	minScreenH         = 640
	maxScreenH         = 3200
	minDensity         = 160
	maxDensity         = 480
	mobileDiskNeed     = 6 << 30
)

var mobileFreeBytes = mobile.FreeBytes

type MobileEngineChoice struct {
	Driver      string                `json:"driver"`
	Kind        string                `json:"kind"`
	Default     bool                  `json:"default"`
	Ready       bool                  `json:"ready"`
	DeviceCount int                   `json:"deviceCount"`
	Reason      string                `json:"reason,omitempty"`
	Message     string                `json:"message,omitempty"`
	Install     *mobile.InstallStatus `json:"install,omitempty"`
}

type MobileAvailability struct {
	Install   *mobile.InstallStatus  `json:"install"`
	Engines   []mobile.InstallStatus `json:"engines"`
	Choices   []MobileEngineChoice   `json:"choices,omitempty"`
	Supported bool                   `json:"supported"`
	Driver    string                 `json:"driver"`
	Pro       bool                   `json:"pro"`
	Ready     bool                   `json:"ready"`
	Reason    string                 `json:"reason"`
	Message   string                 `json:"message"`
}

type MobileRow struct {
	store.MobileDevice
	State         mobile.State        `json:"state"`
	Error         string              `json:"error"`
	ADBPort       int                 `json:"adbPort,omitempty"`
	Landscape     bool                `json:"landscape,omitempty"`
	AFKBackground bool                `json:"afkBackground,omitempty"`
	PlayProtect   *vm.PlayProtectInfo `json:"playProtect,omitempty"`
}

type MobileInput struct {
	Name             string   `json:"name"`
	ProxyID          string   `json:"proxyId"`
	RAMMB            int      `json:"ramMb"`
	CPUs             int      `json:"cpus"`
	Preset           string   `json:"preset"`
	ScreenW          int      `json:"screenW"`
	ScreenH          int      `json:"screenH"`
	Density          int      `json:"density"`
	WithGMS          *bool    `json:"withGms,omitempty"`
	IdentityTemplate string   `json:"identityTemplate,omitempty"`
	Notes            string   `json:"notes"`
	Tags             []string `json:"tags"`
	Pinned           bool     `json:"pinned"`
}

type MobileStart struct {
	Warning string `json:"warning"`
}

var errMobileUnsupported = apperr.New("mobile_unsupported", "mobile devices are not available on this computer yet")

func (s *Service) mobileAllowed() error {
	if cert, err := s.verifiedCert(); err == nil {
		if cert.Allowed(s.now()) && cert.Has("mobile") {
			return nil
		}
		return apperr.New("pro_required", "mobile devices need AnyProfile Pro")
	}
	if s.proCertToken() != "" {
		return apperr.New("pro_required", "mobile devices need AnyProfile Pro")
	}
	st := s.ProStatus()
	if st.Active && (st.State == "active" || st.State == "past_due") {
		return nil
	}
	return apperr.New("pro_required", "mobile devices need AnyProfile Pro")
}

func (s *Service) MobileAvailability() MobileAvailability {
	a := MobileAvailability{Pro: s.mobileAllowed() == nil}
	if s.Mobile == nil {
		a.Reason, a.Message = "mobile_unsupported", errMobileUnsupported.Msg
		return a
	}
	a.Supported, a.Driver = true, s.Mobile.Driver().Name()
	if in, ok := s.Mobile.Driver().(mobile.Installer); ok {
		st := in.InstallStatus()
		if st.Runtime.Engine != "" || st.Image.Engine != "" {
			a.Install = &st
			for _, candidate := range mobileUpdateInstallers(s.Mobile.Driver(), in) {
				a.Engines = append(a.Engines, candidate.InstallStatus())
			}
		}
	}
	if multi, ok := s.Mobile.Driver().(mobile.MultiDriver); ok {
		counts := map[string]int{}
		if devs, err := s.Store.ListMobileDevices(store.ProfileFilter{}); err == nil {
			for _, d := range devs {
				if isAPKManagedDevice(d) {
					continue
				}
				counts[d.Driver]++
			}
		}
		def := multi.DefaultDriver()
		for _, drv := range multi.Drivers() {
			ch := MobileEngineChoice{
				Driver:      drv.Name(),
				Kind:        "external",
				Default:     drv.Name() == def,
				DeviceCount: counts[drv.Name()],
			}
			if in, ok := drv.(mobile.Installer); ok {
				ch.Kind = "builtin"
				st := in.InstallStatus()
				ch.Install = &st
			}
			if err := drv.Available(); err != nil {
				ch.Reason, ch.Message = codeOf(err), err.Error()
				var ae *apperr.Error
				if errors.As(err, &ae) {
					ch.Message = ae.Msg
				}
			} else {
				ch.Ready = true
			}
			a.Choices = append(a.Choices, ch)
		}
	}
	if err := s.Mobile.Driver().Available(); err != nil {
		a.Reason, a.Message = codeOf(err), err.Error()
		var ae *apperr.Error
		if errors.As(err, &ae) {
			a.Message = ae.Msg
		}
		return a
	}
	a.Ready = true
	return a
}

func codeOf(err error) string {
	var ae *apperr.Error
	if errors.As(err, &ae) {
		return ae.Code
	}
	return "mobile_unavailable"
}

const imageDiskNeed = 4 << 30

func (s *Service) OfferMobileRuntime() {
	if s.Mobile == nil {
		return
	}
	o, ok := s.Mobile.Driver().(mobile.RuntimeOfferer)
	if !ok {
		return
	}
	var rs []engine.Release
	if s.mobileAllowed() == nil {
		for _, r := range s.proSaved().Runtimes {
			rs = append(rs, engine.Release{Engine: r.Engine, Version: r.Version, Chromium: r.QEMU, Platform: r.Platform,
				URL: r.URL, SHA256: r.SHA256, Files: r.Files, Bin: r.Bin, Catalogue: r.Engine})
		}
	}
	if err := o.OfferRuntime(rs); err != nil && s.Log != nil {
		s.Log.Warn("mobile: runtime offer", "err", err)
	}
}

func (s *Service) MobileRuntimeSourceURL(ctx context.Context) (string, error) {
	if err := s.mobileAllowed(); err != nil {
		return "", err
	}
	if _, err := s.ProCheck(ctx, true); err != nil {
		return "", err
	}
	for _, r := range s.proSaved().Runtimes {
		if r.Platform == engine.HostPlatform() && r.SourceURL != "" {
			return r.SourceURL, nil
		}
	}
	return "", apperr.New("anymobile_runtime_unavailable", "the Mobile runtime is not published for this computer yet")
}

func (s *Service) InstallMobileRuntime(ctx context.Context, progress func(engine string, done, total int64)) error {
	if err := s.mobileAllowed(); err != nil {
		return err
	}
	if s.Mobile == nil {
		return errMobileUnsupported
	}
	in, ok := s.Mobile.Driver().(mobile.Installer)
	if !ok {
		return apperr.New("mobile_nothing_to_install", "this computer has nothing to download for mobile devices")
	}
	if _, ok := in.(mobile.RuntimeOfferer); ok {
		if _, err := s.ProCheck(ctx, true); err != nil {
			return err
		}
	}
	return s.Mobile.InstallWhenIdle(func() error {
		return s.updateMobileEngines(ctx, in, progress)
	})
}

func (s *Service) installMobile(ctx context.Context, in mobile.Installer, progress func(string, int64, int64)) error {
	if err := s.mobileAllowed(); err != nil {
		return err
	}
	if st := in.InstallStatus(); st.Image.Installed == "" {
		if err := os.MkdirAll(s.Dirs.MobileRuntime(), 0o700); err != nil {
			return err
		}
		if free, err := mobile.FreeBytes(s.Dirs.MobileRuntime()); err == nil && free < imageDiskNeed {
			return apperr.New("disk_full_image", "free at least 4 GB of disk space to download Android")
		}
	}
	if err := in.Install(ctx, progress); err != nil {
		return err
	}
	s.notify("mobile")
	return nil
}

func (s *Service) mobileReady() error {
	if err := s.mobileAllowed(); err != nil {
		return err
	}
	if s.Mobile == nil {
		return errMobileUnsupported
	}
	return s.Mobile.Driver().Available()
}

func (s *Service) mobileRow(d store.MobileDevice) MobileRow {
	s.upgradeMobileDriver(&d)
	d = effectiveAPKProfile(d)
	row := MobileRow{
		MobileDevice: d,
		State:        mobile.Stopped,
		Landscape:    d.ScreenW > d.ScreenH,
		PlayProtect:  vm.ParsePlayProtectJSON(d.PlayProtectJSON, s.now().Unix()),
	}
	if s.Mobile != nil {
		in := s.Mobile.Info(d.ID)
		row.State, row.Error, row.ADBPort = in.State, in.Error, in.ADBPort
		if in.State == mobile.Running {
			if dd, ok := s.Mobile.Driver().(interface {
				DisplayDims(mobile.Device) (int, int, bool)
			}); ok {
				_, _, row.Landscape = dd.DisplayDims(mobileDevice(d))
			}
			row.AFKBackground = s.MobileAFKBackground(d.ID)
		}
	}
	return row
}

func (s *Service) ListMobileDevices(f store.ProfileFilter) ([]MobileRow, error) {
	ds, err := s.Store.ListMobileDevices(f)
	if err != nil {
		return nil, err
	}
	out := make([]MobileRow, 0, len(ds))
	for _, d := range ds {
		if isAPKManagedDevice(d) {
			continue
		}
		out = append(out, s.mobileRow(d))
	}
	return out, nil
}

type mobilePreset struct {
	RAM, CPUs, ScreenW, ScreenH, Density int
}

var mobilePresets = map[string]mobilePreset{
	"automation":  {2048, 2, 540, 1170, 220},
	"afk":         {3072, 2, 720, 1280, 240},
	"balanced":    {defaultMobileRAMMB, defaultMobileCPUs, 780, 1688, 320},
	"interactive": {4096, 6, 780, 1688, 320},
}

func checkMobileInput(in *MobileInput) error {
	in.Name = strings.TrimSpace(in.Name)
	if in.Name == "" {
		return apperr.New("mobile_name_required", "device name is required")
	}
	if in.Preset == "" {
		in.Preset = "balanced"
	}
	p, ok := mobilePresets[in.Preset]
	if !ok {
		return apperr.Newf("mobile_bad_preset", "preset is automation, afk, balanced or interactive")
	}
	if in.RAMMB == 0 {
		in.RAMMB = p.RAM
	}
	if in.CPUs == 0 {
		in.CPUs = p.CPUs
	}
	if in.ScreenW == 0 {
		in.ScreenW = p.ScreenW
	}
	if in.ScreenH == 0 {
		in.ScreenH = p.ScreenH
	}
	if in.Density == 0 {
		in.Density = p.Density
	}
	if in.RAMMB < minMobileRAMMB || in.RAMMB > maxMobileRAMMB {
		return apperr.Newf("mobile_bad_ram", "memory must be between %d and %d MB", minMobileRAMMB, maxMobileRAMMB)
	}
	if in.CPUs < 1 || in.CPUs > maxMobileCPUs {
		return apperr.Newf("mobile_bad_cpus", "between 1 and %d CPU cores", maxMobileCPUs)
	}
	if in.ScreenW < minScreenW || in.ScreenW > maxScreenW || in.ScreenH < minScreenH || in.ScreenH > maxScreenH {
		return apperr.Newf("mobile_bad_screen", "screen must be between %dx%d and %dx%d", minScreenW, minScreenH, maxScreenW, maxScreenH)
	}
	if in.Density < minDensity || in.Density > maxDensity {
		return apperr.Newf("mobile_bad_density", "density must be between %d and %d", minDensity, maxDensity)
	}
	return nil
}

func effectiveAPKProfile(d store.MobileDevice) store.MobileDevice {
	if d.APKPackage == "" || d.Preset != "afk" || d.Density != 240 || d.RAMMB != 3072 || d.CPUs != 2 {
		return d
	}
	if (d.ScreenW == 720 && d.ScreenH == 1280) || (d.ScreenW == 1280 && d.ScreenH == 720) {
		p := apkAccountProfile(d.WithGMS)
		d.ScreenW, d.ScreenH, d.Density, d.RAMMB = p.ScreenW, p.ScreenH, p.Density, p.RAM
	}
	return d
}

func mobileDevice(d store.MobileDevice) mobile.Device {
	d = effectiveAPKProfile(d)
	return mobile.Device{ID: d.ID, Name: d.Name, Driver: d.Driver, Ref: d.DriverRef, RAMMB: d.RAMMB, CPUs: d.CPUs,
		AppMode: d.APKPackage != "", APKPackage: d.APKPackage,
		Preset: d.Preset, ScreenW: d.ScreenW, ScreenH: d.ScreenH, Density: d.Density,
		WithGMS: d.WithGMS, IdentityJSON: d.IdentityJSON}
}

func (s *Service) supportsMobileDriver(name string) bool {
	if s.Mobile == nil {
		return false
	}
	if m, ok := s.Mobile.Driver().(interface{ SupportsDriver(string) bool }); ok {
		return m.SupportsDriver(name)
	}
	return name == s.Mobile.Driver().Name()
}

const mobileEngineSettingKey = "mobile_engine_default"

func (s *Service) RestoreMobileEngineDefault() {
	if s.Mobile == nil {
		return
	}
	multi, ok := s.Mobile.Driver().(mobile.MultiDriver)
	if !ok {
		return
	}
	saved, err := s.Store.GetSetting(mobileEngineSettingKey)
	if err != nil || saved == "" || !multi.SupportsDriver(saved) {
		return
	}
	_ = multi.SetDefaultDriver(saved)
}

func (s *Service) SetMobileEngine(name string) error {
	if s.Mobile == nil {
		return errMobileUnsupported
	}
	multi, ok := s.Mobile.Driver().(mobile.MultiDriver)
	if !ok {
		if name == s.Mobile.Driver().Name() {
			return nil
		}
		return apperr.Newf("mobile_engine_unknown", "mobile engine %q is not selectable on this computer", name)
	}
	if err := multi.SetDefaultDriver(name); err != nil {
		return err
	}
	if err := s.Store.SetSetting(mobileEngineSettingKey, name); err != nil {
		return err
	}
	s.notify("mobile")
	return nil
}

func (s *Service) upgradeMobileDriver(d *store.MobileDevice) {
	if s.Mobile == nil || d.Platform != runtime.GOOS {
		return
	}
	if _, isMulti := s.Mobile.Driver().(mobile.MultiDriver); !isMulti {
		cur := s.Mobile.Driver().Name()
		if cur == "avo" && d.Driver == "vm" {
			return
		}
		if d.Driver != cur && s.supportsMobileDriver(d.Driver) {
			if err := s.Store.SetMobileDriver(d.ID, cur); err == nil {
				d.Driver = cur
			}
		}
	}
}

func resolveWithGMS(in MobileInput) bool {
	if in.WithGMS != nil {
		return *in.WithGMS
	}
	return in.Preset != "automation"
}

func (s *Service) CreateMobileDevice(ctx context.Context, in MobileInput) (store.MobileDevice, error) {
	if reservedAPKNotes(in.Notes) {
		return store.MobileDevice{}, apperr.New("mobile_notes_reserved", "these notes are reserved for APK devices")
	}
	return s.createMobileDevice(ctx, in, "")
}

func (s *Service) createMobileDevice(ctx context.Context, in MobileInput, apkPackage string) (store.MobileDevice, error) {
	if err := checkMobileInput(&in); err != nil {
		return store.MobileDevice{}, err
	}
	if err := s.mobileReady(); err != nil {
		return store.MobileDevice{}, err
	}
	if free, err := mobileFreeBytes(s.Dirs.Mobile()); err == nil && free < mobileDiskNeed {
		return store.MobileDevice{}, apperr.New("disk_full", "free at least 6 GB of disk space first")
	}
	if in.ProxyID == AutoProxy {
		id, err := s.nextFreeProxy()
		if err != nil {
			return store.MobileDevice{}, err
		}
		in.ProxyID = id
	}
	if in.ProxyID != "" {
		if _, err := s.proxyNetwork(ctx, in.ProxyID); err != nil {
			return store.MobileDevice{}, err
		}
	}
	devID := randomHex(8)
	withGMS := resolveWithGMS(in)
	identityJSON := ""
	if withGMS || in.IdentityTemplate != "" {
		identityJSON = vm.MarshalIdentity(s.pickMobileIdentity(devID, in.IdentityTemplate, ""))
	}
	d := store.MobileDevice{ID: devID, Name: in.Name, Driver: s.Mobile.Driver().Name(),
		Platform: runtime.GOOS, ProxyID: in.ProxyID, RAMMB: in.RAMMB, CPUs: in.CPUs,
		Preset: in.Preset, ScreenW: in.ScreenW, ScreenH: in.ScreenH, Density: in.Density,
		WithGMS: withGMS, IdentityJSON: identityJSON,
		Notes: in.Notes, Tags: in.Tags, Pinned: in.Pinned, APKPackage: apkPackage}
	if err := s.Store.CreateMobileDevice(&d); err != nil {
		return d, err
	}
	notifyKind := "mobile"
	if isAPKManagedDevice(d) {
		notifyKind = "apk"
	}
	s.notify(notifyKind)
	ref, img, err := s.Mobile.Create(ctx, mobileDevice(d))
	if err != nil {
		if perr := s.Store.PurgeMobileDevice(d.ID); perr != nil {
			s.Log.Warn("remove a device that could not be made", "device", d.ID, "err", perr)
		}
		os.RemoveAll(s.Dirs.MobileDevice(d.ID))
		s.notify(notifyKind)
		return d, err
	}
	if err := s.Store.SetMobileDriverState(d.ID, ref, img); err != nil {
		return d, err
	}
	d.DriverRef, d.ImageVersion = ref, img
	s.notify(notifyKind)
	return d, nil
}

func (s *Service) UpdateMobileDevice(ctx context.Context, id string, in MobileInput) error {
	if err := checkMobileInput(&in); err != nil {
		return err
	}
	d, err := s.Store.GetMobileDevice(id)
	if err != nil {
		return err
	}
	if in.Notes != d.Notes && (reservedAPKNotes(in.Notes) || isAPKManagedDevice(d)) {
		return apperr.New("mobile_notes_reserved", "these notes are reserved for APK devices")
	}
	hwChanged := in.ProxyID != d.ProxyID || in.RAMMB != d.RAMMB || in.CPUs != d.CPUs ||
		in.ScreenW != d.ScreenW || in.ScreenH != d.ScreenH || in.Density != d.Density ||
		in.IdentityTemplate != "" || (in.WithGMS != nil && *in.WithGMS != d.WithGMS)
	if hwChanged {
		if s.mobileRunning(id) {
			return apperr.New("mobile_running", "close the device first")
		}
		if in.ProxyID != d.ProxyID && in.ProxyID != "" {
			if _, err := s.proxyNetwork(ctx, in.ProxyID); err != nil {
				return err
			}
		}
	}
	if in.WithGMS != nil {
		d.WithGMS = *in.WithGMS
	}
	if in.IdentityTemplate != "" {
		prevTpl := ""
		if cur, ok := vm.ParseIdentity(d.IdentityJSON); ok {
			prevTpl = cur.Template
		}
		seed := d.ID
		tpl := in.IdentityTemplate
		if tpl == "regen" || strings.HasPrefix(tpl, "regen:") {
			seed = d.ID + ":" + randomHex(4)
			tpl = strings.TrimPrefix(tpl, "regen:")
			if tpl == "regen" {
				tpl = prevTpl
			}
		} else if tpl == "auto" {
			tpl = ""
		}
		nextID := s.pickMobileIdentity(seed, tpl, d.ID)
		d.IdentityJSON = vm.MarshalIdentity(nextID)
		s.Log.Info("mobile identity changed", "device", id, "from", prevTpl, "to", nextID.Template, "with_gms", d.WithGMS)
	} else if d.WithGMS && d.IdentityJSON == "" {
		d.IdentityJSON = vm.MarshalIdentity(s.pickMobileIdentity(d.ID, "", d.ID))
	}
	d.Name, d.ProxyID, d.RAMMB, d.CPUs, d.Preset, d.ScreenW, d.ScreenH, d.Density, d.Notes, d.Tags, d.Pinned =
		in.Name, in.ProxyID, in.RAMMB, in.CPUs, in.Preset, in.ScreenW, in.ScreenH, in.Density,
		in.Notes, in.Tags, in.Pinned
	if err := s.Store.UpdateMobileDevice(d); err != nil {
		return err
	}
	s.notify("mobile")
	return nil
}

const mobileFastStartKey = "mobile_fast_start"

func (s *Service) MobileFastStart() (bool, error) {
	v, err := s.Store.GetSetting(mobileFastStartKey)
	if err != nil {
		return true, err
	}
	return v != "0", nil
}

func (s *Service) SetMobileFastStart(on bool) error {
	v := "0"
	if on {
		v = "1"
	}
	if err := s.Store.SetSetting(mobileFastStartKey, v); err != nil {
		return err
	}
	s.applyMobileFastStart()
	s.notify("settings")
	return nil
}

func (s *Service) applyMobileFastStart() {
	if s.Mobile == nil {
		return
	}
	p, ok := s.Mobile.Driver().(interface{ SetFastStart(bool) })
	if !ok {
		return
	}
	on, err := s.MobileFastStart()
	if err != nil {
		return
	}
	p.SetFastStart(on)
}

const mobileIdlePause = 2 * time.Minute

func (s *Service) scheduleMobilePause(id string) {
	if s.Mobile == nil || s.MobileKeepAlive(id) {
		return
	}
	p, ok := s.Mobile.Driver().(mobile.Pauser)
	if !ok {
		return
	}
	s.pauseMu.Lock()
	defer s.pauseMu.Unlock()
	if s.pauseTimers == nil {
		s.pauseTimers = map[string]*time.Timer{}
	}
	if t := s.pauseTimers[id]; t != nil {
		t.Stop()
	}
	s.pauseTimers[id] = time.AfterFunc(mobileIdlePause, func() {
		if s.Mobile.Info(id).State != mobile.Running || s.MobileKeepAlive(id) {
			return
		}
		if p.Windowed(id) || s.mobileRecording(id) {
			s.scheduleMobilePause(id)
			return
		}
		if err := p.Pause(id); err != nil {
			s.Log.Debug("mobile pause", "device", id, "err", err)
			return
		}
		s.Log.Info("mobile paused while idle", "device", id)
	})
}

func (s *Service) forgetMobilePause(id string) {
	s.pauseMu.Lock()
	defer s.pauseMu.Unlock()
	if t := s.pauseTimers[id]; t != nil {
		t.Stop()
		delete(s.pauseTimers, id)
	}
}

func (s *Service) resumeMobile(id string) error {
	if s.Mobile == nil {
		return nil
	}
	if p, ok := s.Mobile.Driver().(mobile.Pauser); ok && p.Paused(id) {
		return p.Resume(id)
	}
	return nil
}

func (s *Service) mobileRunning(id string) bool {
	return s.Mobile != nil && s.Mobile.Info(id).State != mobile.Stopped
}

func (s *Service) liveMobile(id string) (store.MobileDevice, error) {
	d, err := s.Store.GetMobileDevice(id)
	if err != nil {
		return d, err
	}
	if d.DeletedAt != "" {
		return d, apperr.New("mobile_trashed", "restore the device from the trash first")
	}
	if d.Platform != runtime.GOOS || s.Mobile == nil || !s.supportsMobileDriver(d.Driver) {
		return d, apperr.New("mobile_other_os", "this device was made on another operating system")
	}
	s.upgradeMobileDriver(&d)
	return d, nil
}

func (s *Service) StartMobileDevice(ctx context.Context, id string) (MobileStart, error) {
	return s.startMobile(ctx, id, false, false)
}

func (s *Service) StartMobileDeviceHeadless(ctx context.Context, id string) (MobileStart, error) {
	return s.startMobile(ctx, id, true, false)
}

func (s *Service) startMobileBehind(ctx context.Context, id string) (MobileStart, error) {
	return s.startMobile(ctx, id, false, true)
}

func (s *Service) startMobile(ctx context.Context, id string, headless, noFocus bool) (MobileStart, error) {
	started := time.Now()
	s.applyMobileFastStart()
	if err := s.mobileAllowed(); err != nil {
		return MobileStart{}, err
	}
	if s.Mobile == nil {
		return MobileStart{}, errMobileUnsupported
	}
	d, err := s.liveMobile(id)
	if err != nil {
		return MobileStart{}, err
	}
	var accountApp store.MobileAPK
	if d.APKPackage != "" {
		if !s.apkAccountMu.TryRLock() {
			return MobileStart{}, mobile.ErrBusy
		}
		defer s.apkAccountMu.RUnlock()
		d, err = s.liveMobile(id)
		if err != nil {
			return MobileStart{}, err
		}
		accountApp, err = s.Store.GetMobileAPK(d.APKPackage)
		if err != nil {
			return MobileStart{}, err
		}
		if accountApp.DeletedAt != "" {
			return MobileStart{}, apperr.New("apk_trashed", "restore the app before opening an account")
		}
	}
	drv := s.Mobile.Driver()
	if routed, ok := drv.(interface{ AvailableForDevice(mobile.Device) error }); ok {
		err = routed.AvailableForDevice(mobileDevice(d))
	} else {
		err = drv.Available()
	}
	if err != nil {
		return MobileStart{}, err
	}
	proxyStarted := time.Now()
	net, err := s.proxyNetwork(ctx, d.ProxyID)
	if err != nil {
		return MobileStart{}, err
	}
	proxyMS := time.Since(proxyStarted).Milliseconds()
	o := mobile.StartOptions{Timezone: net.Timezone, Locale: androidLocale(net), Country: net.Country, Lat: net.Lat, Lon: net.Lon, Headless: headless || d.APKPackage != "", NoFocus: noFocus}
	badgeStatus, badgeLabel := "direct", "Direct connection"
	if d.ProxyID != "" {
		up, err := s.proxyUpstream(d.ProxyID)
		if err != nil {
			return MobileStart{}, err
		}
		o.Upstream = &up
		badgeStatus = "ok"
		if px, perr := s.Store.GetProxy(d.ProxyID); perr == nil {
			name := px.Label
			if name == "" {
				name = px.Host
			}
			if name != "" {
				badgeLabel = name
				if net.Country != "" {
					badgeLabel += " (" + net.Country + ")"
				}
			}
		} else if net.Country != "" {
			badgeLabel = "Proxy (" + net.Country + ")"
		}
	}
	s.pushMobileBadge(d.ID, net.Country, badgeStatus, badgeLabel)
	if d.WithGMS {
		// Only populate missing/corrupt identities; never silently mutate an existing
		// device's hardware identity on boot, which breaks Google session trust.
		if _, ok := vm.ParseIdentity(d.IdentityJSON); !ok {
			if len(s.loadAVOProfiles()) > 0 {
				upgraded := s.pickMobileIdentity(d.ID, "", d.ID)
				d.IdentityJSON = vm.MarshalIdentity(upgraded)
				if uerr := s.Store.UpdateMobileDevice(d); uerr != nil {
					s.Log.Warn("populate missing mobile identity", "device", d.ID, "err", uerr)
				}
			}
		}
	}
	devSpec := mobileDevice(d)
	perfMode := s.MobilePerfMode()
	if perfMode == "afk" {
		if devSpec.RAMMB <= 0 || devSpec.RAMMB > 3072 {
			devSpec.RAMMB = 3072
		}
		if devSpec.CPUs <= 0 || devSpec.CPUs > 2 {
			devSpec.CPUs = 2
		}
		if devSpec.Preset == "interactive" {
			devSpec.Preset = "afk"
		}
		devSpec.KeepRunning = true
	} else if perfMode == "eco" {
		if devSpec.RAMMB <= 0 || devSpec.RAMMB > 3072 {
			devSpec.RAMMB = 3072
		}
		if devSpec.CPUs <= 0 || devSpec.CPUs > 3 {
			devSpec.CPUs = 3
		}
		if devSpec.Preset == "interactive" {
			devSpec.Preset = "balanced"
		}
	}
	if s.MobileKeepAlive(d.ID) || (d.Preset == "afk" && d.APKPackage == "") {
		devSpec.KeepRunning = true
		s.SetMobileKeepAlive(d.ID, true)
	}
	if !headless {
		s.setMobileAFKBackground(d.ID, false)
	}
	var res MobileStart
	if tight, err := s.ramTight(); err == nil && tight {
		res.Warning = "ram_tight"
	}
	wasRunning := s.mobileRunning(id)
	if err := s.Mobile.Start(ctx, devSpec, o); err != nil {
		return res, err
	}
	if d.APKPackage != "" {
		if err := s.openAPKAccount(ctx, id, accountApp, headless); err != nil {
			if !wasRunning {
				stopCtx, cancel := context.WithTimeout(context.Background(), 30*time.Second)
				defer cancel()
				err = errors.Join(err, s.StopMobileDevice(stopCtx, id))
			}
			return res, err
		}
	}
	s.ctlMu.Lock()
	if s.mobileLocale == nil {
		s.mobileLocale = map[string]string{}
	}
	s.mobileLocale[id] = o.Locale
	s.ctlMu.Unlock()
	s.Log.Info("mobile open timing", "device", id, "proxy_ms", proxyMS, "total_ms", time.Since(started).Milliseconds())
	if err := s.Store.MarkMobileOpened(id); err != nil {
		s.Log.Warn("mark mobile device opened", "device", id, "err", err)
	}
	if !isAPKManagedDevice(d) {
		go func() {
			actx, cancel := context.WithTimeout(context.Background(), 3*time.Minute)
			defer cancel()
			c, err := s.MobileControl(id)
			if err != nil {
				return
			}
			if err := c.EnsureAurora(actx); err != nil {
				s.Log.Warn("ensure aurora store", "device", id, "err", err)
			}
		}()
		if d.WithGMS {
			go s.syncMobilePlayProtectAfterBoot(id)
		}
	}
	s.scheduleMobilePause(id)
	if isAPKManagedDevice(d) {
		s.notify("apk")
	} else {
		s.notify("mobile")
	}
	return res, nil
}

func (s *Service) ResetMobileDevice(ctx context.Context, id, mode string) error {
	if mode != "soft" && mode != "hard" {
		return mobile.ErrBadReset
	}
	d, err := s.liveMobile(id)
	if err != nil {
		return err
	}
	if err := s.resumeMobile(id); err != nil {
		return err
	}
	r, ok := s.Mobile.Driver().(mobile.Resetter)
	if !ok {
		return errMobileUnsupported
	}
	if mode == "hard" {
		if s.mobileRunning(id) {
			if err := s.StopMobileDevice(ctx, id); err != nil {
				return err
			}
		}
		err = s.Mobile.Busy(id, mobile.Working, func() error {
			if err := r.Reset(ctx, mobileDevice(d), mode); err != nil {
				return err
			}
			return s.Store.SetMobilePlayProtect(id, "")
		})
	} else {
		if !s.mobileRunning(id) {
			return mobile.ErrNotRunning
		}
		err = r.Reset(ctx, mobileDevice(d), mode)
	}
	if err != nil {
		return err
	}
	s.notify("mobile")
	return nil
}

func (s *Service) MobileMetrics(id string) (mobile.Metrics, error) {
	if s.Mobile == nil {
		return mobile.Metrics{}, errMobileUnsupported
	}
	m, ok := s.Mobile.Driver().(interface{ Metrics(string) mobile.Metrics })
	if !ok {
		return mobile.Metrics{}, errMobileUnsupported
	}
	out := m.Metrics(id)
	s.ctlMu.Lock()
	if c := s.controls[id]; c != nil {
		cm := c.Metrics()
		out.Actions, out.LastActionMS, out.SnapshotMS = cm.Actions, cm.LastActionMS, cm.SnapshotMS
	}
	s.ctlMu.Unlock()
	return out, nil
}

func (s *Service) forgetControl(id string) {
	s.ctlMu.Lock()
	defer s.ctlMu.Unlock()
	if c := s.controls[id]; c != nil {
		c.Close()
		delete(s.controls, id)
	}
}

func androidLocale(n exitNetwork) string {
	if len(n.Languages) > 0 {
		return n.Languages[0]
	}
	return n.UILocale
}

func mobileSlots(ram int64) int {
	switch gib := ram >> 30; {
	case gib <= 8:
		return 1
	case gib <= 16:
		return 2
	case gib <= 24:
		return 3
	default:
		return 4
	}
}

func (s *Service) ramTight() (bool, error) {
	ram, err := mobile.TotalRAM()
	if err != nil {
		return false, err
	}
	return s.Mobile.Running()+1 > mobileSlots(ram), nil
}

func (s *Service) StopMobileDevice(ctx context.Context, id string) error {
	if s.Mobile == nil {
		return nil
	}
	s.applyMobileFastStart()
	d, err := s.Store.GetMobileDevice(id)
	if err != nil {
		return err
	}
	s.forgetMobilePause(id)
	s.SetMobileKeepAlive(id, false)
	if err := s.Mobile.Stop(ctx, mobileDevice(d)); err != nil {
		return err
	}
	s.forgetControl(id)
	s.recMu.Lock()
	delete(s.recordings, id)
	s.recMu.Unlock()
	if isAPKManagedDevice(d) {
		s.notify("apk")
	} else {
		s.notify("mobile")
	}
	return nil
}

func (s *Service) MobilePreviewFrame(ctx context.Context, id string) (string, error) {
	c, err := s.MobileControl(id)
	if err != nil {
		return "", err
	}
	img, err := c.Screenshot(ctx)
	if err != nil {
		return "", err
	}
	return base64.StdEncoding.EncodeToString(img), nil
}

func (s *Service) TapMobileDevice(ctx context.Context, id string, x, y int) error {
	c, err := s.MobileControl(id)
	if err != nil {
		return err
	}
	if err := c.Tap(ctx, "", x, y); err != nil {
		return err
	}
	s.mirrorTap(ctx, id, x, y)
	return nil
}

func (s *Service) PressMobileKey(ctx context.Context, id, key string) error {
	c, err := s.MobileControl(id)
	if err != nil {
		return err
	}
	if err := c.PressKey(ctx, key); err != nil {
		return err
	}
	s.mirrorKey(ctx, id, key)
	return nil
}

func (s *Service) ScreenshotMobileDevice(ctx context.Context, id string) (string, error) {
	c, err := s.MobileControl(id)
	if err != nil {
		return "", err
	}
	img, err := c.Screenshot(ctx)
	if err != nil {
		return "", err
	}
	d, err := s.liveMobile(id)
	if err != nil {
		return "", err
	}
	home, err := os.UserHomeDir()
	if err != nil {
		return "", err
	}
	dir := filepath.Join(home, "Pictures", "AnyProfile")
	if err := os.MkdirAll(dir, 0o755); err != nil {
		return "", err
	}
	name := safeFileName(d.Name) + "-" + time.Now().Format("20060102-150405") + ".jpg"
	path := filepath.Join(dir, name)
	if err := os.WriteFile(path, img, 0o644); err != nil {
		return "", err
	}
	openPath(path)
	return path, nil
}

func (s *Service) MobileWindowOnTop(id string) (bool, error) {
	d, err := s.liveMobile(id)
	if err != nil {
		return false, err
	}
	w, ok := s.Mobile.Driver().(interface {
		WindowOnTop(mobile.Device) bool
	})
	if !ok {
		return false, nil
	}
	return w.WindowOnTop(mobileDevice(d)), nil
}

func (s *Service) SetMobileWindowOnTop(ctx context.Context, id string, on bool) error {
	d, err := s.liveMobile(id)
	if err != nil {
		return err
	}
	w, ok := s.Mobile.Driver().(interface {
		SetWindowOnTop(context.Context, mobile.Device, bool) error
	})
	if !ok {
		return errMobileUnsupported
	}
	return w.SetWindowOnTop(ctx, mobileDevice(d), on)
}

func (s *Service) MobileWindowMuted(id string) (bool, error) {
	d, err := s.liveMobile(id)
	if err != nil {
		return false, err
	}
	w, ok := s.Mobile.Driver().(interface {
		WindowMuted(mobile.Device) bool
	})
	if !ok {
		return false, nil
	}
	return w.WindowMuted(mobileDevice(d)), nil
}

func (s *Service) SetMobileWindowMuted(ctx context.Context, id string, muted bool) error {
	d, err := s.liveMobile(id)
	if err != nil {
		return err
	}
	w, ok := s.Mobile.Driver().(interface {
		SetWindowMuted(context.Context, mobile.Device, bool) error
	})
	if !ok {
		return errMobileUnsupported
	}
	return w.SetWindowMuted(ctx, mobileDevice(d), muted)
}

var allowedMediaExts = map[string]bool{
	".mp4": true, ".mov": true, ".mkv": true, ".webm": true,
	".jpg": true, ".jpeg": true, ".png": true, ".webp": true, ".heic": true,
}

func (s *Service) PushMobileMedia(ctx context.Context, id string, paths []string) (int, error) {
	for _, p := range paths {
		ext := strings.ToLower(filepath.Ext(p))
		if !allowedMediaExts[ext] {
			return 0, apperr.New("mobile_media_type", "only photo and video files (.mp4, .mov, .jpg, .png, .webp) are supported")
		}
	}
	c, err := s.MobileControl(id)
	if err != nil {
		return 0, err
	}
	s.forgetMobilePause(id)
	defer s.scheduleMobilePause(id)
	if _, err := c.ADB.Shell(ctx, "mkdir -p /sdcard/DCIM/Camera"); err != nil {
		return 0, err
	}
	pushed := 0
	for _, p := range paths {
		base := safeFileName(filepath.Base(p))
		remote := "/sdcard/DCIM/Camera/" + base
		if _, err := c.ADB.Run(ctx, "push", p, remote); err != nil {
			return pushed, apperr.New("mobile_media_push", filepath.Base(p)+": "+err.Error())
		}
		_, _ = c.ADB.Shell(ctx, "am broadcast -a android.intent.action.MEDIA_SCANNER_SCAN_FILE -d 'file://"+remote+"'")
		pushed++
	}
	return pushed, nil
}

func safeFileName(s string) string {
	r := strings.NewReplacer("/", "-", "\\", "-", ":", "-", "*", "-", "?", "-", "\"", "-", "<", "-", ">", "-", "|", "-")
	s = strings.TrimSpace(r.Replace(s))
	if s == "" {
		return "device"
	}
	return s
}

func openPath(path string) {
	switch runtime.GOOS {
	case "darwin":
		_ = exec.Command("open", path).Start()
	case "windows":
		_ = exec.Command("rundll32", "url.dll,FileProtocolHandler", path).Start()
	}
}

func (s *Service) ShowMobileDevice(ctx context.Context, id string) error {
	return s.showMobileDeviceWithTitle(ctx, id, "", false)
}

func (s *Service) showMobileDeviceWithTitle(ctx context.Context, id, title string, appMode bool) error {
	if s.Mobile == nil {
		return errMobileUnsupported
	}
	d, err := s.liveMobile(id)
	if err != nil {
		return err
	}
	sh, ok := s.Mobile.Driver().(mobile.Shower)
	if !ok || s.Mobile.Info(id).State != mobile.Running {
		return apperr.New("mobile_not_running", "open the device first")
	}
	if err := s.resumeMobile(id); err != nil {
		return err
	}
	dev := mobileDevice(d)
	if title != "" {
		dev.Name = title
	}
	dev.AppMode = dev.AppMode || appMode
	dev.KeepRunning = s.MobileKeepAlive(id) || (appMode && s.APKHostConfig().KeepRunning)
	s.setMobileAFKBackground(id, false)
	if err := sh.Show(ctx, dev); err != nil {
		return err
	}
	s.scheduleMobilePause(id)
	s.notify("mobile")
	return nil
}

func (s *Service) InstallMobileApps(ctx context.Context, id string, apks []string) (int, error) {
	for _, f := range apks {
		if !control.IsAppPackage(f) {
			return 0, apperr.New("mobile_apk", "only .apk, .apks, .xapk and .apkm files install")
		}
	}
	c, err := s.MobileControl(id)
	if err != nil {
		return 0, err
	}
	s.forgetMobilePause(id)
	defer s.scheduleMobilePause(id)
	for i, f := range apks {
		if err := c.Install(ctx, f); err != nil {
			var ae *apperr.Error
			if errors.As(err, &ae) {
				return i, err
			}
			if strings.Contains(err.Error(), "NO_MATCHING_ABIS") {
				return i, apperr.New("mobile_apk_abi", filepath.Base(f)+" is not made for ARM phones")
			}
			return i, apperr.New("mobile_install", filepath.Base(f)+": "+err.Error())
		}
	}
	return len(apks), nil
}

func (s *Service) InstallMobileAurora(ctx context.Context, id string) error {
	c, err := s.MobileControl(id)
	if err != nil {
		return err
	}
	s.forgetMobilePause(id)
	defer s.scheduleMobilePause(id)
	if err := c.InstallAurora(ctx); err != nil {
		return apperr.New("mobile_install", "Aurora Store: "+err.Error())
	}
	return nil
}

func (s *Service) MobileControl(id string) (*control.Device, error) {
	if s.Mobile == nil {
		return nil, errMobileUnsupported
	}
	d, err := s.liveMobile(id)
	if err != nil {
		return nil, err
	}
	ab, ok := s.Mobile.Driver().(mobile.ADBer)
	if !ok {
		return nil, errMobileUnsupported
	}
	a, ok := ab.ADB(mobileDevice(d))
	if !ok || s.Mobile.Info(id).State != mobile.Running {
		return nil, apperr.New("mobile_not_running", "open the device first")
	}
	if err := s.resumeMobile(id); err != nil {
		return nil, err
	}
	s.scheduleMobilePause(id)
	s.ctlMu.Lock()
	defer s.ctlMu.Unlock()
	if s.controls == nil {
		s.controls = map[string]*control.Device{}
	}
	if c := s.controls[id]; c != nil && c.ADB == a {
		return c, nil
	} else if c != nil {
		c.Close()
	}
	// shortcut: a device adopted after an app restart has no locale here, so new apps stay in English until its next open.
	c := &control.Device{ADB: a, Runtime: s.Dirs.MobileRuntime(), Locale: s.mobileLocale[id]}
	if fastDrv, ok := s.Mobile.Driver().(interface {
		FastScreenshot(context.Context, mobile.Device) ([]byte, int, int, error)
	}); ok {
		devSpec := mobileDevice(d)
		c.FastScreenshot = func(ctx context.Context) ([]byte, int, int, error) {
			return fastDrv.FastScreenshot(ctx, devSpec)
		}
	}
	if humanDrv, ok := s.Mobile.Driver().(interface {
		HumanTap(context.Context, mobile.Device, int, int) error
		HumanSwipe(context.Context, mobile.Device, int, int, int, int, int) error
	}); ok {
		devSpec := mobileDevice(d)
		c.HumanTap = func(ctx context.Context, x, y int) error {
			return humanDrv.HumanTap(ctx, devSpec, x, y)
		}
		c.HumanSwipe = func(ctx context.Context, x1, y1, x2, y2, ms int) error {
			return humanDrv.HumanSwipe(ctx, devSpec, x1, y1, x2, y2, ms)
		}
	}
	s.controls[id] = c
	return c, nil
}

func (s *Service) RealtimeControlSocket(id string) (string, error) {
	if s.Mobile == nil {
		return "", apperr.New("mobile_unsupported", "mobile devices are not available")
	}
	drv, ok := s.Mobile.Driver().(interface{ ControlSocket(string) (string, error) })
	if !ok {
		return "", errors.New("control socket not supported by driver")
	}
	return drv.ControlSocket(id)
}

func (s *Service) RealtimeRawTouch(ctx context.Context, id, pointers string) error {
	if s.Mobile == nil {
		return apperr.New("mobile_unsupported", "mobile devices are not available")
	}
	d, err := s.Store.GetMobileDevice(id)
	if err != nil {
		return err
	}
	drv, ok := s.Mobile.Driver().(interface {
		RawTouch(context.Context, mobile.Device, string) error
	})
	if !ok {
		return errors.New("raw touch not supported by driver")
	}
	return drv.RawTouch(ctx, mobileDevice(d), pointers)
}

func (s *Service) RealtimeCancelTouch(ctx context.Context, id string) error {
	if s.Mobile == nil {
		return apperr.New("mobile_unsupported", "mobile devices are not available")
	}
	d, err := s.Store.GetMobileDevice(id)
	if err != nil {
		return err
	}
	drv, ok := s.Mobile.Driver().(interface {
		CancelTouch(context.Context, mobile.Device) error
	})
	if !ok {
		return errors.New("cancel touch not supported by driver")
	}
	return drv.CancelTouch(ctx, mobileDevice(d))
}

func (s *Service) RealtimeScreenSize(id string) (int, int) {
	if s.Store != nil {
		if d, err := s.Store.GetMobileDevice(id); err == nil && d.ScreenW > 0 && d.ScreenH > 0 {
			return d.ScreenW, d.ScreenH
		}
	}
	return 1080, 1920
}

func (s *Service) StopAllMobile(ctx context.Context) {
	if s.Mobile == nil {
		return
	}
	var wg sync.WaitGroup
	for _, in := range s.Mobile.List() {
		if in.State == mobile.Stopped {
			continue
		}
		wg.Add(1)
		go func(id string) {
			defer wg.Done()
			if err := s.StopMobileDevice(ctx, id); err != nil {
				s.Log.Warn("stop mobile device", "device", id, "err", err)
			}
		}(in.DeviceID)
	}
	wg.Wait()
}

func (s *Service) TrashMobileDevice(ctx context.Context, id string) error {
	d, err := s.Store.GetMobileDevice(id)
	if err != nil {
		return err
	}
	if isAPKManagedDevice(d) {
		return apperr.New("mobile_apk_managed", "manage this device from the APK tab")
	}
	if err := s.StopMobileDevice(ctx, id); err != nil {
		return err
	}
	if err := s.Store.TrashMobileDevice(id); err != nil {
		return err
	}
	if s.Mobile != nil && d.Platform == runtime.GOOS && s.supportsMobileDriver(d.Driver) {
		if r, ok := s.Mobile.Driver().(interface{ DropRAM(mobile.Device) }); ok {
			r.DropRAM(mobileDevice(d))
		}
	}
	s.notify("mobile")
	return nil
}

func (s *Service) RestoreMobileDevice(id string) error {
	if err := s.Store.RestoreMobileDevice(id); err != nil {
		return err
	}
	s.notify("mobile")
	return nil
}

func (s *Service) destroyMobileDevice(ctx context.Context, d store.MobileDevice) error {
	if s.Mobile != nil && d.Platform == runtime.GOOS && s.supportsMobileDriver(d.Driver) {
		if err := s.Mobile.Stop(ctx, mobileDevice(d)); err != nil {
			return err
		}
		err := s.Mobile.Busy(d.ID, mobile.Working, func() error {
			if d.DriverRef == "" {
				return nil
			}
			return s.Mobile.Driver().Delete(ctx, mobileDevice(d))
		})
		if err != nil {
			return err
		}
	}
	for _, dir := range []string{s.Dirs.MobileDevice(d.ID), s.Dirs.MobileBackup(d.ID)} {
		if err := s.removeDirAsync(dir); err != nil {
			return err
		}
	}
	return s.Store.PurgeMobileDevice(d.ID)
}

func (s *Service) PurgeMobileDevice(ctx context.Context, id string) error {
	d, err := s.Store.GetMobileDevice(id)
	if err != nil {
		return err
	}
	if d.DeletedAt == "" {
		return apperr.New("mobile_not_trashed", "move the device to the trash first")
	}
	if err := s.destroyMobileDevice(ctx, d); err != nil {
		return err
	}
	s.notify("mobile")
	return nil
}

func (s *Service) BackupMobileDevice(ctx context.Context, id string) error {
	d, err := s.liveMobile(id)
	if err != nil {
		return err
	}
	dir := s.Dirs.MobileBackup(id)
	tmp := dir + ".new"
	err = s.Mobile.Busy(id, mobile.Working, func() error {
		if err := os.RemoveAll(tmp); err != nil {
			return err
		}
		if err := os.MkdirAll(tmp, 0o700); err != nil {
			return err
		}
		defer os.RemoveAll(tmp)
		if err := s.Mobile.Driver().Backup(ctx, mobileDevice(d), tmp); err != nil {
			return err
		}
		if err := ctx.Err(); err != nil {
			return err
		}
		return engine.PublishTree(tmp, dir)
	})
	if errors.Is(err, mobile.ErrBusy) {
		return apperr.New("mobile_running", "close the device first")
	}
	if err != nil {
		return err
	}
	if err := s.Store.MarkMobileBackedUp(id); err != nil {
		return err
	}
	s.notify("mobile")
	return nil
}

func (s *Service) RestoreMobileBackup(ctx context.Context, id string) error {
	d, err := s.liveMobile(id)
	if err != nil {
		return err
	}
	dir := s.Dirs.MobileBackup(id)
	if _, err := os.Stat(dir); err != nil {
		return apperr.New("mobile_no_backup", "this device has no backup yet")
	}
	err = s.Mobile.Busy(id, mobile.Working, func() error {
		if err := s.Mobile.Driver().Restore(ctx, mobileDevice(d), dir); err != nil {
			return err
		}
		return s.Store.SetMobilePlayProtect(id, "")
	})
	if errors.Is(err, mobile.ErrBusy) {
		return apperr.New("mobile_running", "close the device first")
	}
	if err != nil {
		return err
	}
	s.notify("mobile")
	return nil
}

func (s *Service) AdoptMobileDevices(ctx context.Context) {
	if s.Mobile == nil {
		return
	}
	ds, err := s.Store.ListMobileDevices(store.ProfileFilter{})
	if err != nil {
		s.Log.Error("list mobile devices", "err", err)
		return
	}
	devs := map[string]mobile.AdoptDevice{}
	for _, d := range ds {
		if d.Platform != runtime.GOOS || !s.supportsMobileDriver(d.Driver) {
			continue
		}
		s.upgradeMobileDriver(&d)
		a := mobile.AdoptDevice{Device: mobileDevice(d)}
		if d.ProxyID != "" {
			up, err := s.proxyUpstream(d.ProxyID)
			if err != nil {
				s.Log.Warn("mobile device proxy", "device", d.ID, "err", err)
				continue
			}
			a.Upstream = &up
		}
		devs[d.ID] = a
	}
	s.Mobile.Adopt(ctx, devs)
	for id := range devs {
		if s.Mobile.Info(id).State == mobile.Running {
			s.scheduleMobilePause(id)
		}
	}
}

func (s *Service) mobileUsesProxy(proxyID string) (string, error) {
	if s.Mobile == nil {
		return "", nil
	}
	ds, err := s.Store.ListMobileDevices(store.ProfileFilter{})
	if err != nil {
		return "", err
	}
	for _, d := range ds {
		if d.ProxyID == proxyID && s.mobileRunning(d.ID) {
			return d.Name, nil
		}
	}
	return "", nil
}

type avoProfileFile struct {
	ID         string            `json:"id"`
	Properties map[string]string `json:"properties"`
	Hardware   *struct {
		SoC *struct {
			Manufacturer string `json:"manufacturer"`
			Platform     string `json:"platform"`
			Board        string `json:"board"`
			Hardware     string `json:"hardware"`
		} `json:"soc"`
		GPU *struct {
			GLVendor   string `json:"glVendor"`
			GLRenderer string `json:"glRenderer"`
		} `json:"gpu"`
	} `json:"hardware"`
}

var legacyAVOAlias = map[string]string{
	"pixel8":        "google-pixel-8-pro",
	"pixel9":        "google-pixel-9-pro",
	"s24ultra":      "samsung-galaxy-s24-ultra",
	"s24":           "samsung-galaxy-s24",
	"s23ultra":      "samsung-galaxy-s24-ultra",
	"a54":           "samsung-galaxy-a54",
	"xiaomi14pro":   "xiaomi-mi-11",
	"xiaomi13ultra": "xiaomi-mi-11",
	"oneplus12":     "oneplus-12",
	"oppofindx6pro": "oppo-reno8-5g",
}

func canonicalMobileTemplate(tpl string) string {
	t := strings.ToLower(strings.TrimSpace(tpl))
	if alias, ok := legacyAVOAlias[t]; ok {
		return alias
	}
	return t
}

func (s *Service) loadAVOProfiles() map[string]avoProfileFile {
	dir := filepath.Join(s.Dirs.Mobile(), "avo", "engine", "profiles")
	entries, err := os.ReadDir(dir)
	if err != nil {
		dir = filepath.Join(s.Dirs.Mobile(), "avo", "profiles")
		entries, err = os.ReadDir(dir)
		if err != nil {
			return nil
		}
	}
	out := make(map[string]avoProfileFile, len(entries))
	for _, e := range entries {
		if e.IsDir() || !strings.HasSuffix(e.Name(), ".json") || e.Name() == "avo-virtual-device.json" {
			continue
		}
		b, err := os.ReadFile(filepath.Join(dir, e.Name()))
		if err != nil {
			continue
		}
		var p avoProfileFile
		if json.Unmarshal(b, &p) != nil || p.ID == "" || p.Properties["ro.product.model"] == "" {
			continue
		}
		if !vm.CertifiedAVOProfile(p.ID) {
			continue
		}
		out[p.ID] = p
	}
	if len(out) == 0 {
		return nil
	}
	return out
}

func avoProfileToIdentity(seed string, p avoProfileFile) (vm.Identity, bool) {
	var board, platform, hardware, glVendor, glRenderer string
	if p.Hardware != nil {
		if p.Hardware.SoC != nil {
			board = p.Hardware.SoC.Board
			platform = p.Hardware.SoC.Platform
			hardware = p.Hardware.SoC.Hardware
			if hardware == "" {
				if p.Hardware.SoC.Manufacturer == "QTI" {
					hardware = "qcom"
				} else {
					hardware = platform
				}
			}
		}
		if p.Hardware.GPU != nil {
			glVendor = p.Hardware.GPU.GLVendor
			glRenderer = p.Hardware.GPU.GLRenderer
		}
	}
	return vm.IdentityFromProfile(seed, p.ID, p.Properties, board, platform, hardware, glVendor, glRenderer)
}

func (s *Service) pickMobileIdentity(seed, template, excludeDeviceID string) vm.Identity {
	tpl := strings.TrimSpace(template)
	if tpl == "auto" {
		tpl = ""
	}
	avoProfiles := s.loadAVOProfiles()
	if tpl != "" {
		if p, ok := avoProfiles[tpl]; ok {
			if id, ok := avoProfileToIdentity(seed, p); ok {
				return id
			}
		}
		if p, ok := avoProfiles[canonicalMobileTemplate(tpl)]; ok {
			if id, ok := avoProfileToIdentity(seed, p); ok {
				return id
			}
		}
		return vm.IdentityFor(seed, tpl)
	}

	used := map[string]int{}
	if s.Store != nil {
		if ds, err := s.Store.ListMobileDevices(store.ProfileFilter{}); err == nil {
			for _, d := range ds {
				if d.ID == excludeDeviceID || d.Notes == apkHostNotes {
					continue
				}
				if id, ok := vm.ParseIdentity(d.IdentityJSON); ok && id.Template != "" {
					used[id.Template]++
					if c := canonicalMobileTemplate(id.Template); c != id.Template {
						used[c]++
					}
				}
			}
		}
	}

	if len(avoProfiles) > 0 {
		cands := make([]string, 0, len(avoProfiles))
		for id := range avoProfiles {
			cands = append(cands, id)
		}
		sort.Strings(cands)
		picked := vm.PickDistinctTemplate(seed, cands, used)
		if id, ok := avoProfileToIdentity(seed, avoProfiles[picked]); ok {
			return id
		}
	}

	picked := vm.PickDistinctTemplate(seed, vm.IdentityTemplates(), used)
	return vm.IdentityFor(seed, picked)
}
