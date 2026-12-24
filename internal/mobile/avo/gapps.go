// SPDX-License-Identifier: AGPL-3.0-or-later

//go:build darwin || windows

package avo

import (
	"archive/zip"
	"bufio"
	"bytes"
	"context"
	_ "embed"
	"encoding/base64"
	"encoding/binary"
	"errors"
	"fmt"
	"io"
	"log/slog"
	"os"
	"os/exec"
	"path/filepath"
	"strings"
	"sync"
	"time"

	"github.com/D0bby999/anyprofile/internal/mobile"
	"github.com/D0bby999/anyprofile/internal/mobile/adb"
	"github.com/D0bby999/anyprofile/internal/mobile/control"
	"github.com/D0bby999/anyprofile/internal/mobile/vm"
)

const (
	gappsReadyStamp   = "cuttlefish-mtg-16.0-v11\n"
	cleanReadyStamp   = "cuttlefish-clean-16.0-v4\n"
	bakedGMSMarker    = ".baked_gms"
	metalVulkanMarker = ".metal_vulkan"
	metalVulkanStamp  = "mesa-25.0.7\n"
	superGMSName      = "super-gms.img"

	// defaultUserdataBytes is the virtual size of each device's /data partition.
	// Cuttlefish's built-in userdata.img is only 8 GiB, and adb remount reserves
	// ~6.5–8 GiB for /data/gsi/remount/scratch.img on GMS bases, leaving <1 GiB
	// free. A 32 GiB sparse file lets Android format a 32 GiB f2fs partition
	// (~23 GiB free with GMS) while consuming only written blocks on APFS.
	defaultUserdataBytes int64 = 32 << 30
)

func isAndroid12Image(rt Runtime) bool {
	return strings.HasPrefix(rt.ImageVersion, "a12-")
}

func needsMetalVulkanBake(rt Runtime) bool {
	return isAndroid12Image(rt) && !exists(filepath.Join(rt.ImageDir, metalVulkanMarker))
}

func prepareBlankUserdata(instDir string) error {
	p := filepath.Join(instDir, "userdata.img")
	f, err := os.OpenFile(p, os.O_CREATE|os.O_TRUNC|os.O_WRONLY, 0o600)
	if err != nil {
		return err
	}
	if err := f.Truncate(defaultUserdataBytes); err != nil {
		f.Close()
		_ = os.Remove(p)
		return err
	}
	return f.Close()
}

// instanceDisks are the per-instance mutable Cuttlefish disk files backed up,
// restored, and cloned from the shared base templates. super.img is shared
// read-only across all devices via --super and never duplicated per instance.
var instanceDisks = []string{
	"userdata.img",
	"metadata.img",
	"misc.img",
	"vbmeta.img",
	"frp.img",
}

// instanceMarkers are small state markers copied alongside instanceDisks by
// CloneDevice, Backup, and Restore so baked GMS and warm-boot flags stay intact.
var instanceMarkers = []string{
	".gpu_layers_ready",
	".home_layout_ready",
	bakedGMSMarker,
	metalVulkanMarker,
}

// ensureSharedSuper guarantees image/<ver>/super.img is an unsparsed raw APFS
// sparse file ready to be shared read-only via --super, and cleans up redundant
// super.img copies left in clean/ or gms/ bases or stale cuttlefish .zip files.
func (d *Driver) ensureSharedSuper(rt Runtime) (string, error) {
	d.superMu.Lock()
	defer d.superMu.Unlock()

	p := filepath.Join(rt.ImageDir, "super.img")
	if err := unsparseImageInPlace(p); err != nil {
		return "", fmt.Errorf("prepare shared super.img: %w", err)
	}
	// Reclaim legacy duplicate super.img copies and leftover image archives.
	for _, stale := range []string{
		filepath.Join(cleanBaseDir(rt), "super.img"),
		filepath.Join(gmsBaseDir(rt), "super.img"),
	} {
		_ = os.Remove(stale)
	}
	if matches, err := filepath.Glob(filepath.Join(rt.ImageDir, "aosp_cf_*-img-*.zip")); err == nil {
		for _, m := range matches {
			_ = os.Remove(m)
		}
	}
	return p, nil
}

// sharedSuperFor selects the read-only super image for instDir: baked
// super-gms.img when the device wants GMS or was provisioned from a baked GMS
// base, or the shared base super.img otherwise. Legacy GMS devices created
// before shared super-gms.img are migrated automatically (vbmeta flags=0x3 +
// .baked_gms marker) so they never lose MindTheGapps by falling back to clean
// super.img.
func (d *Driver) sharedSuperFor(rt Runtime, instDir string, withGMS bool) (string, error) {
	base, err := d.ensureSharedSuper(rt)
	if err != nil {
		return "", err
	}
	wantGMS := withGMS || (instDir != "" && exists(filepath.Join(instDir, bakedGMSMarker)))
	if wantGMS {
		gmsSuper := filepath.Join(rt.ImageDir, superGMSName)
		if exists(gmsSuper) {
			if instDir != "" && !exists(filepath.Join(instDir, bakedGMSMarker)) {
				gmsVbmeta := filepath.Join(gmsBaseDir(rt), "vbmeta.img")
				if data, err := os.ReadFile(gmsVbmeta); err == nil {
					dst := filepath.Join(instDir, "vbmeta.img")
					tmp := dst + ".tmp"
					if err := os.WriteFile(tmp, data, 0o600); err != nil {
						return "", fmt.Errorf("sync gms vbmeta: %w", err)
					}
					if err := os.Rename(tmp, dst); err != nil {
						_ = os.Remove(tmp)
						return "", fmt.Errorf("sync gms vbmeta: %w", err)
					}
				}
				_ = os.WriteFile(filepath.Join(instDir, bakedGMSMarker), []byte("1\n"), 0o600)
			}
			return gmsSuper, nil
		}
	}
	if instDir != "" && exists(filepath.Join(rt.ImageDir, metalVulkanMarker)) && !exists(filepath.Join(instDir, metalVulkanMarker)) {
		if data, err := os.ReadFile(filepath.Join(rt.ImageDir, "vbmeta.img")); err == nil {
			dst := filepath.Join(instDir, "vbmeta.img")
			tmp := dst + ".tmp"
			if err := os.WriteFile(tmp, data, 0o600); err != nil {
				return "", fmt.Errorf("sync metal vbmeta: %w", err)
			}
			if err := os.Rename(tmp, dst); err != nil {
				_ = os.Remove(tmp)
				return "", fmt.Errorf("sync metal vbmeta: %w", err)
			}
		}
		_ = os.WriteFile(filepath.Join(instDir, metalVulkanMarker), []byte(metalVulkanStamp), 0o600)
	}
	return base, nil
}

type vmmCapEntry struct {
	size  int64
	mtime int64
	ok    bool
}

var vmmSuperCaps struct {
	mu      sync.Mutex
	entries map[string]vmmCapEntry
}

