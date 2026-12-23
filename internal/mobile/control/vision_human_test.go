// SPDX-License-Identifier: AGPL-3.0-or-later

package control

import (
	"bytes"
	"context"
	"image"
	"image/color"
	"image/jpeg"
	"sync/atomic"
	"testing"
	"time"
)

func makeTestJPEG(t *testing.T, w, h int, splitX int) []byte {
	t.Helper()
	img := image.NewRGBA(image.Rect(0, 0, w, h))
	for y := 0; y < h; y++ {
		for x := 0; x < w; x++ {
			if x < splitX {
				img.Set(x, y, color.RGBA{R: 220, G: 40, B: 40, A: 255})
			} else {
				img.Set(x, y, color.RGBA{R: 20, G: 180, B: 220, A: 255})
			}
		}
	}
	var buf bytes.Buffer
	if err := jpeg.Encode(&buf, img, &jpeg.Options{Quality: 85}); err != nil {
		t.Fatalf("encode jpeg: %v", err)
	}
	return buf.Bytes()
}

func TestControlScreenshotROICropAndIfChanged(t *testing.T) {
	frame := makeTestJPEG(t, 200, 100, 100)
	dev := &Device{
		wokeAt: time.Now(),
		FastScreenshot: func(context.Context) ([]byte, int, int, error) {
			return frame, 200, 100, nil
		},
	}

	reg := &ImageRegion{X: 20, Y: 10, W: 80, H: 40}
	m1, err := dev.ScreenshotEx(context.Background(), ScreenshotOpts{Region: reg, IfChanged: true})
	if err != nil {
		t.Fatalf("first ScreenshotEx: %v", err)
	}
	if !m1.Changed || len(m1.JPEG) == 0 || m1.Hash == "" {
		t.Fatalf("expected changed image with hash, got %+v", m1)
	}
	decoded, err := jpeg.Decode(bytes.NewReader(m1.JPEG))
	if err != nil {
		t.Fatalf("decode crop: %v", err)
	}
	if decoded.Bounds().Dx() != 80 || decoded.Bounds().Dy() != 40 {
		t.Fatalf("expected 80x40 crop, got %dx%d", decoded.Bounds().Dx(), decoded.Bounds().Dy())
	}

	m2, err := dev.ScreenshotEx(context.Background(), ScreenshotOpts{Region: reg, IfChanged: true})
	if err != nil {
		t.Fatalf("second ScreenshotEx: %v", err)
	}
	if m2.Changed || len(m2.JPEG) != 0 {
		t.Fatalf("expected unchanged nil JPEG, got changed=%v len=%d", m2.Changed, len(m2.JPEG))
	}
}

func TestControlWaitVisual(t *testing.T) {
	frameA := makeTestJPEG(t, 128, 128, 128)
	frameB := makeTestJPEG(t, 128, 128, 0)
	var calls atomic.Int32
	dev := &Device{
		wokeAt: time.Now(),
		FastScreenshot: func(context.Context) ([]byte, int, int, error) {
			if calls.Add(1) <= 2 {
				return frameA, 128, 128, nil
			}
			return frameB, 128, 128, nil
		},
	}
	changed, hash, err := dev.WaitVisual(context.Background(), nil, 0.05, 5)
	if err != nil || !changed || hash == "" {
		t.Fatalf("expected visual change detected, got changed=%v hash=%q err=%v", changed, hash, err)
	}
}

func TestControlHumanInputHook(t *testing.T) {
	var tapped, swiped bool
	dev := &Device{
		wokeAt: time.Now(),
		HumanTap: func(_ context.Context, x, y int) error {
			tapped = x >= 0 && y >= 0
			return nil
		},
		HumanSwipe: func(_ context.Context, x1, y1, x2, y2, ms int) error {
			swiped = ms == 350 && x2 > x1
			return nil
		},
	}
	if err := dev.TapEx(context.Background(), "", 100, 200, true, 3); err != nil {
		t.Fatalf("TapEx: %v", err)
	}
	if err := dev.SwipeEx(context.Background(), "", 100, 200, 400, 200, 350, true, 0); err != nil {
		t.Fatalf("SwipeEx: %v", err)
	}
	if !tapped || !swiped {
		t.Fatalf("expected both human hooks called, got tapped=%v swiped=%v", tapped, swiped)
	}
}
