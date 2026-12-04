// SPDX-License-Identifier: AGPL-3.0-or-later

// Package imgmark provides pure-Go Set-of-Mark (SoM) image annotation and
// line-level snapshot diffing shared by Web, Mobile, and APK agent controllers.
package imgmark

import (
	"bytes"
	"image"
	"image/color"
	"image/draw"
	"image/jpeg"
	"strings"
)

// Box is a labeled rectangle in image pixel coordinates.
type Box struct {
	Label          string
	X1, Y1, X2, Y2 int
}

var palette = []color.RGBA{
	{R: 220, G: 38, B: 38, A: 255},  // red
	{R: 37, G: 99, B: 235, A: 255},  // blue
	{R: 22, G: 163, B: 74, A: 255},  // green
	{R: 147, G: 51, B: 234, A: 255}, // purple
	{R: 217, G: 119, B: 6, A: 255},  // amber
	{R: 13, G: 148, B: 136, A: 255}, // teal
}

// AnnotateJPEG decodes a JPEG image, draws crisp 2px bounding boxes with
// high-contrast labels for each Box without touching any browser/app DOM,
// and re-encodes as JPEG.
func AnnotateJPEG(raw []byte, boxes []Box, quality int) ([]byte, error) {
	if len(boxes) == 0 {
		return raw, nil
	}
	src, err := jpeg.Decode(bytes.NewReader(raw))
	if err != nil {
		return nil, err
	}
	b := src.Bounds()
	dst := image.NewRGBA(image.Rect(0, 0, b.Dx(), b.Dy()))
	draw.Draw(dst, dst.Bounds(), src, b.Min, draw.Src)

	w, h := b.Dx(), b.Dy()
	for i, bx := range boxes {
		x1 := clamp(bx.X1, 0, w-1)
		y1 := clamp(bx.Y1, 0, h-1)
		x2 := clamp(bx.X2, 0, w-1)
		y2 := clamp(bx.Y2, 0, h-1)
		if x2 <= x1+1 || y2 <= y1+1 {
			continue
		}
		col := palette[i%len(palette)]
		drawRectBorder(dst, x1, y1, x2, y2, 2, col)
		if bx.Label != "" {
			drawBadge(dst, x1, y1, bx.Label, col)
		}
	}

	if quality <= 0 || quality > 100 {
		quality = 75
	}
	var out bytes.Buffer
	if err := jpeg.Encode(&out, dst, &jpeg.Options{Quality: quality}); err != nil {
		return nil, err
	}
	return out.Bytes(), nil
}

func clamp(v, lo, hi int) int {
	if v < lo {
		return lo
	}
	if v > hi {
		return hi
	}
	return v
}

func fillRect(dst *image.RGBA, x1, y1, x2, y2 int, c color.RGBA) {
	b := dst.Bounds()
	x1, x2 = clamp(x1, b.Min.X, b.Max.X), clamp(x2, b.Min.X, b.Max.X)
	y1, y2 = clamp(y1, b.Min.Y, b.Max.Y), clamp(y2, b.Min.Y, b.Max.Y)
	for y := y1; y < y2; y++ {
		for x := x1; x < x2; x++ {
			dst.SetRGBA(x, y, c)
		}
	}
}

func drawRectBorder(dst *image.RGBA, x1, y1, x2, y2, thick int, c color.RGBA) {
	fillRect(dst, x1, y1, x2, y1+thick, c)
	fillRect(dst, x1, y2-thick, x2, y2, c)
	fillRect(dst, x1, y1, x1+thick, y2, c)
	fillRect(dst, x2-thick, y1, x2, y2, c)
}

func drawBadge(dst *image.RGBA, x, y int, label string, bg color.RGBA) {
	const scale = 2
	const glyphW, glyphH, gap = 5, 7, 1
	label = strings.ToUpper(label)
	bw := len(label)*(glyphW+gap)*scale + 6
	bh := glyphH*scale + 6

	b := dst.Bounds()
	by := y - bh
	if by < 0 {
		by = y
	}
	bx := clamp(x, 0, max(0, b.Dx()-bw))
	by = clamp(by, 0, max(0, b.Dy()-bh))

	fillRect(dst, bx, by, bx+bw, by+bh, bg)
	white := color.RGBA{R: 255, G: 255, B: 255, A: 255}
	cx := bx + 4
	cy := by + 3
	for _, r := range label {
		g := glyph5x7(r)
		for row := 0; row < glyphH; row++ {
			bits := g[row]
			for col := 0; col < glyphW; col++ {
				if bits&(1<<(glyphW-1-col)) != 0 {
					fillRect(dst, cx+col*scale, cy+row*scale, cx+(col+1)*scale, cy+(row+1)*scale, white)
				}
			}
		}
		cx += (glyphW + gap) * scale
	}
}