// vmmSupportsSuper reports whether vmmPath accepts --super and repack-super.
// Keeps older installed runtimes working if the app updates before the runtime.
func vmmSupportsSuper(vmmPath string) bool {
	info, err := os.Stat(vmmPath)
	if err != nil {
		return false
	}
	vmmSuperCaps.mu.Lock()
	if ent, ok := vmmSuperCaps.entries[vmmPath]; ok && ent.size == info.Size() && ent.mtime == info.ModTime().UnixNano() {
		vmmSuperCaps.mu.Unlock()
		return ent.ok
	}
	vmmSuperCaps.mu.Unlock()

	ctx, cancel := context.WithTimeout(context.Background(), 3*time.Second)
	defer cancel()
	out, _ := exec.CommandContext(ctx, vmmPath, "--help").CombinedOutput()
	supported := bytes.Contains(out, []byte("--super"))

	vmmSuperCaps.mu.Lock()
	if vmmSuperCaps.entries == nil {
		vmmSuperCaps.entries = make(map[string]vmmCapEntry)
	}
	vmmSuperCaps.entries[vmmPath] = vmmCapEntry{size: info.Size(), mtime: info.ModTime().UnixNano(), ok: supported}
	vmmSuperCaps.mu.Unlock()
	return supported
}

// unsparseImageInPlace converts an Android sparse v1.0 image to a raw APFS
// sparse file atomically, preserving DONT_CARE and zero FILL chunks as holes.
// No-op when path is already a raw image.
func unsparseImageInPlace(path string) error {
	const (
		sparseMagic   uint32 = 0xed26ff3a
		chunkRaw      uint16 = 0xcac1
		chunkFill     uint16 = 0xcac2
		chunkDontCare uint16 = 0xcac3
		chunkCRC32    uint16 = 0xcac4
	)
	in, err := os.Open(path)
	if err != nil {
		return err
	}
	var hdr [28]byte
	if _, err := io.ReadFull(in, hdr[:]); err != nil {
		in.Close()
		if errors.Is(err, io.EOF) || errors.Is(err, io.ErrUnexpectedEOF) {
			return nil
		}
		return err
	}
	if binary.LittleEndian.Uint32(hdr[0:4]) != sparseMagic {
		in.Close()
		return nil
	}
	if binary.LittleEndian.Uint16(hdr[4:6]) != 1 {
		in.Close()
		return errors.New("unsupported Android sparse image version")
	}
	fileHdrSz := int64(binary.LittleEndian.Uint16(hdr[8:10]))
	chunkHdrSz := int64(binary.LittleEndian.Uint16(hdr[10:12]))
	blkSz := int64(binary.LittleEndian.Uint32(hdr[12:16]))
	totalBlks := int64(binary.LittleEndian.Uint32(hdr[16:20]))
	totalChunks := binary.LittleEndian.Uint32(hdr[20:24])

	r := bufio.NewReaderSize(in, 1<<20)
	if fileHdrSz > 28 {
		if _, err := io.CopyN(io.Discard, r, fileHdrSz-28); err != nil {
			in.Close()
			return err
		}
	}

	tmp := path + ".raw.tmp"
	_ = os.Remove(tmp)
	out, err := os.OpenFile(tmp, os.O_CREATE|os.O_TRUNC|os.O_WRONLY, 0o600)
	if err != nil {
		in.Close()
		return err
	}
	cleanup := func(e error) error {
		out.Close()
		in.Close()
		_ = os.Remove(tmp)
		return e
	}

	var pos int64
	buf := make([]byte, 1<<20)
	for i := uint32(0); i < totalChunks; i++ {
		var ch [12]byte
		if _, err := io.ReadFull(r, ch[:]); err != nil {
			return cleanup(err)
		}
		kind := binary.LittleEndian.Uint16(ch[0:2])
		blks := int64(binary.LittleEndian.Uint32(ch[4:8]))
		if chunkHdrSz > 12 {
			if _, err := io.CopyN(io.Discard, r, chunkHdrSz-12); err != nil {
				return cleanup(err)
			}
		}
		nbytes := blks * blkSz
		switch kind {
		case chunkRaw:
			if _, err := out.Seek(pos, io.SeekStart); err != nil {
				return cleanup(err)
			}
			left := nbytes
			for left > 0 {
				step := int64(len(buf))
				if left < step {
					step = left
				}
				if _, err := io.ReadFull(r, buf[:step]); err != nil {
					return cleanup(err)
				}
				if _, err := out.Write(buf[:step]); err != nil {
					return cleanup(err)
				}
				left -= step
			}
		case chunkFill:
			var pat [4]byte
			if _, err := io.ReadFull(r, pat[:]); err != nil {
				return cleanup(err)
			}
			if pat != [4]byte{} {
				if _, err := out.Seek(pos, io.SeekStart); err != nil {
					return cleanup(err)
				}
				blk := make([]byte, blkSz)
				for off := int64(0); off < blkSz; off += 4 {
					copy(blk[off:], pat[:])
				}
				for b := int64(0); b < blks; b++ {
					if _, err := out.Write(blk); err != nil {
						return cleanup(err)
					}
				}
			}
		case chunkDontCare:
			// Leave as sparse hole on APFS.
		case chunkCRC32:
			if _, err := io.CopyN(io.Discard, r, 4); err != nil {
				return cleanup(err)
			}
		default:
			return cleanup(fmt.Errorf("unknown sparse chunk 0x%x", kind))
		}
		pos += nbytes
	}
	if err := out.Truncate(totalBlks * blkSz); err != nil {
		return cleanup(err)
	}
	if err := out.Sync(); err != nil {
		return cleanup(err)
	}
	if err := out.Close(); err != nil {
		in.Close()
		_ = os.Remove(tmp)
		return err
	}
	in.Close()
	return os.Rename(tmp, path)
}

func gmsBaseDir(rt Runtime) string   { return filepath.Join(rt.ImageDir, "gms") }
func cleanBaseDir(rt Runtime) string { return filepath.Join(rt.ImageDir, "clean") }

func baseReady(dir, stamp string) (string, bool) {
	b, err := os.ReadFile(filepath.Join(dir, "READY"))
	if err != nil || string(b) != stamp {
		return "", false
	}
	for _, f := range instanceDisks {
		if !exists(filepath.Join(dir, f)) {
			return "", false
		}
	}
	return dir, true
}

func gmsBaseReady(rt Runtime) (string, bool) {
	if needsMetalVulkanBake(rt) {
		return "", false
	}
	dir, ok := baseReady(gmsBaseDir(rt), gappsReadyStamp)
	if !ok {
		return "", false
	}
	if !exists(filepath.Join(rt.ImageDir, superGMSName)) || !exists(filepath.Join(dir, bakedGMSMarker)) {
		return "", false
	}
	return dir, true
}
func cleanBaseReady(rt Runtime) (string, bool) {
	if needsMetalVulkanBake(rt) {
		return "", false
	}
	return baseReady(cleanBaseDir(rt), cleanReadyStamp)
}

// bakeAurora pre-installs Aurora Store into the shared base disk so every new
// device can install apps immediately without signing in to Google Play, and
// configures a clean Launcher3 home screen with Play Store & Aurora Store.
// gmsIdentityScrubScript resets per-device Google checkin/GSF/Play identity while
// preserving /data/app updates and GmsCore's app_chimera/current_config.pb so
// ChimeraModuleLdr does not SIGKILL foreground apps on cloned devices.
const gmsIdentityScrubScript = `am force-stop com.android.vending >/dev/null 2>&1 || true; ` +
	`am force-stop com.google.android.gms >/dev/null 2>&1 || true; ` +
	`am force-stop com.google.android.gsf >/dev/null 2>&1 || true; ` +
	`rm -rf /data/data/com.google.android.gsf/databases/gservices.db* ` +
	`/data/data/com.google.android.gms/shared_prefs/Checkin*.xml ` +
	`/data/data/com.google.android.gms/files/checkin* ` +
	`/data/data/com.google.android.gms/files/gmscompliance ` +
	`/data/data/com.google.android.gms/databases/dg.db* ` +
	`/data/misc_ce/0/checkin/checkin_id_token /data/misc_de/0/checkin ` +
	`/data/system/users/0/settings_ssaid.xml >/dev/null 2>&1 || true; ` +
	`pm clear com.android.vending >/dev/null 2>&1 || true; ` +
	`pm clear com.google.android.gsf >/dev/null 2>&1 || true`

