// SPDX-License-Identifier: AGPL-3.0-or-later

package agent

import (
	"context"
	"encoding/json"
	"fmt"
	"strconv"
	"strings"
	"time"

	"github.com/D0bby999/anyprofile/internal/imgmark"
)

// WaitStable waits briefly for DOM mutations and document readiness to settle
// after an action (inspired by Chromium's PageStabilityMonitor /
// ObservationDelayController). Returns early (~150ms) on static pages and caps
// at maxWait on busy SPAs; never fails the caller.
func (b *Browser) WaitStable(ctx context.Context, id string, maxWait time.Duration) {
	if maxWait <= 0 {
		maxWait = 1200 * time.Millisecond
	}
	t, err := b.tab(ctx, id)
	if err != nil {
		return
	}
	wctx, cancel := context.WithTimeout(ctx, maxWait+300*time.Millisecond)
	defer cancel()

	expr := fmt.Sprintf(`new Promise(resolve => {
		const maxMs = %d;
		const quietMs = 150;
		let done = false;
		let obs = null;
		let quietTimer = null;
		const finish = () => {
			if (done) return;
			done = true;
			if (obs) { try { obs.disconnect(); } catch {} }
			if (quietTimer) clearTimeout(quietTimer);
			resolve(true);
		};
		const bump = () => {
			if (quietTimer) clearTimeout(quietTimer);
			quietTimer = setTimeout(() => {
				if (document.readyState === 'complete' || document.readyState === 'interactive') finish();
				else bump();
			}, quietMs);
		};
		try {
			obs = new MutationObserver(bump);
			if (document.documentElement) {
				obs.observe(document.documentElement, { childList: true, subtree: true, attributes: true });
			}
		} catch {}
		bump();
		setTimeout(finish, maxMs);
	})`, maxWait.Milliseconds())

	var out struct {
		Result struct {
			Value bool `json:"value"`
		} `json:"result"`
	}
	_ = b.call(wctx, t.session, "Runtime.evaluate", map[string]any{
		"expression":    expr,
		"awaitPromise":  true,
		"returnByValue": true,
	}, &out)
}

type layoutHints struct {
	visible    map[int64]bool
	scrollable map[int64]bool
}

type domSnapshotDoc struct {
	Nodes struct {
		BackendNodeID []int64 `json:"backendNodeId"`
	} `json:"nodes"`
	Layout struct {
		NodeIndex   []int       `json:"nodeIndex"`
		Bounds      [][]float64 `json:"bounds"`
		PaintOrders []int       `json:"paintOrders"`
		ClientRects [][]float64 `json:"clientRects"`
		ScrollRects [][]float64 `json:"scrollRects"`
	} `json:"layout"`
}

