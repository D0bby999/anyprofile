// SPDX-License-Identifier: AGPL-3.0-or-later

package anybrowser

import "golang.org/x/sys/unix"

func hostMemBytes() uint64 {
	mem, _ := unix.SysctlUint64("hw.memsize")
	return mem
}

func completeApp(app, chromium string) error { return nil }
