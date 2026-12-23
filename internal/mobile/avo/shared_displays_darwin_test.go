// SPDX-License-Identifier: AGPL-3.0-or-later

package avo

import (
	"context"
	"encoding/base64"
	"fmt"
	"os"
	"path/filepath"
	"regexp"
	"slices"
	"strconv"
	"strings"
	"testing"
	"time"

	"github.com/D0bby999/anyprofile/internal/mobile/adb"
)

var sharedLabA, sharedLabB, sharedLabC string

var displayHeader = regexp.MustCompile(`(?m)^\s*Display: mDisplayId=([0-9]+)\b`)

func labDisplays(dump string) []int {
	var ids []int
	for _, match := range displayHeader.FindAllStringSubmatch(dump, -1) {
		id, err := strconv.Atoi(match[1])
		if err == nil && !slices.Contains(ids, id) {
			ids = append(ids, id)
		}
	}
	slices.Sort(ids)
	return ids
}

type labFrame struct {
	uid, display, frames, taps, x, y int
	matched                          bool
}

func latestLabFrames(raw string) map[string]labFrame {
	return labFramesBy(raw, func(name string, _ labFrame) string { return name })
}

func labFramesBy(raw string, key func(string, labFrame) string) map[string]labFrame {
	frames := make(map[string]labFrame)
	for _, line := range strings.Split(raw, "\n") {
		var name string
		var f labFrame
		n, err := fmt.Sscan(line, &name, &f.uid, &f.display, &f.frames, &f.taps, &f.x, &f.y, &f.matched)
		if err == nil && n == 8 && (name == "A" || name == "B" || name == "C") {
			frames[key(name, f)] = f
		}
	}
	return frames
}

func labUserKey(name string, frame labFrame) string {
	return name + ":" + strconv.Itoa(frame.uid/100000)
}

func TestSharedLabSamples(t *testing.T) {
	users := labFramesBy("A 10101 2 5 0 0 0 true\nA 1010101 12 8 0 0 0 true", labUserKey)
	if users["A:0"].display != 2 || users["A:10"].display != 12 {
		t.Fatal("same APK telemetry mixed across users", users)
	}
	ids := labDisplays(" Display: mDisplayId=12 (overlay)\n Display: mDisplayId=0 \n  mDisplayId=9\n Display: mDisplayId=2 ")
	if !slices.Equal(ids, []int{0, 2, 12}) {
		t.Fatal(ids)
	}
	frames := latestLabFrames("A 10101 2 5 0 0 0 true\nB 10102 12 10 1 310 540 false\nA 10101 2 15 1 220 420 true\nA invalid")
	if len(frames) != 2 || frames["A"] != (labFrame{10101, 2, 15, 1, 220, 420, true}) || frames["B"].matched {
		t.Fatal(frames)
	}
}

func installSharedFixtures(t *testing.T, client adb.Client, dir string) {
	ctx, cancel := context.WithTimeout(t.Context(), 60*time.Second)
	defer cancel()
	for label, encoded := range map[string]string{"a": sharedLabA, "b": sharedLabB, "c": sharedLabC} {
		apk, err := base64.StdEncoding.DecodeString(encoded)
		if err != nil || len(apk) == 0 {
			t.Fatal("missing signed test fixtures")
		}
		path := filepath.Join(dir, label+".apk")
		if err := os.WriteFile(path, apk, 0600); err != nil {
			t.Fatal(err)
		}
		out, err := client.Run(ctx, "install", "--user", "0", path)
		if err != nil || !strings.Contains(out, "Success") {
			t.Fatalf("fixture %s install failed", label)
		}
	}
	if out, err := client.Shell(ctx, "am get-current-user; settings get global overlay_display_devices"); err != nil || strings.Join(strings.Fields(out), " ") != "0 null" {
		t.Fatal("expected fresh user 0 and no existing overlays")
	}
	if _, err := client.Shell(ctx, "input keyevent KEYCODE_WAKEUP; wm dismiss-keyguard"); err != nil {
		t.Fatal("failed to wake the QA guest")
	}
}

