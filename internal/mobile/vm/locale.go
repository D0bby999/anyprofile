// SPDX-License-Identifier: AGPL-3.0-or-later

//go:build darwin || windows

package vm

import (
	"context"
	"fmt"
	"strconv"
	"strings"
	"time"

	"github.com/D0bby999/anyprofile/internal/mobile"
	"github.com/D0bby999/anyprofile/internal/mobile/adb"
)

const browserPkg = "org.lineageos.jelly"

func localeScript(tz, locale string, pkgs []string) (string, error) {
	var cmds []string
	if tz != "" {
		if !mobile.ValidTimezone(tz) {
			return "", fmt.Errorf("bad timezone %q", tz)
		}
		cmds = append(cmds, "cmd time_zone_detector set_auto_detection_enabled false", "cmd alarm set-timezone "+tz)
	}
	if locale != "" {
		if !mobile.ValidLocale(locale) {
			return "", fmt.Errorf("bad locale %q", locale)
		}
		var appCmds []string
		for _, p := range pkgs {
			if mobile.ValidPackage(p) {
				appCmds = append(appCmds, "cmd locale set-app-locales "+p+" --locales "+locale)
			}
		}
		if len(appCmds) > 0 {
			// Per-app `cmd locale` service exists from Android 13 (API 33) onward.
			cmds = append(cmds, `if [ "$(getprop ro.build.version.sdk 0)" -ge 33 ] 2>/dev/null; then `+strings.Join(appCmds, "; ")+"; fi")
		}
	}
	return strings.Join(cmds, "; "), nil
}

func thirdPartyPackages(ctx context.Context, a adb.Client) ([]string, error) {
	out, err := a.Shell(ctx, "pm list packages -3")
	if err != nil {
		return nil, err
	}
	var pkgs []string
	for _, l := range strings.Split(out, "\n") {
		if p, ok := strings.CutPrefix(strings.TrimSpace(l), "package:"); ok {
			pkgs = append(pkgs, p)
		}
	}
	return pkgs, nil
}

func setClock(ctx context.Context, a adb.Client, now time.Time) error {
	ctx, cancel := context.WithTimeout(ctx, 15*time.Second)
	defer cancel()
	_, err := a.Shell(ctx, "settings put global auto_time 0; cmd alarm set-time "+strconv.FormatInt(now.UnixMilli(), 10))
	return err
}

func applyLocale(ctx context.Context, a adb.Client, tz, locale string) error {
	if tz == "" && locale == "" {
		return nil
	}
	ctx, cancel := context.WithTimeout(ctx, 30*time.Second)
	defer cancel()
	var pkgs []string
	if locale != "" {
		var err error
		pkgs, err = thirdPartyPackages(ctx, a)
		if err != nil {
			return err
		}
		pkgs = append(pkgs, browserPkg)
	}
	line, err := localeScript(tz, locale, pkgs)
	if err != nil || line == "" {
		return err
	}
	_, err = a.Shell(ctx, line)
	return err
}
