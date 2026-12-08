// SPDX-License-Identifier: AGPL-3.0-or-later

//go:build windows

package vm

import (
	"unsafe"

	"golang.org/x/sys/windows"
)

type windowRect struct{ X, Y, W, H int }

var (
	modUser32             = windows.NewLazySystemDLL("user32.dll")
	procSystemParamsInfoW = modUser32.NewProc("SystemParametersInfoW")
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
