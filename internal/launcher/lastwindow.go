// SPDX-License-Identifier: AGPL-3.0-or-later

package launcher

import (
	"context"
	"time"

	"github.com/D0bby999/anyprofile/internal/cdppipe"
)

const (
	windowsEvery = time.Second
	emptyChecks  = 2
)

var canLeaveToSelf = selfVisible

var leaveBrowser = func(pid int) bool {
	if pid == 0 || frontPID() != pid {
		return true
	}
	if !canLeaveToSelf() {
		return true
	}
	activateSelf()
	return waitFront(pid, false, time.Second)
}

func (l *Launcher) quitWithLastWindow(profileID string, c *cdppipe.Conn) {
	seen, empty := false, 0
	for {
		select {
		case <-c.Done():
			return
		case <-time.After(windowsEvery):
		}
		ctx, cancel := context.WithTimeout(context.Background(), 2*time.Second)
		ts, err := pageTargets(ctx, c)
		cancel()
		if err != nil {
			continue
		}
		if len(ts) > 0 {
			seen, empty = true, 0
			continue
		}
		if !seen {
			continue
		}
		if empty++; empty < emptyChecks {
			continue
		}
		if in, ok := l.Info(profileID); ok && in.Mode != ModeAgent && !leaveBrowser(in.PID) {
			continue
		}
		l.log.Info("last window closed; quitting the browser", "profile", profileID)
		_ = l.Stop(profileID)
		return
	}
}
