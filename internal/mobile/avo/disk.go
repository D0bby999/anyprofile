// SPDX-License-Identifier: AGPL-3.0-or-later

//go:build darwin || windows

package avo

import (
	"context"
	"crypto/rand"
	"encoding/hex"
	"errors"
	"fmt"
	"io"
	"log/slog"
	"os"
	"path/filepath"
	"strings"
	"time"

	"github.com/D0bby999/anyprofile/internal/mobile"
	"github.com/D0bby999/anyprofile/internal/mobile/adb"
	"github.com/D0bby999/anyprofile/internal/mobile/vm"
)

const (
	cloneReinitMarker       = ".clone_reinit"
	playProtectReinitMarker = ".play_protect_reinit"
	playProtectStampMarker  = ".play_protect_v2"
)

// CloneDevice creates a near-instant APFS copy-on-write clone of a stopped
// Golden Master device's disks and marks the clone so its first boot generates
// a fresh Android ID / SSAID (and optionally clears Google Services IDs) while
// preserving all installed apps.
func (d *Driver) CloneDevice(ctx context.Context, src, dst mobile.Device, resetGoogleIDs bool) (string, string, error) {
	if d.proc(src.ID) != nil {
		return "", "", errors.New("stop the source device before cloning")
	}
	rt, err := Locate(d.avoRoot)
	if err != nil {
		return "", "", err
	}
	srcInst := d.instDir(src)
	if !exists(filepath.Join(srcInst, "userdata.img")) {
		return "", "", errors.New("source device disks are not initialized yet")
	}
	dstInst := d.instDir(dst)
	if err := os.MkdirAll(dstInst, 0o700); err != nil {
		return "", "", err
	}
	for _, f := range instanceDisks {
		sPath := filepath.Join(srcInst, f)
		if !exists(sPath) {
			_ = os.RemoveAll(d.dir(dst))
			return "", "", fmt.Errorf("source device is missing disk %s", f)
		}
		if err := vm.CloneOrCopy(sPath, filepath.Join(dstInst, f)); err != nil {
			_ = os.RemoveAll(d.dir(dst))
			return "", "", err
		}
	}
	for _, marker := range instanceMarkers {
		if b, err := os.ReadFile(filepath.Join(srcInst, marker)); err == nil {
			_ = os.WriteFile(filepath.Join(dstInst, marker), b, 0o600)
		}
	}
	mode := "ids\n"
	if resetGoogleIDs {
		mode = "full\n"
	}
	if err := os.WriteFile(filepath.Join(dstInst, cloneReinitMarker), []byte(mode), 0o600); err != nil {
		_ = os.RemoveAll(d.dir(dst))
		return "", "", err
	}
	_ = ctx
	return dst.ID, "cuttlefish-" + rt.ImageVersion, nil
}

// applyCloneReinit runs once on a cloned device's first boot so it never shares
// the Golden Master's Android ID, app-scoped SSAIDs, or Google Play IDs.
// Optional extra lines in .clone_reinit:
//   - "clear_pkg:<pkg>" wipes <pkg>'s account session while preserving installed APK & OBB.
//   - "launch_pkg:<pkg>" opens <pkg> automatically after reinit finishes.
func applyCloneReinit(ctx context.Context, a adb.Client, instDir string, log *slog.Logger) {
	if instDir == "" {
		return
	}
	marker := filepath.Join(instDir, cloneReinitMarker)
	b, err := os.ReadFile(marker)
	if err != nil {
		return
	}
	mode := "ids"
	var clearPkg, launchPkg string
	for i, line := range strings.Split(strings.TrimSpace(string(b)), "\n") {
		line = strings.TrimSpace(line)
		if line == "" {
			continue
		}
		if i == 0 && !strings.Contains(line, ":") {
			mode = line
			continue
		}
		if p, ok := strings.CutPrefix(line, "clear_pkg:"); ok && mobile.ValidPackage(strings.TrimSpace(p)) {
			clearPkg = strings.TrimSpace(p)
		} else if p, ok := strings.CutPrefix(line, "launch_pkg:"); ok && mobile.ValidPackage(strings.TrimSpace(p)) {
			launchPkg = strings.TrimSpace(p)
		}
	}
	var rnd [8]byte
	if _, err := rand.Read(rnd[:]); err != nil {
		return
	}
	newAndroidID := hex.EncodeToString(rnd[:])
	script := fmt.Sprintf(
		"settings put secure android_id %s; rm -f /data/system/users/0/settings_ssaid.xml",
		newAndroidID,
	)
	if mode == "full" {
		script += "; rm -rf /data/misc_ce/0/checkin/checkin_id_token /data/data/com.google.android.gms/files/gmscompliance >/dev/null 2>&1 || true; pm clear com.google.android.gsf >/dev/null 2>&1 || true; pm clear com.google.android.gms >/dev/null 2>&1 || true; pm clear com.android.vending >/dev/null 2>&1 || true"
	}
	if clearPkg != "" {
		script += "; pm clear " + clearPkg + " >/dev/null 2>&1 || true"
	}
	c, cancel := context.WithTimeout(ctx, 25*time.Second)
	defer cancel()
	if _, err := a.Shell(c, "su 0 sh -c '"+script+"'"); err != nil {
		if _, err2 := a.Shell(c, script); err2 != nil {
			log.Warn("avo clone reinit", "err", err)
			return
		}
	}
	_ = os.Remove(marker)
	if launchPkg != "" {
		lctx, lcancel := context.WithTimeout(context.Background(), 15*time.Second)
		_, _ = a.Shell(lctx, "monkey -p "+launchPkg+" -c android.intent.category.LAUNCHER 1 >/dev/null 2>&1 || true")
		lcancel()
	}
}

