// SPDX-License-Identifier: AGPL-3.0-or-later

package service

import (
	"archive/zip"
	"bytes"
	"context"
	"encoding/binary"
	"encoding/json"
	"errors"
	"net/http"
	"net/http/httptest"
	"os"
	"path/filepath"
	"runtime"
	"strings"
	"testing"
	"time"

	"github.com/D0bby999/anyprofile/internal/apperr"
	"github.com/D0bby999/anyprofile/internal/mobile"
	"github.com/D0bby999/anyprofile/internal/store"
)

func TestAPKProGateAndInspect(t *testing.T) {
	s, _ := newMobileService(t, "")
	ctx := context.Background()

	apkFile := writeMiniAPK(t, t.TempDir(), "com.example.demo", "Demo App", "lib/arm64-v8a/libdemo.so")
	if _, err := s.InspectAPK(ctx, apkFile); err == nil {
		t.Fatal("InspectAPK must be blocked without Pro")
	} else {
		var ae *apperr.Error
		if !errors.As(err, &ae) || ae.Code != "pro_required" {
			t.Fatalf("expected pro_required, got %v", err)
		}
	}
	if _, err := s.AddAPK(ctx, APKInput{FilePath: apkFile}); err == nil {
		t.Fatal("AddAPK must be blocked without Pro")
	}
	if err := s.LaunchAPK(ctx, "com.example.demo", ""); err == nil {
		t.Fatal("LaunchAPK must be blocked without Pro")
	}

	rec := store.MobileAPK{Package: "com.example.old", Label: "Old App"}
	if err := s.Store.UpsertMobileAPK(&rec); err != nil {
		t.Fatal(err)
	}
	list, err := s.ListAPKs()
	if err != nil || len(list) != 1 {
		t.Fatalf("ListAPKs without Pro = %v, %v", list, err)
	}
	if err := s.DeleteAPK(ctx, "com.example.old", false); err != nil {
		t.Fatalf("DeleteAPK without Pro: %v", err)
	}

	sPro, _ := newMobileService(t, "active")
	info, err := sPro.InspectAPK(ctx, apkFile)
	if err != nil {
		t.Fatalf("InspectAPK with Pro: %v", err)
	}
	if info.Package != "com.example.demo" || info.Label != "Demo App" || !info.ABICompatible {
		t.Fatalf("unexpected inspect result: %+v", info)
	}
	if runtime.GOOS == "darwin" && runtime.GOARCH == "arm64" {
		badFile := writeMiniAPK(t, t.TempDir(), "com.example.x86", "OldX86", "lib/x86_64/libold.so")
		badInfo, err := sPro.InspectAPK(ctx, badFile)
		if err != nil {
			t.Fatalf("InspectAPK bad ABI: %v", err)
		}
		if badInfo.ABICompatible {
			t.Fatal("expected x86_64-only APK flagged incompatible on darwin/arm64")
		}
	}

	if _, err := sPro.CreateMobileDevice(ctx, MobileInput{Name: "User Phone"}); err != nil {
		t.Fatalf("CreateMobileDevice: %v", err)
	}
	hostID, err := sPro.ensureAPKDevice(ctx, "")
	if err != nil || hostID == "" {
		t.Fatalf("ensureAPKDevice: %q, %v", hostID, err)
	}
	hostID2, err := sPro.ensureAPKDevice(ctx, "")
	if err != nil || hostID2 != hostID {
		t.Fatalf("ensureAPKDevice not idempotent: %q vs %q (%v)", hostID, hostID2, err)
	}
	rows, err := sPro.ListMobileDevices(store.ProfileFilter{})
	if err != nil {
		t.Fatalf("ListMobileDevices: %v", err)
	}
	if len(rows) != 1 || rows[0].Name != "User Phone" || rows[0].ID == hostID {
		t.Fatalf("hidden APK runner leaked into Mobile list: %+v", rows)
	}

	apkRec := store.MobileAPK{Package: "com.example.demo", Label: "Demo App", Orientation: "auto"}
	if err := sPro.Store.UpsertMobileAPK(&apkRec); err != nil {
		t.Fatal(err)
	}
	p := store.Proxy{ID: "px-us", Label: "US Exit", Scheme: "http", Host: "1.2.3.4", Port: 8080}
	if err := sPro.Store.CreateProxy(&p); err != nil {
		t.Fatal(err)
	}
	updated, err := sPro.UpdateAPK(ctx, APKUpdate{
		Package:          "com.example.demo",
		Label:            "Demo US",
		Orientation:      "landscape",
		ProxyID:          p.ID,
		Notes:            "Shop account",
		IdentityTemplate: "pixel8",
	})
	if err != nil {
		t.Fatalf("UpdateAPK: %v", err)
	}
	if updated.Label != "Demo US" || updated.ProxyID != p.ID || updated.Orientation != "landscape" || updated.Notes != "Shop account" {
		t.Fatalf("unexpected updated APK: %+v", updated)
	}
	if updated.IdentityJSON == "" || updated.AndroidID == "" {
		t.Fatalf("expected hardware identity and androidId, got %+v", updated)
	}
	rotated, err := sPro.UpdateAPK(ctx, APKUpdate{
		Package:          "com.example.demo",
		Label:            "Demo US",
		Orientation:      "landscape",
		ProxyID:          p.ID,
		Notes:            "Shop account",
		IdentityTemplate: "regen:pixel8",
	})
	if err != nil {
		t.Fatalf("UpdateAPK regen: %v", err)
	}
	if rotated.IdentityJSON == updated.IdentityJSON || rotated.AndroidID == updated.AndroidID {
		t.Fatalf("expected regen to rotate identity and androidId: before=%+v after=%+v", updated, rotated)
	}
}

func writeMiniAPK(t *testing.T, dir, pkg, label, libEntry string) string {
	t.Helper()
	p := filepath.Join(dir, pkg+".apk")
	f, err := os.Create(p)
	if err != nil {
		t.Fatal(err)
	}
	zw := zip.NewWriter(f)
	w, _ := zw.Create("AndroidManifest.xml")
	_, _ = w.Write(miniManifestAXML(pkg, label))
	if libEntry != "" {
		lw, _ := zw.Create(libEntry)
		_, _ = lw.Write([]byte("elf"))
	}
	_ = zw.Close()
	_ = f.Close()
	return p
}

