// SPDX-License-Identifier: AGPL-3.0-or-later

package realtime

import (
	"context"
	"crypto/sha256"
	"encoding/binary"
	"fmt"
	"math"
	"math/rand/v2"
	"sync"
	"sync/atomic"
	"time"
)

const (
	actuatorTick          = 8 * time.Millisecond
	finalityWaitMax       = 150 * time.Millisecond
	fittsA                = 80.0
	fittsB                = 110.0
	fittsNoiseSD          = 15.0
	minGestureDurationMS  = 45
	maxGestureDurationMS  = 1500
	maxDelayMS            = 10_000
	maxTapHoldMS          = 3_000
	maxWaitMS             = 30_000
	defaultTapHoldMS      = 42
	defaultTargetWidthPX  = 48
	gaussianInnerFraction = 0.70
)

// StepObserver receives per-step lifecycle callbacks before and after each ChunkStep.
type StepObserver func(stepIdx int, step ChunkStep, before bool, err error)

type chunkJob struct {
	id              uint64
	enqueuedEpoch   uint64
	ctx             context.Context
	expectedEpoch   uint64
	steps           []ChunkStep
	abortOnMismatch bool
	checkPrecond    func(ChunkStep) bool
	observer        StepObserver
	reply           chan ChunkResult
}

// Actuator serializes natural touch gestures on a dedicated goroutine per VM,
// with high-priority barge-in cancellation and speculative finality checks.
type Actuator struct {
	driver      TouchDriver
	ring        *Ring
	rng         *rand.Rand
	stateEpoch  atomic.Uint64
	nextJobID   atomic.Uint64
	activeJobID atomic.Uint64

	gestureCh chan chunkJob
	cancelCh  chan struct{}
	stopCh    chan struct{}
	closeOnce sync.Once
	done      chan struct{}

	lastX, lastY int
	hasLastPos   bool
}

// NewActuator starts a dedicated actuator goroutine seeded deterministically by deviceID.
func NewActuator(deviceID string, driver TouchDriver, ring *Ring) *Actuator {
	sum := sha256.Sum256([]byte("anyprofile-rt-actuator:" + deviceID))
	s1 := binary.LittleEndian.Uint64(sum[0:8])
	s2 := binary.LittleEndian.Uint64(sum[8:16])
	a := &Actuator{
		driver:    driver,
		ring:      ring,
		rng:       rand.New(rand.NewPCG(s1, s2)),
		gestureCh: make(chan chunkJob, 4),
		cancelCh:  make(chan struct{}, 1),
		stopCh:    make(chan struct{}),
		done:      make(chan struct{}),
	}
	a.stateEpoch.Store(1)
	go a.run()
	return a
}

// StateEpoch returns the current monotonic state epoch.
func (a *Actuator) StateEpoch() uint64 {
	return a.stateEpoch.Load()
}

// Close shuts down the actuator goroutine.
func (a *Actuator) Close() {
	a.closeOnce.Do(func() {
		close(a.stopCh)
		<-a.done
	})
}

// ExecuteChunk queues an action chunk on the VM's actuator goroutine and waits for completion.
func (a *Actuator) ExecuteChunk(
	ctx context.Context,
	expectedEpoch uint64,
	steps []ChunkStep,
	abortOnMismatch bool,
	checkPrecond func(ChunkStep) bool,
) ChunkResult {
	return a.ExecuteChunkObserved(ctx, expectedEpoch, steps, abortOnMismatch, checkPrecond, nil)
}

