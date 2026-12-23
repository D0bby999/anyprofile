// SPDX-License-Identifier: AGPL-3.0-or-later

//go:build darwin || windows

package avo

import (
	"bytes"
	"image"
	"image/color"
	"image/jpeg"
	"image/png"
	"math"
	"os"
	"path/filepath"
	"testing"
)

func TestCopyFileAtomic(t *testing.T) {
	dir := t.TempDir()
	src := filepath.Join(dir, "src.bin")
	dst := filepath.Join(dir, "dst.bin")
	want := []byte("frame-payload-0123456789")
	if err := os.WriteFile(src, want, 0o600); err != nil {
		t.Fatal(err)
	}
	if err := copyFileAtomic(src, dst); err != nil {
		t.Fatalf("copyFileAtomic: %v", err)
	}
	got, err := os.ReadFile(dst)
	if err != nil {
		t.Fatal(err)
	}
	if !bytes.Equal(got, want) {
		t.Fatalf("got %q, want %q", got, want)
	}
}

func TestClipboardEchoSuppression(t *testing.T) {
	var received []string
	cs := &clipboardSync{
		onText: func(s string) { received = append(received, s) },
	}
	cs.RecordHostPaste("hello-guest")
	cs.handleGuestText("hello-guest")
	if len(received) != 0 {
		t.Fatalf("expected host paste echo to be suppressed, got %v", received)
	}
	cs.handleGuestText("new-guest-copy")
	if len(received) != 1 || received[0] != "new-guest-copy" {
		t.Fatalf("expected distinct guest text, got %v", received)
	}
	cs.handleGuestText("new-guest-copy")
	if len(received) != 1 {
		t.Fatalf("expected duplicate guest text to be ignored, got %v", received)
	}
}

func TestPrepareStillJPEGs(t *testing.T) {
	dir := t.TempDir()
	src := filepath.Join(dir, "still.png")
	img := image.NewRGBA(image.Rect(0, 0, 16, 8))
	for y := 0; y < 8; y++ {
		for x := 0; x < 16; x++ {
			img.Set(x, y, color.RGBA{R: 120, G: 140, B: 160, A: 255})
		}
	}
	f, err := os.Create(src)
	if err != nil {
		t.Fatal(err)
	}
	if err := png.Encode(f, img); err != nil {
		t.Fatal(err)
	}
	_ = f.Close()

	variants, err := prepareStillJPEGs(src, 32, 64, 90, true)
	if err != nil {
		t.Fatalf("prepareStillJPEGs: %v", err)
	}
	if len(variants) != 4 {
		t.Fatalf("want 4 variants, got %d", len(variants))
	}
	cfg, err := jpeg.DecodeConfig(bytes.NewReader(variants[0]))
	if err != nil {
		t.Fatalf("decode jpeg config: %v", err)
	}
	if cfg.Width != 32 || cfg.Height != 64 {
		t.Fatalf("want 32x64, got %dx%d", cfg.Width, cfg.Height)
	}
	if bytes.Equal(variants[0], variants[1]) {
		t.Fatal("expected micro-noise variants to differ")
	}
}

func TestParseGPXAndHaversine(t *testing.T) {
	raw := []byte(`<?xml version="1.0" encoding="UTF-8"?>
<gpx version="1.1"><trk><trkseg>
  <trkpt lat="35.681236" lon="139.767125"><ele>12.5</ele><time>2026-12-23T00:00:00Z</time></trkpt>
  <trkpt lat="35.682236" lon="139.767125"><ele>13.0</ele><time>2026-12-23T00:01:00Z</time></trkpt>
</trkseg></trk></gpx>`)
	pts, err := parseGPX(raw)
	if err != nil {
		t.Fatalf("parseGPX: %v", err)
	}
	if len(pts) != 2 {
		t.Fatalf("want 2 points, got %d", len(pts))
	}
	dist := haversineMeters(pts[0].Lat, pts[0].Lon, pts[1].Lat, pts[1].Lon)
	if math.Abs(dist-111.2) > 2.0 {
		t.Fatalf("unexpected haversine distance: %.2fm", dist)
	}
	brg := initialBearing(pts[0].Lat, pts[0].Lon, pts[1].Lat, pts[1].Lon)
	if brg > 1.0 && brg < 359.0 {
		t.Fatalf("expected due-north bearing ~0 deg, got %.2f", brg)
	}
}
