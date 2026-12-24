// SPDX-License-Identifier: AGPL-3.0-or-later

// SPDX-License-Identifier: AGPL-3.0-or-later

package realtime

import (
	"context"
	"fmt"
	"math"
	"math/rand/v2"
	"slices"
	"strings"
	"sync"
	"sync/atomic"
	"testing"
	"time"
)

type mockTouchDriver struct {
	w, h        int
	cancelCount atomic.Int64
	downCh      chan struct{}

	mu     sync.Mutex
	isDown bool
	taps   [][2]int
}

func newMockTouchDriver(w, h int) *mockTouchDriver {
	return &mockTouchDriver{
		w:      w,
		h:      h,
		downCh: make(chan struct{}, 1),
	}
}

func (d *mockTouchDriver) RawTouch(_ context.Context, pointers string) error {
	p := strings.TrimSpace(pointers)
	d.mu.Lock()
	if p == "" {
		d.isDown = false
		d.mu.Unlock()
		return nil
	}
	wasDown := d.isDown
	var id, x, y int
	if !wasDown {
		d.isDown = true
		if _, err := fmt.Sscanf(p, "%d:%d:%d", &id, &x, &y); err == nil {
			d.taps = append(d.taps, [2]int{x, y})
		}
	}
	d.mu.Unlock()
	if !wasDown {
		select {
		case d.downCh <- struct{}{}:
		default:
		}
	}
	return nil
}

func (d *mockTouchDriver) CancelTouch(_ context.Context) error {
	d.mu.Lock()
	d.isDown = false
	d.mu.Unlock()
	d.cancelCount.Add(1)
	return nil
}

func (d *mockTouchDriver) ScreenSize() (int, int) {
	return d.w, d.h
}

func (d *mockTouchDriver) drainDown() {
	for {
		select {
		case <-d.downCh:
		default:
			return
		}
	}
}

func (d *mockTouchDriver) recordedTaps() [][2]int {
	d.mu.Lock()
	defer d.mu.Unlock()
	out := make([][2]int, len(d.taps))
	copy(out, d.taps)
	return out
}

func TestInvertedHUDMaskSuppresses3DNoise(t *testing.T) {
	const (
		w       = 640
		h       = 360
		windowN = 12
	)

	ring := NewMockRing(w, h)
	defer ring.Close()

	perceptor := NewPerceptor("test-dev-hud", windowN, defaultStaticThresh)
	rng := rand.New(rand.NewPCG(42, 99))

	topRect := ZoneRect(ZoneTopBar, w, h)
	bottomRect := ZoneRect(ZoneBottomDock, w, h)
	centerRect := ZoneRect(ZoneCenterModal, w, h)

	makeFrame := func(withPopup bool) []byte {
		y := make([]byte, w*h)
		for i := range y {
			y[i] = byte(rng.Uint32() & 0xFF)
		}
		for py := topRect.Y; py < topRect.Y+topRect.H; py++ {
			row := py * w
			for px := topRect.X; px < topRect.X+topRect.W; px++ {
				y[row+px] = byte((px*3 + py*7) % 251)
			}
		}
		for py := bottomRect.Y; py < bottomRect.Y+bottomRect.H; py++ {
			row := py * w
			for px := bottomRect.X; px < bottomRect.X+bottomRect.W; px++ {
				y[row+px] = byte((px*5 + py*11 + 40) % 251)
			}
		}
		if withPopup {
			midX := centerRect.X + centerRect.W/2
			for py := centerRect.Y; py < centerRect.Y+centerRect.H; py++ {
				row := py * w
				for px := centerRect.X; px < centerRect.X+centerRect.W; px++ {
					switch {
					case py < centerRect.Y+16 || py >= centerRect.Y+centerRect.H-16 ||
						px < centerRect.X+16 || px >= centerRect.X+centerRect.W-16:
						y[row+px] = 20
					case px < midX:
						y[row+px] = 235
					default:
						y[row+px] = 45
					}
				}
			}
		}
		return y
	}

	var baseTopHash, baseBottomHash uint64
	for i := 0; i < 16; i++ {
		ring.PushSynthetic(makeFrame(false), nil)
		ev := perceptor.Process(ring.SnapshotWindow(windowN), 1, 0.5)
		if i == 0 {
			baseTopHash = ev.ZoneHashes[ZoneTopBar]
			baseBottomHash = ev.ZoneHashes[ZoneBottomDock]
			continue
		}
		if got := ev.ZoneHashes[ZoneTopBar]; got != baseTopHash {
			t.Fatalf("frame %d: top_bar hash drifted: got 0x%x, want 0x%x", i, got, baseTopHash)
		}
		if got := ev.ZoneHashes[ZoneBottomDock]; got != baseBottomHash {
			t.Fatalf("frame %d: bottom_dock hash drifted: got 0x%x, want 0x%x", i, got, baseBottomHash)
		}
		if slices.Contains(ev.ChangedZones, ZoneTopBar) {
			t.Fatalf("frame %d: false wake on top_bar", i)
		}
		if slices.Contains(ev.ChangedZones, ZoneBottomDock) {
			t.Fatalf("frame %d: false wake on bottom_dock", i)
		}
	}

	popupDetected := false
	for f := 1; f <= 3; f++ {
		ring.PushSynthetic(makeFrame(true), nil)
		ev := perceptor.Process(ring.SnapshotWindow(windowN), 1, 0.5)
		if ev.ZoneHashes[ZoneTopBar] != baseTopHash || ev.ZoneHashes[ZoneBottomDock] != baseBottomHash {
			t.Fatalf("popup frame %d: static HUD zone hashes changed unexpectedly", f)
		}
		if ev.PopupAlert || slices.Contains(ev.ChangedZones, ZoneCenterModal) {
			popupDetected = true
			break
		}
	}
	if !popupDetected {
		t.Fatal("sudden center_modal popup was not detected within 3 frames")
	}
}

