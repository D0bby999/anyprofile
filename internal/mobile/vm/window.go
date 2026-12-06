// SPDX-License-Identifier: AGPL-3.0-or-later

//go:build darwin || windows

package vm

// windowState is where a device window was last seen, in screen points from
// the top left, plus its always-on-top and audio mute flags.
type windowState struct {
	X         int  `json:"x"`
	Y         int  `json:"y"`
	W         int  `json:"w"`
	H         int  `json:"h"`
	OnTop     bool `json:"onTop"`
	Unpinned  bool `json:"unpinned,omitempty"`
	Muted     bool `json:"muted,omitempty"`
	Minimized bool `json:"minimized,omitempty"`
	Landscape bool `json:"landscape,omitempty"`
}

const (
	screenW = 780
	screenH = 1688

	// windowEdge is the outer margin kept from the visible work-area edges.
	windowEdge = 16
	// windowGap is the uniform spacing between phones in rows and grids.
	windowGap = 10
	// windowCascade is how far cascaded or wrapped windows step apart.
	windowCascade = 28
	// windowRailW matches kToolbarWidth (36 pt) in tools/anyprofile-view/main.swift
	// so tiling and auto-slot math never cover or clip the right control rail.
	windowRailW = 36
)

// defaultWindow puts a phone-shaped window in slot n from left to right inside
// the visible work area (clear of the Dock and menu bar), MuMu Player style.
func defaultWindow(n, sw, sh int) windowState {
	a, ok := screenWorkArea()
	if !ok {
		return defaultWindowIn(windowRect{X: 80, Y: 80, W: 400, H: 820}, n, sw, sh)
	}
	return defaultWindowIn(a, n, sw, sh)
}

// defaultWindowIn is defaultWindow against a given work area, without asking
// the screen, so it can be tested.
func defaultWindowIn(a windowRect, n, sw, sh int) windowState {
	if sw <= 0 || sh <= 0 {
		sw, sh = screenW, screenH
	}
	var w, h int
	if sw > sh {
		// Landscape game/tablet window: size comfortably (up to 860×520) instead of
		// clamping to the 420px portrait phone cap, leaving room for the 36pt right rail.
		maxW := min(max(a.W-2*windowEdge-windowRailW, 360), 860)
		maxH := min(max(a.H-80, 220), 520)
		if maxH > a.H-2*windowEdge {
			maxH = max(a.H-2*windowEdge, 220)
		}
		w = maxW
		h = w * sh / sw
		if h > maxH {
			h = maxH
			w = h * sw / sh
		}
		if h < 220 {
			h = 220
			w = h * sw / sh
		}
	} else {
		h = a.H - 80
		if h > 840 {
			h = 840
		}
		if h < 460 {
			h = 460
		}
		if h > a.H-2*windowEdge {
			h = max(a.H-2*windowEdge, 300)
		}
		w = h * sw / sh
		if w > 420 {
			w = 420
			h = w * sh / sw
		}
	}
	winW := w + windowRailW
	perRow := max((a.W-2*windowEdge+windowGap)/(winW+windowGap), 1)
	open := max(n, 0)
	slot, row := open%perRow, open/perRow
	baseY := a.Y + max((a.H-h)/2, windowEdge)
	x := a.X + windowEdge + slot*(winW+windowGap) + row*windowCascade
	y := baseY + row*windowCascade
	maxX := max(a.X+a.W-winW-8, a.X+8)
	maxY := max(a.Y+a.H-h-8, a.Y+8)
	return windowState{X: min(max(x, a.X+8), maxX), Y: min(max(y, a.Y+8), maxY), W: w, H: h, OnTop: false, Landscape: sw > sh}
}

