// SPDX-License-Identifier: AGPL-3.0-or-later

//go:build darwin

package avo

import (
	"os"
	"syscall"
	"unsafe"

	"golang.org/x/sys/unix"
)

func filePhysicalBytes(path string) int64 {
	var st syscall.Stat_t
	if err := syscall.Stat(path, &st); err == nil {
		return st.Blocks * 512
	}
	return 0
}

func punchFileHole(f *os.File, offset, length int64) {
	var ph struct {
		Flags    uint32
		Reserved uint32
		Offset   int64
		Length   int64
	}
	ph.Offset = offset
	ph.Length = length
	_, _, _ = unix.Syscall(unix.SYS_FCNTL, f.Fd(), uintptr(unix.F_PUNCHHOLE), uintptr(unsafe.Pointer(&ph)))
}

func terminateProcess(p *os.Process, force bool) {
	if p == nil {
		return
	}
	if force {
		_ = p.Signal(syscall.SIGKILL)
	} else {
		_ = p.Signal(syscall.SIGTERM)
	}
}

func checkHypervisorReady() error { return nil }