// needsPlayProtectReinit reports whether an existing GMS device's cached
// gmscompliance / Checkin state must be cleared on next boot:
//   - brand-new devices (no identity.prop yet) are stamped immediately and skipped;
//   - existing devices whose ro.build.fingerprint changed, whose identity.prop
//     lacked the release-keys dlkm tags, or that have not yet been stamped by
//     playProtectStampMarker (covering devices that already booted on v1.2.7/v1.3.0
//     with stale pre-v1.2.7 gmscompliance cache) trigger a one-time reinit.
func needsPlayProtectReinit(instDir, propFile string, spec LaunchSpec) bool {
	prevFP := readIdentityProp(propFile, "ro.build.fingerprint")
	if prevFP == "" {
		_ = os.WriteFile(filepath.Join(instDir, playProtectStampMarker), []byte("1\n"), 0o600)
		return false
	}
	if !exists(filepath.Join(instDir, playProtectStampMarker)) {
		return true
	}
	if spec.Fingerprint != "" && prevFP != spec.Fingerprint {
		return true
	}
	prevDLKM := readIdentityProp(propFile, "ro.vendor_dlkm.build.tags")
	return prevDLKM != "release-keys" && strings.Contains(spec.PropertiesText, "ro.vendor_dlkm.build.tags=release-keys")
}

// applyPlayProtectReinit runs once after an existing GMS device switches to a
// new build fingerprint so stale cached "uncertified" compliance state and the
// previous Checkin ID token are cleared before Play Store opens.
func applyPlayProtectReinit(ctx context.Context, a adb.Client, instDir string, log *slog.Logger) {
	if instDir == "" {
		return
	}
	marker := filepath.Join(instDir, playProtectReinitMarker)
	if !exists(marker) {
		return
	}
	c, cancel := context.WithTimeout(ctx, 25*time.Second)
	defer cancel()
	if _, err := a.Shell(c, "su 0 sh -c '"+vm.PlayProtectClearScript+"'"); err != nil {
		if _, err2 := a.Shell(c, vm.PlayProtectClearScript); err2 != nil {
			log.Warn("avo play protect reinit", "err", err)
			return
		}
	}
	_ = os.Remove(marker)
	_ = os.WriteFile(filepath.Join(instDir, playProtectStampMarker), []byte("1\n"), 0o600)
}

// instDiskBytes returns the APFS allocated bytes (st_blocks * 512) used by
// regular files directly inside instDir, not their logical sparse size.
func instDiskBytes(instDir string) int64 {
	entries, err := os.ReadDir(instDir)
	if err != nil {
		return 0
	}
	var total int64
	for _, e := range entries {
		if e.IsDir() {
			continue
		}
		total += filePhysicalBytes(filepath.Join(instDir, e.Name()))
	}
	return total
}

// PhysicalDiskBytes returns the actual APFS allocated bytes (st_blocks * 512)
// used by the device's instance disks, not their logical sparse size.
func (d *Driver) PhysicalDiskBytes(dev mobile.Device) int64 {
	return instDiskBytes(d.instDir(dev))
}

// trimRunningDevice clears Android app/temp caches and forces f2fs to emit
// VirtIO-blk DISCARD requests (punched as APFS holes by anyprofile-vmm),
// waiting until f2fs drains its pending_discard queue (bounded by maxWaitSecs).
func trimRunningDevice(ctx context.Context, a adb.Client, maxWaitSecs int) {
	if maxWaitSecs < 2 {
		maxWaitSecs = 2
	}
	cmd := fmt.Sprintf(
		"pm trim-caches 999G >/dev/null 2>&1 || true; "+
			"rm -rf /data/local/tmp/*.apk /data/tombstones/* /data/anr/* /sdcard/Android/data/*/cache/* /data/media/0/Android/data/*/cache/* 2>/dev/null || true; "+
			"find /sdcard/DCIM/AnyProfile /data/media/0/DCIM/AnyProfile -type f -mtime +1 -delete 2>/dev/null || true; "+
			"sync; "+
			"for d in /sys/fs/f2fs/dm-*; do "+
			"  [ -d \"$d\" ] || continue; "+
			"  echo 0 > \"$d/discard_io_aware\" 2>/dev/null || true; "+
			"  echo 0 > \"$d/discard_idle_interval\" 2>/dev/null || true; "+
			"  echo 1 > \"$d/min_discard_issue_time\" 2>/dev/null || true; "+
			"done; "+
			"(sm fstrim || fstrim /data) >/dev/null 2>&1 || true; sync; "+
			"i=0; while [ $i -lt %d ]; do "+
			"  p=0; for f in /sys/fs/f2fs/dm-*/pending_discard; do [ -f \"$f\" ] && v=$(cat \"$f\" 2>/dev/null) && p=$((p + ${v:-0})); done; "+
			"  [ $i -ge 2 ] && [ $p -eq 0 ] && break; "+
			"  sleep 1; i=$((i + 1)); "+
			"done; "+
			"for d in /sys/fs/f2fs/dm-*; do "+
			"  [ -d \"$d\" ] || continue; "+
			"  echo 1 > \"$d/discard_io_aware\" 2>/dev/null || true; "+
			"  echo 5 > \"$d/discard_idle_interval\" 2>/dev/null || true; "+
			"  echo 50 > \"$d/min_discard_issue_time\" 2>/dev/null || true; "+
			"done",
		maxWaitSecs,
	)
	if _, err := a.Shell(ctx, "su 0 sh -c '"+cmd+"'"); err != nil {
		_, _ = a.Shell(ctx, cmd)
	}
}

