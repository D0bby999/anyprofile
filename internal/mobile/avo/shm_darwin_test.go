// SPDX-License-Identifier: AGPL-3.0-or-later

//go:build darwin

package avo

import (
	"bytes"
	"image/jpeg"
	"testing"
)

func TestSHMRotationKeepsCornersUpright(t *testing.T) {
	const w, h = 32, 64
	raw := make([]byte, w*h*4)
	for y := 0; y < h/2; y++ {
		for x := 0; x < w/2; x++ {
			raw[(y*w+x)*4] = 255
		}
	}
	for rotation, corner := range [][2]int{{4, 4}, {4, w - 5}, {w - 5, h - 5}, {h - 5, 4}} {
		data, _, _, err := encodeSHMFrame(raw, w, h, w*4, 1, rotation)
		if err != nil {
			t.Fatal(err)
		}
		img, err := jpeg.Decode(bytes.NewReader(data))
		if err != nil {
			t.Fatal(err)
		}
		if r, _, _, _ := img.At(corner[0], corner[1]).RGBA(); r>>8 < 200 {
			t.Errorf("rotation %d: missing red corner %v", rotation, corner)
		}
	}
}

func TestEncodeSHMFrameBGRAAndRotate90(t *testing.T) {
	const w, h = 4, 8
	stride := w * 4
	raw := make([]byte, stride*h)
	for i := 0; i < len(raw); i += 4 {
		raw[i], raw[i+1], raw[i+2], raw[i+3] = 0, 0, 255, 255
	}
	jpg, ow, oh, err := encodeSHMFrame(raw, w, h, stride, 0, 0)
	if err != nil {
		t.Fatalf("portrait encode: %v", err)
	}
	if ow != 4 || oh != 8 {
		t.Fatalf("portrait dims = %dx%d, want 4x8", ow, oh)
	}
	img, err := jpeg.Decode(bytes.NewReader(jpg))
	if err != nil {
		t.Fatalf("decode portrait jpeg: %v", err)
	}
	r, g, b, _ := img.At(1, 1).RGBA()
	if r>>8 < 200 || g>>8 > 40 || b>>8 > 40 {
		t.Fatalf("expected red pixel after BGRA swap, got (%d,%d,%d)", r>>8, g>>8, b>>8)
	}

	jpgRot, rw, rh, err := encodeSHMFrame(raw, w, h, stride, 1, 1)
	if err != nil {
		t.Fatalf("rotate90 encode: %v", err)
	}
	if rw != 8 || rh != 4 {
		t.Fatalf("rotate90 dims = %dx%d, want 8x4", rw, rh)
	}
	imgRot, err := jpeg.Decode(bytes.NewReader(jpgRot))
	if err != nil || imgRot.Bounds().Dx() != 8 || imgRot.Bounds().Dy() != 4 {
		t.Fatalf("rotate90 decoded bounds = %v err=%v", imgRot.Bounds(), err)
	}

	blank := make([]byte, stride*h)
	for i := 3; i < len(blank); i += 4 {
		blank[i] = 255
	}
	if !isBlankSHMFrame(blank, w, h, stride) {
		t.Fatal("expected all-black RGBA frame to be detected as blank")
	}
	if isBlankSHMFrame(raw, w, h, stride) {
		t.Fatal("expected colored frame not to be detected as blank")
	}
}
