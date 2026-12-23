// SPDX-License-Identifier: AGPL-3.0-or-later

//go:build darwin

package avo

import (
	"archive/zip"
	"bufio"
	"bytes"
	"context"
	"crypto/sha256"
	"encoding/hex"
	"fmt"
	"io"
	"net"
	"net/http"
	"net/http/httptest"
	"os"
	"os/exec"
	"path/filepath"
	"strings"
	"testing"
	"time"

	"github.com/D0bby999/anyprofile/internal/engine"
	"github.com/D0bby999/anyprofile/internal/mobile"
	"github.com/D0bby999/anyprofile/internal/mobile/adb"
	"github.com/D0bby999/anyprofile/internal/mobile/vm"
)

func TestLocateRuntime(t *testing.T) {
	dir := t.TempDir()
	for _, rel := range []string{
		"bin/anyprofile-vmm",
		"bin/anyprofile-view",
		"bin/adb",
		"gfxstream/lib64/libgfxstream_backend.dylib",
		"image/123/boot.img",
		"image/123/init_boot.img",
		"image/123/vbmeta.img",
		"image/123/vendor_boot.img",
		"image/123/super.img",
		"image/123/userdata.img",
	} {
		p := filepath.Join(dir, rel)
		if err := os.MkdirAll(filepath.Dir(p), 0o755); err != nil {
			t.Fatal(err)
		}
		if err := os.WriteFile(p, []byte("x"), 0o644); err != nil {
			t.Fatal(err)
		}
	}
	if err := os.WriteFile(filepath.Join(dir, "image/current"), []byte("123\n"), 0o644); err != nil {
		t.Fatal(err)
	}
	rt, err := Locate(dir)
	if err != nil {
		t.Fatalf("Locate: %v", err)
	}
	if rt.ImageVersion != "123" {
		t.Fatalf("ImageVersion = %q, want 123", rt.ImageVersion)
	}
	t.Setenv("ANYPROFILE_AVO_DIR", dir)
	if got := RootFor("/ignored/qemu"); got != dir {
		t.Fatalf("RootFor env = %q, want %q", got, dir)
	}
}

func TestDriverAutoMigratesFromLegacyQEMU(t *testing.T) {
	root := t.TempDir()
	t.Setenv("ANYPROFILE_AVO_DIR", filepath.Join(root, "avo"))
	qemu, devices := filepath.Join(root, "runtime"), filepath.Join(root, "devices")
	metal := New(qemu, devices, nil)
	if got := metal.UpdateInstallers(); len(got) != 0 {
		t.Fatalf("fresh install scheduled: %v", got)
	}
	p := filepath.Join(qemu, "qemu", "VERSION")
	if err := os.MkdirAll(filepath.Dir(p), 0o700); err != nil {
		t.Fatal(err)
	}
	if err := os.WriteFile(p, []byte("1.0.2"), 0o600); err != nil {
		t.Fatal(err)
	}
	if got := metal.UpdateInstallers(); len(got) != 1 || got[0] != metal {
		t.Fatalf("legacy QEMU install should auto-migrate to Metal: %v", got)
	}
	if metal.Name() != "avo" || metal.Available() == nil || metal.InstallStatus().Runtime.Engine != RuntimeEngine {
		t.Fatal("Metal driver should be primary when missing")
	}
	if !metal.SupportsDriver("avo") || !metal.SupportsDriver("vm") || metal.SupportsDriver("ldplayer") {
		t.Fatal("Metal driver should accept both avo and legacy macOS vm devices")
	}
	if err := metal.Install(context.Background(), nil); err != errNoRelease {
		t.Fatalf("expected errNoRelease without Metal offer, got: %v", err)
	}
}

func TestLegacyDeviceNeverGetsBlankDisks(t *testing.T) {
	d := New(t.TempDir(), t.TempDir(), nil)
	dev := mobile.Device{ID: "legacy", Driver: "vm"}
	if err := os.MkdirAll(d.dir(dev), 0o700); err != nil {
		t.Fatal(err)
	}
	old := filepath.Join(d.dir(dev), "vdb.qcow2")
	if err := os.WriteFile(old, []byte("legacy"), 0o600); err != nil {
		t.Fatal(err)
	}
	rt := Runtime{ImageDir: t.TempDir()}
	base := cleanBaseDir(rt)
	if err := os.MkdirAll(base, 0o700); err != nil {
		t.Fatal(err)
	}
	for _, f := range append([]string{"READY"}, instanceDisks...) {
		if err := os.WriteFile(filepath.Join(base, f), []byte(cleanReadyStamp), 0o600); err != nil {
			t.Fatal(err)
		}
	}
	if err := d.ensureDisks(context.Background(), rt, dev, d.instDir(dev)); err == nil {
		t.Fatal("initialized blank disks over a legacy device")
	}
	if b, err := os.ReadFile(old); err != nil || string(b) != "legacy" || exists(filepath.Join(d.instDir(dev), "userdata.img")) {
		t.Fatalf("legacy disk not preserved: %v", err)
	}
}

