// SPDX-License-Identifier: AGPL-3.0-or-later

package avo

import (
	"bufio"
	"bytes"
	"context"
	"fmt"
	"image/jpeg"
	"io"
	"net"
	"regexp"
	"strconv"
	"strings"
	"testing"
	"time"

	"github.com/D0bby999/anyprofile/internal/mobile/adb"
)

const displayTokens = `Display id [0-9]+|displayId [0-9]+|type (INTERNAL|EXTERNAL|VIRTUAL|OVERLAY)|state (ON|OFF|DOZE|UNKNOWN)|FLAG_(OWN_CONTENT_ONLY|PRIVATE|TRUSTED|REAR|ALLOWS_CONTENT_MODE_SWITCH|PRESENTATION|SECURE)|canHostTasks[=: ]+(true|false)|mode(Id)? [0-9]+|ownerUid[=: ]+[0-9]+`
const launchReasons = `Launch on display check: (activity launch is not allowed on (a display that cannot host tasks|rear display)|display not found|denied)`

func logLabDisplayState(t *testing.T, ctx context.Context, client adb.Client) {
	for _, cmd := range []string{"cmd display get-displays", "dumpsys display | grep 'mBaseDisplayInfo='"} {
		out, err := client.Shell(ctx, cmd+" | grep -oE '"+displayTokens+"' | head -120")
		if err != nil {
			t.Error("lab display query failed")
			continue
		}
		t.Logf("lab display: %s", strings.Join(regexp.MustCompile(displayTokens).FindAllString(out, 120), " "))
	}
}

func logLabLaunchPolicy(t *testing.T, ctx context.Context, client adb.Client) {
	out, err := client.Shell(ctx, "logcat -d -v raw -s ActivityTaskManager:W ActivityTaskSupervisor:W | grep -oE '"+launchReasons+"' | tail -8")
	if err != nil {
		t.Fatal("lab policy query failed")
	}
	t.Logf("lab policy: %v", regexp.MustCompile(launchReasons).FindAllString(out, 8))
}

func canExtendLabDisplay(pref, effective, lock string) bool {
	return pref == "1" && effective == "mMirrorBuiltInDisplaySetting=true" && lock == "mLockTaskModeState=NONE"
}

func tryLabExtendedDisplay(t *testing.T, ctx context.Context, client adb.Client) {
	const setting = "secure mirror_built_in_display"
	const query = "dumpsys display | grep -oE 'mMirrorBuiltInDisplaySetting=(true|false)' | head -1"
	pref, err := client.Shell(ctx, "settings --user 0 get "+setting)
	if err != nil || (pref != "0" && pref != "1" && pref != "null") {
		t.Fatal("lab mirror preference unavailable")
	}
	effective, err := client.Shell(ctx, query)
	if err != nil {
		t.Fatal("lab mirror state unavailable")
	}
	lock, err := client.Shell(ctx, "dumpsys activity activities | grep -oE 'mLockTaskModeState=(NONE|PINNED|LOCKED)' | head -1")
	if err != nil {
		t.Fatal("lab lock state unavailable")
	}
	t.Logf("lab mirror: preference=%s effective=%s lock=%s", pref, effective, lock)
	if !canExtendLabDisplay(pref, effective, lock) {
		t.Fatal("lab mirror control not applicable; left unchanged")
	}
	t.Cleanup(func() {
		cleanup, stop := context.WithTimeout(context.Background(), 5*time.Second)
		defer stop()
		_, err := client.Shell(cleanup, "settings --user 0 put "+setting+" 1")
		value, readErr := client.Shell(cleanup, "settings --user 0 get "+setting)
		if err != nil || readErr != nil || value != pref {
			t.Error("lab mirror restore failed")
		} else {
			t.Log("lab mirror restored")
		}
	})
	if _, err := client.Shell(ctx, "settings --user 0 put "+setting+" 0"); err != nil {
		t.Fatal("lab display extension rejected")
	}
	for i := 0; i < 10; i++ {
		time.Sleep(200 * time.Millisecond)
		if state, err := client.Shell(ctx, query); err == nil && state == "mMirrorBuiltInDisplaySetting=false" {
			return
		}
	}
	t.Fatal("lab display stayed mirrored")
}

