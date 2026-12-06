// SPDX-License-Identifier: AGPL-3.0-or-later

//go:build windows

package avo

import (
	"context"
	"errors"

	"github.com/D0bby999/anyprofile/internal/mobile"
)

// FastScreenshot falls back cleanly to ADB screencap on Windows until
// OpenFileMappingW SHM frame capture is verified against anyprofile-vmm.exe.
// shortcut: returns unsupported so callers use ADB screencap, upgrade once WHPX SHM is verified on Windows hardware.
func (d *Driver) FastScreenshot(_ context.Context, _ mobile.Device) ([]byte, int, int, error) {
	return nil, 0, 0, errors.New("windows shm screenshot not yet enabled; falling back to adb")
}
