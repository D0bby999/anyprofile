// SPDX-License-Identifier: AGPL-3.0-or-later

package agent

import (
	"context"
	"encoding/json"
	"sort"
	"sync"
	"time"

	"github.com/D0bby999/anyprofile/internal/apperr"
	"github.com/D0bby999/anyprofile/internal/cdppipe"
)

type Conn interface {
	Call(ctx context.Context, session, method string, params any) (json.RawMessage, error)
	Subscribe(size int) (<-chan cdppipe.Event, func())
	Done() <-chan struct{}
}

type Hub struct {
	OnActive func(profileID string, active bool)
	Behind   func(profileID string) (after func())
	idle     time.Duration

	mu       sync.Mutex
	browsers map[string]*Browser
	quit     chan struct{}
	stopped  sync.Once
}

func NewHub(idle time.Duration) *Hub {
	h := &Hub{idle: idle, browsers: map[string]*Browser{}, quit: make(chan struct{})}
	go h.reap()
	return h
}

func (h *Hub) Close() { h.stopped.Do(func() { close(h.quit) }) }

type Browser struct {
	hub       *Hub
	profileID string
	conn      Conn

	mu       sync.Mutex
	attachMu sync.Mutex
	tabs     map[string]*tab
	current  string
	lastUse  time.Time
	active   bool
	fg       chan struct{}
}

type tab struct {
	targetID     string
	session      string
	net          *netLog
	logs         *consoleLog
	lastSnapshot string
	worldLoader  string
	worldID      int
	mouseX       float64
	mouseY       float64
	frames       []*frameSess
	dialog       string
	leaveWarned  time.Time
	stayed       bool
}

func (h *Hub) For(profileID string, c Conn) *Browser {
	h.mu.Lock()
	b := h.browsers[profileID]
	if b != nil && b.conn == c {
		h.mu.Unlock()
		return b
	}
	b = &Browser{hub: h, profileID: profileID, conn: c, tabs: map[string]*tab{}, fg: make(chan struct{}, 1)}
	h.browsers[profileID] = b
	h.mu.Unlock()
	events, cancel := c.Subscribe(1024)
	go b.listen(events, cancel)
	return b
}

func (h *Hub) Active() []string {
	h.mu.Lock()
	bs := make([]*Browser, 0, len(h.browsers))
	for _, b := range h.browsers {
		bs = append(bs, b)
	}
	h.mu.Unlock()
	out := []string{}
	for _, b := range bs {
		b.mu.Lock()
		if b.active {
			out = append(out, b.profileID)
		}
		b.mu.Unlock()
	}
	sort.Strings(out)
	return out
}

func (h *Hub) reap() {
	t := time.NewTicker(time.Second)
	defer t.Stop()
	for {
		select {
		case <-h.quit:
			return
		case <-t.C:
			h.mu.Lock()
			bs := make([]*Browser, 0, len(h.browsers))
			for _, b := range h.browsers {
				bs = append(bs, b)
			}
			h.mu.Unlock()
			for _, b := range bs {
				b.mu.Lock()
				idle := b.active && time.Since(b.lastUse) > h.idle
				if idle {
					b.active = false
				}
				b.mu.Unlock()
				if idle {
					h.report(b.profileID, false)
				}
			}
		}
	}
}

func (h *Hub) report(profileID string, active bool) {
	if h.OnActive != nil {
		h.OnActive(profileID, active)
	}
}

type fgHeldKey struct{ b *Browser }

// LockForeground holds the browser's foreground tab/input lock across a multi-step
// sequence so concurrent sessions cannot steal tab focus mid-sequence. Nested calls
// on the returned context are re-entrant, and the returned unlock is idempotent.
func (b *Browser) LockForeground(ctx context.Context) (context.Context, func(), error) {
	if ctx.Value(fgHeldKey{b}) != nil {
		return ctx, func() {}, nil
	}
	unlock, err := b.lockForeground(ctx)
	if err != nil {
		return ctx, nil, err
	}
	var once sync.Once
	return context.WithValue(ctx, fgHeldKey{b}, true), func() { once.Do(unlock) }, nil
}

// lockForeground serializes tab activation and input/capture across concurrent sessions on one browser.
func (b *Browser) lockForeground(ctx context.Context) (func(), error) {
	if ctx.Value(fgHeldKey{b}) != nil {
		return func() {}, nil
	}
	b.mu.Lock()
	if b.fg == nil {
		b.fg = make(chan struct{}, 1)
	}
	fg := b.fg
	b.mu.Unlock()
	select {
	case fg <- struct{}{}:
		return func() { <-fg }, nil
	case <-ctx.Done():
		return nil, ctx.Err()
	}
}

func (b *Browser) touch() {
	b.mu.Lock()
	was := b.active
	b.active, b.lastUse = true, time.Now()
	b.mu.Unlock()
	if !was {
		b.hub.report(b.profileID, true)
	}
}

func (b *Browser) listen(events <-chan cdppipe.Event, cancel func()) {
	defer cancel()
	for ev := range events {
		switch {
		case ev.Method == "Target.detachedFromTarget":
			var p struct {
				SessionID string `json:"sessionId"`
			}
			json.Unmarshal(ev.Params, &p)
			b.mu.Lock()
			for id, t := range b.tabs {
				if t.session == p.SessionID {
					delete(b.tabs, id)
				}
			}
			b.mu.Unlock()
		case ev.Method == "Page.javascriptDialogOpening":
			b.mu.Lock()
			var t *tab
			for _, x := range b.tabs {
				if x.session == ev.SessionID {
					t = x
				}
				for _, f := range x.frames {
					if f.session == ev.SessionID && f.oopif {
						t = x
					}
				}
			}
			b.mu.Unlock()
			if t != nil {
				go b.answerDialog(t, ev.SessionID, ev.Params)
			}
		case ev.Method == "Log.entryAdded":
			b.mu.Lock()
			for _, t := range b.tabs {
				if t.session == ev.SessionID && t.logs != nil {
					t.logs.add(ev.Params)
					break
				}
			}
			b.mu.Unlock()
		case len(ev.Method) > 8 && ev.Method[:8] == "Network.":
			b.mu.Lock()
			for _, t := range b.tabs {
				if t.session == ev.SessionID {
					t.net.add(ev.Method, ev.Params)
					break
				}
			}
			b.mu.Unlock()
		}
	}
	h := b.hub
	h.mu.Lock()
	if h.browsers[b.profileID] == b {
		delete(h.browsers, b.profileID)
	}
	h.mu.Unlock()
	b.mu.Lock()
	was := b.active
	b.active = false
	b.mu.Unlock()
	if was {
		h.report(b.profileID, false)
	}
}

func (b *Browser) call(ctx context.Context, session, method string, params any, out any) error {
	raw, err := b.conn.Call(ctx, session, method, params)
	if err != nil {
		return err
	}
	if out != nil {
		return json.Unmarshal(raw, out)
	}
	return nil
}

func errGone(ref string) error {
	return apperr.Newf("agent_ref_gone", "%s is no longer on the page; take a new snapshot", ref).Safe()
}
