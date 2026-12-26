// SPDX-License-Identifier: AGPL-3.0-or-later

package launcher

import (
	"context"
	"encoding/json"
	"errors"
	"math"
	"sort"
	"time"

	"github.com/D0bby999/anyprofile/internal/cdppipe"
)

type Rect struct{ X, Y, W, H int }

var screenArea = workArea

var ErrNoScreen = errors.New("could not read the size of the screen")

const cellGap = 8

const (
	minTileW = 460
	minTileH = 340
)

func grid(area Rect, n int) []Rect {
	if n <= 0 {
		return nil
	}
	cols := int(math.Ceil(math.Sqrt(float64(n))))
	rows := (n + cols - 1) / cols
	w := (area.W - cellGap*(cols-1)) / cols
	h := (area.H - cellGap*(rows-1)) / rows
	out := make([]Rect, n)
	for i := range out {
		out[i] = Rect{X: area.X + (i%cols)*(w+cellGap), Y: area.Y + (i/cols)*(h+cellGap), W: w, H: h}
	}
	return out
}

func (l *Launcher) Arrange(ctx context.Context, order []string, raise bool) (int, error) {
	return l.arrange(ctx, order, nil, raise)
}

func (l *Launcher) Tile(ctx context.Context, ids []string) (int, error) {
	return l.arrange(ctx, ids, ids, true)
}

func (l *Launcher) arrange(ctx context.Context, order, only []string, raise bool) (int, error) {
	area, ok := screenArea()
	if !ok {
		return 0, ErrNoScreen
	}
	type open struct {
		pid     int
		cdp     *cdppipe.Conn
		started time.Time
		place   int
	}
	at := make(map[string]int, len(order))
	for i, id := range order {
		at[id] = i
	}
	wanted := make(map[string]bool, len(only))
	for _, id := range only {
		wanted[id] = true
	}
	var ps []open
	l.mu.Lock()
	for id, p := range l.procs {
		if only != nil && !wanted[id] {
			continue
		}
		if p.info.State == Running && p.info.Mode != ModeAgent && p.cdp != nil {
			place, ok := at[id]
			if !ok {
				place = len(order)
			}
			ps = append(ps, open{p.info.PID, p.cdp, p.started, place})
		}
	}
	l.mu.Unlock()
	sort.Slice(ps, func(i, j int) bool {
		if ps[i].place != ps[j].place {
			return ps[i].place < ps[j].place
		}
		return ps[i].started.Before(ps[j].started)
	})
	placed := 0
	cells := grid(area, len(ps))
	if only != nil && len(cells) > 0 && (cells[0].W < minTileW || cells[0].H < minTileH) {
		return 0, nil
	}
	front := -1
	for i, r := range cells {
		if err := placeWindow(ctx, ps[i].cdp, r); err != nil {
			l.log.Warn("arrange window", "pid", ps[i].pid, "err", err)
			continue
		}
		if front < 0 && onCurrentDesktop(ps[i].pid) {
			front = i
		}
		placed++
	}
	if raise && front >= 0 {
		l.claimFront()
		for i := len(ps) - 1; i >= 0; i-- {
			if onCurrentDesktop(ps[i].pid) {
				activate(ps[i].pid)
			}
		}
		activate(ps[front].pid)
	}
	return placed, nil
}

const windowWait = 10 * time.Second

func placeWindow(ctx context.Context, c *cdppipe.Conn, r Rect) error {
	ctx, cancel := context.WithTimeout(ctx, windowWait)
	defer cancel()
	ts, err := pageTargets(ctx, c)
	for err == nil && len(ts) == 0 {
		select {
		case <-ctx.Done():
			return errors.New("no window")
		case <-time.After(200 * time.Millisecond):
		}
		ts, err = pageTargets(ctx, c)
	}
	if err != nil {
		return err
	}
	raw, err := c.Call(ctx, "", "Browser.getWindowForTarget", map[string]any{"targetId": ts[0].TargetID})
	if err != nil {
		return err
	}
	var w struct {
		WindowID int `json:"windowId"`
	}
	if err := json.Unmarshal(raw, &w); err != nil {
		return err
	}
	if _, err := c.Call(ctx, "", "Browser.setWindowBounds", map[string]any{
		"windowId": w.WindowID, "bounds": map[string]any{"windowState": "normal"}}); err != nil {
		return err
	}
	_, err = c.Call(ctx, "", "Browser.setWindowBounds", map[string]any{"windowId": w.WindowID,
		"bounds": map[string]any{"left": r.X, "top": r.Y, "width": r.W, "height": r.H}})
	return err
}

const (
	minHeadlessW = 900
	minHeadlessH = 600
)

// ensureHeadlessMinWindow rescues headless profiles whose persisted Chrome
// Preferences saved a tiny window (e.g. 500x288), where --window-size is ignored.
func ensureHeadlessMinWindow(ctx context.Context, c *cdppipe.Conn, w, h int) {
	if c == nil || w <= 0 || h <= 0 {
		return
	}
	ctx, cancel := context.WithTimeout(ctx, 2*time.Second)
	defer cancel()
	ts, err := pageTargets(ctx, c)
	for err == nil && len(ts) == 0 {
		select {
		case <-ctx.Done():
			return
		case <-time.After(100 * time.Millisecond):
		}
		ts, err = pageTargets(ctx, c)
	}
	if err != nil || len(ts) == 0 {
		return
	}
	seen := map[int]bool{}
	for _, tgt := range ts {
		raw, err := c.Call(ctx, "", "Browser.getWindowForTarget", map[string]any{"targetId": tgt.TargetID})
		if err != nil {
			continue
		}
		var win struct {
			WindowID int `json:"windowId"`
			Bounds   struct {
				Width       int    `json:"width"`
				Height      int    `json:"height"`
				WindowState string `json:"windowState"`
			} `json:"bounds"`
		}
		if err := json.Unmarshal(raw, &win); err != nil || win.WindowID == 0 || seen[win.WindowID] {
			continue
		}
		seen[win.WindowID] = true
		tooSmall := win.Bounds.Width < minHeadlessW || win.Bounds.Height < minHeadlessH
		if !tooSmall && win.Bounds.WindowState != "minimized" {
			continue
		}
		_, _ = c.Call(ctx, "", "Browser.setWindowBounds", map[string]any{
			"windowId": win.WindowID,
			"bounds":   map[string]any{"windowState": "normal"},
		})
		_, _ = c.Call(ctx, "", "Browser.setWindowBounds", map[string]any{
			"windowId": win.WindowID,
			"bounds":   map[string]any{"width": w, "height": h},
		})
	}
}
