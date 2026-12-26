// SPDX-License-Identifier: AGPL-3.0-or-later

package realtime

import (
	"database/sql"
	"encoding/json"
	"errors"
	"fmt"
	"slices"
	"strings"
	"time"

	_ "modernc.org/sqlite"
)

// VMState represents the durable execution state for a single mobile VM.
type VMState struct {
	VMID           string           `json:"vm_id"`
	CurrentGoal    string           `json:"current_goal"`
	SubgoalStack   []string         `json:"subgoal_stack"`
	ActiveScreenID string           `json:"active_screen_id"`
	Cooldowns      map[string]int64 `json:"cooldowns"`
	StuckCounter   int              `json:"stuck_counter"`
	UpdatedAt      int64            `json:"updated_at"`
}

// Receipt records an executed action and its pre/post visual hashes.
type Receipt struct {
	ID         int64  `json:"id"`
	VMID       string `json:"vm_id"`
	Seq        int64  `json:"seq"`
	StateEpoch int64  `json:"state_epoch"`
	ScreenHash uint64 `json:"screen_hash"`
	ActionJSON string `json:"action_json"`
	PostHash   uint64 `json:"post_hash"`
	OK         bool   `json:"ok"`
	ElapsedMS  int64  `json:"elapsed_ms"`
	CreatedAt  int64  `json:"created_at"`
}

// Ledger persists per-VM state and action receipts in SQLite (WAL mode).
type Ledger struct {
	db *sql.DB
}

// OpenLedger opens or initializes the SQLite ledger at dbPath.
func OpenLedger(dbPath string) (*Ledger, error) {
	db, err := sql.Open("sqlite", dbPath)
	if err != nil {
		return nil, fmt.Errorf("ledger: open sqlite: %w", err)
	}
	db.SetMaxOpenConns(1)

	pragmas := []string{
		"PRAGMA journal_mode=WAL;",
		"PRAGMA busy_timeout=5000;",
		"PRAGMA synchronous=NORMAL;",
		"PRAGMA foreign_keys=ON;",
	}
	for _, p := range pragmas {
		if _, err := db.Exec(p); err != nil {
			_ = db.Close()
			return nil, fmt.Errorf("ledger: exec %q: %w", p, err)
		}
	}

	const schema = `
CREATE TABLE IF NOT EXISTS vm_state (
	vm_id TEXT PRIMARY KEY,
	current_goal TEXT NOT NULL DEFAULT '',
	subgoal_stack_json TEXT NOT NULL DEFAULT '[]',
	active_screen_id TEXT NOT NULL DEFAULT '',
	cooldowns_json TEXT NOT NULL DEFAULT '{}',
	stuck_counter INTEGER NOT NULL DEFAULT 0,
	updated_at INTEGER NOT NULL DEFAULT 0
);
CREATE TABLE IF NOT EXISTS action_receipts (
	id INTEGER PRIMARY KEY AUTOINCREMENT,
	vm_id TEXT NOT NULL,
	seq INTEGER NOT NULL,
	state_epoch INTEGER NOT NULL,
	screen_hash INTEGER NOT NULL,
	action_json TEXT NOT NULL,
	post_hash INTEGER NOT NULL,
	ok INTEGER NOT NULL,
	elapsed_ms INTEGER NOT NULL,
	created_at INTEGER NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_action_receipts_vm_id ON action_receipts(vm_id, id DESC);
`
	if _, err := db.Exec(schema); err != nil {
		_ = db.Close()
		return nil, fmt.Errorf("ledger: init schema: %w", err)
	}
	return &Ledger{db: db}, nil
}

// SaveState upserts the VM's current execution state.
func (l *Ledger) SaveState(st VMState) error {
	if st.VMID == "" {
		return errors.New("ledger: vm_id is required")
	}
	if st.SubgoalStack == nil {
		st.SubgoalStack = []string{}
	}
	if st.Cooldowns == nil {
		st.Cooldowns = map[string]int64{}
	}
	if st.UpdatedAt == 0 {
		st.UpdatedAt = time.Now().UnixMilli()
	}

	stackJSON, err := json.Marshal(st.SubgoalStack)
	if err != nil {
		return fmt.Errorf("ledger: marshal subgoal_stack: %w", err)
	}
	coolJSON, err := json.Marshal(st.Cooldowns)
	if err != nil {
		return fmt.Errorf("ledger: marshal cooldowns: %w", err)
	}

	const q = `
INSERT INTO vm_state (vm_id, current_goal, subgoal_stack_json, active_screen_id, cooldowns_json, stuck_counter, updated_at)
VALUES (?, ?, ?, ?, ?, ?, ?)
ON CONFLICT(vm_id) DO UPDATE SET
	current_goal = excluded.current_goal,
	subgoal_stack_json = excluded.subgoal_stack_json,
	active_screen_id = excluded.active_screen_id,
	cooldowns_json = excluded.cooldowns_json,
	stuck_counter = excluded.stuck_counter,
	updated_at = excluded.updated_at;
`
	_, err = l.db.Exec(q, st.VMID, st.CurrentGoal, string(stackJSON), st.ActiveScreenID, string(coolJSON), st.StuckCounter, st.UpdatedAt)
	if err != nil {
		return fmt.Errorf("ledger: save state: %w", err)
	}
	return nil
}

