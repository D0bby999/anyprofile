// SPDX-License-Identifier: AGPL-3.0-or-later

//go:build darwin || windows

package avo

import (
	"context"
	"errors"
	"fmt"
	"io"
	"os"
	"os/exec"
	"path/filepath"
	"runtime"
	"strings"
	"sync"
	"time"
)

var (
	sharedDirFlagCache sync.Map // vmmPath -> bool
	hwCodecFlagCache   sync.Map // vmmPath -> bool
)

func vmmSupportsSharedDir(vmmPath string) bool {
	if v, ok := sharedDirFlagCache.Load(vmmPath); ok {
		return v.(bool)
	}
	ctx, cancel := context.WithTimeout(context.Background(), 3*time.Second)
	defer cancel()
	out, _ := exec.CommandContext(ctx, vmmPath).CombinedOutput()
	ok := strings.Contains(string(out), "--shared-dir")
	sharedDirFlagCache.Store(vmmPath, ok)
	return ok
}

func vmmSupportsHWCodec(vmmPath string) bool {
	if v, ok := hwCodecFlagCache.Load(vmmPath); ok {
		return v.(bool)
	}
	ctx, cancel := context.WithTimeout(context.Background(), 3*time.Second)
	defer cancel()
	out, _ := exec.CommandContext(ctx, vmmPath).CombinedOutput()
	ok := strings.Contains(string(out), "--hw-codec") || strings.Contains(string(out), "--codec")
	hwCodecFlagCache.Store(vmmPath, ok)
	return ok
}

func ensureSharedDir(profileDir, sharedDir string) (string, error) {
	if err := os.MkdirAll(profileDir, 0o700); err != nil {
		return "", err
	}
	if err := os.MkdirAll(sharedDir, 0o755); err != nil {
		return "", err
	}
	// Inside the 0700 profile dir, 0777 lets Android guest UIDs (media_rw/shell)
	// read and write over virtiofs where host UID differs from guest UID.
	if runtime.GOOS != "windows" {
		_ = os.Chmod(sharedDir, 0o777)
	}
	return sharedDir, nil
}

const mountSharedScript = `set -e
mkdir -p /mnt/vendor/anyshare /data/media/0/AnyShare
if ! grep -q ' /mnt/vendor/anyshare ' /proc/mounts; then
  mount -t virtiofs -o rw,nosuid,nodev avo_shared /mnt/vendor/anyshare
fi
if ! grep -q ' /data/media/0/AnyShare ' /proc/mounts; then
  mount --bind /mnt/vendor/anyshare /data/media/0/AnyShare
fi
test -d /sdcard/AnyShare`

func (d *Driver) mountSharedDir(ctx context.Context, devID string, p *proc) {
	c, cancel := context.WithTimeout(ctx, 8*time.Second)
	defer cancel()
	mounted := false
	if os.Getenv("ANYPROFILE_AVO_DISABLE_SHARED_DIR") != "1" {
		if _, err := p.adb.Shell(c, "su 0 sh -c '"+mountSharedScript+"'"); err == nil {
			mounted = true
		} else if _, err2 := p.adb.Shell(c, mountSharedScript); err2 == nil {
			mounted = true
		} else {
			d.log.Debug("avo virtiofs mount skipped; using adb push fallback", "device", devID, "err", err2)
		}
	}
	if !mounted {
		_, _ = p.adb.Shell(c, "mkdir -p /sdcard/AnyShare")
	}
	d.mu.Lock()
	p.sharedMounted = mounted
	d.mu.Unlock()
}

// PushSharedFile copies a host file into /sdcard/AnyShare using virtio-fs when
// mounted, or falls back to adb push on Windows / non-virtiofs guests, then
// notifies MediaProvider for media files.
func (d *Driver) PushSharedFile(ctx context.Context, devID, hostPath string) (string, error) {
	p := d.proc(devID)
	if p == nil {
		return "", errors.New("the device is not running")
	}
	base := filepath.Base(hostPath)
	if base == "" || base == "." || base == ".." || strings.ContainsAny(base, "/\\\x00") {
		return "", errors.New("invalid filename")
	}
	guestPath := "/sdcard/AnyShare/" + base

	d.mu.Lock()
	mounted, sharedDir := p.sharedMounted, p.sharedDir
	d.mu.Unlock()

	if mounted && sharedDir != "" {
		if err := copyFileAtomic(hostPath, filepath.Join(sharedDir, base)); err != nil {
			return "", err
		}
	} else {
		if _, err := p.adb.Run(ctx, "push", hostPath, guestPath); err != nil {
			return "", err
		}
	}

	if isMediaExt(filepath.Ext(base)) {
		q := shellSingleQuote(guestPath)
		qURI := shellSingleQuote("file://" + guestPath)
		scanCmd := fmt.Sprintf(
			"content call --uri content://media --method scan_file --arg %s >/dev/null 2>&1 || am broadcast -a android.intent.action.MEDIA_SCANNER_SCAN_FILE -d %s >/dev/null 2>&1 || true",
			q, qURI,
		)
		sc, cancel := context.WithTimeout(ctx, 5*time.Second)
		_, _ = p.adb.Shell(sc, scanCmd)
		cancel()
	}
	return guestPath, nil
}

func copyFileAtomic(src, dst string) error {
	in, err := os.Open(src)
	if err != nil {
		return err
	}
	defer in.Close()
	tmp, err := os.CreateTemp(filepath.Dir(dst), ".tmp-*")
	if err != nil {
		return err
	}
	tmpName := tmp.Name()
	if _, err := io.Copy(tmp, in); err != nil {
		tmp.Close()
		_ = os.Remove(tmpName)
		return err
	}
	if err := tmp.Close(); err != nil {
		_ = os.Remove(tmpName)
		return err
	}
	if runtime.GOOS != "windows" {
		_ = os.Chmod(tmpName, 0o644)
	}
	if err := os.Rename(tmpName, dst); err != nil {
		_ = os.Remove(tmpName)
		return err
	}
	return nil
}

func isMediaExt(ext string) bool {
	switch strings.ToLower(ext) {
	case ".jpg", ".jpeg", ".png", ".webp", ".gif", ".mp4", ".mov", ".mkv", ".m4v":
		return true
	}
	return false
}

func shellSingleQuote(s string) string {
	return "'" + strings.ReplaceAll(s, "'", `'\''`) + "'"
}

func (d *Driver) stopAuxServices(p *proc) {
	d.mu.Lock()
	clip := p.clip
	p.clip = nil
	route := p.gpsRoute
	p.gpsRoute = nil
	feeds := make([]*cameraFeeder, 0, len(p.camFeeds))
	for k, f := range p.camFeeds {
		feeds = append(feeds, f)
		delete(p.camFeeds, k)
	}
	d.mu.Unlock()
	if clip != nil {
		clip.Stop()
	}
	if route != nil {
		route.Stop()
	}
	for _, f := range feeds {
		f.Stop()
	}
}
