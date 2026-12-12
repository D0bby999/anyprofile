// SPDX-License-Identifier: AGPL-3.0-or-later

package service

import (
	"context"
	"crypto/ed25519"
	"encoding/base64"
	"errors"
	"os"
	"path/filepath"
	"runtime"
	"strings"
	"sync"
	"testing"
	"time"

	"github.com/D0bby999/anyprofile/internal/apperr"
	"github.com/D0bby999/anyprofile/internal/engine"
	"github.com/D0bby999/anyprofile/internal/mobile"
	"github.com/D0bby999/anyprofile/internal/mobile/vm"
	"github.com/D0bby999/anyprofile/internal/netproxy"
	"github.com/D0bby999/anyprofile/internal/pro"
	"github.com/D0bby999/anyprofile/internal/store"
)

type fakeMobile struct {
	mu            sync.Mutex
	avail         error
	createErr     error
	deleteErr     error
	failDeleteRef string
	running       map[string]chan struct{}
	opts          mobile.StartOptions
	startedDev    mobile.Device
	deleted       []string
	backedUp      string
	restored      string
	droppedRAM    []string
}

func (f *fakeMobile) DropRAM(d mobile.Device) { f.droppedRAM = append(f.droppedRAM, d.ID) }

func (f *fakeMobile) Name() string     { return "vm" }
func (f *fakeMobile) Available() error { return f.avail }
func (f *fakeMobile) Create(ctx context.Context, d mobile.Device) (string, string, error) {
	return "dir-" + d.ID, "lineage-23.2", f.createErr
}

func (f *fakeMobile) Start(ctx context.Context, d mobile.Device, o mobile.StartOptions) (mobile.Run, error) {
	f.mu.Lock()
	defer f.mu.Unlock()
	f.opts = o
	f.startedDev = d
	done := make(chan struct{})
	f.running[d.ID] = done
	return mobile.Run{Launch: mobile.Launch{PID: 1}, Done: done}, nil
}

func (f *fakeMobile) Stop(ctx context.Context, d mobile.Device) error {
	f.mu.Lock()
	defer f.mu.Unlock()
	close(f.running[d.ID])
	delete(f.running, d.ID)
	return nil
}

func (f *fakeMobile) Delete(ctx context.Context, d mobile.Device) error {
	f.deleted = append(f.deleted, d.Ref)
	if f.failDeleteRef != "" && d.Ref != f.failDeleteRef {
		return nil
	}
	return f.deleteErr
}

func (f *fakeMobile) Backup(ctx context.Context, d mobile.Device, dir string) error {
	f.backedUp = dir
	return os.WriteFile(filepath.Join(dir, "vdb.qcow2"), []byte("disk"), 0o600)
}

func (f *fakeMobile) Restore(ctx context.Context, d mobile.Device, dir string) error {
	f.restored = dir
	return nil
}

func (f *fakeMobile) Adopt(ctx context.Context, d mobile.Device, l mobile.Launch, up *netproxy.Upstream) (mobile.Run, error) {
	return mobile.Run{}, errors.New("gone")
}

func newMobileService(t *testing.T, proState string) (*Service, *fakeMobile) {
	t.Helper()
	prevFree := mobileFreeBytes
	mobileFreeBytes = func(string) (int64, error) { return 64 << 30, nil }
	t.Cleanup(func() { mobileFreeBytes = prevFree })
	s, sec := newService(t)
	f := &fakeMobile{running: map[string]chan struct{}{}}
	s.Mobile = mobile.NewManager(f, s.Store, s.Log, nil)
	if proState != "" {
		if err := sec.Set(proVault, proAccount, []byte("APRO-1")); err != nil {
			t.Fatal(err)
		}
		if err := s.saveProState(proSaved{State: proState}); err != nil {
			t.Fatal(err)
		}
	}
	return s, f
}

func code(err error) string {
	var ae *apperr.Error
	if errors.As(err, &ae) {
		return ae.Code
	}
	return ""
}

func TestMobileProGate(t *testing.T) {
	ctx := context.Background()
	for _, st := range []string{"", "pending", "expired", "revoked"} {
		s, _ := newMobileService(t, st)
		if _, err := s.CreateMobileDevice(ctx, MobileInput{Name: "a"}); code(err) != "pro_required" {
			t.Errorf("state %q: create = %v", st, err)
		}
		if s.MobileAvailability().Pro {
			t.Errorf("state %q counts as Pro", st)
		}
	}
	for _, st := range []string{"active", "past_due"} {
		s, _ := newMobileService(t, st)
		if _, err := s.CreateMobileDevice(ctx, MobileInput{Name: "a"}); err != nil {
			t.Errorf("state %q: create = %v", st, err)
		}
	}
}

