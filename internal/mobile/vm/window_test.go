// SPDX-License-Identifier: AGPL-3.0-or-later

//go:build darwin

package vm

import "testing"

func TestDefaultWindowStandsPhonesSideBySide(t *testing.T) {
	area := windowRect{X: 0, Y: 30, W: 1440, H: 812}
	first := defaultWindowIn(area, 0, 0, 0)
	if first != (windowState{X: 16, Y: 70, W: 338, H: 732, OnTop: false}) {
		t.Fatalf("first = %+v", first)
	}
	step := first.W + windowRailW + windowGap
	for n := 0; n < 3; n++ {
		got := defaultWindowIn(area, n, 780, 1688)
		want := first.X + n*step
		if got.X != want || got.Y != first.Y {
			t.Fatalf("phone %d = %+v, want x %d y %d", n, got, want, first.Y)
		}
	}
	if got := defaultWindowIn(area, 3, 780, 1688); got.X != first.X+windowCascade || got.Y != first.Y+windowCascade {
		t.Fatalf("fourth = %+v", got)
	}
	retina := defaultWindowIn(area, 0, 1170, 2532)
	if retina.W != first.W || retina.H != first.H {
		t.Fatalf("retina = %+v, want %dx%d", retina, first.W, first.H)
	}
}

func TestDefaultWindowStaysInsideTheScreen(t *testing.T) {
	areas := []windowRect{
		{X: 0, Y: 25, W: 1024, H: 700},
		{X: 0, Y: 30, W: 800, H: 600},
		{X: -1200, Y: 30, W: 1200, H: 800},
	}
	for _, a := range areas {
		for n := 0; n <= 8; n++ {
			w := defaultWindowIn(a, n, 780, 1688)
			if w.X < a.X || w.Y < a.Y || w.X+w.W+windowRailW > a.X+a.W || w.Y+w.H > a.Y+a.H {
				t.Fatalf("n=%d leaves %+v (including rail): %+v", n, a, w)
			}
		}
	}
}

func TestArrangeLayout(t *testing.T) {
	area := windowRect{X: 0, Y: 30, W: 1440, H: 870}
	for _, layout := range []string{"row", "grid2x2", "grid3x2", "cascade"} {
		slots := arrangeLayout(area, layout, 4, 780, 1688)
		if len(slots) != 4 {
			t.Fatalf("%s: got %d slots", layout, len(slots))
		}
		for i, s := range slots {
			if s.W <= 0 || s.H <= 0 || s.X < area.X || s.Y < area.Y || s.X+s.W+windowRailW > area.X+area.W {
				t.Fatalf("%s[%d] out of bounds (with rail): %+v", layout, i, s)
			}
		}
		if slots[0].X == slots[1].X && slots[0].Y == slots[1].Y {
			t.Fatalf("%s placed windows 0 and 1 on top of each other", layout)
		}
	}
	row := arrangeLayout(area, "row", 4, 780, 1688)
	for i := 0; i < len(row)-1; i++ {
		if row[i].X+row[i].W+windowRailW > row[i+1].X {
			t.Fatalf("row[%d] right rail overlaps row[%d]: %+v vs %+v", i, i+1, row[i], row[i+1])
		}
	}
}

func TestLandscapeWindowSizingAndGrid(t *testing.T) {
	area := windowRect{X: 0, Y: 30, W: 1440, H: 870}
	win := defaultWindowIn(area, 0, 1280, 720)
	if !win.Landscape || win.W < 600 || win.H < 300 {
		t.Fatalf("landscape defaultWindow crushed: %+v", win)
	}
	slots := arrangeLayout(area, "grid2x2", 4, 1280, 720)
	if len(slots) != 4 {
		t.Fatalf("expected 4 landscape grid slots, got %d", len(slots))
	}
	for i, s := range slots {
		if !s.Landscape || s.W < 480 || s.H < 240 {
			t.Fatalf("landscape grid2x2[%d] too small: %+v", i, s)
		}
	}
}

func TestExposeLayoutMatchesAppleMissionControl(t *testing.T) {
	area := windowRect{X: 0, Y: 30, W: 1440, H: 870}
	// 5 landscape games (1170x540) should pick 3 rows [1, 2, 2] with top window centered,
	// zero overlap, and strictly larger windows than a naive 3x2 grid.
	slots := arrangeLayout(area, "expose", 5, 1170, 540)
	if len(slots) != 5 {
		t.Fatalf("expose(5) len = %d", len(slots))
	}
	if slots[0].Y >= slots[1].Y || slots[1].Y != slots[2].Y || slots[2].Y >= slots[3].Y || slots[3].Y != slots[4].Y {
		t.Fatalf("expected [1, 2, 2] rows for 5 landscape windows, got %+v", slots)
	}
	// Top row single window must be horizontally centered.
	topCenter := slots[0].X + (slots[0].W+windowRailW)/2
	areaCenter := area.X + area.W/2
	if diff := topCenter - areaCenter; diff < -2 || diff > 2 {
		t.Fatalf("top window not centered: center=%d areaCenter=%d", topCenter, areaCenter)
	}
	// Every window stays inside area and no pair overlaps.
	for i, s := range slots {
		if s.X < area.X || s.Y < area.Y || s.X+s.W+windowRailW > area.X+area.W || s.Y+s.H > area.Y+area.H {
			t.Fatalf("slot[%d] out of bounds: %+v", i, s)
		}
		for j := i + 1; j < len(slots); j++ {
			o := slots[j]
			if s.X < o.X+o.W+windowRailW && o.X < s.X+s.W+windowRailW && s.Y < o.Y+o.H && o.Y < s.Y+s.H {
				t.Fatalf("slot[%d] overlaps slot[%d]: %+v vs %+v", i, j, s, o)
			}
		}
	}
	// 4 portrait phones should stay side-by-side in 1 row.
	phones := arrangeLayout(area, "expose", 4, 780, 1688)
	for i := 1; i < len(phones); i++ {
		if phones[i].Y != phones[0].Y {
			t.Fatalf("expected 4 portrait phones in 1 row, got %+v", phones)
		}
	}
}

func TestExposeSingleWindowFillsWorkAreaAndShrinksWhenMultiple(t *testing.T) {
	areas := []windowRect{
		{X: 0, Y: 30, W: 1440, H: 870},
		{X: 0, Y: 30, W: 1920, H: 1000},
	}
	for _, a := range areas {
		for _, dim := range [][2]int{{1170, 540}, {1280, 720}, {780, 1688}, {720, 1280}} {
			one := arrangeLayout(a, "expose", 1, dim[0], dim[1])[0]
			two := arrangeLayout(a, "expose", 2, dim[0], dim[1])[0]
			if one.W < two.W || one.H < two.H {
				t.Fatalf("area=%+v dim=%v: single %+v smaller than pair %+v", a, dim, one, two)
			}
			if one.X < a.X || one.Y < a.Y || one.X+one.W+windowRailW > a.X+a.W || one.Y+one.H > a.Y+a.H {
				t.Fatalf("area=%+v dim=%v: single out of bounds %+v", a, dim, one)
			}
			centerX := one.X + (one.W+windowRailW)/2
			if diff := centerX - (a.X + a.W/2); diff < -2 || diff > 2 {
				t.Fatalf("area=%+v dim=%v: single not centered (%+v)", a, dim, one)
			}
		}
	}
}
