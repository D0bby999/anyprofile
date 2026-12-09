// SPDX-License-Identifier: AGPL-3.0-or-later

//go:build darwin || windows

package avo

import (
	"context"
	"encoding/base64"
	"log/slog"
	"os"
	"path/filepath"
	"strings"
	"time"

	"github.com/D0bby999/anyprofile/internal/mobile/adb"
	"github.com/D0bby999/anyprofile/internal/mobile/vm"
)

const (
	playProtectAutoHealMarker   = ".play_protect_autoheal"
	playProtectAutoHealCooldown = 24 * time.Hour

	complianceStatusUncertified uint64 = 1
	complianceStatusCertified   uint64 = 2
)

// parseComplianceStatus extracts the Play Protect verdict from GMS's
// gmscompliance/shared/cache.pb (outer field 1 -> inner field 1 -> field 1 varint).
func parseComplianceStatus(raw []byte) (uint64, bool) {
	outer, ok := protoBytesField(raw, 1)
	if !ok {
		return 0, false
	}
	inner, ok := protoBytesField(outer, 1)
	if !ok {
		return 0, false
	}
	return protoVarintField(inner, 1)
}

func readVarint(b []byte) (uint64, int) {
	var v uint64
	for i := 0; i < len(b) && i < 10; i++ {
		c := b[i]
		v |= uint64(c&0x7f) << (7 * i)
		if c&0x80 == 0 {
			return v, i + 1
		}
	}
	return 0, 0
}

func skipProtoValue(b []byte, wt uint64) int {
	switch wt {
	case 0:
		_, n := readVarint(b)
		return n
	case 1:
		if len(b) < 8 {
			return 0
		}
		return 8
	case 2:
		ln, n := readVarint(b)
		if n == 0 || ln > uint64(len(b)-n) {
			return 0
		}
		return n + int(ln)
	case 5:
		if len(b) < 4 {
			return 0
		}
		return 4
	default:
		return 0
	}
}

func protoBytesField(b []byte, field uint64) ([]byte, bool) {
	for len(b) > 0 {
		tag, n := readVarint(b)
		if n == 0 {
			return nil, false
		}
		b = b[n:]
		fn, wt := tag>>3, tag&7
		if fn == field && wt == 2 {
			ln, m := readVarint(b)
			if m == 0 || ln > uint64(len(b)-m) {
				return nil, false
			}
			return b[m : m+int(ln)], true
		}
		skip := skipProtoValue(b, wt)
		if skip == 0 {
			return nil, false
		}
		b = b[skip:]
	}
	return nil, false
}

func protoVarintField(b []byte, field uint64) (uint64, bool) {
	for len(b) > 0 {
		tag, n := readVarint(b)
		if n == 0 {
			return 0, false
		}
		b = b[n:]
		fn, wt := tag>>3, tag&7
		if fn == field && wt == 0 {
			v, m := readVarint(b)
			if m == 0 {
				return 0, false
			}
			return v, true
		}
		skip := skipProtoValue(b, wt)
		if skip == 0 {
			return 0, false
		}
		b = b[skip:]
	}
	return 0, false
}

func autoHealPlayProtect(ctx context.Context, a adb.Client, instDir string, log *slog.Logger) bool {
	if instDir == "" {
		return false
	}
	c, cancel := context.WithTimeout(ctx, 10*time.Second)
	out, err := a.Shell(c, "su 0 cat /data/data/com.google.android.gms/files/gmscompliance/shared/cache.pb 2>/dev/null | base64")
	cancel()
	if err != nil {
		return false
	}
	cleaned := strings.NewReplacer("\r", "", "\n", "", " ", "").Replace(out)
	if cleaned == "" {
		return false
	}
	raw, err := base64.StdEncoding.DecodeString(cleaned)
	if err != nil {
		return false
	}
	status, ok := parseComplianceStatus(raw)
	if !ok || status != complianceStatusUncertified {
		return false
	}
	marker := filepath.Join(instDir, playProtectAutoHealMarker)
	if fi, err := os.Stat(marker); err == nil && time.Since(fi.ModTime()) < playProtectAutoHealCooldown {
		return false
	}
	_ = os.WriteFile(marker, []byte(time.Now().UTC().Format(time.RFC3339)+"\n"), 0o600)
	log.Warn("avo play protect cache.pb reported uncertified; running auto-heal", "inst", instDir)
	hctx, hcancel := context.WithTimeout(ctx, 30*time.Second)
	defer hcancel()
	if _, err := a.Shell(hctx, "su 0 sh -c '"+vm.PlayProtectClearScript+"'"); err != nil {
		if _, err2 := a.Shell(hctx, vm.PlayProtectClearScript); err2 != nil {
			log.Warn("avo play protect auto-heal failed", "err", err)
			return false
		}
	}
	waitFrameworkReady(hctx, a)
	return true
}

func waitFrameworkReady(ctx context.Context, a adb.Client) {
	for i := 0; i < 20; i++ {
		c, cancel := context.WithTimeout(ctx, 2*time.Second)
		out, err := a.Shell(c, "getprop init.svc.zygote")
		cancel()
		if err == nil && strings.TrimSpace(out) == "running" {
			c2, cancel2 := context.WithTimeout(ctx, 2*time.Second)
			out2, err2 := a.Shell(c2, "pm path com.android.vending")
			cancel2()
			if err2 == nil && strings.Contains(out2, "package:") {
				return
			}
		}
		select {
		case <-ctx.Done():
			return
		case <-time.After(500 * time.Millisecond):
		}
	}
}