func TestBootKeepsHealthyADBTransport(t *testing.T) {
	dir := t.TempDir()
	bin := filepath.Join(dir, "adb")
	if err := os.WriteFile(bin, []byte(`#!/bin/sh
cd "${0%/*}" || exit 1
echo "$1" >> calls
case "$1" in
  -s) if [ ! -f offline ]; then touch offline; exit 1; fi
      if [ ! -f booting ]; then touch booting; exit 0; fi
      echo 1 ;;
esac
`), 0700); err != nil {
		t.Fatal(err)
	}
	ctx, cancel := context.WithTimeout(context.Background(), 6*time.Second)
	defer cancel()
	if err := waitBootClean(ctx, adb.Client{Bin: bin, Port: 1234}, nil); err != nil {
		t.Fatal(err)
	}
	calls, err := os.ReadFile(filepath.Join(dir, "calls"))
	if err != nil {
		t.Fatal(err)
	}
	if string(calls) != "connect\n-s\ndisconnect\nconnect\n-s\n-s\n" {
		t.Fatalf("unexpected ADB calls: %s", calls)
	}
}

func TestADBBridgeAndControl(t *testing.T) {
	dir := t.TempDir()
	vsock := filepath.Join(dir, "v.sock")
	ln, err := net.Listen("unix", vsock)
	if err != nil {
		t.Fatal(err)
	}
	defer ln.Close()
	go func() {
		for {
			c, err := ln.Accept()
			if err != nil {
				return
			}
			go func(c net.Conn) {
				defer c.Close()
				r := bufio.NewReader(c)
				line, err := r.ReadString('\n')
				if err != nil || line != "CONNECT 5555\n" {
					return
				}
				_, _ = io.WriteString(c, "OK 10001\n")
				_, _ = io.Copy(c, r)
			}(c)
		}
	}()

	b, err := startADBBridge(vsock)
	if err != nil {
		t.Fatal(err)
	}
	defer b.Close()

	conn, err := net.DialTimeout("tcp", fmt.Sprintf("127.0.0.1:%d", b.Port), 2*time.Second)
	if err != nil {
		t.Fatal(err)
	}
	defer conn.Close()
	_, _ = io.WriteString(conn, "ping-adb")
	buf := make([]byte, 8)
	if _, err := io.ReadFull(conn, buf); err != nil || string(buf) != "ping-adb" {
		t.Fatalf("bridge echo = %q, %v", buf, err)
	}

	ctrl := filepath.Join(dir, "c.sock")
	cln, err := net.Listen("unix", ctrl)
	if err != nil {
		t.Fatal(err)
	}
	defer cln.Close()
	go func() {
		for {
			c, err := cln.Accept()
			if err != nil {
				return
			}
			line, _ := bufio.NewReader(c).ReadString('\n')
			if strings.HasPrefix(line, "bad") {
				_, _ = io.WriteString(c, "error denied\n")
			} else {
				_, _ = io.WriteString(c, "ok\n")
			}
			c.Close()
		}
	}()
	if _, err := sendControl(context.Background(), ctrl, "pause"); err != nil {
		t.Fatalf("sendControl ok: %v", err)
	}
	if _, err := sendControl(context.Background(), ctrl, "bad"); err == nil || !strings.Contains(err.Error(), "denied") {
		t.Fatalf("sendControl bad: got %v", err)
	}
}

func TestBuildLaunchSpecAndClusters(t *testing.T) {
	dir := t.TempDir()
	profiles := filepath.Join(dir, "profiles")
	layers := filepath.Join(dir, "layers")
	if err := os.MkdirAll(profiles, 0o755); err != nil {
		t.Fatal(err)
	}
	if err := os.MkdirAll(layers, 0o755); err != nil {
		t.Fatal(err)
	}
	for _, f := range []string{"libVkLayer_avo_gfxstream_sync.so", "libVkLayer_avo_profile.so", "libGLES_avo_profile.so"} {
		if err := os.WriteFile(filepath.Join(layers, f), []byte("so"), 0o644); err != nil {
			t.Fatal(err)
		}
	}
	tpl := `{
  "schema": 1,
  "id": "samsung-galaxy-s24-ultra",
  "name": "Samsung Galaxy S24 Ultra",
  "properties": {
    "ro.product.brand": "samsung",
    "ro.product.model": "SM-S928B"
  },
  "hardware": {
    "soc": {
      "manufacturer": "QTI",
      "platform": "pineapple",
      "properties": {"ro.vendor.qti.soc_model": "SM8650"}
    },
    "cpu": {
      "clusters": [
        {"cores": 2, "implementer": 65, "part": 3456, "maxFreqKHz": 2265600, "minFreqKHz": 300000},
        {"cores": 1, "implementer": 65, "part": 3458, "maxFreqKHz": 3302400, "minFreqKHz": 576000}
      ]
    },
    "gpu": {
      "glVendor": "Qualcomm",
      "glRenderer": "Adreno (TM) 750"
    }
  }
}`
	if err := os.WriteFile(filepath.Join(profiles, "samsung-galaxy-s24-ultra.json"), []byte(tpl), 0o644); err != nil {
		t.Fatal(err)
	}

	rt := Runtime{ProfilesDir: profiles, LayersDir: layers}
	id := vm.IdentityFor("dev1", "s24ultra")
	dev := mobile.Device{
		ID:           "dev1",
		CPUs:         4,
		IdentityJSON: vm.MarshalIdentity(id),
	}
	spec := BuildLaunchSpec(rt, dev, true)
	if spec.Hardware != "qcom" {
		t.Fatalf("Hardware = %q, want qcom", spec.Hardware)
	}
	for _, want := range []string{
		"ro.product.model=SM-S928B",
		"ro.vendor.qti.soc_model=SM8650",
		"ro.build.display.id=AP3A.240905.015.A2",
		"ro.build.flavor=e3qxxx-user",
		"ro.build.description=e3qxxx-user 15 AP3A.240905.015.A2 S928BXXU4BYD9 release-keys",
		"ro.build.product=e3q",
		"ro.bootimage.build.tags=release-keys",
		"ro.bootimage.build.type=user",
		"debug.avo.gl.vendor=Qualcomm",
		"debug.avo.gl.renderer=Adreno (TM) 750",
		"debug.vulkan.layer.9=VK_LAYER_AVO_gfxstream_sync",
		"debug.avo.gl.es32=1",
		"ro.opengles.version=196610",
		"debug.gles.layers=libGLES_avo_profile.so",
	} {
		if !strings.Contains(spec.PropertiesText, want) {
			t.Fatalf("PropertiesText missing %q:\n%s", want, spec.PropertiesText)
		}
	}
	if spec.CPUClusters != "3x410fd800@300000-2265600,1x410fd820@576000-3302400" {
		t.Fatalf("CPUClusters = %q", spec.CPUClusters)
	}
}