func miniManifestAXML(pkg, label string) []byte {
	const ns = "http://schemas.android.com/apk/res/android"
	pool := []string{ns, "manifest", "package", pkg, "application", "label", label}
	var spData bytes.Buffer
	offs := make([]uint32, len(pool))
	for i, s := range pool {
		offs[i] = uint32(spData.Len())
		spData.WriteByte(byte(len(s)))
		spData.WriteByte(byte(len(s)))
		spData.WriteString(s)
		spData.WriteByte(0)
	}
	for spData.Len()%4 != 0 {
		spData.WriteByte(0)
	}
	var sp bytes.Buffer
	_ = binary.Write(&sp, binary.LittleEndian, uint16(0x0001))
	_ = binary.Write(&sp, binary.LittleEndian, uint16(28))
	_ = binary.Write(&sp, binary.LittleEndian, uint32(28+len(pool)*4+spData.Len()))
	_ = binary.Write(&sp, binary.LittleEndian, uint32(len(pool)))
	_ = binary.Write(&sp, binary.LittleEndian, uint32(0))
	_ = binary.Write(&sp, binary.LittleEndian, uint32(0x100))
	_ = binary.Write(&sp, binary.LittleEndian, uint32(28+len(pool)*4))
	_ = binary.Write(&sp, binary.LittleEndian, uint32(0))
	for _, o := range offs {
		_ = binary.Write(&sp, binary.LittleEndian, o)
	}
	sp.Write(spData.Bytes())

	var body bytes.Buffer
	startElem := func(nameIdx uint32, attrNS, attrName, attrVal uint32) {
		_ = binary.Write(&body, binary.LittleEndian, uint16(0x0102))
		_ = binary.Write(&body, binary.LittleEndian, uint16(16))
		_ = binary.Write(&body, binary.LittleEndian, uint32(56))
		_ = binary.Write(&body, binary.LittleEndian, uint32(1))
		_ = binary.Write(&body, binary.LittleEndian, uint32(0xffffffff))
		_ = binary.Write(&body, binary.LittleEndian, uint32(0xffffffff))
		_ = binary.Write(&body, binary.LittleEndian, nameIdx)
		_ = binary.Write(&body, binary.LittleEndian, uint16(20))
		_ = binary.Write(&body, binary.LittleEndian, uint16(20))
		_ = binary.Write(&body, binary.LittleEndian, uint16(1))
		_ = binary.Write(&body, binary.LittleEndian, uint16(0))
		_ = binary.Write(&body, binary.LittleEndian, uint16(0))
		_ = binary.Write(&body, binary.LittleEndian, uint16(0))
		_ = binary.Write(&body, binary.LittleEndian, attrNS)
		_ = binary.Write(&body, binary.LittleEndian, attrName)
		_ = binary.Write(&body, binary.LittleEndian, attrVal)
		_ = binary.Write(&body, binary.LittleEndian, uint16(8))
		body.WriteByte(0)
		body.WriteByte(0x03)
		_ = binary.Write(&body, binary.LittleEndian, attrVal)
	}
	endElem := func(nameIdx uint32) {
		_ = binary.Write(&body, binary.LittleEndian, uint16(0x0103))
		_ = binary.Write(&body, binary.LittleEndian, uint16(16))
		_ = binary.Write(&body, binary.LittleEndian, uint32(24))
		_ = binary.Write(&body, binary.LittleEndian, uint32(1))
		_ = binary.Write(&body, binary.LittleEndian, uint32(0xffffffff))
		_ = binary.Write(&body, binary.LittleEndian, uint32(0xffffffff))
		_ = binary.Write(&body, binary.LittleEndian, nameIdx)
	}
	startElem(1, 0xffffffff, 2, 3)
	startElem(4, 0, 5, 6)
	endElem(4)
	endElem(1)

	var out bytes.Buffer
	_ = binary.Write(&out, binary.LittleEndian, uint16(0x0003))
	_ = binary.Write(&out, binary.LittleEndian, uint16(8))
	_ = binary.Write(&out, binary.LittleEndian, uint32(8+sp.Len()+body.Len()))
	out.Write(sp.Bytes())
	out.Write(body.Bytes())
	return out.Bytes()
}

func TestAPKStoreHelpersAndDownload(t *testing.T) {
	if cmd := storeDeepLinkCmd(""); cmd != "" {
		t.Fatalf("empty query cmd = %q", cmd)
	}
	if cmd := storeDeepLinkCmd("com.zhiliaoapp.musically"); !strings.Contains(cmd, "market://details?id=com.zhiliaoapp.musically") || !strings.Contains(cmd, "-p com.aurora.store") {
		t.Fatalf("package deep-link = %q", cmd)
	}
	if cmd := storeDeepLinkCmd("TikTok 'US'; rm -rf /"); !strings.Contains(cmd, "market://search?q=") || strings.Contains(cmd, "; rm") {
		t.Fatalf("search deep-link not escaped: %q", cmd)
	}

	raw := "package:com.aurora.store\npackage:com.android.vending\npackage:com.zhiliaoapp.musically\npackage:com.instagram.android\npackage:bad pkg!\n"
	got := parseThirdPartyPackages(raw, map[string]bool{"com.instagram.android": true})
	if len(got) != 1 || got[0] != "com.zhiliaoapp.musically" {
		t.Fatalf("parseThirdPartyPackages = %v, want [com.zhiliaoapp.musically]", got)
	}

	tmp := t.TempDir()
	baseAPK := writeMiniAPK(t, tmp, "com.example.split", "Split App", "lib/arm64-v8a/liba.so")
	cfgAPK := filepath.Join(tmp, "config.arm64_v8a.apk")
	if err := os.WriteFile(cfgAPK, []byte("PK\x03\x04"), 0o600); err != nil {
		t.Fatal(err)
	}
	packed := filepath.Join(tmp, "com.example.split.apks")
	if err := packSplitAPKs([]string{baseAPK, cfgAPK}, packed); err != nil {
		t.Fatalf("packSplitAPKs: %v", err)
	}

	sPro, _ := newMobileService(t, "active")
	ctx := context.Background()
	info, err := sPro.InspectAPK(ctx, packed)
	if err != nil {
		t.Fatalf("InspectAPK(packed .apks): %v", err)
	}
	if info.Package != "com.example.split" || info.Label != "Split App" || !info.IsSplitBundle {
		t.Fatalf("unexpected packed split inspect: %+v", info)
	}

	sFree, _ := newMobileService(t, "")
	if err := sFree.OpenAPKStore(ctx, APKStoreRequest{Query: "TikTok"}); err == nil {
		t.Fatal("OpenAPKStore must require Pro")
	}
	if _, err := sFree.ListUncatalogedAPKs(ctx, ""); err == nil {
		t.Fatal("ListUncatalogedAPKs must require Pro")
	}
	if _, err := sFree.DownloadAPKFromURL(ctx, "https://example.com/app.apk", ""); err == nil {
		t.Fatal("DownloadAPKFromURL must require Pro")
	}

	apkBytes, err := os.ReadFile(baseAPK)
	if err != nil {
		t.Fatal(err)
	}
	srv := httptest.NewTLSServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		switch r.URL.Path {
		case "/ok.apk":
			_, _ = w.Write(apkBytes)
		case "/html.apk":
			_, _ = w.Write([]byte("<html>not an apk</html>"))
		default:
			http.NotFound(w, r)
		}
	}))
	defer srv.Close()
	prevTransport := apkHTTPTransport
	apkHTTPTransport = func() *http.Transport {
		return srv.Client().Transport.(*http.Transport).Clone()
	}
	defer func() { apkHTTPTransport = prevTransport }()

	if _, err := sPro.DownloadAPKFromURL(ctx, "http://example.com/a.apk", ""); err == nil {
		t.Fatal("expected http:// URL to be rejected")
	}
	if _, err := sPro.DownloadAPKFromURL(ctx, srv.URL+"/html.apk", ""); err == nil {
		t.Fatal("expected HTML response to be rejected")
	}
	dlInfo, err := sPro.DownloadAPKFromURL(ctx, srv.URL+"/ok.apk", "")
	if err != nil {
		t.Fatalf("DownloadAPKFromURL valid apk: %v", err)
	}
	if dlInfo.Package != "com.example.split" || dlInfo.Label != "Split App" {
		t.Fatalf("unexpected DownloadAPKFromURL inspect: %+v", dlInfo)
	}
	if _, err := os.Stat(dlInfo.FilePath); err != nil {
		t.Fatalf("expected downloaded temp file to exist: %v", err)
	}
}