func TestMobileLapsedKeepsData(t *testing.T) {
	ctx := context.Background()
	s, f := newMobileService(t, "active")
	d, err := s.CreateMobileDevice(ctx, MobileInput{Name: "phone"})
	if err != nil {
		t.Fatal(err)
	}
	if err := s.saveProState(proSaved{State: "expired"}); err != nil {
		t.Fatal(err)
	}
	if _, err := s.StartMobileDevice(ctx, d.ID); code(err) != "pro_required" {
		t.Fatalf("start = %v", err)
	}
	if err := s.UpdateMobileDevice(ctx, d.ID, MobileInput{Name: "renamed"}); err != nil {
		t.Fatal(err)
	}
	if err := s.BackupMobileDevice(ctx, d.ID); err != nil {
		t.Fatal(err)
	}
	if err := s.TrashMobileDevice(ctx, d.ID); err != nil {
		t.Fatal(err)
	}
	if len(f.droppedRAM) != 1 || f.droppedRAM[0] != d.ID {
		t.Fatalf("trash kept the saved RAM state: %v", f.droppedRAM)
	}
	if err := s.PurgeMobileDevice(ctx, d.ID); err != nil {
		t.Fatal(err)
	}
	if len(f.deleted) != 1 || f.deleted[0] != "dir-"+d.ID {
		t.Fatalf("driver deleted %v", f.deleted)
	}
	if _, err := os.Stat(s.Dirs.MobileBackup(d.ID)); !os.IsNotExist(err) {
		t.Fatal("backup left behind")
	}
}

func TestMobileCreateAndStart(t *testing.T) {
	ctx := context.Background()
	s, f := newMobileService(t, "active")
	if _, err := s.ImportProxies(ctx, "gw.example:10002:u:secret2", ""); err != nil {
		t.Fatal(err)
	}
	px, _ := s.ListProxies()
	d, err := s.CreateMobileDevice(ctx, MobileInput{Name: " phone ", ProxyID: px[0].ID})
	if err != nil {
		t.Fatal(err)
	}
	if d.Name != "phone" || d.RAMMB != defaultMobileRAMMB || d.CPUs != defaultMobileCPUs ||
		d.DriverRef != "dir-"+d.ID || d.ImageVersion != "lineage-23.2" || d.Driver != "vm" {
		t.Fatalf("created %+v", d)
	}
	if _, err := s.StartMobileDevice(ctx, d.ID); err != nil {
		t.Fatal(err)
	}
	if f.opts.Timezone != "Asia/Ho_Chi_Minh" || f.opts.Locale != "vi-VN" {
		t.Fatalf("network %+v", f.opts)
	}
	if f.opts.Upstream == nil || f.opts.Upstream.Port != 10002 || f.opts.Upstream.Password != "secret2" {
		t.Fatalf("upstream %+v", f.opts.Upstream)
	}
	rows, _ := s.ListMobileDevices(store.ProfileFilter{})
	if len(rows) != 1 || rows[0].State != mobile.Running || rows[0].LastOpenAt == "" {
		t.Fatalf("rows %+v", rows)
	}
	if err := s.UpdateMobileDevice(ctx, d.ID, MobileInput{Name: "phone"}); code(err) != "mobile_running" {
		t.Fatalf("proxy change while running = %v", err)
	}
	if err := s.DeleteProxy(px[0].ID); code(err) != "proxy_in_use" {
		t.Fatalf("delete proxy = %v", err)
	}
	if err := s.BackupMobileDevice(ctx, d.ID); code(err) != "mobile_running" {
		t.Fatalf("backup while running = %v", err)
	}
	if err := s.StopMobileDevice(ctx, d.ID); err != nil {
		t.Fatal(err)
	}
	if err := s.DeleteProxy(px[0].ID); err != nil {
		t.Fatalf("delete proxy after close = %v", err)
	}
	got, _ := s.Store.GetMobileDevice(d.ID)
	if got.ProxyID != "" {
		t.Fatal("deleted proxy still set on the device")
	}
}

