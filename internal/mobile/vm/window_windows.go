// SPDX-License-Identifier: AGPL-3.0-or-later

//go:build windows

package vm

import (
	"syscall"
	"unsafe"

	"golang.org/x/sys/windows"
)

type windowRect struct{ X, Y, W, H int }

var (
	modUser32               = windows.NewLazySystemDLL("user32.dll")
	procSystemParamsInfoW   = modUser32.NewProc("SystemParametersInfoW")
	procEnumWindows         = modUser32.NewProc("EnumWindows")
	procGetWindowThreadPID  = modUser32.NewProc("GetWindowThreadProcessId")
	procIsWindowVisible     = modUser32.NewProc("IsWindowVisible")
	procGetWindowRect       = modUser32.NewProc("GetWindowRect")
)

type winRect struct {
	Left, Top, Right, Bottom int32
}

func cloneOrCopy(src, dst string) error {
	return CopyFile(src, dst)
}

func screenWorkArea() (windowRect, bool) {
	const spiGetWorkArea = 0x0030
	var r winRect
	ok, _, _ := procSystemParamsInfoW.Call(spiGetWorkArea, 0, uintptr(unsafe.Pointer(&r)), 0)
	if ok == 0 || r.Right <= r.Left || r.Bottom <= r.Top {
		return windowRect{}, false
	}
	return windowRect{
		X: int(r.Left),
		Y: int(r.Top),
		W: int(r.Right - r.Left),
		H: int(r.Bottom - r.Top),
	}, true
}

func scrcpyWindow(pid int) (windowRect, bool) {
	if pid <= 0 {
		return windowRect{}, false
	}
	var out windowRect
	found := false
	cb := syscall.NewCallback(func(hwnd uintptr, _ uintptr) uintptr {
		var winPID uint32
		_, _, _ = procGetWindowThreadPID.Call(hwnd, uintptr(unsafe.Pointer(&winPID)))
		if int(winPID) == pid {
			vis, _, _ := procIsWindowVisible.Call(hwnd)
			if vis != 0 {
				var r winRect
				if ok, _, _ := procGetWindowRect.Call(hwnd, uintptr(unsafe.Pointer(&r))); ok != 0 {
					w, h := int(r.Right-r.Left), int(r.Bottom-r.Top)
					if w > 0 && h > 0 {
						out = windowRect{X: int(r.Left), Y: int(r.Top), W: w, H: h}
						found = true
						return 0
					}
				}
			}
		}
		return 1
	})
	_, _, _ = procEnumWindows.Call(cb, 0)
	return out, found
}