func TestSearchAPKStore(t *testing.T) {
	s, _ := newMobileService(t, "")
	ctx := context.Background()
	if _, err := s.SearchAPKStore(ctx, "tiktok", ""); err == nil {
		t.Fatal("SearchAPKStore must be Pro-gated")
	}

	sPro, _ := newMobileService(t, "active")

	pop, err := sPro.SearchAPKStore(ctx, "", "")
	if err != nil || len(pop) < 8 {
		t.Fatalf("empty SearchAPKStore = %d, %v", len(pop), err)
	}
	for _, a := range pop {
		if !strings.HasPrefix(a.IconURL, "https://play-lh.googleusercontent.com/") {
			t.Fatalf("popular app %s missing verified icon URL: %q", a.Package, a.IconURL)
		}
	}
	if jp := sPro.popularAppsForRegion("JP"); len(jp) < 2 || jp[1].Package != "jp.naver.line.android" {
		t.Fatalf("expected LINE near top for JP popular apps, got %+v", jp[:2])
	}
	if vn := sPro.popularAppsForRegion("VN"); len(vn) < 4 || vn[2].Package != "com.zing.zalo" {
		t.Fatalf("expected Zalo near top for VN popular apps, got %+v", vn[:4])
	}

	item := make([]any, 16)
	item[0] = []any{"com.shopee.vn", 7}
	item[1] = []any{nil, 2, []any{512, 512}, []any{nil, nil, "https://play-lh.googleusercontent.com/abc123"}}
	item[3] = "Shopee VN"
	item[4] = []any{"4.6", 4.6}
	item[5] = "Shopping"
	item[14] = "Shopee"
	sec := make([]any, 24)
	sec[22] = []any{[]any{[]any{item}}}
	payload := []any{[]any{nil, []any{sec}}}
	raw, _ := json.Marshal(payload)
	html := `<script>AF_initDataCallback({key: 'ds:4', hash: '9', data:` + string(raw) + `, sideChannel: {}});</script>`

	var seenGL string
	srv := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		seenGL = r.URL.Query().Get("gl")
		if r.URL.Query().Get("q") == "offline-test" {
			http.Error(w, "down", http.StatusBadGateway)
			return
		}
		_, _ = w.Write([]byte(html))
	}))
	defer srv.Close()

	prevURL := apkPlaySearchURL
	apkPlaySearchURL = srv.URL
	apkSearchCacheMu.Lock()
	apkSearchCache = map[string]apkSearchCacheEntry{}
	apkSearchCacheMu.Unlock()
	defer func() {
		apkPlaySearchURL = prevURL
		apkSearchCacheMu.Lock()
		apkSearchCache = map[string]apkSearchCacheEntry{}
		apkSearchCacheMu.Unlock()
	}()

	got, err := sPro.SearchAPKStore(ctx, "shopee", "")
	if err != nil || len(got) != 1 {
		t.Fatalf("SearchAPKStore live = %+v, %v", got, err)
	}
	if got[0].Package != "com.shopee.vn" || got[0].Title != "Shopee VN" || got[0].Developer != "Shopee" || !strings.HasSuffix(got[0].IconURL, "=s96") {
		t.Fatalf("unexpected parsed app: %+v", got[0])
	}
	if seenGL != "US" {
		t.Fatalf("expected default gl=US, got %q", seenGL)
	}

	if gotRegion := sPro.fetchPlayStoreApps(ctx, "shopee", "", "DE"); len(gotRegion) != 1 || seenGL != "DE" {
		t.Fatalf("regional fetch = %d apps, gl=%q; want 1 app and gl=DE", len(gotRegion), seenGL)
	}
	if err := sPro.Store.CreateProxy(&store.Proxy{ID: "px-de", Label: "DE Exit", Scheme: "socks5", Host: "127.0.0.1", Port: 1080}); err != nil {
		t.Fatalf("CreateProxy: %v", err)
	}
	if err := sPro.Store.SaveProxyCheck(store.Proxy{ID: "px-de", ExitIP: "5.6.7.8", Country: "de"}); err != nil {
		t.Fatalf("SaveProxyCheck: %v", err)
	}
	if cc := sPro.proxyRegion("px-de"); cc != "DE" {
		t.Fatalf("proxyRegion = %q, want DE", cc)
	}

	fb, err := sPro.SearchAPKStore(ctx, "offline-test", "")
	if err != nil {
		t.Fatalf("fallback returned error: %v", err)
	}
	if len(fb) != 0 {
		t.Fatalf("expected 0 fallback matches for unknown query, got %+v", fb)
	}
}

