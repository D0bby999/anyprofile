// SPDX-License-Identifier: AGPL-3.0-or-later

//go:build darwin || windows

package avo

import (
	"context"
	"fmt"
	"time"

	"github.com/D0bby999/anyprofile/internal/mobile"
)

const (
	balloonTick            = 15 * time.Second
	balloonWarmup          = 45 * time.Second
	balloonGuestFloorMiB   = 1536
	balloonMaxReclaimMiB   = 1024
	balloonStepMiB         = 256
	balloonHostLowAvailMiB = 4096
	balloonHostTightMiB    = 2048
)

func desiredBalloonMiB(ramMB, currentMiB, runningVMs int, hostAvailMiB int64, isFocused, warmedUp bool) int {
	if isFocused || !warmedUp || runningVMs < 2 {
		return 0
	}
	capMiB := ramMB - balloonGuestFloorMiB
	if capMiB <= 0 {
		return 0
	}
	if capMiB > balloonMaxReclaimMiB {
		capMiB = balloonMaxReclaimMiB
	}
	if hostAvailMiB >= balloonHostLowAvailMiB && runningVMs < 4 {
		return max(0, currentMiB-balloonStepMiB)
	}
	limit := capMiB
	if hostAvailMiB >= balloonHostTightMiB && runningVMs < 4 {
		limit = min(capMiB, 512)
	}
	if currentMiB < limit {
		return min(limit, currentMiB+balloonStepMiB)
	}
	return limit
}

func (d *Driver) ensureBalloonGovernor() {
	d.mu.Lock()
	if d.balloonGovRunning || len(d.procs) < 2 {
		d.mu.Unlock()
		return
	}
	d.balloonGovRunning = true
	d.mu.Unlock()
	go d.runBalloonGovernor()
}

func (d *Driver) runBalloonGovernor() {
	ticker := time.NewTicker(balloonTick)
	defer ticker.Stop()
	for range ticker.C {
		type candidate struct {
			id       string
			p        *proc
			ctrlSock string
			target   int
		}
		_, _, availB, _ := mobile.HostMemory()
		availMiB := availB >> 20
		now := time.Now()

		d.mu.Lock()
		n := len(d.procs)
		if n < 2 {
			d.balloonGovRunning = false
			d.mu.Unlock()
			return
		}
		var todo []candidate
		for id, p := range d.procs {
			if p.paused || p.ctrlSock == "" || p.startedAt.IsZero() {
				continue
			}
			warmed := now.Sub(p.startedAt) >= balloonWarmup
			isFocused := id == d.focusedID
			target := desiredBalloonMiB(p.ramMB, p.balloonMiB, n, availMiB, isFocused, warmed)
			if target != p.balloonMiB {
				todo = append(todo, candidate{id: id, p: p, ctrlSock: p.ctrlSock, target: target})
			}
		}
		d.mu.Unlock()

		for _, c := range todo {
			ctx, cancel := context.WithTimeout(context.Background(), 3*time.Second)
			_, err := sendControl(ctx, c.ctrlSock, fmt.Sprintf("balloon %d", c.target))
			cancel()
			if err == nil {
				d.mu.Lock()
				if d.procs[c.id] == c.p {
					c.p.balloonMiB = c.target
				}
				d.mu.Unlock()
			}
		}
	}
}

func (d *Driver) deflateBalloonForFocus(devID string) {
	d.mu.Lock()
	p := d.procs[devID]
	if p == nil || p.balloonMiB == 0 || p.ctrlSock == "" {
		d.mu.Unlock()
		return
	}
	ctrlSock := p.ctrlSock
	p.balloonMiB = 0
	d.mu.Unlock()
	go func() {
		ctx, cancel := context.WithTimeout(context.Background(), 3*time.Second)
		defer cancel()
		_, _ = sendControl(ctx, ctrlSock, "balloon 0")
	}()
}