func TestTemplateMatchFindsIcon(t *testing.T) {
	const (
		w, h    = 640, 360
		tw, th  = 24, 24
		targetX = 213
		targetY = 147
	)

	rng := rand.New(rand.NewPCG(7, 13))
	yPlane := make([]byte, w*h)
	for py := 0; py < h; py++ {
		for px := 0; px < w; px++ {
			yPlane[py*w+px] = byte(60 + rng.IntN(40))
		}
	}

	// Build a high-contrast synthetic 24x24 target icon with smooth ring + center structure.
	tpl := make([]byte, tw*th)
	cx, cy := float64(tw-1)/2.0, float64(th-1)/2.0
	for ty := 0; ty < th; ty++ {
		for tx := 0; tx < tw; tx++ {
			r := math.Hypot(float64(tx)-cx, float64(ty)-cy)
			var val byte
			switch {
			case r <= 3.5:
				val = 245
			case r <= 7.0:
				val = 30
			case r <= 10.5:
				val = 220
			default:
				val = 25
			}
			tpl[ty*tw+tx] = val
		}
	}

	// Embed the icon into yPlane at an odd coordinate to exercise coarse-to-fine refinement.
	for ty := 0; ty < th; ty++ {
		copy(yPlane[(targetY+ty)*w+targetX:(targetY+ty)*w+targetX+tw], tpl[ty*tw:(ty+1)*tw])
	}

	roi := Rect{X: 100, Y: 80, W: 240, H: 180}
	gotX, gotY, score := MatchTemplate(yPlane, w, h, roi, tpl, tw, th)

	dx := gotX - targetX
	if dx < 0 {
		dx = -dx
	}
	dy := gotY - targetY
	if dy < 0 {
		dy = -dy
	}
	if dx > 1 || dy > 1 {
		t.Fatalf("MatchTemplate located (%d,%d), want within +-1px of (%d,%d) (score=%.4f)",
			gotX, gotY, targetX, targetY, score)
	}
	if score <= 0.95 {
		t.Fatalf("MatchTemplate score=%.4f, want > 0.95", score)
	}
}

