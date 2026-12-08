// SPDX-License-Identifier: AGPL-3.0-or-later

package launcher

import (
	"context"
	"sync"
)

type gateWaiter struct{ token byte }

type launchGate struct {
	mu           sync.Mutex
	max, running int
	queue        []*gateWaiter
	changed      chan struct{}
}

func newLaunchGate() *launchGate { return &launchGate{changed: make(chan struct{})} }

func (g *launchGate) broadcastLocked() {
	close(g.changed)
	g.changed = make(chan struct{})
}

func (g *launchGate) SetMax(n int) {
	g.mu.Lock()
	g.max = max(n, 0)
	g.broadcastLocked()
	g.mu.Unlock()
}

func (g *launchGate) Max() int     { g.mu.Lock(); defer g.mu.Unlock(); return g.max }
func (g *launchGate) Running() int { g.mu.Lock(); defer g.mu.Unlock(); return g.running }
func (g *launchGate) Waiting() int { g.mu.Lock(); defer g.mu.Unlock(); return len(g.queue) }

func (g *launchGate) Adopt() {
	g.mu.Lock()
	g.running++
	g.mu.Unlock()
}

func (g *launchGate) Acquire(ctx context.Context) error {
	g.mu.Lock()
	defer g.mu.Unlock()
	if err := ctx.Err(); err != nil {
		return err
	}
	entry := &gateWaiter{}
	g.queue = append(g.queue, entry)
	remove := func() {
		for i, other := range g.queue {
			if other == entry {
				g.queue = append(g.queue[:i], g.queue[i+1:]...)
				break
			}
		}
		g.broadcastLocked()
	}
	for {
		if err := ctx.Err(); err != nil {
			remove()
			return err
		}
		if g.queue[0] == entry && (g.max == 0 || g.running < g.max) {
			g.running++
			remove()
			return nil
		}
		ch := g.changed
		g.mu.Unlock()
		select {
		case <-ctx.Done():
		case <-ch:
		}
		g.mu.Lock()
	}
}

func (g *launchGate) Release() {
	g.mu.Lock()
	if g.running > 0 {
		g.running--
	}
	g.broadcastLocked()
	g.mu.Unlock()
}