// filterDOMSnapshot extracts viewport-visible (non-occluded) and scrollable
// backendDOMNodeIDs from Chromium's DOMSnapshot.captureSnapshot layout tree,
// mirroring AnnotatedPageContent's visible_bounding_box + paint-order filtering.
func filterDOMSnapshot(doc domSnapshotDoc, vw, vh float64) layoutHints {
	hints := layoutHints{
		visible:    make(map[int64]bool),
		scrollable: make(map[int64]bool),
	}
	if vw <= 0 || vh <= 0 {
		return hints
	}
	type box struct {
		backendID int64
		x, y, w, h float64
		paintOrder int
	}
	var boxes []box
	nLayout := len(doc.Layout.NodeIndex)
	for i := 0; i < nLayout && i < len(doc.Layout.Bounds); i++ {
		ni := doc.Layout.NodeIndex[i]
		if ni < 0 || ni >= len(doc.Nodes.BackendNodeID) {
			continue
		}
		bid := doc.Nodes.BackendNodeID[ni]
		if bid <= 0 {
			continue
		}
		b := doc.Layout.Bounds[i]
		if len(b) < 4 || b[2] <= 0 || b[3] <= 0 {
			continue
		}
		// Intersects viewport?
		if b[0]+b[2] <= 0 || b[1]+b[3] <= 0 || b[0] >= vw || b[1] >= vh {
			continue
		}
		po := i
		if i < len(doc.Layout.PaintOrders) {
			po = doc.Layout.PaintOrders[i]
		}
		boxes = append(boxes, box{backendID: bid, x: b[0], y: b[1], w: b[2], h: b[3], paintOrder: po})

		if i < len(doc.Layout.ClientRects) && i < len(doc.Layout.ScrollRects) {
			cr, sr := doc.Layout.ClientRects[i], doc.Layout.ScrollRects[i]
			if len(cr) >= 4 && len(sr) >= 4 && (sr[3] > cr[3]+4 || sr[2] > cr[2]+4) {
				hints.scrollable[bid] = true
			}
		}
	}

	// Mark nodes visible unless a large higher-paint-order overlay (e.g. modal backdrop
	// covering >= 60% of the viewport) sits strictly above their center point.
	const overlayThreshold = 0.60
	var overlays []box
	for _, bx := range boxes {
		if bx.w*bx.h >= vw*vh*overlayThreshold {
			overlays = append(overlays, bx)
		}
	}
	for _, bx := range boxes {
		cx := bx.x + bx.w/2
		cy := bx.y + bx.h/2
		occluded := false
		for _, ov := range overlays {
			if ov.backendID == bx.backendID || ov.paintOrder <= bx.paintOrder {
				continue
			}
			// Skip if bx is likely inside the overlay (smaller area painted after ov is already excluded by paintOrder).
			if cx >= ov.x && cx <= ov.x+ov.w && cy >= ov.y && cy <= ov.y+ov.h {
				occluded = true
				break
			}
		}
		if !occluded {
			hints.visible[bx.backendID] = true
		}
	}
	return hints
}

func (b *Browser) captureLayoutHints(ctx context.Context, t *tab) (layoutHints, bool) {
	var vp struct {
		Result struct {
			Value string `json:"value"`
		} `json:"result"`
	}
	if err := b.call(ctx, t.session, "Runtime.evaluate", map[string]any{
		"expression":    `JSON.stringify({w:window.innerWidth||0,h:window.innerHeight||0})`,
		"returnByValue": true,
	}, &vp); err != nil {
		return layoutHints{}, false
	}
	var dim struct {
		W float64 `json:"w"`
		H float64 `json:"h"`
	}
	if json.Unmarshal([]byte(vp.Result.Value), &dim) != nil || dim.W <= 0 || dim.H <= 0 {
		return layoutHints{}, false
	}
	var snap struct {
		Documents []domSnapshotDoc `json:"documents"`
	}
	if err := b.call(ctx, t.session, "DOMSnapshot.captureSnapshot", map[string]any{
		"computedStyles":    []string{},
		"includeDOMRects":   true,
		"includePaintOrder": true,
	}, &snap); err != nil || len(snap.Documents) == 0 {
		return layoutHints{}, false
	}
	return filterDOMSnapshot(snap.Documents[0], dim.W, dim.H), true
}

// SnapshotWithOpts extends SnapshotMode with APC-style viewport_only filtering
// (drops offscreen/occluded elements and tags scrollable containers).
func (b *Browser) SnapshotWithOpts(ctx context.Context, id, ref, mode string, viewportOnly bool) (string, error) {
	if !viewportOnly {
		return b.SnapshotMode(ctx, id, ref, mode)
	}
	t, err := b.tab(ctx, id)
	if err != nil {
		return "", err
	}
	hints, ok := b.captureLayoutHints(ctx, t)
	if !ok || len(hints.visible) == 0 {
		return b.SnapshotMode(ctx, id, ref, mode)
	}

	b.mu.Lock()
	prev := t.lastSnapshot
	b.mu.Unlock()

	var f *frameSess
	var want int64
	if ref != "" {
		if want, f, err = b.resolve(t, ref); err != nil {
			return "", err
		}
	}
	params := map[string]any{}
	if f != nil && !f.oopif {
		params["frameId"] = f.id
	}
	var r struct {
		Nodes []axNode `json:"nodes"`
	}
	if err := b.call(ctx, sessionOf(t, f), "Accessibility.getFullAXTree", params, &r); err != nil {
		return "", err
	}
	root := ""
	if ref != "" {
		for _, n := range r.Nodes {
			if n.BackendDOMNodeID == want {
				root = n.NodeID
				break
			}
		}
		if root == "" {
			return "", errGone(ref)
		}
	}

	body := b.subtreeFiltered(t, f, r.Nodes, root, MaxText, hints)
	if ref == "" {
		b.mu.Lock()
		t.lastSnapshot = body
		b.mu.Unlock()
	}
	page := b.describe(ctx, t)
	head := fmt.Sprintf("Tab %s: %s\nURL: %s\n", page.ID, page.Title, page.URL)
	if page.Dialog != "" {
		head += "Dialog: " + page.Dialog + "\n"
	}
	full := head + "\n" + body
	switch mode {
	case "interactive":
		return Interactive(full), nil
	case "diff":
		diff, isDiff := imgmark.SnapshotDiff(prev, body)
		if isDiff {
			return head + "\n\n" + diff, nil
		}
		return full, nil
	default:
		return full, nil
	}
}