func TestMobileUsage(t *testing.T) {
	ctx := context.Background()
	s, _ := newMobileService(t, "active")
	if _, err := s.ImportProxies(ctx, "gw.example:10001:u:p", ""); err != nil {
		t.Fatal(err)
	}
	px, _ := s.ListProxies()
	if _, err := s.CreateMobileDevice(ctx, MobileInput{Name: "phone", ProxyID: px[0].ID}); err != nil {
		t.Fatal(err)
	}
	use, err := s.Store.ProxyUsage()
	if err != nil || len(use[px[0].ID]) != 1 || use[px[0].ID][0] != "phone" {
		t.Fatalf("usage %v %v", use, err)
	}
}

func TestMobileRefusals(t *testing.T) {
	ctx := context.Background()
	s, f := newMobileService(t, "active")
	if _, err := s.ImportProxies(ctx, "gw.example:823:u:rot", ""); err != nil {
		t.Fatal(err)
	}
	px, _ := s.ListProxies()
	for _, tc := range []struct {
		in   MobileInput
		want string
	}{
		{MobileInput{Name: "  "}, "mobile_name_required"},
		{MobileInput{Name: "a", RAMMB: 1024}, "mobile_bad_ram"},
		{MobileInput{Name: "a", CPUs: 9}, "mobile_bad_cpus"},
		{MobileInput{Name: "a", ProxyID: px[0].ID}, "proxy_rotating"},
	} {
		if _, err := s.CreateMobileDevice(ctx, tc.in); code(err) != tc.want {
			t.Errorf("%+v: %v, want %s", tc.in, err, tc.want)
		}
	}
	f.avail = apperr.New("ldplayer_missing", "install LDPlayer 9")
	if _, err := s.CreateMobileDevice(ctx, MobileInput{Name: "a"}); code(err) != "ldplayer_missing" {
		t.Fatalf("driver not ready: %v", err)
	}
	if a := s.MobileAvailability(); a.Ready || a.Reason != "ldplayer_missing" || !a.Pro {
		t.Fatalf("availability %+v", a)
	}
	f.avail = nil
	f.createErr = errors.New("first boot failed")
	if _, err := s.CreateMobileDevice(ctx, MobileInput{Name: "a"}); err == nil {
		t.Fatal("no error")
	}
	if rows, _ := s.ListMobileDevices(store.ProfileFilter{}); len(rows) != 0 {
		t.Fatalf("a device the driver could not make was kept: %+v", rows)
	}
}

func TestMobileOtherOS(t *testing.T) {
	ctx := context.Background()
	s, _ := newMobileService(t, "active")
	d := store.MobileDevice{ID: "x", Name: "made elsewhere", Driver: "vm", Platform: "plan9", RAMMB: 3072, CPUs: 4}
	if err := s.Store.CreateMobileDevice(&d); err != nil {
		t.Fatal(err)
	}
	if _, err := s.StartMobileDevice(ctx, "x"); code(err) != "mobile_other_os" {
		t.Fatalf("start = %v", err)
	}
}

func TestMobileSlots(t *testing.T) {
	for gib, want := range map[int64]int{8: 1, 16: 2, 24: 3, 32: 4, 64: 4} {
		if got := mobileSlots(gib << 30); got != want {
			t.Errorf("%d GiB: %d, want %d", gib, got, want)
		}
	}
}

func TestMobileUnsupported(t *testing.T) {
	s, _ := newService(t)
	if a := s.MobileAvailability(); a.Supported || a.Reason != "mobile_unsupported" {
		t.Fatalf("availability %+v", a)
	}
	if rows, err := s.ListMobileDevices(store.ProfileFilter{}); err != nil || len(rows) != 0 {
		t.Fatalf("%v %v", rows, err)
	}
}

func TestInstallMobileApps(t *testing.T) {
	ctx := context.Background()
	s, _ := newMobileService(t, "active")
	d, err := s.CreateMobileDevice(ctx, MobileInput{Name: "a"})
	if err != nil {
		t.Fatal(err)
	}
	if _, err := s.InstallMobileApps(ctx, d.ID, []string{"/x/app.apk", "/x/app.zip"}); code(err) != "mobile_apk" {
		t.Fatalf("not an app package: %v", err)
	}
	for _, ext := range []string{".APK", ".apks", ".xapk", ".apkm"} {
		if n, err := s.InstallMobileApps(ctx, d.ID, []string{"/x/app" + ext}); err == nil || code(err) == "mobile_apk" || n != 0 {
			t.Fatalf("installed %s on a device it cannot reach: %d %v", ext, n, err)
		}
	}
	if err := s.InstallMobileAurora(ctx, d.ID); err == nil {
		t.Fatal("installed Aurora on a device it cannot reach")
	}
}