func TestActuatorBargeInCancelUnder12ms(t *testing.T) {
	drv := newMockTouchDriver(640, 360)
	ring := NewMockRing(640, 360)
	defer ring.Close()

	act := NewActuator("test-dev-bargein", drv, ring)
	defer act.Close()

	swipeStep := []ChunkStep{
		{
			Action:     "swipe",
			X:          100,
			Y:          180,
			X2:         540,
			Y2:         180,
			DurationMS: 400,
		},
	}

	const iterations = 50
	for i := 0; i < iterations; i++ {
		drv.drainDown()
		beforeEpoch := act.StateEpoch()
		beforeCancels := drv.cancelCount.Load()

		// On even iterations, submit a second concurrent swipe sharing beforeEpoch
		// to verify both in-flight and queued chunks abort cleanly on barge-in.
		numChunks := 1
		if i%2 == 0 {
			numChunks = 2
		}

		resCh := make(chan ChunkResult, numChunks)
		var wg sync.WaitGroup
		for j := 0; j < numChunks; j++ {
			wg.Add(1)
			go func() {
				defer wg.Done()
				res := act.ExecuteChunk(context.Background(), beforeEpoch, swipeStep, true, nil)
				resCh <- res
			}()
		}

		select {
		case <-drv.downCh:
		case <-time.After(2 * time.Second):
			t.Fatalf("iter %d: timed out waiting for swipe touch-down", i)
		}

		cancelMS, err := act.BargeInCancel("popup_barge_in")
		if err != nil {
			t.Fatalf("iter %d: BargeInCancel error: %v", i, err)
		}
		if cancelMS >= 12.0 {
			t.Fatalf("iter %d: cancel latency %.3fms >= 12ms", i, cancelMS)
		}

		wg.Wait()
		close(resCh)

		for res := range resCh {
			if !res.Aborted {
				t.Fatalf("iter %d: expected Aborted=true, got %+v", i, res)
			}
		}
		if gotEpoch := act.StateEpoch(); gotEpoch <= beforeEpoch {
			t.Fatalf("iter %d: stateEpoch did not bump: before=%d after=%d", i, beforeEpoch, gotEpoch)
		}
		if gotCancels := drv.cancelCount.Load(); gotCancels <= beforeCancels {
			t.Fatalf("iter %d: CancelTouch was not called (before=%d after=%d)", i, beforeCancels, gotCancels)
		}
	}
}

func TestFFittsAndInner70PercentBox(t *testing.T) {
	drv := newMockTouchDriver(640, 360)
	act := NewActuator("test-dev-fitts", drv, nil)

	const (
		cx, cy     = 320, 180
		boxW, boxH = 100, 80
	)
	halfX := int(math.Round(float64(boxW) * (gaussianInnerFraction / 2.0)))
	halfY := int(math.Round(float64(boxH) * (gaussianInnerFraction / 2.0)))

	// Verify end-to-end ExecuteChunk taps stay within the inner 70% bounding box.
	tapSteps := make([]ChunkStep, 8)
	for i := range tapSteps {
		tapSteps[i] = ChunkStep{
			Action:     "tap",
			X:          cx,
			Y:          cy,
			BoxW:       boxW,
			BoxH:       boxH,
			DurationMS: 1,
		}
	}
	res := act.ExecuteChunk(context.Background(), act.StateEpoch(), tapSteps, true, nil)
	if res.Aborted || res.Completed != len(tapSteps) {
		t.Fatalf("tap chunk failed: %+v", res)
	}
	for i, pt := range drv.recordedTaps() {
		if pt[0] < cx-halfX || pt[0] > cx+halfX || pt[1] < cy-halfY || pt[1] > cy+halfY {
			t.Fatalf("tap %d (%d,%d) outside inner 70%% box [%d..%d, %d..%d]",
				i, pt[0], pt[1], cx-halfX, cx+halfX, cy-halfY, cy+halfY)
		}
	}

	// Stop the actuator goroutine before sampling rng-backed helpers directly (race-clean).
	act.Close()

	unique := make(map[[2]int]struct{})
	for i := 0; i < 1000; i++ {
		tx, ty := act.sampleGaussianPoint(cx, cy, boxW, boxH)
		if tx < cx-halfX || tx > cx+halfX || ty < cy-halfY || ty > cy+halfY {
			t.Fatalf("sample %d (%d,%d) outside inner 70%% box [%d..%d, %d..%d]",
				i, tx, ty, cx-halfX, cx+halfX, cy-halfY, cy+halfY)
		}
		unique[[2]int{tx, ty}] = struct{}{}
	}
	if len(unique) < 20 {
		t.Fatalf("expected meaningful Gaussian tap jitter, got only %d unique points", len(unique))
	}

	// Verify Fitts' Law mean duration scales strictly monotonically with distance.
	dists := []float64{20, 60, 150, 350, 700}
	const (
		width   = 48.0
		samples = 500
	)
	var prevMean float64
	for i, d := range dists {
		var sum int
		for s := 0; s < samples; s++ {
			sum += act.fittsDurationMS(d, width)
		}
		mean := float64(sum) / float64(samples)
		if i > 0 && mean <= prevMean {
			t.Fatalf("Fitts' Law mean duration not monotonic: dist=%.0f mean=%.2fms <= prev=%.2fms",
				d, mean, prevMean)
		}
		prevMean = mean
	}
}