// ExecuteChunkObserved is like ExecuteChunk with an optional per-step lifecycle callback.
func (a *Actuator) ExecuteChunkObserved(
	ctx context.Context,
	expectedEpoch uint64,
	steps []ChunkStep,
	abortOnMismatch bool,
	checkPrecond func(ChunkStep) bool,
	observer StepObserver,
) ChunkResult {
	job := chunkJob{
		id:              a.nextJobID.Add(1),
		enqueuedEpoch:   a.stateEpoch.Load(),
		ctx:             ctx,
		expectedEpoch:   expectedEpoch,
		steps:           steps,
		abortOnMismatch: abortOnMismatch,
		checkPrecond:    checkPrecond,
		observer:        observer,
		reply:           make(chan ChunkResult, 1),
	}
	select {
	case <-a.stopCh:
		return ChunkResult{Aborted: true, AbortReason: "actuator_closed", StateEpoch: a.stateEpoch.Load()}
	case <-ctx.Done():
		return ChunkResult{Aborted: true, AbortReason: "context_cancelled", StateEpoch: a.stateEpoch.Load()}
	case a.gestureCh <- job:
	}

	select {
	case res := <-job.reply:
		return res
	case <-ctx.Done():
		// Only barge-in cancel if this exact job is actively executing; never kill another caller's job.
		if a.activeJobID.Load() == job.id {
			_, _ = a.BargeInCancel("context_cancelled")
		}
		return ChunkResult{Aborted: true, AbortReason: "context_cancelled", StateEpoch: a.stateEpoch.Load()}
	case <-a.stopCh:
		return ChunkResult{Aborted: true, AbortReason: "actuator_closed", StateEpoch: a.stateEpoch.Load()}
	}
}

// BargeInCancel immediately bumps stateEpoch, signals the high-priority cancel
// channel, and releases any active touch contact on the driver.
func (a *Actuator) BargeInCancel(mode string) (float64, error) {
	start := time.Now()
	a.stateEpoch.Add(1)
	select {
	case a.cancelCh <- struct{}{}:
	default:
	}
	cctx, cancel := context.WithTimeout(context.Background(), 200*time.Millisecond)
	defer cancel()
	err := a.driver.CancelTouch(cctx)
	return float64(time.Since(start).Microseconds()) / 1000.0, err
}

func (a *Actuator) run() {
	defer close(a.done)
	for {
		select {
		case <-a.stopCh:
			return
		case <-a.cancelCh:
			// Drain stale cancellation signals between chunks.
		case job := <-a.gestureCh:
			res := a.execJob(job)
			job.reply <- res
		}
	}
}

func (a *Actuator) drainCancel() {
	for {
		select {
		case <-a.cancelCh:
		default:
			return
		}
	}
}