func TestMobileRecordingState(t *testing.T) {
	ctx := context.Background()
	s, _ := newMobileService(t, "active")
	d, err := s.CreateMobileDevice(ctx, MobileInput{Name: "a"})
	if err != nil {
		t.Fatal(err)
	}
	if _, err := s.StartMobileDevice(ctx, d.ID); err != nil {
		t.Fatal(err)
	}
	if s.mobileLocale[d.ID] == "" {
		t.Fatal("open did not remember the device's language for new apps")
	}
	rec := &mobileRecording{done: make(chan struct{})}
	s.recordings = map[string]*mobileRecording{d.ID: rec}
	if !s.mobileRecording(d.ID) {
		t.Fatal("a running recording is not seen")
	}
	close(rec.done)
	if s.mobileRecording(d.ID) {
		t.Fatal("a finished recording still holds off the freeze")
	}
	rec2 := &mobileRecording{done: make(chan struct{})}
	s.recordings[d.ID] = rec2
	if err := s.StopMobileDevice(ctx, d.ID); err != nil {
		t.Fatal(err)
	}
	if s.mobileRecording(d.ID) {
		t.Fatal("closing the device left its recording behind")
	}
}

func TestWatchMobileProxies(t *testing.T) {
	ctx := context.Background()
	s, _ := newMobileService(t, "active")
	if _, err := s.ImportProxies(ctx, "gw.example:10002:u:secret2", ""); err != nil {
		t.Fatal(err)
	}
	px, _ := s.ListProxies()
	d, err := s.CreateMobileDevice(ctx, MobileInput{Name: "phone", ProxyID: px[0].ID})
	if err != nil {
		t.Fatal(err)
	}
	var down bool
	pings := 0
	s.PingProxy = func(_ context.Context, up netproxy.Upstream) error {
		pings++
		if up.Port != 10002 || up.Password != "secret2" {
			t.Errorf("pinged %+v", up)
		}
		if down {
			return errors.New("connection refused")
		}
		return nil
	}
	misses := map[string]int{}
	failed := func() bool { p, _ := s.Store.GetProxy(px[0].ID); return p.FailedAt != "" }

	s.watchMobileProxies(ctx, misses)
	if pings != 0 {
		t.Fatal("a stopped device's proxy was tried")
	}
	if _, err := s.StartMobileDevice(ctx, d.ID); err != nil {
		t.Fatal(err)
	}
	down = true
	s.watchMobileProxies(ctx, misses)
	if failed() {
		t.Fatal("one missed try marked the proxy failed")
	}
	s.watchMobileProxies(ctx, misses)
	if !failed() {
		t.Fatal("two missed tries did not mark the proxy failed")
	}
	down = false
	s.watchMobileProxies(ctx, misses)
	if failed() {
		t.Fatal("an answering proxy stayed failed")
	}
	if pings != 3 {
		t.Fatalf("pings = %d, want 3", pings)
	}
}

type fakeInstaller struct {
	*fakeMobile
	offered  []engine.Release
	installs int
}

func (f *fakeInstaller) InstallStatus() mobile.InstallStatus {
	return mobile.InstallStatus{Image: mobile.Component{Installed: "23.2"}}
}

func (f *fakeInstaller) Install(ctx context.Context, progress func(string, int64, int64)) error {
	f.installs++
	return nil
}

func (f *fakeInstaller) OfferRuntime(rs []engine.Release) error {
	f.offered = rs
	return nil
}