// warmGMSUpdates lets Play Store and Google Play Services self-update into /data/app
// and build Chimera's module config once inside the shared GMS base disk, then scrubs
// device identity so cloned devices don't get SIGKILLed mid-session by ChimeraModuleLdr.
func warmGMSUpdates(ctx context.Context, a adb.Client, log *slog.Logger) {
	c, cancel := context.WithTimeout(ctx, 4*time.Minute)
	defer cancel()
	_, _ = a.Shell(c, virtWifiScript)
	_, _ = a.Shell(c, "su 0 sh -c 'monkey -p com.android.vending 1 >/dev/null 2>&1 || true'")
	checkCmd := `su 0 sh -c 'pm path com.google.android.gms | grep -q /data/app/ && pm path com.android.vending | grep -q /data/app/ && ([ -s /data/user_de/0/com.google.android.gms/app_chimera/current_config.fb ] || [ -s /data/user_de/0/com.google.android.gms/app_chimera/current_config.pb ] || [ -s /data/data/com.google.android.gms/app_chimera/current_config.fb ]) && echo READY'`
	ready := false
	for deadline := time.Now().Add(3*time.Minute + 30*time.Second); time.Now().Before(deadline); {
		if out, err := a.Shell(c, checkCmd); err == nil && strings.Contains(out, "READY") {
			ready = true
			break
		}
		select {
		case <-c.Done():
			break
		case <-time.After(5 * time.Second):
		}
		if c.Err() != nil {
			break
		}
	}
	if ready {
		select {
		case <-c.Done():
		case <-time.After(10 * time.Second):
		}
		log.Info("avo gms base: GmsCore, Phonesky and Chimera warmed")
	} else {
		log.Warn("avo gms base: timed out waiting for GMS self-update; continuing")
	}
	_, _ = a.Shell(c, "su 0 sh -c '"+gmsIdentityScrubScript+"; sync'")
}

func bakeAurora(ctx context.Context, log *slog.Logger, a adb.Client, cacheDir, baseDir string) {
	c, cancel := context.WithTimeout(ctx, 2*time.Minute)
	defer cancel()
	apk, err := control.FetchAurora(c, cacheDir)
	if err != nil {
		log.Warn("avo base: fetch aurora store", "err", err)
		return
	}
	if _, err := a.Run(c, "install", "-r", "-g", apk); err != nil {
		log.Warn("avo base: install aurora store", "err", err)
		return
	}
	_, _ = a.Shell(c, control.AuroraGrantScript)
	configureLauncherHome(c, a, baseDir, log)
}

const launcherBloatDisableScript = `for pkg in \
  com.android.threadnetwork.demoapp \
  com.android.privatespace \
  com.android.quicksearchbox \
  com.google.android.googlequicksearchbox \
  com.android.dialer \
  com.android.messaging \
  com.android.contacts \
  com.android.calendar \
  com.android.deskclock; do
  pm disable-user --user 0 "$pkg" >/dev/null 2>&1 || true
done
pm enable org.chromium.webview_shell >/dev/null 2>&1 || true`

const launcherHomeScript = `for pkg in \
  com.android.threadnetwork.demoapp \
  com.android.privatespace \
  com.android.quicksearchbox \
  com.google.android.googlequicksearchbox \
  com.android.dialer \
  com.android.messaging \
  com.android.contacts \
  com.android.calendar \
  com.android.deskclock; do
  pm disable-user --user 0 "$pkg" >/dev/null 2>&1 || true
done
pm enable org.chromium.webview_shell >/dev/null 2>&1 || true
BROWSER_PKG="org.chromium.webview_shell"
BROWSER_ACT="org.chromium.webview_shell/.WebViewBrowserActivity"
if pm path com.android.chrome >/dev/null 2>&1; then
  BROWSER_PKG="com.android.chrome"
  BROWSER_ACT="com.android.chrome/com.google.android.apps.chrome.Main"
fi
DB_DIR=/data/data/com.android.launcher3/databases
DB=""
i=0
while [ "$i" -lt 6 ]; do
  DB=$(ls -t "$DB_DIR"/launcher*.db 2>/dev/null | head -n 1)
  [ -f "$DB" ] && break
  sleep 1
  i=$((i + 1))
done
[ -f "$DB" ] && command -v sqlite3 >/dev/null 2>&1 || exit 1
am force-stop com.android.launcher3 >/dev/null 2>&1 || true
# AOSP 12 Launcher3QuickStep reserves screen=0 cellY=0 for QSB; placing icons at cellY=1 prevents LoaderTask from deleting them.
SQL="DELETE FROM favorites;"
NEXT_X=0
if pm path com.android.vending >/dev/null 2>&1; then
  SQL="$SQL INSERT INTO favorites (_id, title, intent, container, screen, cellX, cellY, spanX, spanY, itemType, profileId, rank) VALUES (1, 'Play Store', '#Intent;action=android.intent.action.MAIN;category=android.intent.category.LAUNCHER;launchFlags=0x10200000;package=com.android.vending;component=com.android.vending/.AssetBrowserActivity;end', -100, 0, ${NEXT_X}, 1, 1, 1, 0, 0, 0);"
  NEXT_X=$((NEXT_X + 1))
fi
if pm path com.aurora.store >/dev/null 2>&1; then
  SQL="$SQL INSERT INTO favorites (_id, title, intent, container, screen, cellX, cellY, spanX, spanY, itemType, profileId, rank) VALUES (2, 'Aurora Store', '#Intent;action=android.intent.action.MAIN;category=android.intent.category.LAUNCHER;launchFlags=0x10200000;package=com.aurora.store;component=com.aurora.store/.ComposeActivity;end', -100, 0, ${NEXT_X}, 1, 1, 1, 0, 0, 0);"
fi
SQL="$SQL INSERT INTO favorites (_id, title, intent, container, screen, cellX, cellY, spanX, spanY, itemType, profileId, rank) VALUES
  (3, 'Chrome', '#Intent;action=android.intent.action.MAIN;category=android.intent.category.LAUNCHER;launchFlags=0x10200000;package=${BROWSER_PKG};component=${BROWSER_ACT};end', -101, 0, 0, 0, 1, 1, 0, 0, 0),
  (4, 'Files', '#Intent;action=android.intent.action.MAIN;category=android.intent.category.LAUNCHER;launchFlags=0x10200000;package=com.android.documentsui;component=com.android.documentsui/.LauncherActivity;end', -101, 1, 1, 0, 1, 1, 0, 0, 0),
  (5, 'Gallery', '#Intent;action=android.intent.action.MAIN;category=android.intent.category.LAUNCHER;launchFlags=0x10200000;package=com.android.gallery3d;component=com.android.gallery3d/.app.GalleryActivity;end', -101, 2, 2, 0, 1, 1, 0, 0, 0),
  (6, 'Camera', '#Intent;action=android.intent.action.MAIN;category=android.intent.category.LAUNCHER;launchFlags=0x10200000;package=com.android.camera2;component=com.android.camera2/com.android.camera.CameraLauncher;end', -101, 3, 3, 0, 1, 1, 0, 0, 0),
  (7, 'Settings', '#Intent;action=android.intent.action.MAIN;category=android.intent.category.LAUNCHER;launchFlags=0x10200000;package=com.android.settings;component=com.android.settings/.Settings;end', -101, 4, 4, 0, 1, 1, 0, 0, 0);"
sqlite3 -cmd ".timeout 3000" "$DB" "$SQL"
sqlite3 -cmd ".timeout 3000" "$DB" "PRAGMA wal_checkpoint(TRUNCATE);" >/dev/null 2>&1 || true
OWNER=$(stat -c '%u:%g' "$DB_DIR" 2>/dev/null)
[ -n "$OWNER" ] && chown "$OWNER" "$DB"* 2>/dev/null || true
restorecon "$DB"* >/dev/null 2>&1 || true
input keyevent KEYCODE_HOME >/dev/null 2>&1 || true`

