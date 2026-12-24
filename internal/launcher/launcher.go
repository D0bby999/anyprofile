// SPDX-License-Identifier: AGPL-3.0-or-later

package launcher

import (
	"context"
	"fmt"
	"log/slog"
	"sync"
	"sync/atomic"
	"time"

	"github.com/D0bby999/anyprofile/internal/cdppipe"
	"github.com/D0bby999/anyprofile/internal/engine"
	"github.com/D0bby999/anyprofile/internal/netproxy"
	"github.com/D0bby999/anyprofile/internal/paths"
	"github.com/D0bby999/anyprofile/internal/secrets"
	"github.com/D0bby999/anyprofile/internal/store"
)

type State string

const (
	Queued   State = "queued"
	Starting State = "starting"
	Running  State = "running"
	Stopping State = "stopping"
	Stopped  State = "stopped"
)

type Mode string

const (
	ModeNormal Mode = "normal"
	ModeAgent  Mode = "agent"
)

type Info struct {
	ProfileID string `json:"profileId"`
	State     State  `json:"state"`
	Mode      Mode   `json:"mode"`
	PID       int    `json:"pid"`
	CDPPort   int    `json:"cdpPort"`
	Error     string `json:"error"`
}

type proc struct {
	info         Info
	relay        *netproxy.Relay
	cdp          *cdppipe.Conn
	done         chan struct{}
	sessionID    int64
	started      time.Time
	lastActive   atomic.Int64
	behind       bool
	headless     bool
	forceRestore bool
	gated        bool
	cancel       context.CancelFunc
}

type Launcher struct {
	st       *store.Store
	sec      secrets.Store
	dirs     paths.Dirs
	engines  map[string]engine.Engine
	onChange func(Info)
	log      *slog.Logger

	mu          sync.Mutex
	procs       map[string]*proc
	gate        *launchGate
	stoppingAll bool
	stopAllDone chan struct{}
	focusEpoch  atomic.Int64

	readyTimeout, termGrace time.Duration
	agentIdleTimeout        time.Duration
	reaperOnce              sync.Once
	TestArgs                []string

	Capture bool

	Screen      func() (Rect, bool)
	OnData      func(kind string)
	CheckExit   func(ctx context.Context, up netproxy.Upstream) (netproxy.Exit, error)
	BeforeStart func(profileID string) error
	AfterExit   func(profileID string, ranFor time.Duration)
}

func New(st *store.Store, sec secrets.Store, dirs paths.Dirs, engines []engine.Engine, onChange func(Info), log *slog.Logger) *Launcher {
	m := map[string]engine.Engine{}
	for _, e := range engines {
		m[e.ID()] = e
	}
	if onChange == nil {
		onChange = func(Info) {}
	}
	return &Launcher{st: st, sec: sec, dirs: dirs, engines: m, onChange: onChange, log: log,
		procs: map[string]*proc{}, gate: newLaunchGate(), readyTimeout: 15 * time.Second, termGrace: 8 * time.Second,
		agentIdleTimeout: 10 * time.Minute}
}

func (l *Launcher) SetAgentIdleTimeout(d time.Duration) {
	l.mu.Lock()
	l.agentIdleTimeout = d
	l.mu.Unlock()
}

func (l *Launcher) ensureIdleReaper() {
	l.reaperOnce.Do(func() {
		go func() {
			for {
				l.mu.Lock()
				timeout := l.agentIdleTimeout
				l.mu.Unlock()
				interval := 30 * time.Second
				if timeout > 0 && timeout/2 < interval {
					interval = max(20*time.Millisecond, timeout/2)
				}
				time.Sleep(interval)
				if timeout <= 0 {
					continue
				}
				now := time.Now()
				var stale []string
				l.mu.Lock()
				for id, p := range l.procs {
					if p.info.State != Running || p.info.Mode != ModeAgent || !p.headless {
						continue
					}
					last := p.lastActive.Load()
					if last > 0 && now.Sub(time.Unix(0, last)) >= timeout {
						stale = append(stale, id)
					}
				}
				l.mu.Unlock()
				for _, id := range stale {
					l.log.Info("auto-closing idle headless agent browser", "profile", id, "idle", timeout)
					_ = l.Stop(id)
				}
			}
		}()
	})
}

func (l *Launcher) SetMaxRunning(n int) { l.gate.SetMax(n) }

func (l *Launcher) MaxRunning() int { return l.gate.Max() }

func (l *Launcher) WaitingLaunches() int { return l.gate.Waiting() }

