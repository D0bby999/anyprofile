// SPDX-License-Identifier: AGPL-3.0-or-later

// SPDX-License-Identifier: AGPL-3.0-or-later

package realtime

import (
	"math"
	"math/bits"
	"sync"
	"time"
)

const (
	defaultStaticThresh = 12
	defaultWindowN      = 12
	minWindowN          = 8
	maxWindowN          = 16
	defaultHashDiffBits = 2
)

// Perceptor runs inverted temporal HUD masking, zone-grid masked dHash,
// modal popup jump detection, and HSV red-badge density probing.
type Perceptor struct {
	deviceID     string
	windowN      int
	staticThresh uint8

	mu               sync.Mutex
	staticMask       []bool
	minBuf           []byte
	maxBuf           []byte
	prevHashes       map[string]uint64
	prevCenterStatic float64
	prevCenterGrad   float64
	hasPrevCenter    bool
}

// NewPerceptor creates a Perceptor with temporal window N in [8, 16] and static threshold.
func NewPerceptor(deviceID string, windowN int, staticThresh uint8) *Perceptor {
	if windowN < minWindowN {
		windowN = defaultWindowN
	} else if windowN > maxWindowN {
		windowN = maxWindowN
	}
	if staticThresh == 0 {
		staticThresh = defaultStaticThresh
	}
	return &Perceptor{
		deviceID:     deviceID,
		windowN:      windowN,
		staticThresh: staticThresh,
		prevHashes:   make(map[string]uint64, len(AllZones)),
	}
}

// ZoneRect returns the pixel bounds for a named HUD zone in a (w, h) frame.
func ZoneRect(zone ZoneID, w, h int) Rect {
	switch zone {
	case ZoneTopBar:
		return Rect{X: 0, Y: 0, W: w, H: max(1, h*12/100)}
	case ZoneBottomDock:
		y0 := h * 85 / 100
		return Rect{X: 0, Y: y0, W: w, H: max(1, h-y0)}
	case ZoneLeftStrip:
		y0, y1 := h*12/100, h*85/100
		return Rect{X: 0, Y: y0, W: max(1, w*15/100), H: max(1, y1-y0)}
	case ZoneRightStrip:
		x0 := w * 85 / 100
		y0, y1 := h*12/100, h*85/100
		return Rect{X: x0, Y: y0, W: max(1, w-x0), H: max(1, y1-y0)}
	case ZoneCenterModal:
		x0, x1 := w*15/100, w*85/100
		y0, y1 := h*20/100, h*80/100
		return Rect{X: x0, Y: y0, W: max(1, x1-x0), H: max(1, y1-y0)}
	default: // ZoneFullHUD
		return Rect{X: 0, Y: 0, W: w, H: h}
	}
}

// Process evaluates a temporal window of frames (oldest to newest) and returns
// a FrameEvent for the latest frame.
func (p *Perceptor) Process(frames []*FrameSample, stateEpoch uint64, captureMS float64) FrameEvent {
	start := time.Now()
	ev := FrameEvent{
		DeviceID:   p.deviceID,
		StateEpoch: stateEpoch,
		ZoneHashes: make(map[string]uint64, len(AllZones)),
		RedBadges:  make(map[string]float32, len(AllZones)),
		CaptureMS:  captureMS,
	}
	if len(frames) == 0 {
		return ev
	}

	latest := frames[len(frames)-1]
	w, h := latest.Width, latest.Height
	ev.Seq = latest.Seq
	ev.PtsNS = latest.PtsNS
	if w <= 0 || h <= 0 || len(latest.YPlane) < w*h {
		return ev
	}

	if len(frames) > p.windowN {
		frames = frames[len(frames)-p.windowN:]
	}

	p.mu.Lock()
	defer p.mu.Unlock()

	mask := p.computeStaticMaskLocked(frames, w, h)

	for _, zone := range AllZones {
		zr := ZoneRect(zone, w, h)
		hVal := maskedZoneDHash(latest.YPlane, mask, w, h, zr)
		ev.ZoneHashes[zone] = hVal

		prev, hadPrev := p.prevHashes[zone]
		if !hadPrev || bits.OnesCount64(hVal^prev) > defaultHashDiffBits {
			ev.ChangedZones = append(ev.ChangedZones, zone)
		}
		if len(latest.RGBA) >= w*h*4 {
			ev.RedBadges[zone] = redBadgeDensity(latest.RGBA, w, h, zr)
		}
	}

	// Popup/modal jump detection: sudden stabilization + spatial gradient jump in center_modal.
	centerRect := ZoneRect(ZoneCenterModal, w, h)
	centerStatic := zoneStaticRatio(mask, w, h, centerRect)
	centerGrad := zoneSpatialGradient(latest.YPlane, w, h, centerRect)
	if p.hasPrevCenter {
		prevCenterHash := p.prevHashes[ZoneCenterModal]
		curCenterHash := ev.ZoneHashes[ZoneCenterModal]
		hashJump := bits.OnesCount64(curCenterHash^prevCenterHash) > 4
		stabilized := centerStatic >= 0.65 && (centerStatic-p.prevCenterStatic) >= 0.15
		gradJump := math.Abs(centerGrad-p.prevCenterGrad) >= 6.0
		if hashJump && ((stabilized && gradJump) || (centerStatic >= 0.75 && gradJump && (centerGrad-p.prevCenterGrad) >= 6.0)) {
			ev.PopupAlert = true
		}
	}
	p.prevCenterStatic = centerStatic
	p.prevCenterGrad = centerGrad
	p.hasPrevCenter = true

	for _, zone := range AllZones {
		p.prevHashes[zone] = ev.ZoneHashes[zone]
	}

	ev.PerceptMS = float64(time.Since(start).Microseconds()) / 1000.0
	return ev
}