//go:embed embed/anyhome.apk
var anyHomeAPK []byte

const (
	anyHomePkg      = "com.anyprofile.home"
	homeLayoutStamp = "v5\n"
)

func installAnyHome(ctx context.Context, a adb.Client, log *slog.Logger) error {
	if len(anyHomeAPK) == 0 {
		return nil
	}
	f, err := os.CreateTemp("", "anyhome-*.apk")
	if err != nil {
		return err
	}
	tmpPath := f.Name()
	defer os.Remove(tmpPath)
	if _, err := f.Write(anyHomeAPK); err != nil {
		_ = f.Close()
		return err
	}
	if err := f.Close(); err != nil {
		return err
	}
	var lastErr error
	for attempt := 0; attempt < 3; attempt++ {
		if attempt > 0 {
			select {
			case <-ctx.Done():
				return ctx.Err()
			case <-time.After(2 * time.Second):
			}
		}
		if _, err := a.Run(ctx, "install", "-r", "-g", tmpPath); err == nil {
			lastErr = nil
			break
		} else {
			lastErr = err
		}
	}
	if lastErr != nil {
		return fmt.Errorf("install anyhome: %w", lastErr)
	}
	setHome := fmt.Sprintf(
		"cmd role add-role-holder --user 0 android.app.role.HOME %s >/dev/null 2>&1 || true; "+
			"cmd package set-home-activity %s/.MainActivity >/dev/null 2>&1 || true; "+
			"input keyevent KEYCODE_HOME >/dev/null 2>&1 || true",
		anyHomePkg, anyHomePkg,
	)
	if _, err := a.Shell(ctx, "su 0 sh -c '"+setHome+"'"); err != nil {
		if _, err2 := a.Shell(ctx, setHome); err2 != nil {
			log.Warn("avo set anyhome role", "err", err)
		}
	}
	return nil
}

func configureLauncherHome(ctx context.Context, a adb.Client, instDir string, log *slog.Logger) {
	// Avoid double home-screen flashes: when AnyHome is embedded, disable bloat silently without
	// force-stopping Launcher3 or sending KEYCODE_HOME before AnyHome is installed.
	cmd := launcherHomeScript
	if len(anyHomeAPK) > 0 {
		cmd = launcherBloatDisableScript
	}
	c1, cancel1 := context.WithTimeout(ctx, 20*time.Second)
	if _, err := a.Shell(c1, "su 0 sh -c '"+strings.ReplaceAll(cmd, "'", "'\\''")+"'"); err != nil {
		if _, err2 := a.Shell(c1, cmd); err2 != nil {
			log.Warn("avo launcher home layout", "err", err)
		}
	}
	cancel1()

	c2, cancel2 := context.WithTimeout(ctx, 45*time.Second)
	defer cancel2()
	if err := installAnyHome(c2, a, log); err != nil {
		log.Warn("avo install anyhome", "err", err)
		return
	}
	if instDir != "" {
		_ = os.WriteFile(filepath.Join(instDir, ".home_layout_ready"), []byte(homeLayoutStamp), 0o600)
	}
}

func homeLayoutReady(instDir string) bool {
	if instDir == "" {
		return false
	}
	b, err := os.ReadFile(filepath.Join(instDir, ".home_layout_ready"))
	return err == nil && string(b) == homeLayoutStamp
}