func TestBuildLaunchSpecConsistentLegacyAliasAndReleaseProps(t *testing.T) {
	profiles := t.TempDir()
	tpl := `{
  "schema": 1,
  "id": "samsung-galaxy-s24-ultra",
  "name": "Samsung Galaxy S24 Ultra",
  "properties": {
    "ro.product.brand": "samsung",
    "ro.product.manufacturer": "samsung",
    "ro.product.model": "SM-S928B",
    "ro.product.device": "e3q",
    "ro.product.name": "e3qxxx",
    "ro.build.fingerprint": "samsung/e3qxxx/e3q:14/UP1A.231005.007/S928BXXU1AXB5:user/release-keys"
  }
}`
	if err := os.WriteFile(filepath.Join(profiles, "samsung-galaxy-s24-ultra.json"), []byte(tpl), 0o644); err != nil {
		t.Fatal(err)
	}
	dev := mobile.Device{
		ID:           "legacy-s23",
		CPUs:         3,
		IdentityJSON: vm.MarshalIdentity(vm.IdentityFor("legacy-s23", "s23ultra")),
	}
	spec := BuildLaunchSpec(Runtime{ProfilesDir: profiles}, dev, false)
	for _, want := range []string{
		"ro.build.fingerprint=samsung/e3qxxx/e3q:14/UP1A.231005.007/S928BXXU1AXB5:user/release-keys",
		"ro.vendor.build.fingerprint=samsung/e3qxxx/e3q:14/UP1A.231005.007/S928BXXU1AXB5:user/release-keys",
		"ro.system.build.fingerprint=samsung/e3qxxx/e3q:14/UP1A.231005.007/S928BXXU1AXB5:user/release-keys",
		"ro.vendor_dlkm.build.fingerprint=samsung/e3qxxx/e3q:14/UP1A.231005.007/S928BXXU1AXB5:user/release-keys",
		"ro.build.id=UP1A.231005.007",
		"ro.build.version.incremental=S928BXXU1AXB5",
		"ro.product.odm.model=SM-S928B",
		"ro.product.odm.device=e3q",
		"ro.product.system.model=SM-S928B",
		"ro.product.bootimage.model=SM-S928B",
		"ro.product.vendor_dlkm.device=e3q",
		"ro.build.tags=release-keys",
		"ro.build.type=user",
		"ro.boot.verifiedbootstate=green",
		"ro.boot.vbmeta.device_state=locked",
		"ro.boot.flash.locked=1",
		"ro.bootloader=e3q-S928BXXU1AXB5",
	} {
		if !strings.Contains(spec.PropertiesText, want) {
			t.Fatalf("PropertiesText missing %q:\n%s", want, spec.PropertiesText)
		}
	}
	if strings.Contains(spec.PropertiesText, "SM-S918B") || strings.Contains(spec.PropertiesText, "dm3q") {
		t.Fatalf("PropertiesText leaked stale legacy alias props:\n%s", spec.PropertiesText)
	}
	if strings.Contains(spec.PropertiesText, "ro.debuggable=0") {
		t.Fatalf("must not set ro.debuggable=0 (breaks adb root):\n%s", spec.PropertiesText)
	}
}