func (a *Actuator) execJob(job chunkJob) ChunkResult {
	start := time.Now()
	if job.ctx.Err() != nil {
		return ChunkResult{
			Aborted:     true,
			AbortReason: "context_cancelled",
			StateEpoch:  a.stateEpoch.Load(),
			ElapsedMS:   elapsedMS(start),
		}
	}
	a.activeJobID.Store(job.id)
	defer a.activeJobID.CompareAndSwap(job.id, 0)

	curEpoch := a.stateEpoch.Load()
	if curEpoch != job.enqueuedEpoch {
		// A barge-in arrived while this job was queued; do not swallow it.
		a.drainCancel()
		if job.expectedEpoch != 0 && curEpoch != job.expectedEpoch && job.abortOnMismatch {
			return ChunkResult{
				Aborted:     true,
				AbortReason: "epoch_mismatch",
				StateEpoch:  curEpoch,
				ElapsedMS:   elapsedMS(start),
			}
		}
		return ChunkResult{
			Aborted:     true,
			AbortReason: "cancelled",
			StateEpoch:  curEpoch,
			ElapsedMS:   elapsedMS(start),
		}
	}
	a.drainCancel()

	if job.expectedEpoch != 0 && curEpoch != job.expectedEpoch && job.abortOnMismatch {
		return ChunkResult{
			Aborted:     true,
			AbortReason: "epoch_mismatch",
			StateEpoch:  curEpoch,
			ElapsedMS:   elapsedMS(start),
		}
	}

	completed := 0
	for i, step := range job.steps {
		if reason := a.checkInterrupt(job.ctx, job.expectedEpoch, job.abortOnMismatch); reason != "" {
			return ChunkResult{
				Completed:   completed,
				Aborted:     true,
				AbortReason: reason,
				StateEpoch:  a.stateEpoch.Load(),
				ElapsedMS:   elapsedMS(start),
			}
		}

		// Speculative finality boundary: if a precondition is set and not yet met,
		// wait up to 150ms for 2 stable frames while polling cancelCh every 8ms.
		if job.checkPrecond != nil && (step.PrecondZone != "" || step.TemplateName != "") {
			if !a.waitPrecondFinality(job.ctx, step, job.checkPrecond) {
				reason := "precond_failed"
				if a.isCancelled(job.ctx) {
					reason = "cancelled"
				}
				return ChunkResult{
					Completed:   completed,
					Aborted:     true,
					AbortReason: reason,
					StateEpoch:  a.stateEpoch.Load(),
					ElapsedMS:   elapsedMS(start),
				}
			}
		}

		if step.DelayMS > 0 {
			delayMS := min(step.DelayMS, maxDelayMS)
			if !a.sleepTicks(job.ctx, time.Duration(delayMS)*time.Millisecond) {
				return ChunkResult{
					Completed:   completed,
					Aborted:     true,
					AbortReason: "cancelled",
					StateEpoch:  a.stateEpoch.Load(),
					ElapsedMS:   elapsedMS(start),
				}
			}
		}

		if job.observer != nil {
			job.observer(i, step, true, nil)
		}

		var err error
		switch step.Action {
		case "tap":
			err = a.execTap(job.ctx, step)
		case "swipe":
			err = a.execSwipe(job.ctx, step)
		case "wait":
			durMS := min(max(0, step.DurationMS), maxWaitMS)
			if !a.sleepTicks(job.ctx, time.Duration(durMS)*time.Millisecond) {
				if job.observer != nil {
					job.observer(i, step, false, context.Canceled)
				}
				return ChunkResult{
					Completed:   completed,
					Aborted:     true,
					AbortReason: "cancelled",
					StateEpoch:  a.stateEpoch.Load(),
					ElapsedMS:   elapsedMS(start),
				}
			}
		default:
			err = fmt.Errorf("unknown_action:%s", step.Action)
			if job.observer != nil {
				job.observer(i, step, false, err)
			}
			return ChunkResult{
				Completed:   completed,
				Aborted:     true,
				AbortReason: "unknown_action:" + step.Action,
				StateEpoch:  a.stateEpoch.Load(),
				ElapsedMS:   elapsedMS(start),
			}
		}
		if err != nil {
			cctx, ccancel := context.WithTimeout(context.Background(), 200*time.Millisecond)
			_ = a.driver.CancelTouch(cctx)
			ccancel()
			if job.observer != nil {
				job.observer(i, step, false, err)
			}
			reason := err.Error()
			if a.isCancelled(job.ctx) {
				reason = "cancelled"
			}
			return ChunkResult{
				Completed:   completed,
				Aborted:     true,
				AbortReason: reason,
				StateEpoch:  a.stateEpoch.Load(),
				ElapsedMS:   elapsedMS(start),
			}
		}
		if job.observer != nil {
			job.observer(i, step, false, nil)
		}
		completed++
	}

	return ChunkResult{
		Completed:  completed,
		StateEpoch: a.stateEpoch.Load(),
		ElapsedMS:  elapsedMS(start),
	}
}

func (a *Actuator) checkInterrupt(ctx context.Context, expectedEpoch uint64, abortOnMismatch bool) string {
	select {
	case <-a.stopCh:
		return "actuator_closed"
	case <-a.cancelCh:
		return "cancelled"
	case <-ctx.Done():
		return "context_cancelled"
	default:
	}
	if abortOnMismatch && expectedEpoch != 0 && a.stateEpoch.Load() != expectedEpoch {
		return "epoch_mismatch"
	}
	return ""
}

func (a *Actuator) isCancelled(ctx context.Context) bool {
	select {
	case <-a.stopCh:
		return true
	case <-a.cancelCh:
		return true
	case <-ctx.Done():
		return true
	default:
		return false
	}
}