// homePinWatcherScript keeps newly downloaded apps on screen 0 (the Play Store
// screen). AOSP Launcher3's WorkspaceItemSpaceFinder skips FIRST_SCREEN_ID (0)
// and drops new installs onto screen 1; this watcher moves newly inserted
// desktop app icons (strictly newer than the last seen _id) into the first free
// cell on screen 0 without overriding manual user drags.
const homePinWatcherScript = `#!/system/bin/sh
DB_DIR="${AP_HOMEPIN_DB_DIR:-/data/data/com.android.launcher3/databases}"
PREFS="${AP_HOMEPIN_PREFS:-/data/data/com.android.launcher3/shared_prefs/com.android.launcher3.prefs.xml}"
STATE="${AP_HOMEPIN_STATE:-/data/local/tmp/ap-homepin.lastid}"
PIDFILE="${AP_HOMEPIN_PID:-/data/local/tmp/ap-homepin.pid}"
SETTLE="${AP_HOMEPIN_SETTLE:-0}"

q() { sqlite3 -cmd ".timeout 3000" "$DB" "$1"; }

resolve_db() {
  # Launcher3 keeps one DB per grid (launcher.db, launcher_4_by_5.db…); the live one is the newest.
  DB=$(ls -t "$DB_DIR"/launcher*.db 2>/dev/null | head -n 1)
  [ -n "$DB" ] || DB="$DB_DIR/launcher.db"
}

resolve_grid() {
  COLS=4
  ROWS=5
  if [ -f "$PREFS" ]; then
    GRID=$(sed -n 's/.*name="idp_grid_name">\([0-9][0-9]*\)_by_\([0-9][0-9]*\)<.*/\1 \2/p' "$PREFS" 2>/dev/null | head -n 1)
    if [ -n "$GRID" ]; then
      COLS=${GRID%% *}
      ROWS=${GRID##* }
    fi
  fi
}

relocate_new() {
  resolve_db
  [ -f "$DB" ] || return 0
  command -v sqlite3 >/dev/null 2>&1 || return 0

  LAST_ID=0
  [ -f "$STATE" ] && LAST_ID=$(cat "$STATE" 2>/dev/null)
  [ -n "$LAST_ID" ] || LAST_ID=0

  NEW_MAX=$(q "SELECT COALESCE(MAX(_id), 0) FROM favorites;" 2>/dev/null)
  [ -n "$NEW_MAX" ] || return 0
  if [ "$NEW_MAX" -lt "$LAST_ID" ]; then
    echo "$NEW_MAX" > "$STATE"
    return 0
  fi
  [ "$NEW_MAX" -gt "$LAST_ID" ] || return 0

  IDS=$(q "SELECT _id FROM favorites WHERE _id > ${LAST_ID} AND container = -100 AND screen > 0 AND itemType = 0 AND spanX = 1 AND spanY = 1 ORDER BY _id;" 2>/dev/null)
  if [ -z "$IDS" ]; then
    echo "$NEW_MAX" > "$STATE"
    return 0
  fi

  if [ "$SETTLE" -gt 0 ]; then
    sleep "$SETTLE"
    NEW_MAX=$(q "SELECT COALESCE(MAX(_id), 0) FROM favorites;" 2>/dev/null)
    IDS=$(q "SELECT _id FROM favorites WHERE _id > ${LAST_ID} AND container = -100 AND screen > 0 AND itemType = 0 AND spanX = 1 AND spanY = 1 ORDER BY _id;" 2>/dev/null)
    if [ -z "$IDS" ]; then
      [ -n "$NEW_MAX" ] && echo "$NEW_MAX" > "$STATE"
      return 0
    fi
  fi

  resolve_grid

  MOVED=0
  for ID in $IDS; do
    FOUND=0
    # Start at row 1 because AOSP 12 Launcher3QuickStep reserves row 0 on screen 0 for QSB.
    Y=1
    while [ "$Y" -lt "$ROWS" ] && [ "$FOUND" -eq 0 ]; do
      X=0
      while [ "$X" -lt "$COLS" ] && [ "$FOUND" -eq 0 ]; do
        OCC=$(q "SELECT COUNT(*) FROM favorites WHERE container = -100 AND screen = 0 AND cellX <= ${X} AND (cellX + spanX) > ${X} AND cellY <= ${Y} AND (cellY + spanY) > ${Y};" 2>/dev/null)
        if [ "$OCC" = "0" ]; then
          q "UPDATE favorites SET screen = 0, cellX = ${X}, cellY = ${Y} WHERE _id = ${ID};" 2>/dev/null
          FOUND=1
          MOVED=1
        fi
        X=$((X + 1))
      done
      Y=$((Y + 1))
    done
  done

  if [ "$MOVED" -eq 1 ]; then
    q "PRAGMA wal_checkpoint(TRUNCATE);" >/dev/null 2>&1 || true
    OWNER=$(stat -c '%u:%g' "$DB_DIR" 2>/dev/null)
    [ -n "$OWNER" ] && chown "$OWNER" "$DB"* 2>/dev/null || true
    restorecon "$DB"* >/dev/null 2>&1 || true
  fi
  [ -n "$NEW_MAX" ] && echo "$NEW_MAX" > "$STATE"
  if [ "$MOVED" -eq 1 ]; then
    am force-stop com.android.launcher3 >/dev/null 2>&1 || true
  fi
}

if [ "$#" -gt 0 ]; then
  relocate_new
  exit 0
fi

if [ -f "$PIDFILE" ]; then
  OLD=$(cat "$PIDFILE" 2>/dev/null)
  [ -n "$OLD" ] && kill "$OLD" 2>/dev/null || true
fi
echo $$ > "$PIDFILE"

i=0
while [ "$i" -lt 30 ]; do
  resolve_db
  [ -f "$DB" ] && break
  sleep 1
  i=$((i + 1))
done
[ -f "$DB" ] || exit 0
command -v sqlite3 >/dev/null 2>&1 || exit 0

INIT_MAX=$(q "SELECT COALESCE(MAX(_id), 0) FROM favorites;" 2>/dev/null)
echo "${INIT_MAX:-0}" > "$STATE"

if command -v inotifyd >/dev/null 2>&1; then
  exec inotifyd "$0" "$DB_DIR:wc"
fi
while true; do
  sleep 2
  relocate_new
done
`

// startHomePinWatcher installs and launches the lightweight in-guest watcher
// that moves newly downloaded app icons onto screen 0 (the Play Store screen).
func startHomePinWatcher(ctx context.Context, a adb.Client, log *slog.Logger) {
	c, cancel := context.WithTimeout(ctx, 10*time.Second)
	defer cancel()
	encoded := base64.StdEncoding.EncodeToString([]byte(homePinWatcherScript))
	// Write synchronously before backgrounding so the subshell does not hold adb's stdout/stderr pipe open.
	launch := fmt.Sprintf(
		"echo %s | base64 -d > /data/local/tmp/ap-homepin.sh && chmod 700 /data/local/tmp/ap-homepin.sh; setsid nohup sh /data/local/tmp/ap-homepin.sh </dev/null >/dev/null 2>&1 &",
		encoded,
	)
	if _, err := a.Shell(c, "su 0 sh -c '"+launch+"'"); err != nil {
		if _, err2 := a.Shell(c, launch); err2 != nil {
			log.Warn("avo home pin watcher", "err", err)
		}
	}
}

func cloneBaseDisks(srcDir, dstDir string) error {
	if err := os.MkdirAll(dstDir, 0o700); err != nil {
		return err
	}
	for _, f := range instanceDisks {
		if err := vm.CloneOrCopy(filepath.Join(srcDir, f), filepath.Join(dstDir, f)); err != nil {
			return err
		}
	}
	for _, marker := range []string{".gpu_layers_ready", bakedGMSMarker, metalVulkanMarker} {
		if exists(filepath.Join(srcDir, marker)) {
			_ = os.WriteFile(filepath.Join(dstDir, marker), []byte("1\n"), 0o600)
		}
	}
	return nil
}

func cloneGMSDisks(rt Runtime, dstDir string) error {
	srcDir, ok := gmsBaseReady(rt)
	if !ok {
		return errors.New("GMS base is not prepared")
	}
	return cloneBaseDisks(srcDir, dstDir)
}

func cloneCleanDisks(rt Runtime, dstDir string) error {
	srcDir, ok := cleanBaseReady(rt)
	if !ok {
		return errors.New("clean base is not prepared")
	}
	return cloneBaseDisks(srcDir, dstDir)
}

