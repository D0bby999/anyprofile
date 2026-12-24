// SPDX-License-Identifier: AGPL-3.0-or-later

// SPDX-License-Identifier: AGPL-3.0-or-later

package realtime

import (
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"path/filepath"
	"strings"
	"testing"
	"time"
)

func TestLedgerPersistenceAndCompactContext(t *testing.T) {
	dbPath := filepath.Join(t.TempDir(), "ledger.db")

	l, err := OpenLedger(dbPath)
	if err != nil {
		t.Fatalf("OpenLedger: %v", err)
	}

	wantState := VMState{
		VMID:           "vm-pioneer-1",
		CurrentGoal:    "Collect daily rewards and claim quest milestones",
		SubgoalStack:   []string{"open_app", "dismiss_banner", "open_quests", "claim_all"},
		ActiveScreenID: "quests_modal",
		Cooldowns: map[string]int64{
			"claim_btn": time.Now().Add(90 * time.Second).UnixMilli(),
		},
		StuckCounter: 1,
		UpdatedAt:    time.Now().UnixMilli(),
	}
	if err := l.SaveState(wantState); err != nil {
		t.Fatalf("SaveState: %v", err)
	}

	for i := 1; i <= 15; i++ {
		actionJSON := fmt.Sprintf(`{"Action":"tap","X":%d,"Y":%d,"note":"%s"}`, 100+i*10, 200+i*5, strings.Repeat("x", 160))
		r := Receipt{
			VMID:       wantState.VMID,
			Seq:        int64(i),
			StateEpoch: 2,
			ScreenHash: uint64(0x1000 + i),
			ActionJSON: actionJSON,
			PostHash:   uint64(0x2000 + i),
			OK:         i%5 != 0,
			ElapsedMS:  int64(15 + i),
		}
		if err := l.AppendReceipt(r); err != nil {
			t.Fatalf("AppendReceipt(%d): %v", i, err)
		}
	}

	if err := l.Close(); err != nil {
		t.Fatalf("Close: %v", err)
	}

	reopened, err := OpenLedger(dbPath)
	if err != nil {
		t.Fatalf("reopen OpenLedger: %v", err)
	}
	defer func() { _ = reopened.Close() }()

	gotState, err := reopened.GetState(wantState.VMID)
	if err != nil {
		t.Fatalf("GetState: %v", err)
	}
	if gotState.VMID != wantState.VMID ||
		gotState.CurrentGoal != wantState.CurrentGoal ||
		gotState.ActiveScreenID != wantState.ActiveScreenID ||
		gotState.StuckCounter != wantState.StuckCounter ||
		len(gotState.SubgoalStack) != len(wantState.SubgoalStack) {
		t.Fatalf("persisted state mismatch: got %+v, want %+v", gotState, wantState)
	}

	recent, err := reopened.RecentReceipts(wantState.VMID, 15)
	if err != nil {
		t.Fatalf("RecentReceipts: %v", err)
	}
	if len(recent) != 15 || recent[0].Seq != 1 || recent[14].Seq != 15 {
		t.Fatalf("unexpected recent receipts: len=%d first=%d last=%d", len(recent), recent[0].Seq, recent[len(recent)-1].Seq)
	}

	ctxStr := reopened.CompactPromptContext(wantState.VMID)
	if ctxStr == "" {
		t.Fatal("CompactPromptContext returned empty string")
	}
	if len(ctxStr) >= 3200 {
		t.Fatalf("CompactPromptContext exceeded 3200 chars: got %d", len(ctxStr))
	}
	if !strings.Contains(ctxStr, "VM=vm-pioneer-1") || !strings.Contains(ctxStr, "Recent:") {
		t.Fatalf("CompactPromptContext missing expected sections: %q", ctxStr)
	}
}