// CompactDisk reclaims wasted cache and sparse disk blocks without losing apps
// or logins. On a running device it trims app caches and invokes Android fstrim;
// on a stopped device it performs a quick offline headless boot to run fstrim
// (needed because dm-default-key encrypted userdata never zeroes freed blocks)
// and falls back to offline zero-hole punching if the runtime is unavailable.
func (d *Driver) CompactDisk(ctx context.Context, dev mobile.Device) (beforeBytes, afterBytes int64, err error) {
	inst := d.instDir(dev)
	beforeBytes = instDiskBytes(inst)
	if p := d.proc(dev.ID); p != nil {
		c, cancel := context.WithTimeout(ctx, 90*time.Second)
		defer cancel()
		trimRunningDevice(c, p.adb, 25)
		p.startedAt = time.Now()
		p.startDiskBytes = instDiskBytes(inst)
	} else {
		ud := filepath.Join(inst, "userdata.img")
		if exists(ud) {
			if err := d.headlessCompact(ctx, dev, inst); err != nil {
				d.log.Warn("avo headless compact fallback to punchZeroHoles", "device", dev.ID, "err", err)
				if perr := punchZeroHoles(ud); perr != nil {
					return beforeBytes, beforeBytes, perr
				}
			}
		}
	}
	afterBytes = instDiskBytes(inst)
	return beforeBytes, afterBytes, nil
}

// headlessCompact briefly boots a stopped device offline without a GUI window,
// runs trimRunningDevice so f2fs discards freed encrypted blocks via VirtIO-blk
// DISCARD -> APFS F_PUNCHHOLE, and shuts it down cleanly.
func (d *Driver) headlessCompact(ctx context.Context, dev mobile.Device, inst string) error {
	rt, err := Locate(d.avoRoot)
	if err != nil {
		return err
	}
	compactDev := dev
	compactDev.CPUs = 2
	compactDev.RAMMB = 2048
	compactDev.Preset = "automation"
	p, err := d.launchVMM(ctx, rt, compactDev, inst, vm.OfflineDialer(), 90*time.Second, nil)
	if err != nil {
		return err
	}
	p.skipAutoTrim = true
	tctx, tcancel := context.WithTimeout(ctx, 60*time.Second)
	trimRunningDevice(tctx, p.adb, 25)
	tcancel()
	sctx, scancel := context.WithTimeout(context.Background(), 20*time.Second)
	defer scancel()
	return d.shutdownProc(sctx, p)
}

// punchZeroHoles scans path in 1 MiB chunks and asks APFS (F_PUNCHHOLE) to
// deallocate runs of pure zero bytes without changing logical file contents.
func punchZeroHoles(path string) error {
	f, err := os.OpenFile(path, os.O_RDWR, 0)
	if err != nil {
		return err
	}
	defer f.Close()

	st, err := f.Stat()
	if err != nil {
		return err
	}
	size := st.Size()
	if size == 0 {
		return nil
	}
	const chunkSize int64 = 1 << 20 // 1 MiB alignment matches APFS extents well
	buf := make([]byte, chunkSize)
	var holeStart int64 = -1

	flushHole := func(end int64) {
		if holeStart < 0 || end <= holeStart {
			return
		}
		punchFileHole(f, holeStart, end-holeStart)
		holeStart = -1
	}

	var off int64
	for off < size {
		n, rerr := f.ReadAt(buf, off)
		if n > 0 && int64(n) == chunkSize && isAllZero(buf[:n]) {
			if holeStart < 0 {
				holeStart = off
			}
		} else {
			flushHole(off)
		}
		off += int64(n)
		if rerr == io.EOF {
			break
		}
		if rerr != nil {
			return rerr
		}
	}
	flushHole(off)
	return nil
}

func isAllZero(b []byte) bool {
	for _, v := range b {
		if v != 0 {
			return false
		}
	}
	return true
}