func TestBuildLaunchSpecRemapsUncertifiedGMSProfile(t *testing.T) {
	profiles := t.TempDir()
	certified := `{
  "schema": 1,
  "id": "google-pixel-9-pro",
  "name": "Google Pixel 9 Pro",
  "properties": {
    "ro.product.brand": "google",
    "ro.product.manufacturer": "Google",
    "ro.product.model": "Pixel 9 Pro",
    "ro.product.device": "caiman",
    "ro.product.name": "caiman",
    "ro.build.fingerprint": "google/caiman/caiman:15/AP4A.250205.002/12821496:user/release-keys"
  },
  "hardware": {"soc": {"board": "zumapro", "platform": "zumapro", "hardware": "caiman"}}
}`
	uncertified := `{
  "schema": 1,
  "id": "realme-c33",
  "name": "realme C33",
  "properties": {
    "ro.product.brand": "realme",
    "ro.product.manufacturer": "realme",
    "ro.product.model": "RMX3624",
    "ro.product.device": "RMX3624L1",
    "ro.product.name": "RMX3624",
    "ro.build.fingerprint": "realme/RMX3624/RMX3624L1:12/SP1A.210812.016/R.202210121500:user/release-keys"
  }
}`
	if err := os.WriteFile(filepath.Join(profiles, "google-pixel-9-pro.json"), []byte(certified), 0o644); err != nil {
		t.Fatal(err)
	}
	if err := os.WriteFile(filepath.Join(profiles, "realme-c33.json"), []byte(uncertified), 0o644); err != nil {
		t.Fatal(err)
	}
	id, ok := vm.IdentityFromProfile("dobby-1", "realme-c33", map[string]string{
		"ro.product.brand":     "realme",
		"ro.product.model":     "RMX3624",
		"ro.product.device":    "RMX3624L1",
		"ro.product.name":      "RMX3624",
		"ro.build.fingerprint": "realme/RMX3624/RMX3624L1:12/SP1A.210812.016/R.202210121500:user/release-keys",
	}, "ums9230", "ums9230", "ums9230", "ARM", "Mali-G57")
	if !ok {
		t.Fatal("IdentityFromProfile failed")
	}
	dev := mobile.Device{
		ID:           "dobby-1",
		CPUs:         3,
		WithGMS:      true,
		IdentityJSON: vm.MarshalIdentity(id),
	}
	spec := BuildLaunchSpec(Runtime{ProfilesDir: profiles}, dev, false)
	wantFP := "google/caiman/caiman:15/AP4A.250205.002/12821496:user/release-keys"
	if spec.Fingerprint != wantFP {
		t.Fatalf("Fingerprint = %q, want %q", spec.Fingerprint, wantFP)
	}
	for _, want := range []string{
		"ro.build.fingerprint=" + wantFP,
		"ro.product.model=Pixel 9 Pro",
		"ro.product.board=zumapro",
		"ro.board.platform=zumapro",
		"ro.build.id=AP4A.250205.002",
		"ro.build.version.incremental=12821496",
	} {
		if !strings.Contains(spec.PropertiesText, want) {
			t.Fatalf("PropertiesText missing %q:\n%s", want, spec.PropertiesText)
		}
	}
	if strings.Contains(spec.PropertiesText, "RMX3624") || strings.Contains(spec.PropertiesText, "ums9230") {
		t.Fatalf("PropertiesText leaked uncertified realme-c33 props:\n%s", spec.PropertiesText)
	}
	propPath := filepath.Join(t.TempDir(), "identity.prop")
	if err := os.WriteFile(propPath, []byte(spec.PropertiesText), 0o600); err != nil {
		t.Fatal(err)
	}
	if got := readIdentityProp(propPath, "ro.build.fingerprint"); got != wantFP {
		t.Fatalf("readIdentityProp = %q, want %q", got, wantFP)
	}
}

func TestShowOnPlacesMultipleDevicesSideBySideWithoutOverlap(t *testing.T) {
	dir := t.TempDir()
	viewBin := filepath.Join(dir, "view")
	if err := os.WriteFile(viewBin, []byte("#!/bin/sh\nsleep 30\n"), 0o700); err != nil {
		t.Fatal(err)
	}
	drv := New(dir, dir, nil)
	slot0 := vm.DefaultWindow(0, 780, 1688)
	d1 := mobile.Device{ID: "dev-1", Name: "Phone 1", ScreenW: 780, ScreenH: 1688}
	d2 := mobile.Device{ID: "dev-2", Name: "Phone 2", ScreenW: 780, ScreenH: 1688}
	if err := os.MkdirAll(drv.dir(d1), 0o700); err != nil {
		t.Fatal(err)
	}
	if err := os.MkdirAll(drv.dir(d2), 0o700); err != nil {
		t.Fatal(err)
	}
	_ = drv.saveWindow(d1, slot0)
	_ = drv.saveWindow(d2, slot0)

	p1 := &proc{rt: Runtime{View: viewBin}, ctrlSock: filepath.Join(dir, "1.sock"), adb: adb.Client{Bin: "/usr/bin/true", Port: 5555}}
	p2 := &proc{rt: Runtime{View: viewBin}, ctrlSock: filepath.Join(dir, "2.sock"), adb: adb.Client{Bin: "/usr/bin/true", Port: 5556}}
	defer func() {
		drv.closeWindow(p1)
		drv.closeWindow(p2)
	}()

	drv.showOn(context.Background(), d1, p1)
	drv.showOn(context.Background(), d2, p2)

	drv.mu.Lock()
	r1, ok1 := drv.views[d1.ID]
	r2, ok2 := drv.views[d2.ID]
	drv.mu.Unlock()
	if !ok1 || !ok2 {
		t.Fatalf("missing tracked views: ok1=%v ok2=%v", ok1, ok2)
	}
	if rectsOverlap(r1, r2) {
		t.Fatalf("second phone overlapped first: r1=%+v r2=%+v", r1, r2)
	}
	if r1.Y != r2.Y || r1.W != r2.W || r1.H != r2.H {
		t.Fatalf("phones not aligned in row: r1=%+v r2=%+v", r1, r2)
	}
}