func TestDeleteAPKQueuesPendingUninstallWhenStopped(t *testing.T) {
	s, _ := newMobileService(t, "active")
	ctx := context.Background()
	rec := store.MobileAPK{Package: "org.fdroid.fdroid", Label: "F-Droid", DeviceID: "stopped-host"}
	if err := s.Store.UpsertMobileAPK(&rec); err != nil {
		t.Fatalf("UpsertMobileAPK: %v", err)
	}
	if err := s.DeleteAPK(ctx, "org.fdroid.fdroid", true); err != nil {
		t.Fatalf("DeleteAPK: %v", err)
	}
	pending := s.pendingAPKUninstalls()
	if len(pending) != 1 || pending[0] != "org.fdroid.fdroid" {
		t.Fatalf("pendingAPKUninstalls = %v, want [org.fdroid.fdroid]", pending)
	}
	s.removePendingAPKUninstall("org.fdroid.fdroid")
	if got := s.pendingAPKUninstalls(); len(got) != 0 {
		t.Fatalf("expected pending list cleared, got %v", got)
	}
}

func TestResolveStoreAPKPartsAndFallback(t *testing.T) {
	s, _ := newMobileService(t, "active")
	ctx := context.Background()

	var srvURL string
	srv := httptest.NewTLSServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		switch {
		case r.URL.Path == "/aptoide":
			pkg := r.URL.Query().Get("package_name")
			switch pkg {
			case "com.example.split":
				_ = json.NewEncoder(w).Encode(map[string]any{
					"data": map[string]any{
						"file": map[string]any{
							"path":    srvURL + "/dl/base.apk",
							"malware": map[string]any{"rank": "TRUSTED"},
						},
						"aab": map[string]any{
							"splits": []map[string]any{
								{"name": "config.arm64_v8a", "type": "ABI", "path": srvURL + "/dl/arm64.apk"},
								{"name": "config.armeabi_v7a", "type": "ABI", "path": srvURL + "/dl/arm32.apk"},
								{"name": "config.xhdpi", "type": "DENSITY", "path": srvURL + "/dl/xhdpi.apk"},
							},
						},
					},
				})
			case "com.example.bad":
				_ = json.NewEncoder(w).Encode(map[string]any{
					"data": map[string]any{
						"file": map[string]any{
							"path":    srvURL + "/dl/bad.apk",
							"malware": map[string]any{"rank": "CRITICAL"},
						},
					},
				})
			default:
				http.NotFound(w, r)
			}
		case r.URL.Path == "/fdroid/api/org.example.foss":
			_ = json.NewEncoder(w).Encode(map[string]any{"suggestedVersionCode": 42})
		default:
			http.NotFound(w, r)
		}
	}))
	defer srv.Close()
	srvURL = srv.URL

	prevAptoide, prevFDAPI, prevFDRepo := aptoideMetaBaseURL, fdroidAPIBaseURL, fdroidRepoBaseURL
	aptoideMetaBaseURL = srv.URL + "/aptoide"
	fdroidAPIBaseURL = srv.URL + "/fdroid/api"
	fdroidRepoBaseURL = srv.URL + "/fdroid/repo"
	defer func() {
		aptoideMetaBaseURL, fdroidAPIBaseURL, fdroidRepoBaseURL = prevAptoide, prevFDAPI, prevFDRepo
	}()

	client := srv.Client()

	parts, err := s.resolveStoreAPKParts(ctx, client, "com.example.split")
	if err != nil {
		t.Fatalf("resolveStoreAPKParts(split): %v", err)
	}
	if len(parts) < 2 || parts[0].url != srvURL+"/dl/base.apk" {
		t.Fatalf("unexpected parts: %+v", parts)
	}
	foundArm64 := false
	for _, p := range parts {
		if strings.Contains(p.url, "arm64.apk") {
			foundArm64 = true
		}
	}
	if !foundArm64 {
		t.Fatalf("expected arm64 split in %+v", parts)
	}

	if _, err := s.resolveStoreAPKParts(ctx, client, "com.example.bad"); err == nil || !strings.Contains(err.Error(), "direct download unavailable") {
		t.Fatalf("expected malware entry to be rejected, got %v", err)
	}

	fdParts, err := s.resolveStoreAPKParts(ctx, client, "org.example.foss")
	if err != nil || len(fdParts) != 1 || fdParts[0].url != srvURL+"/fdroid/repo/org.example.foss_42.apk" {
		t.Fatalf("F-Droid fallback = %+v, %v", fdParts, err)
	}
}

func TestPruneAPKCacheCopiesAndIdleStopCancel(t *testing.T) {
	s, _ := newMobileService(t, "pro")
	cacheDir := s.apkCacheDir()
	if err := os.MkdirAll(filepath.Join(cacheDir, "icons"), 0o700); err != nil {
		t.Fatal(err)
	}
	if err := os.WriteFile(filepath.Join(cacheDir, "com.demo.game.xapk"), make([]byte, 4096), 0o600); err != nil {
		t.Fatal(err)
	}
	if err := os.WriteFile(filepath.Join(cacheDir, "icons", "icon.png"), []byte("png"), 0o600); err != nil {
		t.Fatal(err)
	}
	freed := s.pruneAPKCacheCopies()
	if freed != 4096 {
		t.Fatalf("pruneAPKCacheCopies() = %d, want 4096", freed)
	}
	if _, err := os.Stat(filepath.Join(cacheDir, "com.demo.game.xapk")); !os.IsNotExist(err) {
		t.Fatal("expected cached .xapk to be removed")
	}
	if _, err := os.Stat(filepath.Join(cacheDir, "icons", "icon.png")); err != nil {
		t.Fatalf("expected icons/ to be preserved: %v", err)
	}

	s.apkIdleTimeout = 40 * time.Millisecond
	s.scheduleAPKIdleStop("nonexistent-host")
	s.cancelAPKIdleStop()
	s.apkIdleMu.Lock()
	hasTimer := s.apkIdleTimer != nil
	s.apkIdleMu.Unlock()
	if hasTimer {
		t.Fatal("expected cancelAPKIdleStop to clear apkIdleTimer")
	}
}