func (a *Actuator) waitPrecondFinality(ctx context.Context, step ChunkStep, check func(ChunkStep) bool) bool {
	if check(step) {
		return true
	}
	deadline := time.Now().Add(finalityWaitMax)
	var lastSeq uint64
	stableCount := 0
	ticker := time.NewTicker(actuatorTick)
	defer ticker.Stop()

	for time.Now().Before(deadline) {
		select {
		case <-a.stopCh:
			return false
		case <-a.cancelCh:
			return false
		case <-ctx.Done():
			return false
		case <-ticker.C:
		}
		if a.ring != nil {
			if seq := a.ring.LatestSeq(); seq != 0 {
				if seq == lastSeq {
					stableCount++
				} else {
					lastSeq = seq
					stableCount = 1
				}
				if stableCount < 2 {
					continue
				}
			}
		}
		if check(step) {
			return true
		}
	}
	return check(step)
}

func (a *Actuator) sleepTicks(ctx context.Context, d time.Duration) bool {
	if d <= 0 {
		return !a.isCancelled(ctx)
	}
	deadline := time.Now().Add(d)
	ticker := time.NewTicker(actuatorTick)
	defer ticker.Stop()
	for {
		if a.isCancelled(ctx) {
			return false
		}
		if !time.Now().Before(deadline) {
			return true
		}
		select {
		case <-a.stopCh:
			return false
		case <-a.cancelCh:
			return false
		case <-ctx.Done():
			return false
		case <-ticker.C:
		}
	}
}

func (a *Actuator) execTap(ctx context.Context, step ChunkStep) error {
	tx, ty := a.sampleGaussianPoint(step.X, step.Y, step.BoxW, step.BoxH)
	if a.hasLastPos {
		// Brief natural approach delay scaled by Fitts' Law.
		dist := math.Hypot(float64(tx-a.lastX), float64(ty-a.lastY))
		width := max(defaultTargetWidthPX, minNonZero(step.BoxW, step.BoxH))
		approachMS := a.fittsDurationMS(dist, float64(width)) / 4
		if approachMS > 0 && !a.sleepTicks(ctx, time.Duration(approachMS)*time.Millisecond) {
			return context.Canceled
		}
	}
	if err := a.driver.RawTouch(ctx, fmt.Sprintf("0:%d:%d", tx, ty)); err != nil {
		return err
	}
	holdMS := step.DurationMS
	if holdMS <= 0 {
		holdMS = int(math.Round(float64(defaultTapHoldMS) + a.rng.NormFloat64()*8.0))
		holdMS = max(24, min(holdMS, 95))
	} else {
		holdMS = min(holdMS, maxTapHoldMS)
	}
	if !a.sleepTicks(ctx, time.Duration(holdMS)*time.Millisecond) {
		return context.Canceled
	}
	if err := a.driver.RawTouch(ctx, ""); err != nil {
		return err
	}
	a.lastX, a.lastY, a.hasLastPos = tx, ty, true
	return nil
}