func gridSlots(a windowRect, cols, rows, count, sw, sh int) []windowState {
	minCellH := 260
	if sw > sh {
		minCellH = 180
	}
	availW := max(a.W-2*windowEdge-(cols-1)*windowGap-cols*windowRailW, 200)
	availH := max(a.H-2*windowEdge-(rows-1)*windowGap, minCellH)
	maxCellW := max(availW/cols, 180)
	maxCellH := max(availH/rows, minCellH)
	cellH := min(maxCellH, maxCellW*sh/sw)
	if cellH > 860 {
		cellH = 860
	}
	cellW := cellH * sw / sh
	if cellW > maxCellW {
		cellW = maxCellW
		cellH = cellW * sh / sw
	}
	cellWinW := cellW + windowRailW
	totalW := cols*cellWinW + (cols-1)*windowGap
	totalH := rows*cellH + (rows-1)*windowGap
	startX := a.X + max((a.W-totalW)/2, windowEdge)
	startY := a.Y + max((a.H-totalH)/2, windowEdge)
	out := make([]windowState, count)
	for i := 0; i < count; i++ {
		slot := i % (cols * rows)
		layer := i / (cols * rows)
		c, r := slot%cols, slot/cols
		x := startX + c*(cellWinW+windowGap) + layer*windowCascade
		y := startY + r*(cellH+windowGap) + layer*windowCascade
		out[i] = windowState{
			X: min(max(x, a.X+8), max(a.X+a.W-cellWinW-8, a.X+8)),
			Y: min(max(y, a.Y+8), max(a.Y+a.H-cellH-8, a.Y+8)),
			W: cellW, H: cellH, Landscape: sw > sh,
		}
	}
	return out
}

// arrangeLayout computes clean, non-overlapping MuMu-style window positions for
// count devices in work area a. Supported layouts: "row", "grid2x2", "grid3x2",
// and "cascade".
func arrangeLayout(a windowRect, layout string, count, sw, sh int) []windowState {
	if count <= 0 {
		return nil
	}
	if sw <= 0 || sh <= 0 {
		sw, sh = screenW, screenH
	}
	switch layout {
	case "grid2x2":
		rows := 1
		if count > 2 {
			rows = 2
		}
		if count > 8 {
			rows = 3
		}
		cols := (count + rows - 1) / rows
		return gridSlots(a, cols, rows, count, sw, sh)
	case "grid3x2":
		rows := 1
		if count > 3 {
			rows = 2
		}
		if count > 6 {
			rows = 3
		}
		cols := (count + rows - 1) / rows
		return gridSlots(a, cols, rows, count, sw, sh)
	case "cascade":
		base := defaultWindowIn(a, 0, sw, sh)
		winW := base.W + windowRailW
		out := make([]windowState, count)
		for i := 0; i < count; i++ {
			x := min(a.X+windowEdge+i*windowCascade, max(a.X+a.W-winW-8, a.X+8))
			y := min(a.Y+windowEdge+i*windowCascade, max(a.Y+a.H-base.H-8, a.Y+8))
			out[i] = windowState{X: x, Y: y, W: base.W, H: base.H}
		}
		return out
	default: // "row": MuMu side-by-side left-to-right, accounting for the 36pt right rail
		base := defaultWindowIn(a, 0, sw, sh)
		winW := base.W + windowRailW
		perRow := max((a.W-2*windowEdge+windowGap)/(winW+windowGap), 1)
		if count <= perRow {
			out := make([]windowState, count)
			for i := 0; i < count; i++ {
				out[i] = defaultWindowIn(a, i, sw, sh)
			}
			return out
		}
		// Fit cleanly in 1 row if shrinking slightly still keeps phones readable,
		// otherwise wrap into 2-3 rows with full rail clearance.
		if count <= 5 {
			shrunk := gridSlots(a, count, 1, count, sw, sh)
			if len(shrunk) == count && shrunk[0].W >= 240 {
				return shrunk
			}
		}
		rows := 2
		if count > perRow*2 {
			rows = 3
		}
		cols := (count + rows - 1) / rows
		return gridSlots(a, cols, rows, count, sw, sh)
	}
}