func makeZipBytes(t *testing.T, files map[string]string) ([]byte, string, map[string]string) {
	t.Helper()
	var buf bytes.Buffer
	zw := zip.NewWriter(&buf)
	hashes := make(map[string]string, len(files))
	for name, content := range files {
		w, err := zw.Create(name)
		if err != nil {
			t.Fatal(err)
		}
		if _, err := io.WriteString(w, content); err != nil {
			t.Fatal(err)
		}
		sum := sha256.Sum256([]byte(content))
		hashes[name] = hex.EncodeToString(sum[:])
	}
	if err := zw.Close(); err != nil {
		t.Fatal(err)
	}
	raw := buf.Bytes()
	sum := sha256.Sum256(raw)
	return raw, hex.EncodeToString(sum[:]), hashes
}

func TestInstallAvoRuntimeAndCuttlefish(t *testing.T) {
	rtZip, rtSHA, rtFiles := makeZipBytes(t, map[string]string{
		"bin/anyprofile-vmm":  "vmm-bin",
		"bin/anyprofile-view": "view-bin",
		"bin/adb":             "adb-bin",
		"gfxstream/lib64/libgfxstream_backend.dylib": "gfx-lib",
	})
	imageFiles := map[string]string{
		"boot.img":              "boot",
		"init_boot.img":         "init",
		"vbmeta.img":            "vbmeta",
		"vendor_boot.img":       "vboot",
		"super.img":             "super",
		superGMSName:            "super-gms",
		metalVulkanMarker:       metalVulkanStamp,
		"userdata.img":          "user",
		"gms/READY":             gappsReadyStamp,
		"gms/" + bakedGMSMarker: "1\n",
	}
	for _, disk := range instanceDisks {
		imageFiles["gms/"+disk] = "disk"
	}
	imgZip, imgSHA, _ := makeZipBytes(t, imageFiles)

	var srv *httptest.Server
	srv = httptest.NewTLSServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		switch {
		case r.URL.Path == "/anymobile-avo-1.0.0.zip":
			_, _ = w.Write(rtZip)
		case strings.HasSuffix(r.URL.Path, "/url"):
			w.Header().Set("Content-Type", "application/json")
			_, _ = fmt.Fprintf(w, `{"signedUrl":"%s/cuttlefish.zip"}`, srv.URL)
		case r.URL.Path == "/cuttlefish.zip":
			_, _ = w.Write(imgZip)
		default:
			http.NotFound(w, r)
		}
	}))
	defer srv.Close()
	oldClient := http.DefaultClient
	http.DefaultClient = srv.Client()
	defer func() { http.DefaultClient = oldClient }()

	prevAPI, prevURL, prevSHA, prevAMD64URL, prevAMD64SHA := cuttlefishAPIBase, cuttlefishURL, cuttlefishSHA256, cuttlefishAMD64URL, cuttlefishAMD64SHA256
	cuttlefishAPIBase, cuttlefishURL, cuttlefishSHA256, cuttlefishAMD64URL, cuttlefishAMD64SHA256 = srv.URL, srv.URL+"/cuttlefish.zip", imgSHA, srv.URL+"/cuttlefish.zip", imgSHA
	defer func() {
		cuttlefishAPIBase, cuttlefishURL, cuttlefishSHA256, cuttlefishAMD64URL, cuttlefishAMD64SHA256 = prevAPI, prevURL, prevSHA, prevAMD64URL, prevAMD64SHA
	}()

	avoRoot := t.TempDir()
	t.Setenv("ANYPROFILE_AVO_DIR", avoRoot)
	drv := New(filepath.Join(t.TempDir(), "runtime"), t.TempDir(), nil)

	if err := drv.OfferRuntime([]engine.Release{{
		Engine:    RuntimeEngine,
		Version:   "1.0.0",
		Chromium:  "16.0",
		Platform:  engine.HostPlatform(),
		URL:       srv.URL + "/anymobile-avo-1.0.0.zip",
		SHA256:    rtSHA,
		Files:     rtFiles,
		Bin:       "bin/anyprofile-vmm",
		Catalogue: RuntimeEngine,
	}}); err != nil {
		t.Fatalf("OfferRuntime: %v", err)
	}
	if !drv.HasOffer() {
		t.Fatal("expected HasOffer == true")
	}
	st0 := drv.InstallStatus()
	if st0.Runtime.Installed != "" || st0.Runtime.Latest != "1.0.0" {
		t.Fatalf("initial InstallStatus = %+v", st0)
	}
	legacy := filepath.Join(drv.qemuRuntime, "image", "legacy.img")
	if err := os.MkdirAll(filepath.Dir(legacy), 0o700); err != nil {
		t.Fatal(err)
	}
	if err := os.WriteFile(legacy, []byte("legacy"), 0o600); err != nil {
		t.Fatal(err)
	}
	if err := drv.Install(context.Background(), nil); err != nil {
		t.Fatalf("Install: %v", err)
	}
	if !exists(legacy) {
		t.Error("install deleted the legacy image")
	}
	if err := drv.Available(); err != nil {
		t.Fatalf("Available after Install: %v", err)
	}
	st1 := drv.InstallStatus()
	if st1.Runtime.Installed != "1.0.0" || st1.Image.Installed != CuttlefishBuild || st1.CanUpdate {
		t.Fatalf("post-install InstallStatus = %+v", st1)
	}

	for _, dir := range []string{"bin", "gfxstream"} {
		if err := os.Rename(filepath.Join(avoRoot, "engine", dir), filepath.Join(avoRoot, dir)); err != nil {
			t.Fatal(err)
		}
	}
	if err := os.RemoveAll(filepath.Join(avoRoot, "engine")); err != nil {
		t.Fatal(err)
	}
	if st := drv.InstallStatus(); st.Runtime.Installed != "dev" || !st.CanUpdate {
		t.Fatalf("dev layout should offer the signed release: %+v", st)
	}
	if err := drv.Install(context.Background(), func(component string, _, _ int64) {
		if component == ImageEngine {
			t.Fatal("redownloaded existing Android image")
		}
	}); err != nil {
		t.Fatal(err)
	}
	if st := drv.InstallStatus(); st.CanUpdate || st.Runtime.Installed != "1.0.0" || !exists(filepath.Join(avoRoot, "bin", "anyprofile-vmm")) {
		t.Fatalf("official runtime should take priority without deleting dev files: %+v", st)
	}
	rt, err := Locate(avoRoot)
	if err != nil {
		t.Fatal(err)
	}
	if err := os.WriteFile(rt.VMM, []byte("unexpected runtime"), 0o700); err != nil {
		t.Fatal(err)
	}
	if err := drv.Available(); err == nil || drv.InstallStatus().CanUpdate {
		t.Fatal("expected explicit repair, not auto-update, for a modified runtime")
	}
	if err := drv.Install(context.Background(), func(component string, _, _ int64) {
		if component == ImageEngine {
			t.Fatal("runtime repair must not replace Android")
		}
	}); err != nil || drv.Available() != nil {
		t.Fatalf("repair runtime: %v", err)
	}
	if err := os.Remove(filepath.Join(gmsBaseDir(rt), "READY")); err != nil {
		t.Fatal(err)
	}
	ctx, cancel := context.WithCancel(context.Background())
	cancel()
	var stage string
	if err := drv.Install(ctx, func(component string, _, _ int64) { stage = component }); err == nil || stage != "anymobile-avo-google-play" {
		t.Fatalf("cancelled preparation: err=%v, stage=%q", err, stage)
	}
	if _, ready := gmsBaseReady(rt); ready {
		t.Fatal("cancelled base marked ready")
	}
	if err := os.Remove(filepath.Join(rt.ImageDir, "boot.img")); err != nil {
		t.Fatal(err)
	}
	if err := drv.Install(context.Background(), nil); err == nil || exists(filepath.Join(rt.ImageDir, "boot.img")) {
		t.Fatal("silently replaced an incomplete existing image")
	}
}