func TestMobileRuntimeComesWithPro(t *testing.T) {
	s, _ := newService(t)
	f := newFakePro(t, s)
	rt := pro.Runtime{Engine: "anymobile", Version: "1.0.0", Platform: engine.HostPlatform(), QEMU: "11.1.2",
		SHA256: strings.Repeat("a", 64), Files: map[string]string{"bin/qemu-system-aarch64": strings.Repeat("b", 64)},
		Bin: "bin/qemu-system-aarch64", URL: "https://pro.test/v1/runtime/1/t/anymobile-1.0.0-darwin-arm64.tar.xz",
		SourceURL: "https://pro.test/v1/runtime/1/t/anymobile-1.0.0-source.tar"}
	rt.Sig = base64.StdEncoding.EncodeToString(ed25519.Sign(f.priv, pro.RuntimeMessage(rt.Engine, rt.Platform, rt.Version, rt.SHA256)))
	forged := rt
	forged.Version, forged.Sig = "9.9.9", base64.StdEncoding.EncodeToString(make([]byte, 64))
	f.runtimes = []pro.Runtime{forged, rt}
	inst := &fakeInstaller{fakeMobile: &fakeMobile{running: map[string]chan struct{}{}}}
	s.Mobile = mobile.NewManager(inst, s.Store, s.Log, nil)
	ctx := context.Background()

	s.OfferMobileRuntime()
	if len(inst.offered) != 0 {
		t.Fatalf("offered without Pro: %+v", inst.offered)
	}
	if _, err := s.ProActivate(ctx, f.key); err != nil {
		t.Fatal(err)
	}
	if len(inst.offered) != 1 || inst.offered[0].Version != "1.0.0" || inst.offered[0].Chromium != "11.1.2" ||
		inst.offered[0].Validate() != nil {
		t.Fatalf("offered %+v", inst.offered)
	}
	asks := f.asks
	if err := s.InstallMobileRuntime(ctx, func(string, int64, int64) {}); err != nil || inst.installs != 1 || f.asks != asks+1 {
		t.Fatalf("install: %v, %d installs, %d asks", err, inst.installs, f.asks-asks)
	}
	if u, err := s.MobileRuntimeSourceURL(ctx); err != nil || u != rt.SourceURL {
		t.Fatalf("source %q %v", u, err)
	}
	f.revoked = true
	if _, err := s.ProCheck(ctx, true); code(err) != "pro_revoked" {
		t.Fatalf("revoked: %v", err)
	}
	if len(inst.offered) != 0 {
		t.Fatalf("offered after revoking: %+v", inst.offered)
	}
}

func TestMobilePresets(t *testing.T) {
	for _, tc := range []struct {
		preset              string
		ram, cpus, w, h, dp int
	}{
		{"automation", 2048, 2, 540, 1170, 220},
		{"balanced", 4096, 3, 780, 1688, 320},
		{"interactive", 4096, 6, 780, 1688, 320},
	} {
		in := MobileInput{Name: "phone", Preset: tc.preset}
		if err := checkMobileInput(&in); err != nil {
			t.Fatalf("%s: %v", tc.preset, err)
		}
		if in.RAMMB != tc.ram || in.CPUs != tc.cpus || in.ScreenW != tc.w || in.ScreenH != tc.h || in.Density != tc.dp {
			t.Fatalf("%s = %+v", tc.preset, in)
		}
	}
	for _, tc := range []struct {
		in   MobileInput
		want string
	}{
		{MobileInput{Name: "a", Preset: "huge"}, "mobile_bad_preset"},
		{MobileInput{Name: "a", Preset: "automation", ScreenW: 100}, "mobile_bad_screen"},
		{MobileInput{Name: "a", Preset: "automation", Density: 999}, "mobile_bad_density"},
	} {
		if err := checkMobileInput(&tc.in); code(err) != tc.want {
			t.Errorf("%+v = %v, want %s", tc.in, err, tc.want)
		}
	}
}

func TestMobileHeadlessStart(t *testing.T) {
	ctx := context.Background()
	s, f := newMobileService(t, "active")
	d, err := s.CreateMobileDevice(ctx, MobileInput{Name: "phone", Preset: "automation"})
	if err != nil {
		t.Fatal(err)
	}
	if d.RAMMB != 2048 || d.CPUs != 2 || d.ScreenW != 540 || d.ScreenH != 1170 || d.WithGMS {
		t.Fatalf("created %+v", d)
	}
	if _, err := s.StartMobileDeviceHeadless(ctx, d.ID); err != nil {
		t.Fatal(err)
	}
	if !f.opts.Headless {
		t.Fatal("headless start passed Headless=false")
	}
	if err := s.StopMobileDevice(ctx, d.ID); err != nil {
		t.Fatal(err)
	}
	if _, err := s.StartMobileDevice(ctx, d.ID); err != nil {
		t.Fatal(err)
	}
	if f.opts.Headless {
		t.Fatal("the UI start opened headless")
	}
}

