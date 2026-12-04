// SPDX-License-Identifier: AGPL-3.0-or-later

package agent

import (
	"bytes"
	"context"
	"encoding/base64"
	"image"
	"image/jpeg"
	"strconv"
	"time"

	"github.com/D0bby999/anyprofile/internal/apperr"
	"github.com/D0bby999/anyprofile/internal/imgmark"
)

// MaxShotWidth is the widest screenshot returned, in pixels.
const MaxShotWidth = 1280

// Screenshot returns a JPEG of what the tab shows. The browser takes it at full
// size and it is scaled down here: a clip or scale would have Chromium change
// the page's metrics, which the page can notice.
func (b *Browser) Screenshot(ctx context.Context, id string) ([]byte, error) {
	img, _, _, err := b.ScreenshotWithMeta(ctx, id, false)
	return img, err
}

// ScreenshotWithMeta captures a JPEG screenshot and returns the tab's CSS
// viewport dimensions (viewW, viewH). When annotate is true, actionable
// elements visible in the viewport are labeled with Set-of-Mark boxes [eN]
// drawn purely in Go on the JPEG image (zero DOM injection).
func (b *Browser) ScreenshotWithMeta(ctx context.Context, id string, annotate bool) (img []byte, viewW, viewH int, err error) {
	t, err := b.tab(ctx, id)
	if err != nil {
		return nil, 0, 0, err
	}
	if err := b.activate(ctx, t); err != nil {
		return nil, 0, 0, err
	}
	var m struct {
		CSSLayoutViewport struct {
			ClientWidth  float64 `json:"clientWidth"`
			ClientHeight float64 `json:"clientHeight"`
		} `json:"cssLayoutViewport"`
	}
	if b.call(ctx, t.session, "Page.getLayoutMetrics", nil, &m) == nil {
		viewW, viewH = int(m.CSSLayoutViewport.ClientWidth), int(m.CSSLayoutViewport.ClientHeight)
	}
	sctx, cancel := context.WithTimeout(ctx, 15*time.Second)
	defer cancel()
	var r struct {
		Data string `json:"data"`
	}
	if err := b.call(sctx, t.session, "Page.captureScreenshot", map[string]any{"format": "jpeg", "quality": 85}, &r); err != nil {
		if sctx.Err() != nil {
			return nil, 0, 0, apperr.New("agent_screenshot", "the window did not draw in 15 s; is it minimised?")
		}
		return nil, 0, 0, err
	}
	raw, err := base64.StdEncoding.DecodeString(r.Data)
	if err != nil {
		return nil, 0, 0, err
	}
	scaled, imgW, imgH, err := shrinkMeta(raw, MaxShotWidth)
	if err != nil {
		return nil, 0, 0, err
	}
	if annotate && viewW > 0 && viewH > 0 && imgW > 0 && imgH > 0 {
		if boxes := b.visibleRefBoxes(ctx, t, float64(viewW), float64(viewH), float64(imgW), float64(imgH)); len(boxes) > 0 {
			if marked, aerr := imgmark.AnnotateJPEG(scaled, boxes, 75); aerr == nil {
				scaled = marked
			}
		}
	}
	return scaled, viewW, viewH, nil
}

// visibleRefBoxes collects up to 60 viewport-visible actionable element boxes
// from the AX tree + DOM.getContentQuads without injecting anything into the page.
func (b *Browser) visibleRefBoxes(ctx context.Context, t *tab, viewW, viewH, imgW, imgH float64) []imgmark.Box {
	var r struct {
		Nodes []axNode `json:"nodes"`
	}
	if b.call(ctx, t.session, "Accessibility.getFullAXTree", map[string]any{}, &r) != nil {
		return nil
	}
	sx, sy := imgW/viewW, imgH/viewH
	var boxes []imgmark.Box
	seen := map[int64]bool{}
	for _, n := range r.Nodes {
		if len(boxes) >= 60 {
			break
		}
		if n.Ignored || n.BackendDOMNodeID == 0 || seen[n.BackendDOMNodeID] {
			continue
		}
		role := n.Role.str()
		if !actionable[role] {
			continue
		}
		seen[n.BackendDOMNodeID] = true
		var q struct {
			Quads [][]float64 `json:"quads"`
		}
		if b.call(ctx, t.session, "DOM.getContentQuads", map[string]any{"backendNodeId": n.BackendDOMNodeID}, &q) != nil || len(q.Quads) == 0 {
			continue
		}
		quad := q.Quads[0]
		if len(quad) != 8 {
			continue
		}
		minX, maxX, minY, maxY := quad[0], quad[0], quad[1], quad[1]
		for i := 0; i < 8; i += 2 {
			minX, maxX = min(minX, quad[i]), max(maxX, quad[i])
			minY, maxY = min(minY, quad[i+1]), max(maxY, quad[i+1])
		}
		if maxX-minX < 6 || maxY-minY < 6 || maxX <= 0 || maxY <= 0 || minX >= viewW || minY >= viewH {
			continue
		}
		boxes = append(boxes, imgmark.Box{
			Label: "e" + strconv.FormatInt(n.BackendDOMNodeID, 10),
			X1:    int(minX * sx),
			Y1:    int(minY * sy),
			X2:    int(maxX * sx),
			Y2:    int(maxY * sy),
		})
	}
	return boxes
}

// shrink scales a JPEG down to width by averaging pixel boxes, and encodes it
// at quality 70.
func shrink(raw []byte, width int) ([]byte, error) {
	out, _, _, err := shrinkMeta(raw, width)
	return out, err
}

func shrinkMeta(raw []byte, width int) ([]byte, int, int, error) {
	src, err := jpeg.Decode(bytes.NewReader(raw))
	if err != nil {
		return nil, 0, 0, err
	}
	sb := src.Bounds()
	if sb.Dx() <= width {
		var out bytes.Buffer
		err := jpeg.Encode(&out, src, &jpeg.Options{Quality: 70})
		return out.Bytes(), sb.Dx(), sb.Dy(), err
	}
	height := sb.Dy() * width / sb.Dx()
	dst := image.NewRGBA(image.Rect(0, 0, width, height))
	for y := 0; y < height; y++ {
		y0, y1 := sb.Min.Y+y*sb.Dy()/height, sb.Min.Y+(y+1)*sb.Dy()/height
		for x := 0; x < width; x++ {
			x0, x1 := sb.Min.X+x*sb.Dx()/width, sb.Min.X+(x+1)*sb.Dx()/width
			var r, g, bl, n uint32
			for yy := y0; yy < max(y1, y0+1); yy++ {
				for xx := x0; xx < max(x1, x0+1); xx++ {
					cr, cg, cb, _ := src.At(xx, yy).RGBA()
					r, g, bl, n = r+cr, g+cg, bl+cb, n+1
				}
			}
			i := dst.PixOffset(x, y)
			dst.Pix[i], dst.Pix[i+1], dst.Pix[i+2], dst.Pix[i+3] = uint8(r/n>>8), uint8(g/n>>8), uint8(bl/n>>8), 255
		}
	}
	var out bytes.Buffer
	err = jpeg.Encode(&out, dst, &jpeg.Options{Quality: 70})
	return out.Bytes(), width, height, err
}