func TestWindowedMinimized(t *testing.T) {
	drv := New(t.TempDir(), t.TempDir(), nil)
	dev := mobile.Device{ID: "dev-min"}
	if err := os.MkdirAll(drv.dir(dev), 0o700); err != nil {
		t.Fatal(err)
	}
	drv.procs[dev.ID] = &proc{view: exec.Command("true")}

	if !drv.Windowed(dev.ID) {
		t.Fatal("expected Windowed() == true before minimize")
	}
	if err := drv.saveWindow(dev, vm.WindowState{X: 100, Y: 100, W: 360, H: 720, Minimized: true}); err != nil {
		t.Fatal(err)
	}
	if drv.Windowed(dev.ID) {
		t.Fatal("expected Windowed() == false when minimized")
	}
	if err := drv.saveWindow(dev, vm.WindowState{X: 100, Y: 100, W: 360, H: 720, Minimized: false}); err != nil {
		t.Fatal(err)
	}
	if !drv.Windowed(dev.ID) {
		t.Fatal("expected Windowed() == true after restore")
	}
}

func TestShowOnFocusesOrRelaunchesOpenView(t *testing.T) {
	dir := t.TempDir()
	view := filepath.Join(dir, "view.sh")
	starts := filepath.Join(dir, "starts")
	if err := os.WriteFile(view, []byte("#!/bin/sh\necho \"$*\" >> \""+starts+"\"\nsleep 30\n"), 0o700); err != nil {
		t.Fatal(err)
	}
	drv := New(dir, filepath.Join(dir, "devices"), nil)
	dev := mobile.Device{ID: "dev-focus", Name: "Phone", ScreenW: 780, ScreenH: 1688}
	if err := os.MkdirAll(drv.dir(dev), 0o700); err != nil {
		t.Fatal(err)
	}
	p := &proc{rt: Runtime{View: view}}
	drv.procs[dev.ID] = p
	t.Cleanup(func() { drv.closeWindow(p) })

	drv.showOn(context.Background(), dev, p)
	first := p.view
	if first == nil || first.Process == nil {
		t.Fatal("expected initial view process")
	}

	origActivate := activateView
	t.Cleanup(func() { activateView = origActivate })
	var activated int
	activateView = func(pid int) bool {
		activated = pid
		return true
	}

	drv.showOn(context.Background(), mobile.Device{ID: dev.ID, Name: dev.Name, ScreenW: dev.ScreenW, ScreenH: dev.ScreenH, NoFocus: true}, p)
	if activated != 0 || p.view != first {
		t.Fatalf("NoFocus should not activate or relaunch: activated=%d same=%v", activated, p.view == first)
	}

	drv.showOn(context.Background(), dev, p)
	if activated != first.Process.Pid || p.view != first {
		t.Fatalf("expected activate PID %d without relaunch, got %d same=%v", first.Process.Pid, activated, p.view == first)
	}

	if err := drv.saveWindow(dev, vm.WindowState{X: 100, Y: 100, W: 360, H: 720, Minimized: true}); err != nil {
		t.Fatal(err)
	}
	drv.showOn(context.Background(), dev, p)
	if p.view == nil || p.view == first {
		t.Fatal("expected minimized view to relaunch")
	}
}