func TestCloneAPKToMobileProtectsCacheAndAutoProxy(t *testing.T) {
	s, _ := newMobileService(t, "active")
	ctx := context.Background()

	cacheDir := s.apkCacheDir()
	if err := os.MkdirAll(cacheDir, 0o700); err != nil {
		t.Fatal(err)
	}
	cachedXAPK := filepath.Join(cacheDir, "com.farm.game.xapk")
	if err := os.WriteFile(cachedXAPK, make([]byte, 2048), 0o600); err != nil {
		t.Fatal(err)
	}
	unreferencedAPK := filepath.Join(cacheDir, "com.old.unused.apk")
	if err := os.WriteFile(unreferencedAPK, make([]byte, 1024), 0o600); err != nil {
		t.Fatal(err)
	}
	if err := s.Store.UpsertMobileAPK(&store.MobileAPK{
		Package:     "com.farm.game",
		Label:       "Farm Game",
		VersionName: "1.0",
		Orientation: "landscape",
		FilePath:    cachedXAPK,
	}); err != nil {
		t.Fatal(err)
	}

	p1 := store.Proxy{
		ID: "px-farm-1", Label: "US-1", Scheme: "http", Host: "127.0.0.1", Port: 8080,
		ExitIP: "198.51.100.1", Country: "US", Timezone: "America/New_York", CheckedAt: time.Now().UTC().Format(time.RFC3339),
	}
	if err := s.Store.CreateProxy(&p1); err != nil {
		t.Fatal(err)
	}
	if err := s.Store.SaveProxyCheck(p1); err != nil {
		t.Fatal(err)
	}

	devs, err := s.CloneAPKToMobile(ctx, "com.farm.game", "Farm", 2, true, "clean", true)
	if err != nil {
		t.Fatalf("CloneAPKToMobile(clean): %v", err)
	}
	if len(devs) != 2 {
		t.Fatalf("created %d devices, want 2", len(devs))
	}
	if devs[0].ProxyID != "px-farm-1" || devs[1].ProxyID != "" {
		t.Fatalf("proxy assignment = [%q, %q], want [px-farm-1, \"\"]", devs[0].ProxyID, devs[1].ProxyID)
	}
	if devs[0].ScreenW != 540 || devs[0].ScreenH != 1170 || devs[0].RAMMB != 3072 {
		t.Fatalf("expected native GMS display 540x1170 with 3 GiB, got %dx%d with %d MiB", devs[0].ScreenW, devs[0].ScreenH, devs[0].RAMMB)
	}

	raw, err := os.ReadFile(filepath.Join(s.Dirs.MobileDevice(devs[0].ID), "inst", ".auto_install_apk"))
	if err != nil {
		t.Fatalf("read .auto_install_apk: %v", err)
	}
	if !strings.Contains(string(raw), `"autoLaunch":true`) || !strings.Contains(string(raw), `"package":"com.farm.game"`) {
		t.Fatalf("unexpected .auto_install_apk payload: %s", raw)
	}

	freed := s.pruneAPKCacheCopies()
	if freed != 1024 {
		t.Fatalf("pruneAPKCacheCopies() = %d, want 1024", freed)
	}
	if _, err := os.Stat(cachedXAPK); err != nil {
		t.Fatalf("expected queued cachedXAPK to be protected from pruning: %v", err)
	}
	if _, err := os.Stat(unreferencedAPK); !os.IsNotExist(err) {
		t.Fatal("expected unreferencedAPK to be pruned")
	}

	userPhone, err := s.CreateMobileDevice(ctx, MobileInput{Name: "Personal Phone"})
	if err != nil {
		t.Fatalf("CreateMobileDevice: %v", err)
	}
	mobileRows, err := s.ListMobileDevices(store.ProfileFilter{})
	if err != nil {
		t.Fatalf("ListMobileDevices: %v", err)
	}
	if len(mobileRows) != 1 || mobileRows[0].ID != userPhone.ID {
		t.Fatalf("APK multi-accounts leaked into Mobile list: %+v", mobileRows)
	}
	apkAccs, err := s.ListAPKAccounts("com.farm.game")
	if err != nil || len(apkAccs) != 2 {
		t.Fatalf("ListAPKAccounts(com.farm.game) = %d, %v; want 2", len(apkAccs), err)
	}
	if apkAccs[0].Package != "com.farm.game" || apkAccs[1].Package != "com.farm.game" {
		t.Fatalf("unexpected account package metadata: %+v", apkAccs)
	}
	if other, err := s.ListAPKAccounts("com.other.game"); err != nil || len(other) != 0 {
		t.Fatalf("ListAPKAccounts(other) = %d, %v; want 0", len(other), err)
	}
	if err := s.DeleteAPKAccount(ctx, userPhone.ID); err == nil {
		t.Fatal("DeleteAPKAccount must refuse regular Mobile devices")
	}
	if err := s.DeleteAPKAccount(ctx, devs[0].ID); err != nil {
		t.Fatalf("DeleteAPKAccount: %v", err)
	}
	if apkAccs, err := s.ListAPKAccounts(""); err != nil || len(apkAccs) != 1 || apkAccs[0].ID != devs[1].ID {
		t.Fatalf("ListAPKAccounts after single delete = %+v, %v", apkAccs, err)
	}
	if err := s.DeleteAPK(ctx, "com.farm.game", false); err != nil {
		t.Fatalf("DeleteAPK: %v", err)
	}
	if apkAccs, err := s.ListAPKAccounts(""); err != nil || len(apkAccs) != 0 {
		t.Fatalf("ListAPKAccounts after DeleteAPK = %+v, %v; want 0", apkAccs, err)
	}
	if mobileRows, err := s.ListMobileDevices(store.ProfileFilter{}); err != nil || len(mobileRows) != 1 || mobileRows[0].ID != userPhone.ID {
		t.Fatalf("DeleteAPK must not affect regular Mobile devices: %+v, %v", mobileRows, err)
	}
}