func TestMobileGMSAndIdentityDefaults(t *testing.T) {
	ctx := context.Background()
	s, _ := newMobileService(t, "active")
	d, err := s.CreateMobileDevice(ctx, MobileInput{
		Name: "iPhone Frame", Preset: "interactive",
		ScreenW: 1170, ScreenH: 2532, Density: 460,
		IdentityTemplate: "pixel8",
	})
	if err != nil {
		t.Fatal(err)
	}
	if !d.WithGMS || d.ScreenW != 1170 || d.ScreenH != 2532 {
		t.Fatalf("created %+v", d)
	}
	if !strings.Contains(d.IdentityJSON, "Pixel 8") || !strings.Contains(d.IdentityJSON, "0x411fd410") {
		t.Fatalf("identity = %q", d.IdentityJSON)
	}
}

func TestStartMobilePreservesExistingGMSIdentity(t *testing.T) {
	ctx := context.Background()
	s, f := newMobileService(t, "active")
	profDir := filepath.Join(s.Dirs.Mobile(), "avo", "engine", "profiles")
	if err := os.MkdirAll(profDir, 0o700); err != nil {
		t.Fatal(err)
	}
	body := `{"id":"google-pixel-9-pro","properties":{"ro.product.brand":"google","ro.product.manufacturer":"Google","ro.product.model":"Pixel 9 Pro","ro.product.device":"caiman","ro.product.name":"caiman","ro.build.fingerprint":"google/caiman/caiman:15/AP4A.250205.002/12821496:user/release-keys"}}`
	if err := os.WriteFile(filepath.Join(profDir, "google-pixel-9-pro.json"), []byte(body), 0o600); err != nil {
		t.Fatal(err)
	}
	origID, _ := vm.IdentityFromProfile("legacy-keep", "realme-c33", map[string]string{
		"ro.product.brand":     "realme",
		"ro.product.model":     "RMX3624",
		"ro.product.device":    "RMX3624L1",
		"ro.product.name":      "RMX3624",
		"ro.build.fingerprint": "realme/RMX3624/RMX3624L1:12/SP1A.210812.016/R.202210121500:user/release-keys",
	}, "ums9230", "ums9230", "ums9230", "ARM", "Mali-G57")
	origJSON := vm.MarshalIdentity(origID)
	dev := store.MobileDevice{
		ID: "legacy-keep", Name: "Dobby", Driver: "vm", Platform: runtime.GOOS,
		RAMMB: 4096, CPUs: 3, Preset: "balanced", ScreenW: 780, ScreenH: 1688, Density: 320,
		WithGMS: true, IdentityJSON: origJSON,
	}
	if err := s.Store.CreateMobileDevice(&dev); err != nil {
		t.Fatal(err)
	}
	if _, err := s.StartMobileDevice(ctx, dev.ID); err != nil {
		t.Fatalf("StartMobileDevice: %v", err)
	}
	got, err := s.Store.GetMobileDevice(dev.ID)
	if err != nil {
		t.Fatal(err)
	}
	if got.IdentityJSON != origJSON {
		t.Fatalf("existing identity was silently mutated: got %q want %q", got.IdentityJSON, origJSON)
	}
	if f.startedDev.IdentityJSON != origJSON {
		t.Fatalf("driver received mutated identity: got %q want %q", f.startedDev.IdentityJSON, origJSON)
	}
}

func TestStartMobilePopulatesMissingGMSIdentity(t *testing.T) {
	ctx := context.Background()
	s, _ := newMobileService(t, "active")
	profDir := filepath.Join(s.Dirs.Mobile(), "avo", "engine", "profiles")
	if err := os.MkdirAll(profDir, 0o700); err != nil {
		t.Fatal(err)
	}
	body := `{"id":"google-pixel-9-pro","properties":{"ro.product.brand":"google","ro.product.manufacturer":"Google","ro.product.model":"Pixel 9 Pro","ro.product.device":"caiman","ro.product.name":"caiman","ro.build.fingerprint":"google/caiman/caiman:15/AP4A.250205.002/12821496:user/release-keys"}}`
	if err := os.WriteFile(filepath.Join(profDir, "google-pixel-9-pro.json"), []byte(body), 0o600); err != nil {
		t.Fatal(err)
	}
	dev := store.MobileDevice{
		ID: "missing-id", Name: "Empty", Driver: "vm", Platform: runtime.GOOS,
		RAMMB: 4096, CPUs: 3, Preset: "balanced", ScreenW: 780, ScreenH: 1688, Density: 320,
		WithGMS: true, IdentityJSON: "",
	}
	if err := s.Store.CreateMobileDevice(&dev); err != nil {
		t.Fatal(err)
	}
	if _, err := s.StartMobileDevice(ctx, dev.ID); err != nil {
		t.Fatalf("StartMobileDevice: %v", err)
	}
	got, err := s.Store.GetMobileDevice(dev.ID)
	if err != nil {
		t.Fatal(err)
	}
	filled, ok := vm.ParseIdentity(got.IdentityJSON)
	if !ok || filled.Template != "google-pixel-9-pro" {
		t.Fatalf("expected populated certified identity, got %+v", filled)
	}
}

