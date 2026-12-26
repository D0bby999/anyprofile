// SPDX-License-Identifier: AGPL-3.0-or-later

package realtime

import (
	"context"
	"fmt"
	"math/rand/v2"
	"testing"
	"time"
)

func TestSIMDHUDMaskSpeedAndAccuracy(t *testing.T) {
	ring := NewMockRing(640, 360)
	percept := NewPerceptor("simd-vm", 16, 12)
	rng := rand.New(rand.NewPCG(7, 13))

	baseY := make([]byte, 640*360)
	for y := 0; y < 360; y++ {
		for x := 0; x < 640; x++ {
			if y < 40 || y >= 310 {
				baseY[y*640+x] = byte((x/4 + y*5) & 0xff)
			}
		}
	}
	for f := 0; f < 16; f++ {
		frame := append([]byte(nil), baseY...)
		for y := 40; y < 310; y++ {
			for x := 0; x < 640; x++ {
				frame[y*640+x] = byte(rng.IntN(256))
			}
		}
		ring.PushSynthetic(frame, nil)
		percept.Process(ring.SnapshotWindow(16), 1, 0.5)
	}

	falseWakes := 0
	var prevTop, prevBot uint64
	t0 := time.Now()
	for f := 0; f < 50; f++ {
		frame := append([]byte(nil), baseY...)
		for y := 40; y < 310; y++ {
			for x := 0; x < 640; x++ {
				frame[y*640+x] = byte(rng.IntN(256))
			}
		}
		ring.PushSynthetic(frame, nil)
		ev := percept.Process(ring.SnapshotWindow(16), 1, 0.5)
		if f > 0 && (ev.ZoneHashes[ZoneTopBar] != prevTop || ev.ZoneHashes[ZoneBottomDock] != prevBot) {
			falseWakes++
		}
		prevTop = ev.ZoneHashes[ZoneTopBar]
		prevBot = ev.ZoneHashes[ZoneBottomDock]
	}
	avgMS := float64(time.Since(t0).Microseconds()) / 50.0 / 1000.0
	t.Logf("SIMD_PERCEPT_AVG_MS=%.3f FALSE_WAKES=%d/50", avgMS, falseWakes)
	if falseWakes != 0 {
		t.Fatalf("expected 0 false wakes, got %d", falseWakes)
	}
}

func TestScaleInvariantKeypointReaim(t *testing.T) {
	// Create a textured 40x40 icon at 1.0x and re-aim it when scaled 1.25x and shifted.
	srcW, srcH := 320, 180
	src := make([]byte, srcW*srcH)
	drawIcon := func(buf []byte, bw, bh, ox, oy int, sc float64) {
		for y := 0; y < int(40*sc); y++ {
			for x := 0; x < int(40*sc); x++ {
				ux := int(float64(x) / sc)
				uy := int(float64(y) / sc)
				var v byte = 20
				if (ux/8+uy/8)%2 == 0 {
					v = 230
				}
				if ux < 4 || uy < 4 || ux >= 36 || uy >= 36 {
					v = 250
				}
				px, py := ox+x, oy+y
				if px >= 0 && px < bw && py >= 0 && py < bh {
					buf[py*bw+px] = v
				}
			}
		}
	}
	drawIcon(src, srcW, srcH, 60, 50, 1.0)
	anchor := ExtractKeypoints(src, srcW, srcH, Rect{X: 56, Y: 46, W: 48, H: 48}, 24)
	if len(anchor.Points) < 4 {
		t.Fatalf("expected >=4 keypoints, got %d", len(anchor.Points))
	}

	dst := make([]byte, srcW*srcH)
	drawIcon(dst, srcW, srcH, 140, 70, 1.25)
	t0 := time.Now()
	bx, by, sc, conf := ReaimKeypoints(dst, srcW, srcH, Rect{X: 110, Y: 50, W: 120, H: 100}, anchor)
	ms := float64(time.Since(t0).Microseconds()) / 1000.0
	t.Logf("KEYPOINT_REAIM_MS=%.2f POS=(%d,%d) SCALE=%.2f CONF=%.2f", ms, bx, by, sc, conf)
	// Expected center of 40*1.25=50 box at (140,70) is ~(165,95).
	if bx < 145 || bx > 185 || by < 75 || by > 115 || conf < 0.3 {
		t.Fatalf("reaim missed target: got (%d,%d) scale=%.2f conf=%.2f", bx, by, sc, conf)
	}
}

