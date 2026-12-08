// SPDX-License-Identifier: AGPL-3.0-or-later

package launcher

import "unsafe"

func frontPID() int { return 0 }

func setHidden(int, bool) bool { return false }

func activateSelf() {}

func selfVisible() bool { return false }

func PassFocus() int { return 0 }

func workArea() (Rect, bool) {
	var r struct{ Left, Top, Right, Bottom int32 }
	if ok, _, _ := procSystemParametersInfoW.Call(spiGetWorkArea, 0, uintptr(unsafe.Pointer(&r)), 0); ok == 0 {
		return Rect{}, false
	}
	dpi, _, _ := procGetDpiForSystem.Call()
	if dpi == 0 {
		dpi = 96
	}
	k := func(v int32) int { return int(v) * 96 / int(dpi) }
	return Rect{X: k(r.Left), Y: k(r.Top), W: k(r.Right - r.Left), H: k(r.Bottom - r.Top)}, r.Right > r.Left
}

func onCurrentDesktop(int) bool { return true }

func activate(pid int) bool {
	wins := browserWindows(pid)
	if len(wins) == 0 {
		return false
	}
	if min, _, _ := procIsIconic.Call(wins[0]); min != 0 {
		procShowWindow.Call(wins[0], swRestore)
	}
	ok, _, _ := procSetForegroundWindow.Call(wins[0])
	return ok != 0
}
