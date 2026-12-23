// SPDX-License-Identifier: AGPL-3.0-or-later

package avo

import (
	"bufio"
	"bytes"
	"context"
	"fmt"
	"image/jpeg"
	"math"
	"net"
	"path/filepath"
	"slices"
	"strings"
	"testing"
	"time"
)

func TestSharedLabScanoutHeader(t *testing.T) {
	path := filepath.Join(t.TempDir(), "ctrl")
	ln, err := net.Listen("unix", path)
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
			c.SetDeadline(time.Now().Add(time.Second))
			if line, _ := bufio.NewReader(c).ReadString('\n'); line == "subscribe\n" {
				fmt.Fprint(c, "frames 0 1 540 1170 2160 1 shm:/first\n"+strings.Repeat("frame 0 1\n", 8)+"frames 2 1 720 1280 2880 1 shm:/third\nframe 1 4\nframes 2 2 720 1280 2880 1 shm:/new\nframe 2 7\nframes 3 1 720 1280 2880 1 shm:/old\n")
			}
			c.Close()
		}
	}()
	h, err := waitSHMHeader(t.Context(), path, 2, true)
	if err != nil || h.name != "/new" || h.seq != 7 {
		t.Fatalf("expected fresh frame on new layout: %v %v", h, err)
	}
	if _, err := waitSHMHeader(t.Context(), path, 3, true); err == nil {
		t.Fatal("accepted layout without a fresh frame")
	}
	for id, name := range map[int]string{0: "/first", 1: "", 2: "/third"} {
		h, err := readSHMHeader(t.Context(), path, id)
		if (err != nil) != (name == "") || h.name != name {
			t.Fatalf("scanout %d: %v %v", id, h, err)
		}
	}
}

func probeSharedScanouts(t *testing.T, p *proc, extended bool) {
	ctx, cancel := context.WithTimeout(t.Context(), 80*time.Second)
	defer cancel()
	shell := func(line string) string {
		t.Helper()
		out, err := p.adb.Shell(ctx, line)
		if err != nil {
			t.Fatalf("scanout command failed: %s", line)
		}
		return out
	}
	control := func(line string) {
		t.Helper()
		if _, err := sendControl(ctx, p.ctrlSock, line); err != nil {
			t.Fatalf("scanout control rejected: %s", line)
		}
	}
	waitDisplays := func(n int) []int {
		t.Helper()
		var ids []int
		for i := 0; i < 20; i++ {
			ids = labDisplays(shell("dumpsys window displays"))
			if len(ids) == n && ids[0] == 0 {
				return ids
			}
			time.Sleep(300 * time.Millisecond)
		}
		t.Fatalf("scanout expected %d displays; got %v", n, ids)
		return nil
	}
	for _, label := range []string{"a", "b", "c"} {
		shell("am force-stop --user 0 dev.anyprofile.sharedlab." + label)
	}
	if strings.TrimSpace(shell("am get-current-user")) != "0" {
		t.Fatal("scanout unexpected foreground user")
	}
	ids := waitDisplays(1)
	for i := 1; i <= 2; i++ {
		control(fmt.Sprintf("display %d 540 1170 60", i))
		next := waitDisplays(i + 1)
		if !slices.Equal(next[:i], ids) {
			t.Fatal("scanout display mapping changed")
		}
		ids = next
		enabled, err := p.adb.Shell(ctx, fmt.Sprintf("cmd display enable-display %d", ids[i]))
		t.Logf("scanout %d enable: error=%t rejected=%t", i, err != nil, strings.Contains(strings.ToLower(enabled), "error"))
	}
	t.Logf("scanout bindings: %v", ids)
	time.Sleep(time.Second)
	logLabDisplayState(t, ctx, p.adb)
	if extended {
		tryLabExtendedDisplay(t, ctx, p.adb)
		logLabDisplayState(t, ctx, p.adb)
	}
	colors := [][3]int{{35, 109, 182}, {186, 86, 34}, {33, 133, 78}}
	for i, label := range []string{"a", "b", "c"} {
		out, err := p.adb.Shell(ctx, fmt.Sprintf("am start -W --user 0 --display %d -n dev.anyprofile.sharedlab.%s/dev.anyprofile.sharedlab.Main", ids[i], label))
		if err != nil || !strings.Contains(out, "Status: ok") {
			t.Errorf("scanout launch rejected: fixture=%s display=%d securityException=%t", label, ids[i], strings.Contains(out, "SecurityException"))
		}
	}
	logLabLaunchPolicy(t, ctx, p.adb)
	sample := func() map[string]labFrame { return latestLabFrames(shell("logcat -d -v raw -s SharedQA:I")) }
	time.Sleep(3 * time.Second)
	before := sample()
	t.Logf("scanout start: %v", before)
	if before["A"].display == 0 && before["A"].matched {
		observePrimaryReadback(t, p.ctrlSock)
	}
	if t.Failed() {
		return
	}
	for i, color := range colors {
		frame := before[string(rune('A'+i))]
		if frame.display != ids[i] || !frame.matched || frame.taps != 0 {
			t.Fatalf("scanout %d wrong guest binding", i)
		}
		h, err := waitSHMHeader(ctx, p.ctrlSock, i, true)
		if err != nil {
			t.Fatalf("scanout %d missing SHM header", i)
		}
		data, w, height, err := captureSHMToJPEG(h, 0)
		if err != nil {
			t.Fatalf("scanout %d capture failed: %v", i, err)
		}
		img, err := jpeg.Decode(bytes.NewReader(data))
		if err != nil {
			t.Fatal(err)
		}
		r, g, b, _ := img.At(w/2, height/2).RGBA()
		actual := [3]int{int(r >> 8), int(g >> 8), int(b >> 8)}
		t.Logf("scanout %d: %dx%d center %v", i, w, height, actual)
		for j, v := range actual {
			if math.Abs(float64(v-color[j])) > 12 {
				t.Fatalf("scanout %d wrong host pixels; refusing touch", i)
			}
		}
	}
	for i := range ids {
		control(fmt.Sprintf("touch %d 1:%d:16384", i, 8192*(i+1)))
		time.Sleep(80 * time.Millisecond)
		control(fmt.Sprintf("touch %d", i))
	}
	time.Sleep(3 * time.Second)
	after := sample()
	t.Logf("scanout end: %v", after)
	for i, label := range []string{"A", "B", "C"} {
		a, b := before[label], after[label]
		if a.uid != b.uid || b.display != ids[i] || !b.matched || b.frames <= a.frames || b.taps != 1 || math.Abs(float64(b.x-135*(i+1))) > 3 || math.Abs(float64(b.y-585)) > 3 {
			t.Errorf("scanout %s input/frame mismatch", label)
		}
	}
	shell("am force-stop --user 0 dev.anyprofile.sharedlab.c")
	control("display 2 off")
	if !slices.Equal(waitDisplays(2), ids[:2]) {
		t.Fatal("scanout unexpected display after unplug")
	}
	time.Sleep(2 * time.Second)
	remaining := sample()
	for _, label := range []string{"A", "B"} {
		a, b := after[label], remaining[label]
		if a.uid != b.uid || a.display != b.display || !b.matched || b.frames <= a.frames {
			t.Errorf("scanout %s stalled after unplug", label)
		}
	}
	control("display 1 off")
	waitDisplays(1)
}