// PrepareCleanBase boots Cuttlefish once without GMS so userdata.img is pre-formatted,
// GPU layers are baked in, and VirtWifi is pre-enabled; subsequent non-GMS devices
// clone in <50ms via APFS clonefile instead of formatting 32 GB f2fs on first boot.
func (d *Driver) PrepareCleanBase(ctx context.Context, rt Runtime) (string, error) {
	if dir, ok := cleanBaseReady(rt); ok {
		return dir, nil
	}
	d.gmsMu.Lock()
	defer d.gmsMu.Unlock()
	if dir, ok := cleanBaseReady(rt); ok {
		return dir, nil
	}

	d.log.Info("preparing AnyMobile Avo clean base image (one-time setup)")
	outDir := cleanBaseDir(rt)
	_ = os.RemoveAll(outDir)
	if err := os.MkdirAll(outDir, 0o700); err != nil {
		return "", err
	}
	workDir, err := os.MkdirTemp(outDir, "build-*")
	if err != nil {
		return "", err
	}
	defer os.RemoveAll(workDir)

	if needsMetalVulkanBake(rt) && vmmSupportsSuper(rt.VMM) {
		sharedSuper, err := d.ensureSharedSuper(rt)
		if err != nil {
			return "", err
		}
		partsDir := filepath.Join(workDir, "parts")
		if err := os.MkdirAll(partsDir, 0o700); err != nil {
			return "", err
		}
		if err := d.buildPartitions(ctx, rt, workDir, "", partsDir, false, true); err != nil {
			return "", err
		}
		if err := d.applyA12MetalVendor(ctx, rt, sharedSuper, filepath.Join(partsDir, "vendor_a.img")); err != nil {
			return "", err
		}
	}

	instDir := filepath.Join(workDir, "inst")
	if err := os.MkdirAll(instDir, 0o700); err != nil {
		return "", err
	}
	if err := prepareBlankUserdata(instDir); err != nil {
		return "", fmt.Errorf("create userdata.img: %w", err)
	}
	dummy := mobile.Device{
		ID:      "clean-build",
		Name:    "clean-build",
		CPUs:    4,
		RAMMB:   4096,
		ScreenW: 780,
		ScreenH: 1688,
		Density: 320,
	}
	p, err := d.launchVMM(ctx, rt, dummy, instDir, vm.OfflineDialer(), 5*time.Minute, nil)
	if err != nil {
		return "", fmt.Errorf("boot cuttlefish for clean base: %w", err)
	}
	stopBuild := func() {
		p.skipAutoTrim = true
		sctx, cancel := context.WithTimeout(context.Background(), 20*time.Second)
		defer cancel()
		_ = d.shutdownProc(sctx, p)
	}
	ok := false
	defer func() {
		if !ok {
			stopBuild()
		}
	}()

	ensureGPULayers(ctx, rt, p.adb, outDir, d.log)
	bakeAurora(ctx, d.log, p.adb, d.qemuRuntime, outDir)
	_, _ = p.adb.Shell(ctx, "settings put global captive_portal_mode 0; settings put global bluetooth_on 0; settings put secure immersive_mode_confirmations confirmed; settings put secure anr_show_background 0; settings put global show_first_crash_dialog 0; cmd wifi set-wifi-enabled enabled; sync")
	tctx, tcancel := context.WithTimeout(ctx, 60*time.Second)
	trimRunningDevice(tctx, p.adb, 15)
	tcancel()
	stopBuild()

	for _, f := range instanceDisks {
		src := filepath.Join(instDir, f)
		if !exists(src) {
			return "", fmt.Errorf("missing built clean disk %s", f)
		}
		if err := os.Rename(src, filepath.Join(outDir, f)); err != nil {
			if err := vm.CopyFile(src, filepath.Join(outDir, f)); err != nil {
				return "", err
			}
		}
	}
	if exists(filepath.Join(rt.ImageDir, metalVulkanMarker)) {
		if err := os.WriteFile(filepath.Join(outDir, metalVulkanMarker), []byte(metalVulkanStamp), 0o600); err != nil {
			return "", err
		}
	}
	if err := os.WriteFile(filepath.Join(outDir, "READY"), []byte(cleanReadyStamp), 0o600); err != nil {
		return "", err
	}
	ok = true
	d.log.Info("AnyMobile Avo clean base image ready", "dir", outDir)
	return outDir, nil
}

// PrepareGMSBase bakes MindTheGapps directly into a shared read-only
// image/<version>/super-gms.img (eliminating adb remount and
// /data/gsi/remount/scratch.img) and prepares a clean pre-warmed base under
// image/<version>/gms/ so every new WithGMS device clones in <1s via APFS
// clonefile at ~250 MB userdata.
func (d *Driver) PrepareGMSBase(ctx context.Context, rt Runtime) (string, error) {
	if dir, ok := gmsBaseReady(rt); ok {
		return dir, nil
	}
	if !vmmSupportsSuper(rt.VMM) {
		return "", errors.New("installed AnyMobile runtime is outdated; update it in Settings -> Mobile Engine before enabling Google Play")
	}
	d.gmsMu.Lock()
	defer d.gmsMu.Unlock()
	if dir, ok := gmsBaseReady(rt); ok {
		return dir, nil
	}
	if !vmmSupportsSuper(rt.VMM) {
		return "", errors.New("installed AnyMobile runtime is outdated; update it in Settings -> Mobile Engine before enabling Google Play")
	}

	sharedSuper, err := d.ensureSharedSuper(rt)
	if err != nil {
		return "", err
	}

	cacheDir := filepath.Join(d.qemuRuntime, "cache")
	d.log.Info("preparing AnyMobile Avo baked GMS base image (one-time setup)")
	zipPath, err := vm.FetchMindTheGappsForImage(ctx, cacheDir, rt.ImageVersion)
	if err != nil {
		return "", fmt.Errorf("fetch MindTheGapps: %w", err)
	}

	outDir := gmsBaseDir(rt)
	_ = os.RemoveAll(outDir)
	if err := os.MkdirAll(outDir, 0o700); err != nil {
		return "", err
	}
	workDir, err := os.MkdirTemp(outDir, "build-*")
	if err != nil {
		return "", err
	}
	defer os.RemoveAll(workDir)

	stageDir := filepath.Join(workDir, "gapps")
	if err := extractMindTheGapps(zipPath, stageDir); err != nil {
		return "", fmt.Errorf("extract MindTheGapps: %w", err)
	}
	if err := stagePropSeal(stageDir); err != nil {
		return "", fmt.Errorf("stage ap-prop-seal: %w", err)
	}

	// Step 1: Boot a temporary builder VM to construct repacked ext4 images of
	// product_a and system_ext_a with MindTheGapps merged (plus vendor_a with
	// Mesa 25.0.7 gfxstream vulkan.ranchu.so on Android 12.1) and exact SELinux
	// contexts preserved from the live read-only partitions.
	partsDir := filepath.Join(workDir, "parts")
	if err := os.MkdirAll(partsDir, 0o700); err != nil {
		return "", err
	}
	bakeVendor := needsMetalVulkanBake(rt)
	if err := d.buildPartitions(ctx, rt, workDir, stageDir, partsDir, true, bakeVendor); err != nil {
		return "", err
	}
	if bakeVendor {
		if err := d.applyA12MetalVendor(ctx, rt, sharedSuper, filepath.Join(partsDir, "vendor_a.img")); err != nil {
			return "", err
		}
	}

	// Step 2: Repack shared super.img -> image/<ver>/super-gms.img and patch
	// gms vbmeta flags on host using anyprofile-vmm's pure-Rust LP repacker.
	superGMS := filepath.Join(rt.ImageDir, superGMSName)
	superGMSTmp := superGMS + ".tmp"
	_ = os.Remove(superGMSTmp)
	vbGMS := filepath.Join(workDir, "vbmeta-gms.img")
	repackCmd := exec.CommandContext(ctx, rt.VMM,
		"repack-super",
		"--base", sharedSuper,
		"--out", superGMSTmp,
		"--replace", "product_a="+filepath.Join(partsDir, "product_a.img"),
		"--replace", "system_ext_a="+filepath.Join(partsDir, "system_ext_a.img"),
		"--vbmeta-in", filepath.Join(rt.ImageDir, "vbmeta.img"),
		"--vbmeta-out", vbGMS,
	)
	if out, err := repackCmd.CombinedOutput(); err != nil {
		_ = os.Remove(superGMSTmp)
		return "", fmt.Errorf("repack super-gms.img: %w (%s)", err, strings.TrimSpace(string(out)))
	}
	if err := os.Rename(superGMSTmp, superGMS); err != nil {
		_ = os.Remove(superGMSTmp)
		return "", fmt.Errorf("install super-gms.img: %w", err)
	}

	// Step 3: Warm a fresh userdata.img once on super-gms.img (read-only, zero
	// overlayfs/scratch.img), install Aurora + GPU layers, and fstrim clean.
	instDir := filepath.Join(workDir, "inst-warm")
	if err := os.MkdirAll(instDir, 0o700); err != nil {
		return "", err
	}
	if err := prepareBlankUserdata(instDir); err != nil {
		return "", fmt.Errorf("create userdata.img: %w", err)
	}
	if err := vm.CopyFile(vbGMS, filepath.Join(instDir, "vbmeta.img")); err != nil {
		return "", fmt.Errorf("stage gms vbmeta.img: %w", err)
	}
	if err := os.WriteFile(filepath.Join(instDir, bakedGMSMarker), []byte("1\n"), 0o600); err != nil {
		return "", err
	}
	dummy := mobile.Device{
		ID:      "gms-warm",
		Name:    "gms-warm",
		CPUs:    4,
		RAMMB:   4096,
		ScreenW: 780,
		ScreenH: 1688,
		Density: 320,
	}
	p, err := d.launchVMM(ctx, rt, dummy, instDir, vm.DialerFor(nil), 5*time.Minute, nil)
	if err != nil {
		return "", fmt.Errorf("boot cuttlefish on super-gms.img: %w", err)
	}
	stopWarm := func() {
		p.skipAutoTrim = true
		sctx, cancel := context.WithTimeout(context.Background(), 20*time.Second)
		defer cancel()
		_ = d.shutdownProc(sctx, p)
	}
	ok := false
	defer func() {
		if !ok {
			stopWarm()
		}
	}()

	if _, err := p.adb.Shell(ctx, "test -f /product/priv-app/Phonesky/Phonesky.apk"); err != nil {
		return "", errors.New("Phonesky.apk missing after booting super-gms.img")
	}
	for _, pkg := range []string{"com.android.vending", "com.google.android.gms", "com.google.android.gsf"} {
		out, err := p.adb.Shell(ctx, "pm path "+pkg)
		if err != nil || !strings.Contains(out, "package:") {
			return "", fmt.Errorf("GMS package %s failed to load on super-gms.img (MindTheGapps SDK mismatch): %w", pkg, err)
		}
	}
	ensureGPULayers(ctx, rt, p.adb, outDir, d.log)
	bakeAurora(ctx, d.log, p.adb, d.qemuRuntime, outDir)
	warmGMSUpdates(ctx, p.adb, d.log)
	_, _ = p.adb.Shell(ctx, "settings put global captive_portal_mode 0; settings put global bluetooth_on 0; settings put secure immersive_mode_confirmations confirmed; settings put secure anr_show_background 0; settings put global show_first_crash_dialog 0; cmd wifi set-wifi-enabled enabled; sync")
	tctx, tcancel := context.WithTimeout(ctx, 60*time.Second)
	trimRunningDevice(tctx, p.adb, 15)
	tcancel()
	stopWarm()

	for _, f := range instanceDisks {
		src := filepath.Join(instDir, f)
		if !exists(src) {
			return "", fmt.Errorf("missing built GMS disk %s", f)
		}
		if err := os.Rename(src, filepath.Join(outDir, f)); err != nil {
			if err := vm.CopyFile(src, filepath.Join(outDir, f)); err != nil {
				return "", err
			}
		}
	}
	if exists(filepath.Join(rt.ImageDir, metalVulkanMarker)) {
		if err := os.WriteFile(filepath.Join(outDir, metalVulkanMarker), []byte(metalVulkanStamp), 0o600); err != nil {
			return "", err
		}
	}
	if err := os.WriteFile(filepath.Join(outDir, bakedGMSMarker), []byte("1\n"), 0o600); err != nil {
		return "", err
	}
	if err := os.WriteFile(filepath.Join(outDir, "READY"), []byte(gappsReadyStamp), 0o600); err != nil {
		return "", err
	}
	ok = true
	d.log.Info("AnyMobile Avo baked GMS base image ready", "dir", outDir, "super", superGMS)
	return outDir, nil
}