func TestAPKProfileOnlyReplacesOriginalAccountDefaults(t *testing.T) {
	phone := store.MobileDevice{Preset: "afk", ScreenW: 720, ScreenH: 1280, Density: 240, RAMMB: 3072, CPUs: 2}
	custom := phone
	custom.APKPackage, custom.Density = "com.example.game", 260
	for _, d := range []store.MobileDevice{phone, custom} {
		dev := mobileDevice(d)
		if dev.ScreenW != d.ScreenW || dev.ScreenH != d.ScreenH || dev.Density != d.Density || dev.RAMMB != d.RAMMB || dev.AppMode != (d.APKPackage != "") {
			t.Fatalf("overrode mobile or custom profile: %+v", dev)
		}
	}
	phone.APKPackage, phone.WithGMS = "com.example.game", true
	phone.ScreenW, phone.ScreenH = 1280, 720
	if dev := mobileDevice(phone); dev.ScreenW != 540 || dev.ScreenH != 1170 || dev.RAMMB != 3072 || !dev.AppMode {
		t.Fatalf("wrong landscape GMS account: %+v", dev)
	}
}

func TestCloneAPKUsesInstallerNotHostDisks(t *testing.T) {
	s, _ := newMobileService(t, "active")
	ctx := context.Background()
	host, err := s.CreateMobileDevice(ctx, MobileInput{Name: "Source"})
	if err != nil {
		t.Fatal(err)
	}
	pkg := "com.example.isolated"
	path := filepath.Join(t.TempDir(), "demo.apk")
	if err := s.Store.UpsertMobileAPK(&store.MobileAPK{Package: pkg, Label: "Demo", DeviceID: host.ID, FilePath: path}); err != nil {
		t.Fatal(err)
	}
	clone := func() ([]store.MobileDevice, error) {
		return s.CloneAPKToMobile(ctx, pkg, "", 1, false, "clone", false)
	}
	if _, err := clone(); code(err) != "apk_not_ready" {
		t.Fatalf("missing installer: %v", err)
	}
	if err := os.WriteFile(path, []byte("installer"), 0o600); err != nil {
		t.Fatal(err)
	}
	devices, err := clone()
	if err != nil || len(devices) != 1 || devices[0].WithGMS != host.WithGMS || devices[0].ID == host.ID {
		t.Fatalf("isolated clone: %+v %v", devices, err)
	}
	data, err := os.ReadFile(filepath.Join(s.Dirs.MobileDevice(devices[0].ID), "inst", ".auto_install_apk"))
	if err != nil || !strings.Contains(string(data), pkg) || !strings.Contains(string(data), "demo.apk") {
		t.Fatalf("installer not queued: %s, %v", data, err)
	}
	if rows, err := s.ListAPKAccounts(pkg); err != nil || len(rows) != 1 {
		t.Fatalf("unexpected accounts after retry: %d, %v", len(rows), err)
	}
	if err := s.TrashMobileDevice(ctx, devices[0].ID); err == nil {
		t.Fatal("account can disappear into the hidden device trash")
	}
	if err := s.Store.DeleteMobileAPK(pkg); err == nil {
		t.Fatal("removed catalog entry with an attached account")
	}
}

func TestPurgeAPKLeavesUnrelatedFilesAlone(t *testing.T) {
	s, _ := newMobileService(t, "active")
	const pkg = "com.example.safe"
	dir := s.apkCacheDir() + "-personal"
	if err := os.MkdirAll(dir, 0700); err != nil {
		t.Fatal(err)
	}
	file := filepath.Join(dir, "demo.apk")
	if err := os.WriteFile(file, []byte("personal"), 0600); err != nil {
		t.Fatal(err)
	}
	if err := s.Store.UpsertMobileAPK(&store.MobileAPK{Package: pkg, Label: "Demo", FilePath: file, ShortcutPath: t.TempDir()}); err != nil {
		t.Fatal(err)
	}
	rec, err := s.Store.GetMobileAPK(pkg)
	if err != nil {
		t.Fatal(err)
	}
	if err := s.DeleteAPK(context.Background(), pkg, false); err != nil {
		t.Fatal(err)
	}
	for _, path := range []string{file, rec.ShortcutPath} {
		if _, err := os.Stat(path); err != nil {
			t.Errorf("removed unrelated path %s", filepath.Base(path))
		}
	}
}

func TestAPKOwnershipNeverComesFromLegacyNotes(t *testing.T) {
	s, _ := newMobileService(t, "active")
	ctx := context.Background()
	const pkg = "com.example.legacy"
	if err := s.Store.UpsertMobileAPK(&store.MobileAPK{Package: pkg, Label: "Game"}); err != nil {
		t.Fatal(err)
	}
	d := store.MobileDevice{ID: "personal", Name: "Game", Platform: runtime.GOOS, Driver: "vm", Notes: apkAccountNotesPrefix + pkg, Tags: []string{"apk-acc"}}
	if err := s.Store.CreateMobileDevice(&d); err != nil {
		t.Fatal(err)
	}
	if rows, err := s.ListMobileDevices(store.ProfileFilter{}); err != nil || len(rows) != 1 || rows[0].ID != d.ID {
		t.Errorf("legacy device hidden by notes: %d rows, %v", len(rows), err)
	}
	if rows, err := s.ListAPKAccounts(pkg); err != nil || len(rows) != 0 {
		t.Errorf("unverified APK accounts: %d, %v", len(rows), err)
	}
	if err := s.TrashAPK(ctx, pkg); err != nil {
		t.Fatal(err)
	}
	if err := s.PurgeAPK(ctx, pkg); err != nil {
		t.Fatal(err)
	}
	if got, err := s.Store.GetMobileDevice(d.ID); err != nil || got.Notes != d.Notes {
		t.Fatalf("purge touched legacy device: %v", err)
	}
	if err := s.DeleteAPKAccount(ctx, d.ID); code(err) != "apk_account_invalid" {
		t.Fatalf("delete by notes: %v", err)
	}
}