func TestLiteStockDiagnostics(t *testing.T) {
	const on, unlocked = "mMirrorBuiltInDisplaySetting=true", "mLockTaskModeState=NONE"
	if !canExtendLabDisplay("1", on, unlocked) || canExtendLabDisplay("1", on, "mLockTaskModeState=LOCKED") || canExtendLabDisplay("null", on, unlocked) || canExtendLabDisplay("1", "", unlocked) {
		t.Fatal("wrong display extension guard")
	}
	line := "Launch on display check: activity launch is not allowed on a display that cannot host tasks"
	if regexp.MustCompile(launchReasons).FindString(line+" private") != line {
		t.Fatal("unexpected policy diagnostic")
	}
	flags := regexp.MustCompile(displayTokens).FindAllString("displayId 4 FLAG_TRUSTED owner=other canHostTasks=false", -1)
	if strings.Join(flags, " ") != "displayId 4 FLAG_TRUSTED canHostTasks=false" {
		t.Fatal(flags)
	}
}

func observePrimaryReadback(t *testing.T, socket string) {
	t.Helper()
	ctx, cancel := context.WithTimeout(t.Context(), 10*time.Second)
	defer cancel()
	h, err := readSHMHeader(ctx, socket, 0)
	if err != nil {
		t.Log("lab one-shot: missing header")
	} else if _, _, _, err := captureSHMToJPEG(h, 0); err != nil {
		t.Logf("lab one-shot: capture failed blank=%t", err.Error() == "shm frame is blank")
	} else {
		t.Log("lab one-shot: nonblank")
	}
	var dialer net.Dialer
	conn, err := dialer.DialContext(ctx, "unix", socket)
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { conn.Close() })
	deadline, _ := ctx.Deadline()
	conn.SetDeadline(deadline)
	if _, err := conn.Write([]byte("subscribe\n")); err != nil {
		t.Fatal(err)
	}
	var generation, first, last uint64
	var gpu, matched bool
	start := time.Now()
	sc := bufio.NewScanner(conn)
	for sc.Scan() {
		line := sc.Text()
		if strings.HasPrefix(line, "gpu active ") {
			gpu = true
		}
		if strings.HasPrefix(line, "frames 0 ") {
			if _, err := fmt.Sscanf(line, "frames 0 %d", &generation); err != nil {
				t.Fatal("invalid primary generation")
			}
			first, last = 0, 0
			continue
		}
		num, ok := strings.CutPrefix(line, "frame 0 ")
		if !ok {
			continue
		}
		seq, err := strconv.ParseUint(num, 10, 64)
		if err != nil || seq <= last {
			continue
		}
		last = seq
		if first == 0 {
			first = last
			continue
		}
		h, err := readSHMHeader(ctx, socket, 0)
		if err != nil {
			continue
		}
		data, w, height, err := captureSHMToJPEG(h, 0)
		if err != nil {
			continue
		}
		img, err := jpeg.Decode(bytes.NewReader(data))
		if err != nil {
			t.Fatal(err)
		}
		r, g, b, _ := img.At(w/2, height/2).RGBA()
		matched = r>>8 >= 23 && r>>8 <= 47 && g>>8 >= 97 && g>>8 <= 121 && b>>8 >= 170 && b>>8 <= 194
		if matched {
			break
		}
	}
	t.Logf("lab stream: gpuActive=%t generation=%d seq=%d..%d matchedA=%t elapsedMs=%d", gpu, generation, first, last, matched, time.Since(start).Milliseconds())
	if !matched || first == 0 || first >= last {
		t.Error("lab stream lacked fresh primary fixture pixels")
		return
	}
	// Keep one subscriber alive while the other scanouts are being sampled.
	conn.SetReadDeadline(time.Time{})
	go func() { _, _ = io.Copy(io.Discard, conn) }()
}

func probeLabPrimary(t *testing.T, p *proc) {
	ctx, cancel := context.WithTimeout(t.Context(), 35*time.Second)
	defer cancel()
	out, err := p.adb.Shell(ctx, "am start -W --user 0 --display 0 -n dev.anyprofile.sharedlab.a/dev.anyprofile.sharedlab.Main")
	if err != nil || !strings.Contains(out, "Status: ok") {
		t.Fatal("lab primary launch failed")
	}
	logLabDisplayState(t, ctx, p.adb)
	sample := func() labFrame {
		out, err := p.adb.Shell(ctx, "logcat -d -v raw -s SharedQA:I")
		if err != nil {
			t.Fatal("lab primary telemetry unavailable")
		}
		return latestLabFrames(out)["A"]
	}
	time.Sleep(2 * time.Second)
	a := sample()
	if !a.matched || a.display != 0 {
		t.Fatal("lab primary not bound to display 0")
	}
	observePrimaryReadback(t, p.ctrlSock)
	time.Sleep(time.Second)
	b := sample()
	t.Logf("lab primary: guest=%d..%d matchedA=%t", a.frames, b.frames, b.matched)
	if b.frames <= a.frames || b.uid != a.uid || b.display != 0 || !b.matched {
		t.Error("lab primary guest stalled or switched")
	}
}
