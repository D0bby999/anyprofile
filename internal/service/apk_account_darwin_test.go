// SPDX-License-Identifier: AGPL-3.0-or-later

package service

import (
	"context"
	"os"
	"path/filepath"
	"strings"
	"testing"

	"github.com/D0bby999/anyprofile/internal/mobile"
	"github.com/D0bby999/anyprofile/internal/store"
)

type accountDriver struct {
	*complianceDriver
	shown []mobile.Device
	locks []bool
}

func (d *accountDriver) Show(_ context.Context, dev mobile.Device) error {
	d.shown = append(d.shown, dev)
	return nil
}

func (d *accountDriver) SetDisplayOrientation(_ context.Context, _ mobile.Device, landscape bool) error {
	d.locks = append(d.locks, landscape)
	return nil
}

func TestAPKAccountReopensAppNotLauncher(t *testing.T) {
	ctx := context.Background()
	s, f := newMobileService(t, "active")
	dir := t.TempDir()
	bin := filepath.Join(dir, "adb")
	if err := os.WriteFile(bin, []byte(`#!/bin/sh
cd "${0%/*}" || exit 1
case "$*" in
 *"am start"*|*"monkey -p"*) echo "$*" >> launches; if test -f fail; then echo 'No activities found'; exit 1; fi; echo 'Status: ok' ;;
esac
`), 0700); err != nil {
		t.Fatal(err)
	}
	drv := &accountDriver{complianceDriver: &complianceDriver{f, bin}}
	s.Mobile = mobile.NewManager(drv, s.Store, s.Log, nil)
	const pkg = "com.example.game"
	if err := s.Store.UpsertMobileAPK(&store.MobileAPK{Package: pkg, Label: "Game", LaunchActivity: "com.example.game.Main", Orientation: "landscape"}); err != nil {
		t.Fatal(err)
	}
	no := false
	d, err := s.createMobileDevice(ctx, MobileInput{Name: "Game #1", Preset: "afk", WithGMS: &no}, pkg)
	if err != nil {
		t.Fatal(err)
	}
	if _, err = s.StartMobileDeviceHeadless(ctx, d.ID); err != nil {
		t.Fatal(err)
	}
	if !f.opts.Headless || len(drv.shown) != 0 {
		t.Fatal("headless start opened a window")
	}
	if _, err = s.StartMobileDevice(ctx, d.ID); err != nil {
		t.Fatal(err)
	}
	if len(drv.shown) != 1 || !drv.shown[0].AppMode || drv.shown[0].KeepRunning || drv.shown[0].Name != d.Name {
		t.Fatalf("wrong account window: %+v", drv.shown)
	}
	if f.startedDev.ScreenW != 540 || f.startedDev.ScreenH != 1170 || f.startedDev.RAMMB != 2048 || f.startedDev.CPUs != 2 {
		t.Fatalf("legacy account not using lightweight profile: %+v", f.startedDev)
	}
	if err = s.StopMobileDevice(ctx, d.ID); err != nil {
		t.Fatal(err)
	}
	if _, err = s.StartMobileDevice(ctx, d.ID); err != nil {
		t.Fatal(err)
	}
	if len(drv.locks) != 3 || !drv.locks[0] || !drv.locks[1] || !drv.locks[2] {
		t.Fatalf("expected saved landscape lock on every launch, got %v", drv.locks)
	}
	log, err := os.ReadFile(filepath.Join(dir, "launches"))
	if err != nil || strings.Count(string(log), "am start") != 3 || !f.opts.Headless || len(drv.shown) != 2 {
		t.Fatalf("expected app launch on every open before showing a window: %s, %v", log, err)
	}
	if err = s.StopMobileDevice(ctx, d.ID); err != nil {
		t.Fatal(err)
	}
	if err = os.WriteFile(filepath.Join(dir, "fail"), nil, 0600); err != nil {
		t.Fatal(err)
	}
	if _, err = s.StartMobileDevice(ctx, d.ID); err == nil || s.mobileRunning(d.ID) || len(drv.shown) != 2 {
		t.Fatal("failed launch leaked a VM or showed Home")
	}
}
