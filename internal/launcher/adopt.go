// SPDX-License-Identifier: AGPL-3.0-or-later

package launcher

import (
	"time"

	"github.com/D0bby999/anyprofile/internal/netproxy"
)

func (l *Launcher) Adopt() {
	launches, err := l.st.ListLaunches()
	if err != nil {
		l.log.Error("list launches", "err", err)
		return
	}
	running := map[string]bool{}
	defer func() {
		if err := l.st.CloseStaleSessions(running); err != nil {
			l.log.Warn("close stale sessions", "err", err)
		}
	}()
	for _, ln := range launches {
		udd := l.dirs.Profile(ln.ProfileID)
		if !sameProcess(ln.PID, ln.PIDStartTime) || singletonPID(udd) != ln.PID {
			_ = l.st.DeleteLaunch(ln.ProfileID)
			continue
		}
		if isHeadlessPID(ln.PID) {
			// Orphaned headless agent browser has a dead CDP pipe after app restart; reap it instead of leaking RAM.
			l.log.Info("reaping orphaned headless browser", "profile", ln.ProfileID, "pid", ln.PID)
			askQuit(ln.PID, nil)
			killTree(ln.PID)
			_ = l.st.DeleteLaunch(ln.ProfileID)
			continue
		}
		p := &proc{info: Info{ProfileID: ln.ProfileID, State: Running, Mode: ModeNormal, PID: ln.PID, CDPPort: ln.CDPPort},
			done: make(chan struct{})}
		running[ln.ProfileID] = true
		if sess, ok, err := l.st.OpenSession(ln.ProfileID); err == nil && ok {
			p.sessionID = sess.ID
			p.started, _ = time.Parse(time.RFC3339, sess.StartedAt)
		}
		if ln.RelayPort > 0 {
			if err := l.adoptRelay(p, ln.ProfileID, ln.RelayPort); err != nil {
				p.info.Error = "proxy relay could not be restored: " + err.Error()
				l.log.Warn("adopt relay", "profile", ln.ProfileID, "err", err)
			}
		}
		l.mu.Lock()
		l.gate.Adopt()
		p.gated = true
		l.procs[ln.ProfileID] = p
		l.mu.Unlock()
		l.onChange(p.info)
		go l.watch(p, ln.PID, nil)
	}
}

func (l *Launcher) adoptRelay(p *proc, profileID string, port int) error {
	prof, err := l.st.GetProfile(profileID)
	if err != nil {
		return err
	}
	if prof.ProxyID == "" {
		return nil
	}
	up, err := l.upstream(prof.ProxyID)
	if err != nil {
		return err
	}
	p.relay, err = netproxy.StartRelay(up, port)
	return err
}