func TestHiveMindAutoPruneRemovesDetoursAndNoOps(t *testing.T) {
	hm, err := OpenHiveMind(t.TempDir() + "/hm.db")
	if err != nil {
		t.Fatal(err)
	}
	defer hm.Close()

	receipts := []Receipt{
		{VMID: "acc-1", Seq: 1, ScreenHash: 0x111, PostHash: 0x222, OK: true, ActionJSON: `{"action":"tap","x":100,"y":100}`},
		{VMID: "acc-1", Seq: 2, ScreenHash: 0x222, PostHash: 0x222, OK: true, ActionJSON: `{"action":"tap","x":120,"y":100}`}, // no-op
		{VMID: "acc-1", Seq: 3, ScreenHash: 0x222, PostHash: 0x333, OK: true, ActionJSON: `{"action":"tap","x":200,"y":100}`}, // detour start
		{VMID: "acc-1", Seq: 4, ScreenHash: 0x333, PostHash: 0x222, OK: true, ActionJSON: `{"action":"tap","x":50,"y":50}`},   // detour back to 0x222
		{VMID: "acc-1", Seq: 5, ScreenHash: 0x222, PostHash: 0x444, OK: false, ActionJSON: `{"action":"tap","x":999,"y":999}`},
		{VMID: "acc-1", Seq: 6, ScreenHash: 0x222, PostHash: 0x555, OK: true, ActionJSON: `{"action":"tap","x":300,"y":200}`},
	}
	cap, err := hm.PruneAndCompile(context.Background(), "pruned_skill", "com.igg.android.lordsmobile", receipts, nil,
		func(_ context.Context, steps []SkillStep, _ []Receipt) ([]SkillStep, []string, error) {
			return steps, []string{fmt.Sprintf("system2 verified %d clean steps", len(steps))}, nil
		})
	if err != nil {
		t.Fatal(err)
	}
	if len(cap.Steps) != 2 {
		t.Fatalf("expected 2 clean steps after pruning no-ops/detours/failures, got %d", len(cap.Steps))
	}
	if cap.Version != 2 || len(cap.Tips) == 0 {
		t.Fatalf("expected system2 pruner bump version=2 & tip, got v=%d tips=%v", cap.Version, cap.Tips)
	}
}

func TestActuatorQueuedCancelDoesNotKillActiveJob(t *testing.T) {
	drv := &mockTouchDriver{w: 640, h: 360}
	act := NewActuator("vm-queue-test", drv, nil)
	defer act.Close()

	// Start Job 1 (200ms wait) on the actuator.
	job1Done := make(chan ChunkResult, 1)
	go func() {
		job1Done <- act.ExecuteChunk(context.Background(), 0, []ChunkStep{{Action: "wait", DurationMS: 200}}, false, nil)
	}()
	time.Sleep(30 * time.Millisecond)

	// Queue Job 2 with a 40ms timeout while Job 1 is actively running.
	ctx2, cancel2 := context.WithTimeout(context.Background(), 40*time.Millisecond)
	defer cancel2()
	res2 := act.ExecuteChunk(ctx2, 0, []ChunkStep{{Action: "wait", DurationMS: 50}}, false, nil)
	if !res2.Aborted || res2.AbortReason != "context_cancelled" {
		t.Fatalf("expected queued job2 to abort on context_cancelled, got %+v", res2)
	}

	// Job 1 MUST finish normally and NOT be killed by job2's timeout.
	res1 := <-job1Done
	if res1.Aborted || res1.Completed != 1 {
		t.Fatalf("queued job2 cancel killed active job1: %+v", res1)
	}
}

func TestHubPumpsRingFramesToSubscribers(t *testing.T) {
	hub, err := NewHub("")
	if err != nil {
		t.Fatal(err)
	}
	defer hub.Close()

	drv := &mockTouchDriver{w: 640, h: 360}
	sess, err := hub.EnsureSession("vm-sub-test", "", drv)
	if err != nil {
		t.Fatal(err)
	}
	evCh, unsub := sess.Subscribe()
	defer unsub()

	y := make([]byte, defaultRingW*defaultRingH)
	for i := range y {
		y[i] = byte(i % 251)
	}
	sess.Ring.PushSynthetic(y, nil)

	select {
	case ev := <-evCh:
		if ev.Seq == 0 {
			t.Fatalf("expected pumped FrameEvent with seq > 0, got %+v", ev)
		}
	case <-time.After(time.Second):
		t.Fatal("timed out waiting for Hub to pump FrameEvent to subscriber")
	}
}