// computeStaticMaskLocked computes inverted temporal HUD masking:
// staticMask[i] = (maxY - minY) < staticThresh across N frames (SIMD accelerated).
func (p *Perceptor) computeStaticMaskLocked(frames []*FrameSample, w, h int) []bool {
	n := w * h
	if len(p.staticMask) != n {
		p.staticMask = make([]bool, n)
		p.minBuf = make([]byte, n)
		p.maxBuf = make([]byte, n)
	}
	mask := p.staticMask
	if len(frames) < 2 || n == 0 || len(frames[0].YPlane) < n {
		for i := range mask {
			mask[i] = true
		}
		return mask
	}
	computeStaticMaskSIMD(frames, n, p.staticThresh, p.minBuf, p.maxBuf, mask)
	return mask
}

// maskedZoneDHash computes a 64-bit dHash over static pixels in rect,
// falling back to all pixels if static pixel coverage is below 10%.
func maskedZoneDHash(yPlane []byte, mask []bool, w, h int, r Rect) uint64 {
	x0 := max(0, r.X)
	y0 := max(0, r.Y)
	x1 := min(w, r.X+r.W)
	y1 := min(h, r.Y+r.H)
	zw, zh := x1-x0, y1-y0
	if zw <= 0 || zh <= 0 {
		return 0
	}

	useMask := zoneStaticRatio(mask, w, h, r) >= 0.10

	var grid [8][9]uint8
	for row := 0; row < 8; row++ {
		cy0 := y0 + row*zh/8
		cy1 := y0 + (row+1)*zh/8
		if cy1 <= cy0 {
			cy1 = min(y1, cy0+1)
		}
		for col := 0; col < 9; col++ {
			cx0 := x0 + col*zw/9
			cx1 := x0 + (col+1)*zw/9
			if cx1 <= cx0 {
				cx1 = min(x1, cx0+1)
			}
			var sum, cnt uint64
			var allSum, allCnt uint64
			for y := cy0; y < cy1; y++ {
				rowOff := y * w
				for x := cx0; x < cx1; x++ {
					idx := rowOff + x
					v := uint64(yPlane[idx])
					allSum += v
					allCnt++
					if useMask && mask[idx] {
						sum += v
						cnt++
					}
				}
			}
			if cnt > 0 {
				grid[row][col] = uint8(sum / cnt)
			} else if allCnt > 0 {
				grid[row][col] = uint8(allSum / allCnt)
			}
		}
	}

	var hash uint64
	var bit uint
	for row := 0; row < 8; row++ {
		for col := 0; col < 8; col++ {
			if grid[row][col] > grid[row][col+1] {
				hash |= 1 << bit
			}
			bit++
		}
	}
	return hash
}

func zoneStaticRatio(mask []bool, w, h int, r Rect) float64 {
	x0, y0 := max(0, r.X), max(0, r.Y)
	x1, y1 := min(w, r.X+r.W), min(h, r.Y+r.H)
	total := (x1 - x0) * (y1 - y0)
	if total <= 0 || len(mask) < w*h {
		return 0
	}
	var staticCnt int
	for y := y0; y < y1; y++ {
		rowOff := y * w
		for x := x0; x < x1; x++ {
			if mask[rowOff+x] {
				staticCnt++
			}
		}
	}
	return float64(staticCnt) / float64(total)
}