// glyph5x7 returns a 7-row bitmap (5 LSBs per row) for uppercase ASCII labels.
func glyph5x7(r rune) [7]byte {
	switch r {
	case '0':
		return [7]byte{0x0E, 0x11, 0x13, 0x15, 0x19, 0x11, 0x0E}
	case '1':
		return [7]byte{0x04, 0x0C, 0x04, 0x04, 0x04, 0x04, 0x0E}
	case '2':
		return [7]byte{0x0E, 0x11, 0x01, 0x02, 0x04, 0x08, 0x1F}
	case '3':
		return [7]byte{0x1E, 0x01, 0x01, 0x0E, 0x01, 0x01, 0x1E}
	case '4':
		return [7]byte{0x02, 0x06, 0x0A, 0x12, 0x1F, 0x02, 0x02}
	case '5':
		return [7]byte{0x1F, 0x10, 0x1E, 0x01, 0x01, 0x11, 0x0E}
	case '6':
		return [7]byte{0x06, 0x08, 0x10, 0x1E, 0x11, 0x11, 0x0E}
	case '7':
		return [7]byte{0x1F, 0x01, 0x02, 0x04, 0x08, 0x08, 0x08}
	case '8':
		return [7]byte{0x0E, 0x11, 0x11, 0x0E, 0x11, 0x11, 0x0E}
	case '9':
		return [7]byte{0x0E, 0x11, 0x11, 0x0F, 0x01, 0x02, 0x0C}
	case 'E':
		return [7]byte{0x1F, 0x10, 0x10, 0x1E, 0x10, 0x10, 0x1F}
	case 'F':
		return [7]byte{0x1F, 0x10, 0x10, 0x1E, 0x10, 0x10, 0x10}
	case 'M':
		return [7]byte{0x11, 0x1B, 0x15, 0x15, 0x11, 0x11, 0x11}
	case '-':
		return [7]byte{0x00, 0x00, 0x00, 0x1F, 0x00, 0x00, 0x00}
	case '_':
		return [7]byte{0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x1F}
	default:
		// Compact fallback for any other letter (A-Z).
		if g, ok := extraGlyphs[r]; ok {
			return g
		}
		return [7]byte{0x0E, 0x11, 0x01, 0x06, 0x04, 0x00, 0x04} // '?'
	}
}

var extraGlyphs = map[rune][7]byte{
	'A': {0x0E, 0x11, 0x11, 0x1F, 0x11, 0x11, 0x11},
	'B': {0x1E, 0x11, 0x11, 0x1E, 0x11, 0x11, 0x1E},
	'C': {0x0E, 0x11, 0x10, 0x10, 0x10, 0x11, 0x0E},
	'D': {0x1C, 0x12, 0x11, 0x11, 0x11, 0x12, 0x1C},
	'G': {0x0E, 0x11, 0x10, 0x17, 0x11, 0x11, 0x0F},
	'H': {0x11, 0x11, 0x11, 0x1F, 0x11, 0x11, 0x11},
	'I': {0x0E, 0x04, 0x04, 0x04, 0x04, 0x04, 0x0E},
	'J': {0x07, 0x02, 0x02, 0x02, 0x12, 0x12, 0x0C},
	'K': {0x11, 0x12, 0x14, 0x18, 0x14, 0x12, 0x11},
	'L': {0x10, 0x10, 0x10, 0x10, 0x10, 0x10, 0x1F},
	'N': {0x11, 0x19, 0x15, 0x13, 0x11, 0x11, 0x11},
	'O': {0x0E, 0x11, 0x11, 0x11, 0x11, 0x11, 0x0E},
	'P': {0x1E, 0x11, 0x11, 0x1E, 0x10, 0x10, 0x10},
	'Q': {0x0E, 0x11, 0x11, 0x11, 0x15, 0x12, 0x0D},
	'R': {0x1E, 0x11, 0x11, 0x1E, 0x14, 0x12, 0x11},
	'S': {0x0F, 0x10, 0x10, 0x0E, 0x01, 0x01, 0x1E},
	'T': {0x1F, 0x04, 0x04, 0x04, 0x04, 0x04, 0x04},
	'U': {0x11, 0x11, 0x11, 0x11, 0x11, 0x11, 0x0E},
	'V': {0x11, 0x11, 0x11, 0x11, 0x11, 0x0A, 0x04},
	'W': {0x11, 0x11, 0x11, 0x15, 0x15, 0x1B, 0x11},
	'X': {0x11, 0x11, 0x0A, 0x04, 0x0A, 0x11, 0x11},
	'Y': {0x11, 0x11, 0x0A, 0x04, 0x04, 0x04, 0x04},
	'Z': {0x1F, 0x01, 0x02, 0x04, 0x08, 0x10, 0x1F},
}