func TestPurgeAPKPreservesCatalogOnAccountFailure(t *testing.T) {
	s, driver := newMobileService(t, "active")
	ctx := context.Background()
	const pkg = "com.example.busy"
	if err := s.Store.UpsertMobileAPK(&store.MobileAPK{Package: pkg, Label: "Busy"}); err != nil {
		t.Fatal(err)
	}
	in := MobileInput{Name: "Account", Notes: apkAccountNotesPrefix + pkg}
	if _, err := s.CreateMobileDevice(ctx, in); err == nil {
		t.Fatal("ordinary device accepted an APK ownership marker")
	}
	for range 2 {
		if _, err := s.createMobileDevice(ctx, MobileInput{Name: "Account"}, pkg); err != nil {
			t.Fatal(err)
		}
	}
	if err := s.PurgeAPK(ctx, pkg); code(err) != "apk_not_trashed" {
		t.Fatalf("purged active app: %v", err)
	}
	if err := s.TrashAPK(ctx, pkg); err != nil {
		t.Fatal(err)
	}
	if _, err := s.CloneAPKToMobile(ctx, pkg, "", 1, false, "clean", false); code(err) != "apk_trashed" {
		t.Fatalf("cloned trashed app: %v", err)
	}
	s.apkAccountMu.Lock()
	err := s.PurgeAPK(ctx, pkg)
	_, updateErr := s.UpdateAPK(ctx, APKUpdate{Package: pkg, Label: "Reused"})
	s.apkAccountMu.Unlock()
	if !errors.Is(updateErr, mobile.ErrBusy) {
		t.Fatalf("concurrent label change: %v", updateErr)
	}
	if !errors.Is(err, mobile.ErrBusy) {
		t.Fatalf("concurrent purge: %v", err)
	}
	accounts, err := s.ListAPKAccounts(pkg)
	if err != nil || len(accounts) != 2 {
		t.Fatalf("accounts: %v, %v", accounts, err)
	}
	if _, err := s.StartMobileDevice(ctx, accounts[0].ID); code(err) != "apk_trashed" {
		t.Fatalf("started account while package trashed: %v", err)
	}
	err = s.Mobile.Busy(accounts[1].ID, mobile.Working, func() error {
		return s.PurgeAPK(ctx, pkg)
	})
	if !errors.Is(err, mobile.ErrBusy) {
		t.Fatalf("purge while busy: %v", err)
	}
	if len(driver.deleted) != 0 {
		t.Fatal("began deleting siblings while an account was busy")
	}
	driver.deleteErr = errors.New("driver failed")
	if err := s.PurgeAPK(ctx, pkg); !errors.Is(err, driver.deleteErr) {
		t.Fatalf("driver failure: %v", err)
	}
	driver.deleteErr = nil
	if len(s.pendingAPKUninstalls()) != 0 {
		t.Fatal("queued host uninstall despite account failure")
	}
	if rows, err := s.ListTrashedAPKs(); err != nil || len(rows) != 1 {
		t.Fatalf("missing retryable trash entry: %v, %v", rows, err)
	}
	if rows, err := s.ListAPKAccounts(pkg); err != nil || len(rows) != 2 {
		t.Fatalf("partial deletion: %v, %v", rows, err)
	}
	driver.failDeleteRef, driver.deleteErr = accounts[1].DriverRef, errors.New("second account failed")
	if err := s.PurgeAPK(ctx, pkg); !errors.Is(err, driver.deleteErr) || !strings.Contains(err.Error(), "1/2") {
		t.Fatalf("missing partial purge details: %v", err)
	}
	if rows, err := s.ListAPKAccounts(pkg); err != nil || len(rows) != 1 || rows[0].ID != accounts[1].ID {
		t.Fatalf("wrong account left for retry: %+v, %v", rows, err)
	}
	driver.deleteErr = nil
	if err := s.PurgeAPK(ctx, pkg); err != nil {
		t.Fatal(err)
	}
	if rows, err := s.ListAPKAccounts(pkg); err != nil || len(rows) != 0 {
		t.Fatalf("accounts after retry: %v, %v", rows, err)
	}
}

func TestTrashRestorePurgeAPK(t *testing.T) {
	s, _ := newMobileService(t, "active")
	ctx := context.Background()
	if err := s.Store.UpsertMobileAPK(&store.MobileAPK{
		Package: "com.trash.demo", Label: "Trash Demo", VersionName: "2.0",
	}); err != nil {
		t.Fatal(err)
	}
	if err := s.TrashAPK(ctx, "com.trash.demo"); err != nil {
		t.Fatalf("TrashAPK: %v", err)
	}
	live, err := s.ListAPKs()
	if err != nil || len(live) != 0 {
		t.Fatalf("ListAPKs after trash = %v, %v", live, err)
	}
	trashed, err := s.ListTrashedAPKs()
	if err != nil || len(trashed) != 1 || trashed[0].Package != "com.trash.demo" || trashed[0].DeletedAt == "" {
		t.Fatalf("ListTrashedAPKs = %+v, %v", trashed, err)
	}
	if err := s.RestoreAPK("com.trash.demo"); err != nil {
		t.Fatalf("RestoreAPK: %v", err)
	}
	live, err = s.ListAPKs()
	if err != nil || len(live) != 1 || live[0].Package != "com.trash.demo" {
		t.Fatalf("ListAPKs after restore = %+v, %v", live, err)
	}
	if err := s.TrashAPK(ctx, "com.trash.demo"); err != nil {
		t.Fatalf("TrashAPK 2: %v", err)
	}
	if err := s.PurgeAPK(ctx, "com.trash.demo"); err != nil {
		t.Fatalf("PurgeAPK: %v", err)
	}
	trashed, _ = s.ListTrashedAPKs()
	if len(trashed) != 0 {
		t.Fatalf("expected 0 trashed APKs after purge, got %d", len(trashed))
	}
}