func TestPrepareBlankUserdata(t *testing.T) {
	dir := t.TempDir()
	if err := prepareBlankUserdata(dir); err != nil {
		t.Fatal(err)
	}
	info, err := os.Stat(filepath.Join(dir, "userdata.img"))
	if err != nil {
		t.Fatal(err)
	}
	if info.Size() != defaultUserdataBytes {
		t.Fatalf("userdata.img size = %d, want %d", info.Size(), defaultUserdataBytes)
	}
	if perm := info.Mode().Perm(); perm != 0o600 {
		t.Fatalf("userdata.img perm = %o, want 600", perm)
	}
}

func TestCameraManifestAndEntitlements(t *testing.T) {
	root := filepath.Join("..", "..", "..")
	checks := []struct {
		rel  string
		want []string
	}{
		{"build/darwin/Info.plist", []string{"NSCameraUsageDescription", "NSMicrophoneUsageDescription"}},
		{"build/darwin/Info.dev.plist", []string{"NSCameraUsageDescription", "NSMicrophoneUsageDescription"}},
		{"build/darwin/entitlements.plist", []string{"com.apple.security.device.camera", "com.apple.security.device.audio-input"}},
		{"tools/anyprofile-view/entitlements.plist", []string{"com.apple.security.device.camera"}},
	}
	for _, c := range checks {
		b, err := os.ReadFile(filepath.Join(root, c.rel))
		if err != nil {
			t.Fatalf("read %s: %v", c.rel, err)
		}
		for _, w := range c.want {
			if !strings.Contains(string(b), w) {
				t.Errorf("%s missing %q", c.rel, w)
			}
		}
	}
}