func probeSharedDisplays(t *testing.T, client adb.Client) {
	ctx, cancel := context.WithTimeout(t.Context(), 90*time.Second)
	defer cancel()
	shell := func(command string) string {
		t.Helper()
		out, err := client.Shell(ctx, command)
		if err != nil {
			t.Fatalf("display probe command failed: %s", command)
		}
		return strings.TrimSpace(out)
	}
	before := labDisplays(shell("dumpsys window displays"))
	if !slices.Equal(before, []int{0}) {
		t.Fatalf("unexpected initial display IDs: %v", before)
	}
	shell("settings put global overlay_display_devices '540x1170/220,own_content_only;540x1170/220,own_content_only'")
	defer func() {
		cleanup, stop := context.WithTimeout(context.Background(), 5*time.Second)
		defer stop()
		if _, err := client.Shell(cleanup, "settings delete global overlay_display_devices"); err != nil {
			t.Error("overlay cleanup failed")
		}
	}()
	var ids []int
	for i := 0; i < 20; i++ {
		time.Sleep(300 * time.Millisecond)
		ids = labDisplays(shell("dumpsys window displays"))
		if len(ids) >= 3 {
			break
		}
	}
	if len(ids) != 3 || ids[0] != 0 {
		t.Fatalf("expected two new secondary displays, got %v", ids)
	}
	t.Logf("lab displays: %v", ids)
	logLabDisplayState(t, ctx, client)
	t.Run("Mixed", func(t *testing.T) {
		for i, label := range []string{"a", "b"} {
			cmd := fmt.Sprintf("am start -W --user 0 --display %d -n dev.anyprofile.sharedlab.%s/dev.anyprofile.sharedlab.Main", ids[i+1], label)
			out, err := client.Shell(ctx, cmd)
			if err != nil || !strings.Contains(out, "Status: ok") {
				t.Fatalf("fixture %s launch rejected on display %d", label, ids[i+1])
			}
		}
		sample := func() map[string]labFrame {
			out, err := client.Shell(ctx, "logcat -d -v raw -s SharedQA:I")
			if err != nil {
				t.Fatal("fixture telemetry unavailable")
			}
			return latestLabFrames(out)
		}
		time.Sleep(2 * time.Second)
		start := sample()
		t.Logf("lab start: %v", start)
		if start["A"].display != ids[1] || start["B"].display != ids[2] || start["A"].uid == start["B"].uid {
			t.Fatal("refusing input without two distinct app/display bindings")
		}
		for i, point := range []string{"180 430", "320 660"} {
			if _, err := client.Shell(ctx, fmt.Sprintf("input -d %d tap %s", ids[i+1], point)); err != nil {
				t.Fatalf("input rejected for display %d", ids[i+1])
			}
		}
		time.Sleep(3 * time.Second)
		end := sample()
		t.Logf("lab end: %v", end)
		for label, point := range map[string][2]int{"A": {180, 430}, "B": {320, 660}} {
			a, b := start[label], end[label]
			if !a.matched || !b.matched || a.uid != b.uid || a.display != b.display || b.frames <= a.frames || a.taps != 0 || b.taps != 1 || b.x != point[0] || b.y != point[1] {
				t.Errorf("fixture %s frame, pixel or input mismatch", label)
			}
		}
	})
	t.Run("SecondaryUser", func(t *testing.T) {
		out, err := client.Shell(ctx, "pm create-user SharedQA")
		match := regexp.MustCompile(`^Success: created user id ([1-9][0-9]*)$`).FindStringSubmatch(strings.TrimSpace(out))
		if err != nil || match == nil {
			t.Fatal("secondary QA user not created")
		}
		id := match[1]
		if _, err := client.Shell(ctx, "cmd package install-existing --user "+id+" dev.anyprofile.sharedlab.a"); err != nil {
			t.Fatal("secondary fixture install rejected")
		}
		if _, err := client.Shell(ctx, "am force-stop --user 0 dev.anyprofile.sharedlab.b"); err != nil {
			t.Fatal("fixture B stop failed")
		}
		startCtx, stop := context.WithTimeout(ctx, 15*time.Second)
		defer stop()
		out, startErr := client.Shell(startCtx, fmt.Sprintf("am start-user -w --display %d %s", ids[2], id))
		visible, err := client.Shell(ctx, fmt.Sprintf("cmd user is-user-visible --display %d %s", ids[2], id))
		visible = strings.TrimSpace(visible)
		if err != nil || (visible != "true" && visible != "false") {
			t.Fatal("secondary visibility query failed")
		}
		t.Logf("lab secondary user: startError=%t timeout=%t unsupported=%t visible=%s", startErr != nil, startCtx.Err() != nil, strings.Contains(strings.ToLower(out), "not support"), visible)
		if startErr != nil || visible != "true" {
			t.Fatal("secondary user not visible on assigned display")
		}
		const pkg = "dev.anyprofile.sharedlab.a"
		for i, user := range []string{"0", id} {
			cmd := fmt.Sprintf("am start -W --user %s --display %d -n %s/dev.anyprofile.sharedlab.Main", user, ids[i+1], pkg)
			if out, err := client.Shell(ctx, cmd); err != nil || !strings.Contains(out, "Status: ok") {
				t.Fatalf("fixture A did not start on display %d", ids[i+1])
			}
		}
		sample := func() map[string]labFrame {
			t.Helper()
			time.Sleep(2 * time.Second)
			out, err := client.Shell(ctx, "logcat -d -v raw -s SharedQA:I")
			if err != nil {
				t.Fatal("user telemetry unavailable")
			}
			return labFramesBy(out, labUserKey)
		}
		before := sample()
		a, b := before["A:0"], before["A:"+id]
		if !a.matched || !b.matched || a.display != ids[1] || b.display != ids[2] || a.uid%100000 != b.uid%100000 {
			t.Fatal("refusing input without distinct user bindings for the same APK")
		}
		if _, err := client.Shell(ctx, fmt.Sprintf("input -d %d tap 320 660", ids[2])); err != nil {
			t.Fatal("secondary user input failed")
		}
		after := sample()
		first, second := after["A:0"], after["A:"+id]
		if first.frames <= a.frames || second.frames <= b.frames || !first.matched || !second.matched || first.display != a.display || second.display != b.display || first.taps != a.taps || second.taps != b.taps+1 || second.x != 320 || second.y != 660 {
			t.Fatal("same-package frame or input isolation failed")
		}
		if _, err := client.Shell(ctx, "am force-stop --user "+id+" "+pkg); err != nil {
			t.Fatal("secondary fixture stop failed")
		}
		if remaining := sample()["A:0"]; remaining.frames <= first.frames || remaining.uid != first.uid || remaining.display != first.display || !remaining.matched {
			t.Fatal("stopping the secondary app interrupted the primary user")
		}
	})
}
