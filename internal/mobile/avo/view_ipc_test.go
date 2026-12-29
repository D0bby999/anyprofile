// SPDX-License-Identifier: AGPL-3.0-or-later

//go:build darwin

package avo

import (
	"bufio"
	"context"
	"encoding/json"
	"net"
	"os"
	"os/exec"
	"path/filepath"
	"testing"
	"time"

	"github.com/D0bby999/anyprofile/internal/mobile"
)

func TestViewIPCZeroFlickerArrangeAndEvents(t *testing.T) {
	shortDir, err := os.MkdirTemp("/tmp", "ap-vipc-*")
	if err != nil {
		t.Fatal(err)
	}
	defer os.RemoveAll(shortDir)
	sock := filepath.Join(shortDir, "v.sock")
	gotFocus := make(chan bool, 1)
	connected := make(chan struct{}, 1)

	ipc, err := startViewIPC(sock, func(v *viewIPC) {
		select {
		case connected <- struct{}{}:
		default:
		}
	}, func(ev viewEvent) {
		if ev.Ev == "focus" {
			gotFocus <- true
		}
	})
	if err != nil {
		t.Fatalf("startViewIPC: %v", err)
	}
	defer ipc.close()

	client, err := net.Dial("unix", sock)
	if err != nil {
		t.Fatalf("dial view.sock: %v", err)
	}
	defer client.Close()

	select {
	case <-connected:
	case <-time.After(2 * time.Second):
		t.Fatal("timed out waiting for server accept")
	}

	d := New(t.TempDir(), t.TempDir(), nil)
	dev := mobile.Device{ID: "dev1", Name: "Phone 1", ScreenW: 780, ScreenH: 1688}
	d.procs[dev.ID] = &proc{view: &exec.Cmd{}, ipc: ipc}

	n := d.ArrangeWindows(context.Background(), "row", []mobile.Device{dev})
	if n != 1 {
		t.Fatalf("expected 1 arranged window, got %d", n)
	}

	_ = client.SetReadDeadline(time.Now().Add(2 * time.Second))
	line, err := bufio.NewReader(client).ReadBytes('\n')
	if err != nil {
		t.Fatalf("read set-frame: %v", err)
	}
	var cmd map[string]any
	if err := json.Unmarshal(line, &cmd); err != nil {
		t.Fatalf("unmarshal cmd: %v", err)
	}
	if cmd["cmd"] != "set-frame" {
		t.Fatalf("expected set-frame command, got %v", cmd)
	}

	if _, err := client.Write([]byte(`{"ev":"focus"}` + "\n")); err != nil {
		t.Fatalf("write focus event: %v", err)
	}
	select {
	case <-gotFocus:
	case <-time.After(2 * time.Second):
		t.Fatal("timed out waiting for focus event")
	}

	d.SetPerfMode("afk")
	_ = client.SetReadDeadline(time.Now().Add(2 * time.Second))
	rd := bufio.NewReader(client)
	line2, err := rd.ReadBytes('\n')
	if err != nil {
		t.Fatalf("read set-fps: %v", err)
	}
	var fpsCmd map[string]any
	if err := json.Unmarshal(line2, &fpsCmd); err != nil {
		t.Fatalf("unmarshal fps cmd: %v", err)
	}
	if fpsCmd["cmd"] != "set-fps" || fpsCmd["fg"] != float64(15) || fpsCmd["bg"] != float64(5) || fpsCmd["afk"] != true {
		t.Fatalf("unexpected afk set-fps cmd: %v", fpsCmd)
	}

	if err := d.SetDisplayOrientation(context.Background(), dev, true); err != nil {
		t.Fatalf("SetDisplayOrientation: %v", err)
	}
	line3, err := rd.ReadBytes('\n')
	if err != nil {
		t.Fatalf("read set-orientation: %v", err)
	}
	var oriCmd map[string]any
	if err := json.Unmarshal(line3, &oriCmd); err != nil {
		t.Fatalf("unmarshal ori cmd: %v", err)
	}
	if oriCmd["cmd"] != "set-orientation" || oriCmd["landscape"] != true {
		t.Fatalf("unexpected set-orientation cmd: %v", oriCmd)
	}
	w, h, land := d.DisplayDims(dev)
	if !land || w <= h {
		t.Fatalf("expected landscape DisplayDims, got %dx%d land=%v", w, h, land)
	}
}

func TestPerVMAFKAndMultiVMFPSLimits(t *testing.T) {
	d := New(t.TempDir(), t.TempDir(), nil)
	d.procs["p1"] = &proc{preset: "balanced"}
	if fg, bg, hid, afk := d.fpsLimitsForLocked("p1"); fg != 0 || bg != 15 || hid != 1 || afk {
		t.Fatalf("single balanced VM got (%d,%d,%d,%v), want (0,15,1,false)", fg, bg, hid, afk)
	}

	d.procs["afk1"] = &proc{preset: "afk", isAPK: true}
	if fg, bg, hid, afk := d.fpsLimitsForLocked("afk1"); fg != 30 || bg != 5 || hid != 1 || afk {
		t.Fatalf("afk APK VM got (%d,%d,%d,%v), want (30,5,1,false)", fg, bg, hid, afk)
	}

	// Opening a 3rd VM drops even balanced VMs to 30/5 FPS.
	d.procs["p2"] = &proc{preset: "balanced"}
	if fg, bg, hid, afk := d.fpsLimitsForLocked("p1"); fg != 30 || bg != 5 || hid != 1 || afk {
		t.Fatalf("3+ VMs balanced got (%d,%d,%d,%v), want (30,5,1,false)", fg, bg, hid, afk)
	}
}
