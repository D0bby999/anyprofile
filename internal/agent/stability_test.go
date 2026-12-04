// SPDX-License-Identifier: AGPL-3.0-or-later

package agent

import (
	"encoding/json"
	"strings"
	"testing"
)

func TestFilterDOMSnapshotViewportOcclusionAndScrollable(t *testing.T) {
	doc := domSnapshotDoc{}
	// Nodes: 0=bgButton (occluded by modal), 1=offscreenBtn, 2=modalBackdrop, 3=modalConfirmBtn, 4=scrollList
	doc.Nodes.BackendNodeID = []int64{10, 11, 12, 13, 14}
	doc.Layout.NodeIndex = []int{0, 1, 2, 3, 4}
	doc.Layout.Bounds = [][]float64{
		{100, 100, 120, 40},   // 10: inside viewport, paintOrder 1 (behind modal)
		{100, 1800, 120, 40},  // 11: below viewport (vh=800)
		{0, 0, 1200, 800},     // 12: full-screen modal backdrop, paintOrder 50
		{400, 400, 120, 40},   // 13: button inside modal, paintOrder 55
		{50, 50, 300, 400},    // 14: scrollable container painted above modal, paintOrder 60
	}
	doc.Layout.PaintOrders = []int{1, 2, 50, 55, 60}
	doc.Layout.ClientRects = [][]float64{
		{0, 0, 120, 40},
		{0, 0, 120, 40},
		{0, 0, 1200, 800},
		{0, 0, 120, 40},
		{0, 0, 300, 400},
	}
	doc.Layout.ScrollRects = [][]float64{
		{0, 0, 120, 40},
		{0, 0, 120, 40},
		{0, 0, 1200, 800},
		{0, 0, 120, 40},
		{0, 0, 300, 2400}, // scrollable!
	}

	hints := filterDOMSnapshot(doc, 1200, 800)
	if hints.visible[10] {
		t.Fatal("expected background button 10 to be occluded by modal backdrop 12")
	}
	if hints.visible[11] {
		t.Fatal("expected offscreen button 11 to be filtered out")
	}
	if !hints.visible[13] {
		t.Fatal("expected foreground modal button 13 to be visible")
	}
	if !hints.scrollable[14] {
		t.Fatal("expected container 14 to be detected as scrollable")
	}

	rawStr := func(s string) *axValue {
		b, _ := json.Marshal(s)
		return &axValue{Value: b}
	}
	nodes := []axNode{
		{NodeID: "1", Role: rawStr("RootWebArea"), ChildIDs: []string{"2", "3", "4", "5"}},
		{NodeID: "2", Role: rawStr("button"), Name: rawStr("Hidden Behind Modal"), BackendDOMNodeID: 10},
		{NodeID: "3", Role: rawStr("button"), Name: rawStr("Offscreen Button"), BackendDOMNodeID: 11},
		{NodeID: "4", Role: rawStr("button"), Name: rawStr("Confirm"), BackendDOMNodeID: 13},
		{NodeID: "5", Role: rawStr("generic"), Name: rawStr("Feed"), BackendDOMNodeID: 14},
	}
	out := outlineFiltered(nodes, "1", MaxText, nil, hints)
	if strings.Contains(out, "Hidden Behind Modal") || strings.Contains(out, "Offscreen Button") {
		t.Fatalf("occluded/offscreen nodes leaked into filtered snapshot:\n%s", out)
	}
	if !strings.Contains(out, `button "Confirm" [ref=e13]`) {
		t.Fatalf("missing visible Confirm button:\n%s", out)
	}
	if !strings.Contains(out, `[scrollable]`) {
		t.Fatalf("missing [scrollable] tag:\n%s", out)
	}
}