func (l *Launcher) List() []Info {
	l.mu.Lock()
	defer l.mu.Unlock()
	out := make([]Info, 0, len(l.procs))
	for _, p := range l.procs {
		out = append(out, p.info)
	}
	return out
}

func (l *Launcher) Info(profileID string) (Info, bool) {
	l.mu.Lock()
	defer l.mu.Unlock()
	p, ok := l.procs[profileID]
	if !ok {
		return Info{}, false
	}
	return p.info, true
}

func (l *Launcher) opening() int {
	l.mu.Lock()
	defer l.mu.Unlock()
	return len(l.procs)
}

func (l *Launcher) set(p *proc, s State, errMsg string) {
	l.mu.Lock()
	p.info.State, p.info.Error = s, errMsg
	info := p.info
	l.mu.Unlock()
	l.onChange(info)
}

func (l *Launcher) Start(ctx context.Context, profileID string) error {
	return l.open(ctx, profileID, false, ModeNormal, false)
}

func (l *Launcher) StartBehind(ctx context.Context, profileID string) error {
	return l.open(ctx, profileID, true, ModeNormal, false)
}

func (l *Launcher) StartHeadless(ctx context.Context, profileID string) error {
	return l.open(ctx, profileID, true, ModeAgent, false)
}

func (l *Launcher) StartAgent(ctx context.Context, profileID string) error {
	l.mu.Lock()
	p, ok := l.procs[profileID]
	if ok && p.info.State == Running && p.info.Mode != ModeAgent {
		l.mu.Unlock()
		if err := l.Stop(profileID); err != nil {
			return err
		}
		return l.open(ctx, profileID, true, ModeAgent, true)
	}
	l.mu.Unlock()
	return l.open(ctx, profileID, true, ModeAgent, false)
}

func (l *Launcher) claimFront() { l.focusEpoch.Add(1) }

func (l *Launcher) open(ctx context.Context, profileID string, behind bool, mode Mode, forceRestore bool) error {
	if err := ctx.Err(); err != nil {
		return err
	}
	l.mu.Lock()
	if l.stoppingAll {
		l.mu.Unlock()
		return fmt.Errorf("launcher is stopping all profiles")
	}
	if p, ok := l.procs[profileID]; ok {
		pid, state, curMode := p.info.PID, p.info.State, p.info.Mode
		if state == Running {
			p.lastActive.Store(time.Now().UnixNano())
			if !behind && curMode == ModeAgent {
				l.mu.Unlock()
				if err := l.Stop(profileID); err != nil {
					return err
				}
				return l.open(ctx, profileID, false, ModeNormal, true)
			}
			l.mu.Unlock()
			if !behind {
				l.claimFront()
				activate(pid)
			}
			return nil
		}
		l.mu.Unlock()
		return fmt.Errorf("profile is %s", state)
	}
	ctx, cancel := context.WithCancel(ctx)
	defer cancel()
	headless := mode == ModeAgent
	p := &proc{info: Info{ProfileID: profileID, State: Queued, Mode: mode}, done: make(chan struct{}), behind: behind, headless: headless, forceRestore: forceRestore, cancel: cancel}
	l.procs[profileID] = p
	l.mu.Unlock()
	l.onChange(Info{ProfileID: profileID, State: Queued, Mode: mode})

	err := l.gate.Acquire(ctx)
	if err == nil {
		l.mu.Lock()
		p.gated = true
		l.mu.Unlock()
		l.set(p, Starting, "")
		err = l.start(ctx, p)
	}
	if err != nil {
		if p.relay != nil {
			p.relay.Close()
		}
		if p.cdp != nil {
			p.cdp.Close()
		}
		l.mu.Lock()
		delete(l.procs, profileID)
		if p.gated {
			l.gate.Release()
		}
		p.info.Mode = ""
		l.mu.Unlock()
		msg := err.Error()
		if ctx.Err() != nil {
			msg = ""
		}
		l.set(p, Stopped, msg)
		close(p.done)
		return err
	}
	return nil
}

func (l *Launcher) Conn(profileID string) (*cdppipe.Conn, bool) {
	l.mu.Lock()
	defer l.mu.Unlock()
	p, ok := l.procs[profileID]
	if !ok || p.info.State != Running || p.cdp == nil {
		return nil, false
	}
	p.lastActive.Store(time.Now().UnixNano())
	return p.cdp, true
}

func (l *Launcher) WaitConn(ctx context.Context, profileID string) (*cdppipe.Conn, error) {
	for {
		if c, ok := l.Conn(profileID); ok {
			return c, nil
		}
		select {
		case <-ctx.Done():
			return nil, ctx.Err()
		case <-time.After(200 * time.Millisecond):
		}
	}
}
