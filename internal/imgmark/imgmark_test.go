// SPDX-License-Identifier: AGPL-3.0-or-later

package imgmark

import (
	"bytes"
	"image"
	"image/color"
	"image/jpeg"
	"strings"
	"testing"
)

func makeTestJPEG(t *testing.T, w, h int) []byte {
	t.Helper()
	img := image.NewRGBA(image.Rect(0, 0, w, h))
	for y := 0; y < h; y++ {
		for x := 0; x < w; x++ {
			img.SetRGBA(x, y, color.RGBA{R: 240, G: 240, B: 240, A: 255})
		}
	}
	var buf bytes.Buffer
	if err := jpeg.Encode(&buf, img, &jpeg.Options{Quality: 90}); err != nil {
		t.Fatal(err)
	}
	return buf.Bytes()
}

func TestAnnotateJPEG(t *testing.T) {
	raw := makeTestJPEG(t, 200, 120)
	boxes := []Box{
		{Label: "e12", X1: 10, Y1: 20, X2: 90, Y2: 60},
		{Label: "m3", X1: -5, Y1: -5, X2: 250, Y2: 150}, // out-of-bounds clamped safely
	}
	out, err := AnnotateJPEG(raw, boxes, 80)
	if err != nil {
		t.Fatalf("AnnotateJPEG: %v", err)
	}
	if bytes.Equal(out, raw) {
		t.Fatal("expected annotated JPEG to differ from original")
	}
	decoded, err := jpeg.Decode(bytes.NewReader(out))
	if err != nil {
		t.Fatalf("decode output: %v", err)
	}
	if decoded.Bounds().Dx() != 200 || decoded.Bounds().Dy() != 120 {
		t.Fatalf("unexpected bounds: %v", decoded.Bounds())
	}
}

func TestSnapshotDiff(t *testing.T) {
	prev := "- button \"Home\" [ref=e1]\n- textbox \"Email\" [ref=e2]\n- button \"Login\" [ref=e3]\n- text: \"Footer\"\n"
	same, ok := SnapshotDiff(prev, prev)
	if !ok || !strings.Contains(same, "no change") {
		t.Fatalf("expected no-change diff, got ok=%v out=%q", ok, same)
	}

	curr := "- button \"Home\" [ref=e1]\n- textbox \"Email\" [ref=e2] [value=\"a@b.com\"]\n- button \"Login\" [ref=e3]\n- text: \"Footer\"\n"
	diff, ok := SnapshotDiff(prev, curr)
	if !ok {
		t.Fatalf("expected compact diff, got full fallback:\n%s", diff)
	}
	if !strings.Contains(diff, "+ - textbox \"Email\" [ref=e2] [value=\"a@b.com\"]") {
		t.Fatalf("diff missing added line:\n%s", diff)
	}

	// Full navigation (>65% new lines) falls back to full snapshot.
	other := "- heading \"Dashboard\"\n- link \"Orders\" [ref=e10]\n- link \"Settings\" [ref=e11]\n- button \"Logout\" [ref=e12]\n"
	full, ok := SnapshotDiff(prev, other)
	if ok || full != other {
		t.Fatalf("expected full fallback on navigation, got ok=%v", ok)
	}
}
