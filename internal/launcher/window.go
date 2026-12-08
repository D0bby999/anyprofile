// SPDX-License-Identifier: AGPL-3.0-or-later

package launcher

const (
	firstW, firstH       = 1280, 900
	maxFirstW, maxFirstH = 1280, 900
	minFirstW, minFirstH = 960, 600
	windowMargin         = 44
	cascade              = 24
	cascadeMax           = 4
)

func firstWindow(area Rect, n int) Rect {
	room := Rect{X: area.X, Y: area.Y, W: max(area.W-windowMargin, 1), H: max(area.H-windowMargin, 1)}
	w := min(min(maxFirstW, room.W), max(minFirstW, room.W))
	h := min(min(maxFirstH, room.H), max(minFirstH, room.H))
	w, h = min(w, area.W), min(h, area.H)
	step := cascade * (max(n-1, 0) % cascadeMax)
	x := min(area.X+(area.W-w)/2+step, area.X+area.W-w)
	y := min(area.Y+(area.H-h)/2+step, area.Y+area.H-h)
	return Rect{X: x, Y: y, W: w, H: h}
}