// GetState retrieves the stored state for vmID.
func (l *Ledger) GetState(vmID string) (VMState, error) {
	const q = `
SELECT vm_id, current_goal, subgoal_stack_json, active_screen_id, cooldowns_json, stuck_counter, updated_at
FROM vm_state WHERE vm_id = ?;
`
	var (
		st        VMState
		stackJSON string
		coolJSON  string
	)
	err := l.db.QueryRow(q, vmID).Scan(
		&st.VMID,
		&st.CurrentGoal,
		&stackJSON,
		&st.ActiveScreenID,
		&coolJSON,
		&st.StuckCounter,
		&st.UpdatedAt,
	)
	if err != nil {
		return VMState{}, err
	}
	if err := json.Unmarshal([]byte(stackJSON), &st.SubgoalStack); err != nil {
		st.SubgoalStack = nil
	}
	if err := json.Unmarshal([]byte(coolJSON), &st.Cooldowns); err != nil {
		st.Cooldowns = map[string]int64{}
	}
	return st, nil
}

// AppendReceipt inserts a new action receipt for a VM.
func (l *Ledger) AppendReceipt(r Receipt) error {
	if r.VMID == "" {
		return errors.New("ledger: vm_id is required")
	}
	if r.CreatedAt == 0 {
		r.CreatedAt = time.Now().UnixMilli()
	}
	okInt := 0
	if r.OK {
		okInt = 1
	}

	const q = `
INSERT INTO action_receipts (vm_id, seq, state_epoch, screen_hash, action_json, post_hash, ok, elapsed_ms, created_at)
VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?);
`
	_, err := l.db.Exec(
		q,
		r.VMID,
		r.Seq,
		r.StateEpoch,
		int64(r.ScreenHash),
		r.ActionJSON,
		int64(r.PostHash),
		okInt,
		r.ElapsedMS,
		r.CreatedAt,
	)
	if err != nil {
		return fmt.Errorf("ledger: append receipt: %w", err)
	}
	return nil
}

// RecentReceipts returns up to limit most recent receipts for vmID in chronological order.
func (l *Ledger) RecentReceipts(vmID string, limit int) ([]Receipt, error) {
	if limit <= 0 {
		limit = 10
	}
	const q = `
SELECT id, vm_id, seq, state_epoch, screen_hash, action_json, post_hash, ok, elapsed_ms, created_at
FROM action_receipts
WHERE vm_id = ?
ORDER BY id DESC
LIMIT ?;
`
	rows, err := l.db.Query(q, vmID, limit)
	if err != nil {
		return nil, fmt.Errorf("ledger: recent receipts: %w", err)
	}
	defer rows.Close()

	var out []Receipt
	for rows.Next() {
		var (
			r      Receipt
			sh, ph int64
			okInt  int
		)
		if err := rows.Scan(&r.ID, &r.VMID, &r.Seq, &r.StateEpoch, &sh, &r.ActionJSON, &ph, &okInt, &r.ElapsedMS, &r.CreatedAt); err != nil {
			return nil, fmt.Errorf("ledger: scan receipt: %w", err)
		}
		r.ScreenHash = uint64(sh)
		r.PostHash = uint64(ph)
		r.OK = okInt != 0
		out = append(out, r)
	}
	if err := rows.Err(); err != nil {
		return nil, err
	}

	// Reverse to chronological order (oldest -> newest).
	for i, j := 0, len(out)-1; i < j; i, j = i+1, j-1 {
		out[i], out[j] = out[j], out[i]
	}
	return out, nil
}

// CompactPromptContext builds a bounded (<800 tokens / <=2800 chars) prompt summary of VM state and recent actions.
func (l *Ledger) CompactPromptContext(vmID string) string {
	const maxChars = 2800

	var b strings.Builder
	st, err := l.GetState(vmID)
	if err == nil {
		fmt.Fprintf(&b, "VM=%s Screen=%s Stuck=%d\n", st.VMID, st.ActiveScreenID, st.StuckCounter)
		if st.CurrentGoal != "" {
			fmt.Fprintf(&b, "Goal: %s\n", truncateStr(st.CurrentGoal, 300))
		}
		if len(st.SubgoalStack) > 0 {
			start := max(0, len(st.SubgoalStack)-4)
			fmt.Fprintf(&b, "Subgoals: %s\n", truncateStr(strings.Join(st.SubgoalStack[start:], " > "), 300))
		}
		now := time.Now().UnixMilli()
		var activeCD []string
		for k, exp := range st.Cooldowns {
			if exp > now {
				activeCD = append(activeCD, fmt.Sprintf("%s(%ds)", k, (exp-now)/1000))
			}
		}
		if len(activeCD) > 0 {
			slices.Sort(activeCD)
			fmt.Fprintf(&b, "Cooldowns: %s\n", truncateStr(strings.Join(activeCD, ", "), 200))
		}
	}

	receipts, err := l.RecentReceipts(vmID, 8)
	if err == nil && len(receipts) > 0 {
		b.WriteString("Recent:\n")
		for _, r := range receipts {
			status := "OK"
			if !r.OK {
				status = "FAIL"
			}
			changed := "same"
			if r.PostHash != r.ScreenHash {
				changed = "chg"
			}
			line := fmt.Sprintf("- #%d [%s/%s %dms] %s\n", r.Seq, status, changed, r.ElapsedMS, truncateStr(r.ActionJSON, 180))
			if b.Len()+len(line) > maxChars {
				break
			}
			b.WriteString(line)
		}
	}

	return truncateStr(b.String(), maxChars)
}

// Close closes the underlying SQLite database connection.
func (l *Ledger) Close() error {
	if l == nil || l.db == nil {
		return nil
	}
	return l.db.Close()
}

func truncateStr(s string, maxLen int) string {
	runes := []rune(s)
	if len(runes) <= maxLen {
		return s
	}
	if maxLen <= 3 {
		return string(runes[:maxLen])
	}
	return string(runes[:maxLen-3]) + "..."
}
