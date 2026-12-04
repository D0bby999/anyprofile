// SPDX-License-Identifier: AGPL-3.0-or-later

package automation

import (
	"encoding/json"
	"testing"
)

func TestFlowStoreCRUDAndSafety(t *testing.T) {
	fs := FlowStore{Dir: t.TempDir()}
	if _, err := fs.Save(SavedFlow{Name: "../evil"}); err == nil {
		t.Fatal("expected traversal flow name to be rejected")
	}
	saved, err := fs.Save(SavedFlow{
		Name:    "daily-claim",
		Surface: "mobile",
		Steps:   []json.RawMessage{json.RawMessage(`{"action":"tap","target":{"text":"Claim"}}`)},
	})
	if err != nil {
		t.Fatalf("Save: %v", err)
	}
	if saved.CreatedAt == "" || saved.UpdatedAt == "" {
		t.Fatalf("missing timestamps: %+v", saved)
	}
	list, err := fs.List()
	if err != nil || len(list) != 1 || list[0].Name != "daily-claim" {
		t.Fatalf("List = %+v err=%v", list, err)
	}
	if err := fs.Delete("daily-claim"); err != nil {
		t.Fatalf("Delete: %v", err)
	}
	list, _ = fs.List()
	if len(list) != 0 {
		t.Fatalf("expected empty list after delete, got %d", len(list))
	}
}

func TestHealMatch(t *testing.T) {
	outline := `
- button "Settings" [ref=e1]
- button "Claim Reward" [ref=e2]
- link "Help Center" [ref=e3]
`
	m, score, ok := HealMatch(outline, Target{Role: "button", Text: "Claim"})
	if !ok || m.Ref != "e2" || score < 0.70 {
		t.Fatalf("expected e2 healed, got ref=%q score=%.2f ok=%v", m.Ref, score, ok)
	}

	// Ambiguous two near-identical buttons should refuse to guess blindly.
	ambig := `
- button "Claim Gold" [ref=m1]
- button "Claim Wood" [ref=m2]
`
	if _, score, ok := HealMatch(ambig, Target{Role: "button", Text: "Claim"}); ok {
		t.Fatalf("expected ambiguous match to refuse, got ok=true score=%.2f", score)
	}
}
