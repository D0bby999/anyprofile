// SPDX-License-Identifier: AGPL-3.0-or-later

//go:build darwin || windows

package vm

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

	windowEdge    = 16
	windowGap     = 10
	windowCascade = 28
	windowRailW   = 36
	exposeEdge    = 20
	exposeGapX    = 18
	exposeGapY    = 42 // macOS ~28px titlebar + 14px breathing gap
)

func defaultWindow(n, sw, sh int) windowState {
	a, ok := screenWorkArea()
	if !ok {
		return defaultWindowIn(windowRect{X: 80, Y: 80, W: 400, H: 820}, n, sw, sh)
	}
	return defaultWindowIn(a, n, sw, sh)
}

func defaultWindowIn(a windowRect, n, sw, sh int) windowState {
	if sw <= 0 || sh <= 0 {
		sw, sh = screenW, screenH
	}
	var w, h int
	if sw > sh {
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

// exposeSlots mirrors macOS Mission Control / Exposé: picks the row count that
// maximizes uniform window area, puts shorter rows on top, and centers every row.
func exposeSlots(a windowRect, count, sw, sh int) []windowState {
	if count <= 0 {
		return nil
	}
	if count == 1 {
		s := defaultWindowIn(a, 0, sw, sh)
		winW := s.W + windowRailW
		s.X = a.X + max((a.W-winW)/2, exposeEdge)
		s.Y = a.Y + max((a.H-s.H)/2, exposeEdge)
		return []windowState{s}
	}
	bestRows, bestW, bestH, bestArea := 1, 0, 0, -1
	for rows := 1; rows <= count; rows++ {
		maxCols := (count + rows - 1) / rows
		availW := a.W - 2*exposeEdge - (maxCols-1)*exposeGapX - maxCols*windowRailW
		availH := a.H - 2*exposeEdge - (rows-1)*exposeGapY
		if availW < maxCols*140 || availH < rows*100 {
			continue
		}
		maxCellW := availW / maxCols
		maxCellH := availH / rows
		ch := min(maxCellH, maxCellW*sh/sw)
		if ch > 860 {
			ch = 860
		}
		cw := ch * sw / sh
		if cw > maxCellW {
			cw = maxCellW
			ch = cw * sh / sw
		}
		if cw*ch > bestArea {
			bestRows, bestW, bestH, bestArea = rows, cw, ch, cw*ch
		}
	}
	if bestArea < 0 {
		cols := (count + 1) / 2
		return gridSlots(a, cols, 2, count, sw, sh)
	}
	base := count / bestRows
	rem := count % bestRows
	shortRows := bestRows - rem
	totalH := bestRows*bestH + (bestRows-1)*exposeGapY
	startY := a.Y + max((a.H-totalH)/2, exposeEdge)
	winW := bestW + windowRailW
	out := make([]windowState, 0, count)
	for r := 0; r < bestRows; r++ {
		nRow := base
		if r >= shortRows {
			nRow = base + 1
		}
		rowTotalW := nRow*winW + (nRow-1)*exposeGapX
		startX := a.X + max((a.W-rowTotalW)/2, exposeEdge)
		y := min(max(startY+r*(bestH+exposeGapY), a.Y+8), max(a.Y+a.H-bestH-8, a.Y+8))
		for c := 0; c < nRow; c++ {
			x := min(max(startX+c*(winW+exposeGapX), a.X+8), max(a.X+a.W-winW-8, a.X+8))
			out = append(out, windowState{
				X: x, Y: y, W: bestW, H: bestH, Landscape: sw > sh,
			})
		}
	}
	return out
}

func arrangeLayout(a windowRect, layout string, count, sw, sh int) []windowState {
	if count <= 0 {
		return nil
	}
	if sw <= 0 || sh <= 0 {
		sw, sh = screenW, screenH
	}
	switch layout {
	case "expose":
		return exposeSlots(a, count, sw, sh)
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
	default:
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