func (a *Actuator) execSwipe(ctx context.Context, step ChunkStep) error {
	x1, y1 := a.sampleGaussianPoint(step.X, step.Y, step.BoxW, step.BoxH)
	x2, y2 := a.sampleGaussianPoint(step.X2, step.Y2, step.BoxW, step.BoxH)

	dx := float64(x2 - x1)
	dy := float64(y2 - y1)
	dist := math.Hypot(dx, dy)

	durMS := step.DurationMS
	if durMS <= 0 {
		width := max(defaultTargetWidthPX, minNonZero(step.BoxW, step.BoxH))
		durMS = a.fittsDurationMS(dist, float64(width))
	}
	durMS = max(minGestureDurationMS, min(durMS, maxGestureDurationMS))

	// Subtle perpendicular arc for natural finger curvature.
	var perpX, perpY float64
	if dist > 1 {
		arc := a.rng.NormFloat64() * min(18.0, dist*0.04)
		perpX = (-dy / dist) * arc
		perpY = (dx / dist) * arc
	}

	if err := a.driver.RawTouch(ctx, fmt.Sprintf("0:%d:%d", x1, y1)); err != nil {
		return err
	}

	totalDur := time.Duration(durMS) * time.Millisecond
	screenW, screenH := a.driver.ScreenSize()
	clampPt := func(x, y int) (int, int) {
		if screenW > 0 {
			x = max(0, min(x, screenW-1))
		} else {
			x = max(0, x)
		}
		if screenH > 0 {
			y = max(0, min(y, screenH-1))
		} else {
			y = max(0, y)
		}
		return x, y
	}
	start := time.Now()
	ticker := time.NewTicker(actuatorTick)
	defer ticker.Stop()

	for {
		select {
		case <-a.stopCh:
			return context.Canceled
		case <-a.cancelCh:
			return context.Canceled
		case <-ctx.Done():
			return ctx.Err()
		case <-ticker.C:
		}
		t := float64(time.Since(start)) / float64(totalDur)
		if t >= 1.0 {
			break
		}
		// 5th-order minimum-jerk profile: s(t) = 10t^3 - 15t^4 + 6t^5
		s := minJerk(t)
		bow := 4.0 * t * (1.0 - t)
		cx, cy := clampPt(
			int(math.Round(float64(x1)+dx*s+perpX*bow)),
			int(math.Round(float64(y1)+dy*s+perpY*bow)),
		)
		if err := a.driver.RawTouch(ctx, fmt.Sprintf("0:%d:%d", cx, cy)); err != nil {
			return err
		}
	}

	if err := a.driver.RawTouch(ctx, ""); err != nil {
		return err
	}
	a.lastX, a.lastY, a.hasLastPos = x2, y2, true
	return nil
}

// fittsDurationMS computes MT = a + b*log2(D/W + 1) + noise.
func (a *Actuator) fittsDurationMS(dist, width float64) int {
	if width < 1 {
		width = defaultTargetWidthPX
	}
	mt := fittsA + fittsB*math.Log2(dist/width+1.0) + a.rng.NormFloat64()*fittsNoiseSD
	return max(minGestureDurationMS, min(int(math.Round(mt)), maxGestureDurationMS))
}

// sampleGaussianPoint samples a 2D Gaussian point constrained to the inner 70% of the target box.
func (a *Actuator) sampleGaussianPoint(cx, cy, boxW, boxH int) (int, int) {
	if boxW <= 0 && boxH <= 0 {
		return a.clampX(cx), a.clampY(cy)
	}
	ox, oy := 0, 0
	if boxW > 0 {
		half := float64(boxW) * (gaussianInnerFraction / 2.0)
		sd := half / 3.0
		v := max(-half, min(half, a.rng.NormFloat64()*sd))
		ox = int(math.Round(v))
	}
	if boxH > 0 {
		half := float64(boxH) * (gaussianInnerFraction / 2.0)
		sd := half / 3.0
		v := max(-half, min(half, a.rng.NormFloat64()*sd))
		oy = int(math.Round(v))
	}
	return a.clampX(cx + ox), a.clampY(cy + oy)
}

func (a *Actuator) clampX(x int) int {
	w, _ := a.driver.ScreenSize()
	if w > 0 {
		return max(0, min(x, w-1))
	}
	return max(0, x)
}

func (a *Actuator) clampY(y int) int {
	_, h := a.driver.ScreenSize()
	if h > 0 {
		return max(0, min(y, h-1))
	}
	return max(0, y)
}

func minJerk(t float64) float64 {
	t3 := t * t * t
	return t3 * (10.0 + t*(-15.0+6.0*t))
}

func minNonZero(a, b int) int {
	switch {
	case a > 0 && b > 0:
		return min(a, b)
	case a > 0:
		return a
	default:
		return b
	}
}

func elapsedMS(start time.Time) float64 {
	return float64(time.Since(start).Microseconds()) / 1000.0
}