func (d *Driver) applyA12MetalVendor(ctx context.Context, rt Runtime, sharedSuper, vendorImg string) error {
	superTmp := sharedSuper + ".metal.tmp"
	vbIn := filepath.Join(rt.ImageDir, "vbmeta.img")
	vbTmp := vbIn + ".metal.tmp"
	_ = os.Remove(superTmp)
	_ = os.Remove(vbTmp)
	repackCmd := exec.CommandContext(ctx, rt.VMM,
		"repack-super",
		"--base", sharedSuper,
		"--out", superTmp,
		"--replace", "vendor_a="+vendorImg,
		"--vbmeta-in", vbIn,
		"--vbmeta-out", vbTmp,
	)
	if out, err := repackCmd.CombinedOutput(); err != nil {
		_ = os.Remove(superTmp)
		_ = os.Remove(vbTmp)
		return fmt.Errorf("repack super.img with Metal Vulkan vendor_a: %w (%s)", err, strings.TrimSpace(string(out)))
	}
	// Disable verity on vbmeta before swapping super.img so a crash never leaves stricter verity against repacked super.
	if err := os.Rename(vbTmp, vbIn); err != nil {
		_ = os.Remove(superTmp)
		_ = os.Remove(vbTmp)
		return fmt.Errorf("install metal vbmeta.img: %w", err)
	}
	if err := os.Rename(superTmp, sharedSuper); err != nil {
		_ = os.Remove(superTmp)
		return fmt.Errorf("install metal super.img: %w", err)
	}
	if err := os.WriteFile(filepath.Join(rt.ImageDir, metalVulkanMarker), []byte(metalVulkanStamp), 0o600); err != nil {
		return fmt.Errorf("write %s: %w", metalVulkanMarker, err)
	}
	d.log.Info("baked Mesa 25.0.7 gfxstream Vulkan HAL into Android 12.1 super.img", "image", rt.ImageVersion)
	return nil
}