func TestCustomImageSourceInstallAndValidation(t *testing.T) {
	t.Setenv("ANYPROFILE_MOBILE_IMAGE_URL", "ftp://bad.example/img.zip")
	if _, err := resolveImageSource(); err == nil {
		t.Fatal("expected non-http(s) custom image URL to fail")
	}
	t.Setenv("ANYPROFILE_MOBILE_IMAGE_URL", "https://r2.example/a12.zip")
	t.Setenv("ANYPROFILE_MOBILE_IMAGE_SHA256", "not-a-sha")
	if _, err := resolveImageSource(); err == nil {
		t.Fatal("expected invalid SHA256 to fail")
	}

	zipBytes, hexSHA, _ := makeZipBytes(t, map[string]string{
		"boot.img":        "ANDROID!\x00\x00\x00\x00\x01\x00\x00\x00",
		"vbmeta.img":      "vb",
		"vendor_boot.img": "v",
		"super.img":       "s",
		"userdata.img":    "u",
	})

	srv := httptest.NewTLSServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		_, _ = w.Write(zipBytes)
	}))
	defer srv.Close()
	oldClient := http.DefaultClient
	http.DefaultClient = srv.Client()
	defer func() { http.DefaultClient = oldClient }()

	t.Setenv("ANYPROFILE_MOBILE_IMAGE_URL", srv.URL+"/aosp_cf_arm64_only_phone-img-a12.zip")
	t.Setenv("ANYPROFILE_MOBILE_IMAGE_SHA256", hexSHA)
	t.Setenv("ANYPROFILE_MOBILE_IMAGE_VERSION", "a12-20261214")

	avoRoot := t.TempDir()
	for _, rel := range []string{"bin/anyprofile-vmm", "bin/anyprofile-view", "bin/adb", "gfxstream/lib64/libgfxstream_backend.dylib"} {
		p := filepath.Join(avoRoot, rel)
		if err := os.MkdirAll(filepath.Dir(p), 0700); err != nil {
			t.Fatal(err)
		}
		if err := os.WriteFile(p, []byte("fixture"), 0600); err != nil {
			t.Fatal(err)
		}
	}
	t.Setenv("ANYPROFILE_MOBILE_GAPPS_URL", "")
	drv := &Driver{avoRoot: avoRoot}
	if err := drv.Install(t.Context(), nil); err != nil {
		t.Fatalf("install clean custom image: %v", err)
	}
	got, err := os.ReadFile(filepath.Join(avoRoot, "image", "current"))
	if err != nil {
		t.Fatal(err)
	}
	if strings.TrimSpace(string(got)) != "a12-20261214" {
		t.Fatalf("current = %q, want a12-20261214", strings.TrimSpace(string(got)))
	}
	dir := filepath.Join(avoRoot, "image", "a12-20261214")
	t.Setenv("ANYPROFILE_MOBILE_IMAGE_VERSION", "different-build")
	if err := drv.Install(t.Context(), nil); err == nil {
		t.Fatal("silently switched active image")
	}
	t.Setenv("ANYPROFILE_MOBILE_IMAGE_VERSION", "a12-20261214")
	t.Setenv("ANYPROFILE_MOBILE_IMAGE_SHA256", strings.Repeat("0", 64))
	if _, err := drv.checkedRuntime(); err == nil {
		t.Fatal("accepted changed archive under same version")
	}
	if current, err := os.ReadFile(filepath.Join(avoRoot, "image", "current")); err != nil || !bytes.Equal(current, got) {
		t.Fatal("changed active image on conflict")
	}
	if err := os.WriteFile(filepath.Join(dir, "boot.img"), []byte("ANDROID!\x00\x00\x00\x00\x00\x00\x00\x00"), 0600); err != nil {
		t.Fatal(err)
	}
	if validateImage(dir) == nil {
		t.Fatal("accepted missing generic ramdisk")
	}
	if err := os.WriteFile(filepath.Join(dir, "init_boot.img"), []byte("init"), 0600); err != nil {
		t.Fatal(err)
	}
	if err := validateImage(dir); err != nil {
		t.Fatal(err)
	}
	if err := os.Truncate(filepath.Join(dir, "vbmeta.img"), 0); err != nil {
		t.Fatal(err)
	}
	if _, err := Locate(avoRoot); err == nil {
		t.Fatal("accepted empty vbmeta")
	}
	if err := os.Remove(filepath.Join(dir, "vbmeta.img")); err != nil {
		t.Fatal(err)
	}
	if validateImage(dir) == nil {
		t.Fatal("accepted missing vbmeta")
	}
}

func TestDefaultImageSourceArch(t *testing.T) {
	arm, err := defaultImageSourceForArch("arm64")
	if err != nil || arm.Target != CuttlefishTarget || arm.Artifact != CuttlefishArtifact || arm.DirectURL != CuttlefishURL || arm.SHA256 != CuttlefishSHA256 {
		t.Fatalf("arm64 source = %+v, err=%v", arm, err)
	}
	amd, err := defaultImageSourceForArch("amd64")
	if err != nil || amd.Target != CuttlefishAMD64Target || amd.Artifact != CuttlefishAMD64Artifact || amd.DirectURL != CuttlefishAMD64URL || amd.SHA256 != CuttlefishAMD64SHA256 {
		t.Fatalf("amd64 source = %+v, err=%v", amd, err)
	}
	if _, err := defaultImageSourceForArch("386"); err == nil {
		t.Fatal("expected unsupported arch error")
	}
}

func TestExtractVulkanRanchu(t *testing.T) {
	dst := filepath.Join(t.TempDir(), "vulkan.ranchu.so")
	if err := extractVulkanRanchu(dst); err != nil {
		t.Fatalf("extractVulkanRanchu: %v", err)
	}
	data, err := os.ReadFile(dst)
	if err != nil {
		t.Fatal(err)
	}
	if len(data) < 512<<10 || !bytes.HasPrefix(data, []byte{0x7f, 'E', 'L', 'F'}) {
		t.Fatalf("invalid ELF vulkan.ranchu.so: len=%d", len(data))
	}
	if !bytes.Contains(data, []byte("HMI")) {
		t.Fatal("vulkan.ranchu.so missing Android HAL HMI symbol")
	}
}

func TestNeedsMetalVulkanBake(t *testing.T) {
	dir := t.TempDir()
	a12 := Runtime{ImageDir: dir, ImageVersion: "a12-20261222"}
	if !needsMetalVulkanBake(a12) {
		t.Fatal("expected a12 without marker to need Metal Vulkan bake")
	}
	if err := os.WriteFile(filepath.Join(dir, metalVulkanMarker), []byte(metalVulkanStamp), 0o600); err != nil {
		t.Fatal(err)
	}
	if needsMetalVulkanBake(a12) {
		t.Fatal("expected a12 with marker not to need Metal Vulkan bake")
	}
	a17 := Runtime{ImageDir: t.TempDir(), ImageVersion: "16968706"}
	if needsMetalVulkanBake(a17) {
		t.Fatal("Android 17 must not trigger A12 Metal Vulkan bake")
	}
}