func TestRestoreDropsPreviousPlayProtectVerdict(t *testing.T) {
	s, _ := newMobileService(t, "active")
	ctx := context.Background()
	d, err := s.CreateMobileDevice(ctx, MobileInput{Name: "Restore"})
	if err != nil {
		t.Fatal(err)
	}
	if err := s.BackupMobileDevice(ctx, d.ID); err != nil {
		t.Fatal(err)
	}
	s.Clock = func() time.Time { return time.Unix(100, 0) }
	s.saveMobilePlayProtect(d, vm.PlayProtectInfo{Status: "certified", IssuedAt: 90, ExpiresAt: 110, CheckedAt: 99})
	if err := s.RestoreMobileBackup(ctx, d.ID); err != nil {
		t.Fatal(err)
	}
	if _, err := s.MobilePlayProtectInfo(ctx, d.ID); code(err) != "mobile_not_running" {
		t.Fatalf("restore reused a verdict from different disk contents: %v", err)
	}
}

func TestMobilePlayProtectOfflineCache(t *testing.T) {
	ctx := context.Background()
	s, _ := newMobileService(t, "active")
	d, err := s.CreateMobileDevice(ctx, MobileInput{Name: "Dobby"})
	if err != nil {
		t.Fatal(err)
	}
	if _, err := s.MobilePlayProtectInfo(ctx, d.ID); err == nil {
		t.Fatal("expected mobile_not_running when stopped without cached status")
	}
	now := int64(1700000200)
	s.Clock = func() time.Time { return time.Unix(now, 0) }
	changes := 0
	s.OnChange = func(kind string) {
		if kind == "mobile" {
			changes++
		}
	}
	s.saveMobilePlayProtect(d, vm.PlayProtectInfo{
		Status:          "uncertified",
		Kind:            "uncertified",
		GSFID:           "4519623168241069461",
		IssuedAt:        1700000000,
		ExpiresAt:       1700700000,
		CheckedAt:       1700000100,
		RegistrationURL: vm.PlayProtectUncertifiedURL,
	})
	info, err := s.MobilePlayProtectInfo(ctx, d.ID)
	if err != nil || info.GSFID != "4519623168241069461" || info.Kind != "uncertified" {
		t.Fatalf("cached MobilePlayProtectInfo = (%+v, %v)", info, err)
	}
	rows, err := s.ListMobileDevices(store.ProfileFilter{})
	if err != nil || len(rows) != 1 || rows[0].PlayProtect == nil || rows[0].PlayProtect.GSFID != "4519623168241069461" {
		t.Fatalf("ListMobileDevices PlayProtect = %+v, err = %v", rows, err)
	}
	info.CheckedAt++
	s.saveMobilePlayProtect(rows[0].MobileDevice, info)
	if changes != 1 {
		t.Fatalf("timestamp-only update triggered a reload: %d events", changes)
	}
	if got, err := s.MobilePlayProtectInfo(ctx, d.ID); err != nil || got.CheckedAt != info.CheckedAt {
		t.Fatalf("latest check not persisted: %+v, %v", got, err)
	}
	now = info.ExpiresAt
	if got, err := s.MobilePlayProtectInfo(ctx, d.ID); err != nil || got.Status != "unknown" || got.Kind != "expired" || got.GSFID != info.GSFID {
		t.Fatalf("expired result: %+v, %v", got, err)
	}
	rows, err = s.ListMobileDevices(store.ProfileFilter{})
	if err != nil || len(rows) != 1 || rows[0].PlayProtect == nil || rows[0].PlayProtect.Kind != "expired" {
		t.Fatalf("expired row: %+v, %v", rows, err)
	}
}
