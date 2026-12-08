// SPDX-License-Identifier: AGPL-3.0-or-later

package adb

import (
	"syscall"

	"golang.org/x/sys/windows"
)

func hidden() *syscall.SysProcAttr {
	return &syscall.SysProcAttr{HideWindow: true, CreationFlags: windows.CREATE_NO_WINDOW}
}