func zoneSpatialGradient(yPlane []byte, w, h int, r Rect) float64 {
	x0, y0 := max(0, r.X), max(0, r.Y)
	x1, y1 := min(w-1, r.X+r.W-1), min(h-1, r.Y+r.H-1)
	if x1 <= x0 || y1 <= y0 {
		return 0
	}
	var sum int64
	var cnt int64
	for y := y0; y < y1; y += 2 {
		rowOff := y * w
		nextRow := (y + 1) * w
		for x := x0; x < x1; x += 2 {
			c := int(yPlane[rowOff+x])
			gx := int(yPlane[rowOff+x+1]) - c
			if gx < 0 {
				gx = -gx
			}
			gy := int(yPlane[nextRow+x]) - c
			if gy < 0 {
				gy = -gy
			}
			sum += int64(gx + gy)
			cnt += 2
		}
	}
	if cnt == 0 {
		return 0
	}
	return float64(sum) / float64(cnt)
}

// redBadgeDensity computes the fraction of saturated red notification-badge pixels in rect.
func redBadgeDensity(rgba []byte, w, h int, r Rect) float32 {
	x0, y0 := max(0, r.X), max(0, r.Y)
	x1, y1 := min(w, r.X+r.W), min(h, r.Y+r.H)
	if x1 <= x0 || y1 <= y0 {
		return 0
	}
	var redCnt, total int
	for y := y0; y < y1; y += 2 {
		rowOff := y * w * 4
		for x := x0; x < x1; x += 2 {
			i := rowOff + x*4
			rf := float64(rgba[i]) / 255.0
			gf := float64(rgba[i+1]) / 255.0
			bf := float64(rgba[i+2]) / 255.0
			cmax := max(rf, max(gf, bf))
			cmin := min(rf, min(gf, bf))
			delta := cmax - cmin
			total++
			if cmax < 0.45 || delta == 0 {
				continue
			}
			sat := delta / cmax
			if sat < 0.65 {
				continue
			}
			// Red hue lies within [-12°, +12°] around 0°/360° (cmax == rf).
			if cmax == rf {
				hue := 60.0 * math.Mod((gf-bf)/delta, 6.0)
				if hue < 0 {
					hue += 360.0
				}
				if hue <= 12.0 || hue >= 348.0 {
					redCnt++
				}
			}
		}
	}
	if total == 0 {
		return 0
	}
	return float32(redCnt) / float32(total)
}

// MatchTemplate performs fast zero-mean normalized cross-correlation (NCC)
// of a grayscale template tpl (tw x th) against yPlane (w x h) within roi.
func MatchTemplate(yPlane []byte, w, h int, roi Rect, tpl []byte, tw, th int) (bestX, bestY int, score float64) {
	if tw <= 0 || th <= 0 || w < tw || h < th || len(yPlane) < w*h || len(tpl) < tw*th {
		return 0, 0, 0
	}
	x0 := max(0, roi.X)
	y0 := max(0, roi.Y)
	x1 := min(w-tw, roi.X+roi.W-tw)
	y1 := min(h-th, roi.Y+roi.H-th)
	if x1 < x0 || y1 < y0 {
		return 0, 0, 0
	}

	n := float64(tw * th)
	var tSum float64
	for i := 0; i < tw*th; i++ {
		tSum += float64(tpl[i])
	}
	tMean := tSum / n
	tZero := make([]float64, tw*th)
	var tVar float64
	for i := 0; i < tw*th; i++ {
		d := float64(tpl[i]) - tMean
		tZero[i] = d
		tVar += d * d
	}
	if tVar < 1e-9 {
		return x0, y0, 0
	}
	tNorm := math.Sqrt(tVar)

	evalAt := func(px, py int) float64 {
		var iSum, iSq, dot float64
		for ty := 0; ty < th; ty++ {
			imgRow := (py+ty)*w + px
			tplRow := ty * tw
			for tx := 0; tx < tw; tx++ {
				iv := float64(yPlane[imgRow+tx])
				iSum += iv
				iSq += iv * iv
				dot += iv * tZero[tplRow+tx]
			}
		}
		iVar := iSq - (iSum*iSum)/n
		if iVar < 1e-9 {
			return 0
		}
		return dot / (math.Sqrt(iVar) * tNorm)
	}

	bestScore := -1.0
	bestX, bestY = x0, y0
	searchArea := (x1 - x0 + 1) * (y1 - y0 + 1)
	step := 1
	if searchArea > 2500 {
		step = 2
	}

	for py := y0; py <= y1; py += step {
		for px := x0; px <= x1; px += step {
			if s := evalAt(px, py); s > bestScore {
				bestScore = s
				bestX, bestY = px, py
			}
		}
	}

	if step > 1 {
		rx0, rx1 := max(x0, bestX-step), min(x1, bestX+step)
		ry0, ry1 := max(y0, bestY-step), min(y1, bestY+step)
		for py := ry0; py <= ry1; py++ {
			for px := rx0; px <= rx1; px++ {
				if s := evalAt(px, py); s > bestScore {
					bestScore = s
					bestX, bestY = px, py
				}
			}
		}
	}

	if bestScore < 0 {
		bestScore = 0
	}
	return bestX, bestY, bestScore
}