func TestTrashRestorePurgeAPKAccount(t *testing.T) {
	s, driver := newMobileService(t, "active")
	ctx := context.Background()
	const pkg = "com.trash.acc"
	if err := s.Store.UpsertMobileAPK(&store.MobileAPK{Package: pkg, Label: "Acc App"}); err != nil {
		t.Fatal(err)
	}
	var accs []store.MobileDevice
	for _, name := range []string{"Acc #1", "Acc #2"} {
		d, err := s.createMobileDevice(ctx, MobileInput{Name: name}, pkg)
		if err != nil {
			t.Fatalf("createMobileDevice: %v", err)
		}
		accs = append(accs, d)
	}
	if err := s.PurgeAPKAccount(ctx, accs[0].ID); code(err) != "apk_account_not_trashed" {
		t.Fatalf("purge live account = %v, want apk_account_not_trashed", err)
	}
	if err := s.TrashAPKAccount(ctx, accs[0].ID); err != nil {
		t.Fatalf("TrashAPKAccount: %v", err)
	}
	if live, _ := s.ListAPKAccounts(pkg); len(live) != 1 || live[0].ID != accs[1].ID {
		t.Fatalf("ListAPKAccounts after trash = %+v", live)
	}
	if trashed, err := s.ListTrashedAPKAccounts(); err != nil || len(trashed) != 1 || trashed[0].ID != accs[0].ID {
		t.Fatalf("ListTrashedAPKAccounts = %+v, %v", trashed, err)
	}
	if mobileTrashed, err := s.ListMobileDevices(store.ProfileFilter{Trashed: true}); err != nil || len(mobileTrashed) != 0 {
		t.Fatalf("APK account leaked into trashed Mobile list: %+v, %v", mobileTrashed, err)
	}
	// Restoring an account whose parent app is trashed restores both.
	if err := s.TrashAPK(ctx, pkg); err != nil {
		t.Fatalf("TrashAPK: %v", err)
	}
	if err := s.RestoreAPKAccount(accs[0].ID); err != nil {
		t.Fatalf("RestoreAPKAccount: %v", err)
	}
	if apps, _ := s.ListAPKs(); len(apps) != 1 {
		t.Fatalf("parent APK was not restored with account: %+v", apps)
	}
	if live, _ := s.ListAPKAccounts(pkg); len(live) != 2 {
		t.Fatalf("ListAPKAccounts after restore = %+v", live)
	}
	// Trash and purge account 0; then trash account 1 and purge parent APK to verify both clean up.
	if err := s.TrashAPKAccount(ctx, accs[0].ID); err != nil {
		t.Fatalf("TrashAPKAccount 2: %v", err)
	}
	if err := s.PurgeAPKAccount(ctx, accs[0].ID); err != nil {
		t.Fatalf("PurgeAPKAccount: %v", err)
	}
	if trashed, _ := s.ListTrashedAPKAccounts(); len(trashed) != 0 {
		t.Fatalf("expected 0 trashed accounts after purge, got %d", len(trashed))
	}
	if err := s.TrashAPKAccount(ctx, accs[1].ID); err != nil {
		t.Fatalf("TrashAPKAccount accs[1]: %v", err)
	}
	if err := s.TrashAPK(ctx, pkg); err != nil {
		t.Fatalf("TrashAPK 2: %v", err)
	}
	if err := s.PurgeAPK(ctx, pkg); err != nil {
		t.Fatalf("PurgeAPK with trashed account: %v", err)
	}
	if trashed, _ := s.ListTrashedAPKAccounts(); len(trashed) != 0 {
		t.Fatalf("PurgeAPK left trashed account behind: %+v", trashed)
	}
	if len(driver.deleted) != 2 {
		t.Fatalf("driver.deleted = %v, want 2 accounts deleted", driver.deleted)
	}
}

func TestCheckAPKUpdate(t *testing.T) {
	s, _ := newMobileService(t, "active")
	ctx := context.Background()
	const pkg = "com.example.updateapp"
	if err := s.Store.UpsertMobileAPK(&store.MobileAPK{
		Package:     pkg,
		Label:       "Update App",
		VersionName: "1.0.0",
		VersionCode: 100,
	}); err != nil {
		t.Fatal(err)
	}

	var srvVerName string
	var srvVerCode int64
	srv := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		w.Header().Set("Content-Type", "application/json")
		_ = json.NewEncoder(w).Encode(map[string]any{
			"data": map[string]any{
				"file": map[string]any{
					"vername":  srvVerName,
					"vercode":  srvVerCode,
					"path":     "https://cdn.example.com/app.apk",
					"filesize": 1234,
					"malware":  map[string]any{"rank": "TRUSTED"},
				},
			},
		})
	}))
	defer srv.Close()

	var playVer string
	playSrv := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		if playVer == "" {
			http.NotFound(w, r)
			return
		}
		w.Header().Set("Content-Type", "text/html")
		_, _ = w.Write([]byte(`AF_initDataCallback({key: 'ds:5', hash: '1', data:[[["` + playVer + `"]]], sideChannel: {}})`))
	}))
	defer playSrv.Close()

	origAptoide := aptoideMetaBaseURL
	origFDroid := fdroidAPIBaseURL
	origPlay := apkPlayDetailsURL
	aptoideMetaBaseURL = srv.URL
	fdroidAPIBaseURL = srv.URL + "/404"
	apkPlayDetailsURL = playSrv.URL
	defer func() {
		aptoideMetaBaseURL = origAptoide
		fdroidAPIBaseURL = origFDroid
		apkPlayDetailsURL = origPlay
	}()

	srvVerName, srvVerCode = "2.1.0", 210
	got, err := s.CheckAPKUpdate(ctx, pkg)
	if err != nil {
		t.Fatalf("CheckAPKUpdate (newer): %v", err)
	}
	if !got.UpdateAvailable || got.LatestVersion != "2.1.0" || got.LatestCode != 210 || got.Source != "aptoide" {
		t.Fatalf("unexpected newer check: %+v", got)
	}

	srvVerName, srvVerCode = "1.0.0", 100
	got, err = s.CheckAPKUpdate(ctx, pkg)
	if err != nil {
		t.Fatalf("CheckAPKUpdate (same): %v", err)
	}
	if got.UpdateAvailable || got.LatestVersion != "1.0.0" {
		t.Fatalf("expected up-to-date, got: %+v", got)
	}

	// Aptoide is stale (1.0.0), but Google Play already has 1.2.0.
	playVer = "1.2.0"
	got, err = s.CheckAPKUpdate(ctx, pkg)
	if err != nil {
		t.Fatalf("CheckAPKUpdate (play newer): %v", err)
	}
	if !got.UpdateAvailable || got.LatestVersion != "1.2.0" || got.Source != "play" {
		t.Fatalf("expected google play update, got: %+v", got)
	}
	if compareVersionNames("19.32.21", "19.30.5") <= 0 || compareVersionNames("2.10.0", "2.9.9") <= 0 {
		t.Fatal("compareVersionNames failed numeric comparison")
	}
	xml := `<hierarchy><node text="Open" clickable="true" bounds="[10,10][110,50]"/><node text="Update" clickable="true" bounds="[200,400][400,480]"/></hierarchy>`
	x, y, lbl, ok := findAuroraAutoTapTarget(xml, false)
	if !ok || x != 300 || y != 440 || lbl != "Update" {
		t.Fatalf("findAuroraAutoTapTarget = (%d,%d,%q,%v), want (300,440,Update,true)", x, y, lbl, ok)
	}
}