func TestRAMAdmissionController16GiB(t *testing.T) {
	cases := []struct {
		name       string
		hostRAMGiB float64
		activeVMs  int
		ready      bool
		want       TierPolicy
	}{
		{name: "16GiB_4VMs_ready", hostRAMGiB: 16, activeVMs: 4, ready: true, want: TierLocal4BMLX},
		{name: "16GiB_6VMs_ready", hostRAMGiB: 16, activeVMs: 6, ready: true, want: TierLocalFastVLM},
		{name: "16GiB_7VMs_ready", hostRAMGiB: 16, activeVMs: 7, ready: true, want: TierCloudBurst},
		{name: "16GiB_worker_not_ready", hostRAMGiB: 16, activeVMs: 4, ready: false, want: TierCloudBurst},
		{name: "32GiB_8VMs_ready", hostRAMGiB: 32, activeVMs: 8, ready: true, want: TierLocal7B},
		{name: "32GiB_18VMs_ready", hostRAMGiB: 32, activeVMs: 18, ready: true, want: TierCloudBurst},
	}

	for _, tc := range cases {
		t.Run(tc.name, func(t *testing.T) {
			got := SelectTierPolicy(tc.hostRAMGiB, tc.activeVMs, tc.ready)
			if got != tc.want {
				t.Fatalf("SelectTierPolicy(%.0f, %d, %v) = %v, want %v",
					tc.hostRAMGiB, tc.activeVMs, tc.ready, got, tc.want)
			}
		})
	}
}

func TestLoopBreakerTriggersOn3Repeats(t *testing.T) {
	lb := NewLoopBreaker()
	fixedNow := time.Unix(1_700_000_000, 0)
	lb.nowFn = func() time.Time { return fixedNow }

	const (
		vmID       = "vm-loop-1"
		screenHash = uint64(0xdeadbeefcafebabe)
		actionKey  = "tap:540,960"
	)

	if lb.Check(vmID, screenHash, actionKey) {
		t.Fatal("1st occurrence should not trigger loop breaker")
	}
	if lb.Check(vmID, screenHash, actionKey) {
		t.Fatal("2nd occurrence should not trigger loop breaker")
	}
	if !lb.Check(vmID, screenHash, actionKey) {
		t.Fatal("3rd repeat of same (hash, action) should trigger loop breaker")
	}
}

type mockSkillEnv struct {
	hashes   []uint64
	stepIdx  int
	executed []ChunkStep
}

func (m *mockSkillEnv) ZoneHash(_ context.Context, _ string, _, _, _, _ float64) (uint64, error) {
	if m.stepIdx >= len(m.hashes) {
		return m.hashes[len(m.hashes)-1], nil
	}
	return m.hashes[m.stepIdx], nil
}

func (m *mockSkillEnv) MatchTemplate(_ context.Context, _ []byte, _, _ int, _, _, _, _ float64) (bool, error) {
	return true, nil
}

func (m *mockSkillEnv) MatchOCR(_ context.Context, _ string, _, _, _, _ float64) (bool, error) {
	return true, nil
}

func (m *mockSkillEnv) ExecuteStep(_ context.Context, step ChunkStep) error {
	m.executed = append(m.executed, step)
	m.stepIdx++
	return nil
}

