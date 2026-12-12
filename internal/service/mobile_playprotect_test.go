// SPDX-License-Identifier: AGPL-3.0-or-later

//go:build darwin

package service

import (
	"context"
	"encoding/base64"
	"errors"
	"os"
	"path/filepath"
	"testing"
	"time"

	"github.com/D0bby999/anyprofile/internal/mobile"
	"github.com/D0bby999/anyprofile/internal/mobile/adb"
)

type complianceDriver struct {
	*fakeMobile
	bin string
}

func (d *complianceDriver) ADB(mobile.Device) (adb.Client, bool) {
	return adb.Client{Bin: d.bin, Port: 1234}, true
}

func TestVerifyMobilePlayProtectNeedsFreshResult(t *testing.T) {
	ctx := context.Background()
	s, f := newMobileService(t, "active")
	dir := t.TempDir()
	bin := filepath.Join(dir, "adb")
	if err := os.WriteFile(bin, []byte(`#!/bin/sh
cd "${0%/*}" || exit 1
case "$*" in
  *base64*) cat current ;;
  *CHECKIN*) cp next current ;;
esac
`), 0700); err != nil {
		t.Fatal(err)
	}
	s.Mobile = mobile.NewManager(&complianceDriver{f, bin}, s.Store, s.Log, nil)
	d, err := s.CreateMobileDevice(ctx, MobileInput{Name: "QA"})
	if err != nil {
		t.Fatal(err)
	}
	if err := s.Mobile.Start(ctx, mobileDevice(d), mobile.StartOptions{}); err != nil {
		t.Fatal(err)
	}
	defer s.Mobile.Stop(ctx, mobileDevice(d))
	old := playProtectPollWait
	playProtectPollWait = 0
	defer func() { playProtectPollWait = old }()
	s.Clock = func() time.Time { return time.Unix(100, 0) }
	write := func(name string, issued, status byte) {
		pb := []byte{10, 16, 10, 14, 8, status, 18, 2, 8, issued, 26, 2, 8, 120, 34, 2, 8, 42}
		if err := os.WriteFile(filepath.Join(dir, name), []byte(base64.StdEncoding.EncodeToString(pb)), 0600); err != nil {
			t.Fatal(err)
		}
	}
	for _, tc := range []struct {
		issued, status byte
		want           string
	}{{90, 2, ""}, {95, 2, ""}, {101, 2, ""}, {100, 2, "certified"}, {100, 1, "uncertified"}} {
		if err := s.Store.SetMobilePlayProtect(d.ID, ""); err != nil {
			t.Fatal(err)
		}
		write("current", 90, 2)
		write("next", tc.issued, tc.status)
		got, err := s.VerifyMobilePlayProtect(ctx, d.ID)
		if tc.want == "" {
			if code(err) != "mobile_play_protect_pending" || got.Status == "certified" {
				t.Fatalf("accepted stale/future result %+v: %+v %v", tc, got, err)
			}
		} else if err != nil || got.Status != tc.want || got.IssuedAt != 100 || got.GSFID != "42" {
			t.Fatalf("fresh result %+v: %+v %v", tc, got, err)
		}
	}
	oldDelay := playProtectBootDelay
	playProtectBootDelay = 0
	defer func() { playProtectBootDelay = oldDelay }()
	write("current", 100, 2)
	s.syncMobilePlayProtectAfterBoot(d.ID)
	if err := os.Remove(filepath.Join(dir, "current")); err != nil {
		t.Fatal(err)
	}
	write("next", 100, 2)
	if _, err := s.VerifyMobilePlayProtect(ctx, d.ID); code(err) != "mobile_play_protect_pending" {
		t.Fatalf("accepted the same stored result after a failed live read: %v", err)
	}
	deadline, cancel := context.WithDeadline(ctx, time.Now().Add(-time.Second))
	defer cancel()
	if _, err := s.VerifyMobilePlayProtect(deadline, d.ID); !errors.Is(err, context.DeadlineExceeded) {
		t.Fatalf("deadline: %v", err)
	}
	write("current", 90, 2)
	calls := 0
	s.Clock = func() time.Time {
		calls++
		if calls == 3 {
			if err := s.Mobile.Stop(ctx, mobileDevice(d)); err != nil {
				t.Fatal(err)
			}
		}
		return time.Unix(100, 0)
	}
	if _, err := s.VerifyMobilePlayProtect(ctx, d.ID); !errors.Is(err, mobile.ErrNotRunning) {
		t.Fatalf("stopped during verify: %v", err)
	}
	if got, err := s.MobilePlayProtectInfo(ctx, d.ID); err != nil || got.IssuedAt != 90 {
		t.Fatalf("late read overwrote offline cache: issued=%d err=%v", got.IssuedAt, err)
	}
}
