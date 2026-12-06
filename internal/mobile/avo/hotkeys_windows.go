// SPDX-License-Identifier: AGPL-3.0-or-later

//go:build windows

package avo

import "sync"

var (
	hotkeyMu sync.Mutex
	hotkeyCB func(action string)
)

// RegisterGlobalHotkeys stores the callback on Windows; global Win32 hotkey
// registration (Ctrl+Shift+A/M/B) will be bound on the UI message pump during
// Windows hardware QA.
// shortcut: stores callback without RegisterHotKey thread pump, upgrade on Windows hardware QA.
func (d *Driver) RegisterGlobalHotkeys(cb func(action string)) {
	hotkeyMu.Lock()
	hotkeyCB = cb
	hotkeyMu.Unlock()
}

func (d *Driver) UnregisterGlobalHotkeys() {
	hotkeyMu.Lock()
	hotkeyCB = nil
	hotkeyMu.Unlock()
}