func TestHiveMindCompileRunAndPatch(t *testing.T) {
	dbPath := filepath.Join(t.TempDir(), "hivemind.db")

	hm, err := OpenHiveMind(dbPath)
	if err != nil {
		t.Fatalf("OpenHiveMind: %v", err)
	}
	defer func() { _ = hm.Close() }()

	step1JSON, err := json.Marshal(ChunkStep{Action: "tap", X: 320, Y: 640})
	if err != nil {
		t.Fatalf("marshal step1: %v", err)
	}
	step2JSON, err := json.Marshal(ChunkStep{Action: "tap", X: 540, Y: 1200})
	if err != nil {
		t.Fatalf("marshal step2: %v", err)
	}

	receipts := []Receipt{
		{
			ID:         1,
			VMID:       "pioneer-account-1",
			Seq:        1,
			ScreenHash: 0x1111111111111111,
			ActionJSON: string(step1JSON),
			PostHash:   0x2222222222222222,
			OK:         true,
		},
		{
			ID:         2,
			VMID:       "pioneer-account-1",
			Seq:        2,
			ScreenHash: 0x9999999999999999,
			ActionJSON: string(step1JSON),
			PostHash:   0x9999999999999999,
			OK:         false, // Failed receipt must be skipped during compilation.
		},
		{
			ID:         3,
			VMID:       "pioneer-account-1",
			Seq:        3,
			ScreenHash: 0x2222222222222222,
			ActionJSON: string(step2JSON),
			PostHash:   0x3333333333333333,
			OK:         true,
		},
	}

	compiled, err := hm.CompileFromReceipts("daily_checkin", "com.example.pioneer", receipts, []string{"skip_promo"})
	if err != nil {
		t.Fatalf("CompileFromReceipts: %v", err)
	}
	if compiled.Version != 1 || len(compiled.Steps) != 2 {
		t.Fatalf("unexpected compiled capsule: version=%d steps=%d", compiled.Version, len(compiled.Steps))
	}

	got, ok := hm.Get(compiled.ID)
	if !ok || got.ID != compiled.ID || got.Name != "daily_checkin" {
		t.Fatalf("Get(%q) = (%+v, %v), want compiled capsule", compiled.ID, got, ok)
	}
	listed := hm.List()
	if len(listed) != 1 || listed[0].ID != compiled.ID {
		t.Fatalf("List() returned %d items, want 1 (%s)", len(listed), compiled.ID)
	}

	env := &mockSkillEnv{
		hashes: []uint64{
			0x1111111111111111,
			0x2222222222222222,
			0x3333333333333333,
		},
	}
	completed, fallbacks, _, err := hm.RunSkill(context.Background(), compiled.ID, env, env, func(_ context.Context, _ int, _ SkillStep, reason string) (*VisualAnchor, *ChunkStep, error) {
		return nil, nil, fmt.Errorf("unexpected fallback: %s", reason)
	})
	if err != nil {
		t.Fatalf("RunSkill: %v", err)
	}
	if completed != 2 || fallbacks != 0 || len(env.executed) != 2 {
		t.Fatalf("RunSkill result: completed=%d fallbacks=%d executed=%d, want 2/0/2", completed, fallbacks, len(env.executed))
	}

	newAnchor := VisualAnchor{
		Zone:       "full",
		ZoneHash:   0x4444444444444444,
		MaxHamming: 4,
		NormW:      1.0,
		NormH:      1.0,
	}
	newStep := ChunkStep{Action: "tap", X: 600, Y: 1280}
	patched, err := hm.PatchStep(compiled.ID, 1, newAnchor, newStep)
	if err != nil {
		t.Fatalf("PatchStep: %v", err)
	}
	if patched.Version != 2 {
		t.Fatalf("patched Version = %d, want 2", patched.Version)
	}

	cached, ok := hm.Get(compiled.ID)
	if !ok {
		t.Fatalf("Get(%q) after PatchStep returned false", compiled.ID)
	}
	if cached.Version != 2 || cached.Steps[1].Action.X != 600 || cached.Steps[1].Gate.ZoneHash != 0x4444444444444444 {
		t.Fatalf("atomic cache did not hot-reload patched step: %+v", cached)
	}
}

func TestMetricsAndBudgetCap(t *testing.T) {
	m := NewMetrics()
	m.RecordS0(4 * time.Millisecond)
	m.RecordS0(6 * time.Millisecond)
	m.RecordS1(120 * time.Millisecond)
	m.BargeInCount.Add(3)
	m.RecordUsage(1500, 350, 750_000)

	snap := m.Snapshot()
	if got := snap["s0_hits"]; got != int64(2) {
		t.Fatalf("s0_hits = %v, want 2", got)
	}
	if got := snap["s1_hits"]; got != int64(1) {
		t.Fatalf("s1_hits = %v, want 1", got)
	}
	if got := snap["barge_in_count"]; got != int64(3) {
		t.Fatalf("barge_in_count = %v, want 3", got)
	}
	if got := snap["tokens_in"]; got != int64(1500) {
		t.Fatalf("tokens_in = %v, want 1500", got)
	}
	if got := snap["tokens_out"]; got != int64(350) {
		t.Fatalf("tokens_out = %v, want 350", got)
	}
	if got := snap["estimated_cost_micro_usd"]; got != int64(750_000) {
		t.Fatalf("estimated_cost_micro_usd = %v, want 750000", got)
	}

	if err := m.CheckBudget(1_000_000); err != nil {
		t.Fatalf("CheckBudget under cap returned unexpected error: %v", err)
	}

	m.RecordUsage(500, 100, 300_000)
	err := m.CheckBudget(1_000_000)
	if !errors.Is(err, ErrBudgetExceeded) {
		t.Fatalf("CheckBudget over cap = %v, want ErrBudgetExceeded", err)
	}
}