func (d *Driver) buildPartitions(ctx context.Context, rt Runtime, workDir, stageDir, partsDir string, withGMS, withMetalVendor bool) error {
	instDir := filepath.Join(workDir, "inst-build")
	if err := os.MkdirAll(instDir, 0o700); err != nil {
		return err
	}
	if err := prepareBlankUserdata(instDir); err != nil {
		return fmt.Errorf("create builder userdata.img: %w", err)
	}
	dummy := mobile.Device{
		ID:      "gms-build",
		Name:    "gms-build",
		CPUs:    4,
		RAMMB:   4096,
		ScreenW: 780,
		ScreenH: 1688,
		Density: 320,
	}
	p, err := d.launchVMM(ctx, rt, dummy, instDir, vm.OfflineDialer(), 5*time.Minute, nil)
	if err != nil {
		return fmt.Errorf("boot cuttlefish for partition build: %w", err)
	}
	defer func() {
		p.skipAutoTrim = true
		sctx, cancel := context.WithTimeout(context.Background(), 20*time.Second)
		defer cancel()
		_ = d.shutdownProc(sctx, p)
	}()

	d.log.Info("partition build step: adb root")
	if err := adbRootAndWait(ctx, p.adb, p.exited); err != nil {
		return err
	}
	_, _ = p.adb.Shell(ctx, "rm -rf /data/local/tmp/avo-gapps && mkdir -p /data/local/tmp/avo-gapps")
	var parts []string
	if withGMS {
		d.log.Info("partition build step: pushing MindTheGapps")
		for _, part := range []string{"product", "system_ext"} {
			localPart := filepath.Join(stageDir, part)
			if !exists(localPart) {
				continue
			}
			if out, err := p.adb.Run(ctx, "push", localPart, "/data/local/tmp/avo-gapps/"); err != nil {
				return fmt.Errorf("push %s: %w (%s)", part, err, out)
			}
		}
		parts = append(parts, "product", "system_ext")
	}
	if withMetalVendor {
		d.log.Info("partition build step: pushing Mesa 25.0.7 gfxstream vulkan.ranchu.so")
		vkLocal := filepath.Join(workDir, "vulkan.ranchu.so")
		if err := extractVulkanRanchu(vkLocal); err != nil {
			return fmt.Errorf("extract vulkan.ranchu.so: %w", err)
		}
		if _, err := p.adb.Shell(ctx, "mkdir -p /data/local/tmp/avo-gapps/vendor/lib64/hw"); err != nil {
			return fmt.Errorf("mkdir vendor stage: %w", err)
		}
		if out, err := p.adb.Run(ctx, "push", vkLocal, "/data/local/tmp/avo-gapps/vendor/lib64/hw/vulkan.ranchu.so"); err != nil {
			return fmt.Errorf("push vulkan.ranchu.so: %w (%s)", err, out)
		}
		parts = append(parts, "vendor")
	}

	d.log.Info("partition build step: building ext4 partition images", "parts", parts)
	buildScript := fmt.Sprintf(`set -e
S=/data/local/tmp/avo-gapps
find "$S" -type d -exec chmod 0755 {} +
find "$S" -type f -exec chmod 0644 {} +
[ -f "$S/product/bin/ap-prop-seal" ] && chmod 0755 "$S/product/bin/ap-prop-seal"
chown -R 0:0 "$S"
for P in %s; do
  SRC_KB=$(du -sk "/$P" | awk '{print $1}')
  ADD_KB=0
  if [ -d "$S/$P" ]; then
    ADD_KB=$(du -sk "$S/$P" | awk '{print $1}')
  fi
  SIZE_MB=$(( (SRC_KB + ADD_KB) * 14 / 10240 + 128 ))
  IMG="/data/local/tmp/${P}_a.img"
  MNT="/data/local/tmp/mnt_${P}"
  rm -f "$IMG"
  mkdir -p "$MNT"
  truncate -s "${SIZE_MB}M" "$IMG"
  /system/bin/mke2fs -t ext4 -b 4096 -I 256 -L "$P" -O ^has_journal,extent,dir_index -m 0 -F "$IMG" >/dev/null
  mount -t ext4 -o loop,rw "$IMG" "$MNT"
  cp -a "/$P/." "$MNT/"
  if [ -d "$S/$P" ]; then
    cp -a "$S/$P/." "$MNT/"
  fi
  DEF_CTX="u:object_r:system_file:s0"
  if [ "$P" = "vendor" ]; then DEF_CTX="u:object_r:vendor_file:s0"; fi
  chcon -R -h "$DEF_CTX" "$MNT" || true
  (cd "/$P" && find . -exec stat -c '%%C %%n' {} +) | { grep -v "^${DEF_CTX} " || true; } | while read -r ctx rel; do
    if [ "$rel" = "." ]; then t="$MNT"; else t="$MNT/${rel#./}"; fi
    if [ -e "$t" ] || [ -L "$t" ]; then chcon -h "$ctx" "$t" || true; fi
  done
  if [ "$P" = "vendor" ] && [ -f "$MNT/lib64/hw/vulkan.ranchu.so" ]; then
    chcon -h u:object_r:same_process_hal_file:s0 "$MNT/lib64/hw/vulkan.ranchu.so" || true
  fi
  sync
  umount "$MNT"
  /system/bin/e2fsck -fy "$IMG" >/dev/null 2>&1 || true
  /system/bin/resize2fs -M "$IMG" >/dev/null
  /system/bin/e2fsck -fy "$IMG" >/dev/null 2>&1 || true
  chmod 0644 "$IMG"
done`, strings.Join(parts, " "))
	bctx, bcancel := context.WithTimeout(ctx, 5*time.Minute)
	defer bcancel()
	if out, err := p.adb.Shell(bctx, buildScript); err != nil {
		return fmt.Errorf("build partitions %v: %w (%s)", parts, err, out)
	}

	for _, part := range parts {
		name := part + "_a.img"
		if out, err := p.adb.Run(ctx, "pull", "/data/local/tmp/"+name, filepath.Join(partsDir, name)); err != nil {
			return fmt.Errorf("pull %s: %w (%s)", name, err, out)
		}
	}
	return nil
}

func adbRootAndWait(ctx context.Context, a adb.Client, exited <-chan struct{}) error {
	rctx, rcancel := context.WithTimeout(ctx, 15*time.Second)
	_, _ = a.Run(rctx, "root")
	rcancel()

	deadline := time.Now().Add(45 * time.Second)
	for time.Now().Before(deadline) {
		select {
		case <-ctx.Done():
			return ctx.Err()
		case <-exited:
			return errors.New("cuttlefish exited while restarting adbd as root")
		case <-time.After(800 * time.Millisecond):
		}
		c, cancel := context.WithTimeout(ctx, 3*time.Second)
		a.Connect(c)
		idOut, err := a.Shell(c, "id")
		cancel()
		if err == nil && strings.Contains(idOut, "uid=0") {
			return nil
		}
	}
	return errors.New("timed out waiting for adb root")
}

func extractMindTheGapps(zipPath, dstDir string) error {
	r, err := zip.OpenReader(zipPath)
	if err != nil {
		return err
	}
	defer r.Close()

	skipSubstrings := []string{
		"/Velvet/",
		"/VelvetTitan/",
		"/SetupWizard/",
		"/GoogleRestore/",
		"/GmsSetupWizardOverlay",
		"/AndroidAutoStub/",
		"/FamilyLinkParentalControls/",
		"/talkback/",
		"/SpeechServicesByGoogle/",
	}
	for _, f := range r.File {
		if f.FileInfo().IsDir() {
			continue
		}
		var rel string
		switch {
		case strings.HasPrefix(f.Name, "system/product/"):
			rel = strings.TrimPrefix(f.Name, "system/")
		case strings.HasPrefix(f.Name, "system/system_ext/"):
			rel = strings.TrimPrefix(f.Name, "system/")
		default:
			continue
		}
		skip := false
		for _, s := range skipSubstrings {
			if strings.Contains(rel, s) {
				skip = true
				break
			}
		}
		if skip {
			continue
		}
		target := filepath.Join(dstDir, filepath.FromSlash(rel))
		if !strings.HasPrefix(target, filepath.Clean(dstDir)+string(os.PathSeparator)) {
			continue
		}
		if err := os.MkdirAll(filepath.Dir(target), 0o755); err != nil {
			return err
		}
		rc, err := f.Open()
		if err != nil {
			return err
		}
		w, err := os.OpenFile(target, os.O_CREATE|os.O_TRUNC|os.O_WRONLY, 0o644)
		if err != nil {
			rc.Close()
			return err
		}
		_, err = io.Copy(w, rc)
		wErr := w.Close()
		rc.Close()
		if err != nil {
			return err
		}
		if wErr != nil {
			return wErr
		}
	}
	return nil
}

func stagePropSeal(stageDir string) error {
	binDir := filepath.Join(stageDir, "product", "bin")
	initDir := filepath.Join(stageDir, "product", "etc", "init")
	if err := os.MkdirAll(binDir, 0o755); err != nil {
		return err
	}
	if err := os.MkdirAll(initDir, 0o755); err != nil {
		return err
	}
	if err := extractPropSeal(filepath.Join(binDir, "ap-prop-seal")); err != nil {
		return err
	}
	return os.WriteFile(filepath.Join(initDir, "ap-prop-seal.rc"), []byte(propSealInitRC), 0o644)
}