func (b *Browser) subtreeFiltered(t *tab, f *frameSess, nodes []axNode, root string, limit int, hints layoutHints) string {
	if root == "" && len(nodes) > 0 {
		root = nodes[0].NodeID
	}
	return outlineFiltered(nodes, root, limit, func(n int64) string { return t.refFor(n, f) }, hints)
}

func outlineFiltered(nodes []axNode, root string, limit int, ref func(int64) string, hints layoutHints) string {
	if ref == nil {
		ref = func(n int64) string { return "e" + strconv.FormatInt(n, 10) }
	}
	byID := make(map[string]*axNode, len(nodes))
	for i := range nodes {
		byID[nodes[i].NodeID] = &nodes[i]
	}
	var sb strings.Builder
	left := 0
	var walk func(id, parentName string, depth int)
	walk = func(id, parentName string, depth int) {
		n := byID[id]
		if n == nil {
			return
		}
		if sb.Len() > limit {
			left++
			return
		}
		role, name := n.Role.str(), clean(n.Name.str())
		if role == "InlineTextBox" || role == "LineBreak" {
			return
		}
		focusable := false
		for _, p := range n.Properties {
			if p.Name == "focusable" && p.Value.str() == "true" {
				focusable = true
			}
		}
		hasRef := n.BackendDOMNodeID != 0 && !n.Ignored && (actionable[role] || (focusable && name != ""))
		isVis := n.BackendDOMNodeID == 0 || hints.visible[n.BackendDOMNodeID]
		isScroll := n.BackendDOMNodeID != 0 && hints.scrollable[n.BackendDOMNodeID]
		skip := n.Ignored || role == "RootWebArea" || !isVis || (wrappers[role] && !hasRef && !isScroll && name == "") ||
			(role == "StaticText" && (name == "" || name == parentName))
		next := depth
		if !skip {
			sb.WriteString(strings.Repeat("  ", depth))
			if role == "StaticText" {
				sb.WriteString("- text: " + strconv.Quote(name))
			} else {
				sb.WriteString("- " + role)
				if name != "" {
					sb.WriteString(" " + strconv.Quote(name))
				}
				if hasRef {
					sb.WriteString(" [ref=" + ref(n.BackendDOMNodeID) + "]")
				}
				if isScroll {
					sb.WriteString(" [scrollable]")
				}
				for _, s := range states {
					for _, p := range n.Properties {
						if p.Name != s {
							continue
						}
						switch v := p.Value.str(); {
						case s == "level":
							sb.WriteString(" [level=" + v + "]")
						case v == "true" || v == "mixed":
							sb.WriteString(" [" + s + "]")
						}
					}
				}
				if v := clean(n.Value.str()); v != "" && v != name {
					sb.WriteString(" [value=" + strconv.Quote(v) + "]")
				}
			}
			sb.WriteByte('\n')
			next = depth + 1
			parentName = name
		}
		for _, c := range n.ChildIDs {
			walk(c, parentName, next)
		}
	}
	walk(root, "", 0)
	out := sb.String()
	if left > 0 {
		out += fmt.Sprintf("… cut at %d characters; %d more elements.\n", limit, left)
	}
	return out
}
