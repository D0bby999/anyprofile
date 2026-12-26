// SPDX-License-Identifier: AGPL-3.0-or-later

package realtime

import (
	"context"
	"crypto/sha256"
	"database/sql"
	"encoding/hex"
	"encoding/json"
	"errors"
	"fmt"
	"maps"
	"math/bits"
	"slices"
	"sync"
	"sync/atomic"
	"time"

	_ "modernc.org/sqlite"
)

// VisualAnchor defines a fast S0 visual precondition for a skill step.
type VisualAnchor struct {
	Zone       string           `json:"zone"`
	ZoneHash   uint64           `json:"zone_hash"`
	MaxHamming int              `json:"max_hamming"`
	Template   []byte           `json:"template,omitempty"`
	TplW       int              `json:"tpl_w,omitempty"`
	TplH       int              `json:"tpl_h,omitempty"`
	NormX      float64          `json:"norm_x"`
	NormY      float64          `json:"norm_y"`
	NormW      float64          `json:"norm_w"`
	NormH      float64          `json:"norm_h"`
	OCRText    string           `json:"ocr_text,omitempty"`
	Keypoints  *AnchorKeypoints `json:"keypoints,omitempty"`
}

// SkillStep pairs a visual precondition gate with an executable ChunkStep and post-condition check.
type SkillStep struct {
	Name           string       `json:"name"`
	Gate           VisualAnchor `json:"gate"`
	Action         ChunkStep    `json:"action"`
	PostZone       string       `json:"post_zone,omitempty"`
	PostMustChange bool         `json:"post_must_change,omitempty"`
	MaxRetries     int          `json:"max_retries,omitempty"`
}

// SkillCapsule is a versioned, replayable S0 macro compiled from successful receipts.
type SkillCapsule struct {
	ID         string      `json:"id"`
	Name       string      `json:"name"`
	AppPackage string      `json:"app_package"`
	Version    int         `json:"version"`
	Steps      []SkillStep `json:"steps"`
	Tips       []string    `json:"tips,omitempty"`
	CreatedAt  int64       `json:"created_at"`
}

// SkillPerceptor provides fast visual perception hooks for S0 skill execution.
type SkillPerceptor interface {
	ZoneHash(ctx context.Context, zone string, normX, normY, normW, normH float64) (uint64, error)
	MatchTemplate(ctx context.Context, tpl []byte, tplW, tplH int, normX, normY, normW, normH float64) (bool, error)
	MatchOCR(ctx context.Context, text string, normX, normY, normW, normH float64) (bool, error)
}

// SkillActuator executes a single ChunkStep against the target VM.
type SkillActuator interface {
	ExecuteStep(ctx context.Context, step ChunkStep) error
}

// SkillFallbackFunc is invoked when a step gate or post-condition fails; returning a non-zero
// newStep allows RunSkill to execute and optionally patch the capsule.
type SkillFallbackFunc func(ctx context.Context, stepIdx int, step SkillStep, reason string) (newAnchor *VisualAnchor, newStep *ChunkStep, err error)

// HiveMind stores SkillCapsules in SQLite and serves lock-free (<2ms) lookups via atomic.Pointer.
type HiveMind struct {
	db      *sql.DB
	writeMu sync.Mutex
	cache   atomic.Pointer[map[string]*SkillCapsule]
}

// OpenHiveMind opens or initializes the skills SQLite store and preloads the lock-free cache.
func OpenHiveMind(dbPath string) (*HiveMind, error) {
	db, err := sql.Open("sqlite", dbPath)
	if err != nil {
		return nil, fmt.Errorf("hivemind: open sqlite: %w", err)
	}
	db.SetMaxOpenConns(1)

	for _, p := range []string{"PRAGMA journal_mode=WAL;", "PRAGMA busy_timeout=5000;", "PRAGMA synchronous=NORMAL;"} {
		if _, err := db.Exec(p); err != nil {
			_ = db.Close()
			return nil, fmt.Errorf("hivemind: exec %q: %w", p, err)
		}
	}

	const schema = `
CREATE TABLE IF NOT EXISTS skills (
	id TEXT PRIMARY KEY,
	name TEXT NOT NULL,
	app_package TEXT NOT NULL,
	version INTEGER NOT NULL,
	capsule_json TEXT NOT NULL,
	updated_at INTEGER NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_skills_app_pkg ON skills(app_package);
`
	if _, err := db.Exec(schema); err != nil {
		_ = db.Close()
		return nil, fmt.Errorf("hivemind: init schema: %w", err)
	}

	hm := &HiveMind{db: db}
	if err := hm.reloadCache(); err != nil {
		_ = db.Close()
		return nil, err
	}
	return hm, nil
}

func (hm *HiveMind) reloadCache() error {
	rows, err := hm.db.Query(`SELECT capsule_json FROM skills;`)
	if err != nil {
		return fmt.Errorf("hivemind: load skills: %w", err)
	}
	defer rows.Close()

	m := make(map[string]*SkillCapsule)
	for rows.Next() {
		var raw string
		if err := rows.Scan(&raw); err != nil {
			return fmt.Errorf("hivemind: scan skill: %w", err)
		}
		var cap SkillCapsule
		if err := json.Unmarshal([]byte(raw), &cap); err != nil {
			return fmt.Errorf("hivemind: unmarshal skill: %w", err)
		}
		c := cap
		m[c.ID] = &c
	}
	if err := rows.Err(); err != nil {
		return err
	}
	hm.cache.Store(&m)
	return nil
}

func (hm *HiveMind) saveCapsuleLocked(cap *SkillCapsule) error {
	raw, err := json.Marshal(cap)
	if err != nil {
		return fmt.Errorf("hivemind: marshal capsule: %w", err)
	}
	now := time.Now().UnixMilli()
	const q = `
INSERT INTO skills (id, name, app_package, version, capsule_json, updated_at)
VALUES (?, ?, ?, ?, ?, ?)
ON CONFLICT(id) DO UPDATE SET
	name = excluded.name,
	app_package = excluded.app_package,
	version = excluded.version,
	capsule_json = excluded.capsule_json,
	updated_at = excluded.updated_at;
`
	if _, err := hm.db.Exec(q, cap.ID, cap.Name, cap.AppPackage, cap.Version, string(raw), now); err != nil {
		return fmt.Errorf("hivemind: save skill: %w", err)
	}

	cur := hm.cache.Load()
	next := make(map[string]*SkillCapsule, len(*cur)+1)
	maps.Copy(next, *cur)
	next[cap.ID] = cloneCapsule(cap)
	hm.cache.Store(&next)
	return nil
}

// PruneAndCompile removes failed receipts, no-op taps (post_hash == screen_hash),
// and A->B->A detours, then optionally invokes an async System-2 pruner callback
// before saving the distilled SkillCapsule.
func (hm *HiveMind) PruneAndCompile(
	ctx context.Context,
	name, appPkg string,
	receipts []Receipt,
	tips []string,
	sys2Pruner func(ctx context.Context, steps []SkillStep, raw []Receipt) ([]SkillStep, []string, error),
) (*SkillCapsule, error) {
	clean := make([]Receipt, 0, len(receipts))
	for _, r := range receipts {
		if !r.OK {
			continue
		}
		if r.ScreenHash != 0 && r.PostHash != 0 && r.ScreenHash == r.PostHash {
			continue
		}
		if r.PostHash != 0 {
			loopIdx := -1
			for i := len(clean) - 1; i >= 0; i-- {
				if clean[i].ScreenHash == r.PostHash {
					loopIdx = i
					break
				}
			}
			if loopIdx >= 0 {
				clean = clean[:loopIdx]
				continue
			}
		}
		clean = append(clean, r)
	}
	if len(clean) == 0 {
		return nil, errors.New("hivemind: no effective receipts left after pruning")
	}

	cap, err := hm.CompileFromReceipts(name, appPkg, clean, tips)
	if err != nil {
		return nil, err
	}
	if sys2Pruner != nil {
		prunedSteps, extraTips, perr := sys2Pruner(ctx, cap.Steps, clean)
		if perr != nil {
			return nil, perr
		}
		if len(prunedSteps) > 0 {
			hm.writeMu.Lock()
			latest := cap
			if cur, ok := (*hm.cache.Load())[cap.ID]; ok {
				latest = cloneCapsule(cur)
			}
			latest.Steps = prunedSteps
			latest.Tips = append(latest.Tips, extraTips...)
			latest.Version++
			err = hm.saveCapsuleLocked(latest)
			hm.writeMu.Unlock()
			if err != nil {
				return nil, err
			}
			cap = cloneCapsule(latest)
		}
	}
	return cap, nil
}

// CompileFromReceipts compiles successful action receipts into a persisted SkillCapsule.
func (hm *HiveMind) CompileFromReceipts(name, appPkg string, receipts []Receipt, tips []string) (*SkillCapsule, error) {
	if name == "" {
		return nil, errors.New("hivemind: skill name is required")
	}

	steps := make([]SkillStep, 0, len(receipts))
	for i, r := range receipts {
		if !r.OK || r.ActionJSON == "" {
			continue
		}
		var action ChunkStep
		if err := json.Unmarshal([]byte(r.ActionJSON), &action); err != nil {
			return nil, fmt.Errorf("hivemind: decode receipt %d action: %w", r.ID, err)
		}
		steps = append(steps, SkillStep{
			Name: fmt.Sprintf("step_%d", i+1),
			Gate: VisualAnchor{
				Zone:       "full",
				ZoneHash:   r.ScreenHash,
				MaxHamming: 8,
				NormW:      1.0,
				NormH:      1.0,
			},
			Action:         action,
			PostZone:       "full",
			PostMustChange: r.PostHash != 0 && r.PostHash != r.ScreenHash,
			MaxRetries:     2,
		})
	}
	if len(steps) == 0 {
		return nil, errors.New("hivemind: no valid successful receipts to compile")
	}

	h := sha256.Sum256([]byte(appPkg + "::" + name))
	id := hex.EncodeToString(h[:8])

	hm.writeMu.Lock()
	defer hm.writeMu.Unlock()

	version := 1
	if existing, ok := (*hm.cache.Load())[id]; ok {
		version = existing.Version + 1
	}
	cap := &SkillCapsule{
		ID:         id,
		Name:       name,
		AppPackage: appPkg,
		Version:    version,
		Steps:      steps,
		Tips:       slices.Clone(tips),
		CreatedAt:  time.Now().UnixMilli(),
	}
	if err := hm.saveCapsuleLocked(cap); err != nil {
		return nil, err
	}
	return cloneCapsule(cap), nil
}

// Get performs a lock-free lookup of a SkillCapsule by ID.
func (hm *HiveMind) Get(id string) (*SkillCapsule, bool) {
	m := hm.cache.Load()
	if m == nil {
		return nil, false
	}
	cap, ok := (*m)[id]
	if !ok {
		return nil, false
	}
	return cloneCapsule(cap), true
}

// List returns all cached SkillCapsules sorted by ID.
func (hm *HiveMind) List() []*SkillCapsule {
	m := hm.cache.Load()
	if m == nil {
		return nil
	}
	out := make([]*SkillCapsule, 0, len(*m))
	for _, cap := range *m {
		out = append(out, cloneCapsule(cap))
	}
	slices.SortFunc(out, func(a, b *SkillCapsule) int {
		if a.ID < b.ID {
			return -1
		}
		if a.ID > b.ID {
			return 1
		}
		return 0
	})
	return out
}

// PatchStep updates a step's visual anchor and action, bumping the capsule version.
func (hm *HiveMind) PatchStep(skillID string, stepIdx int, newAnchor VisualAnchor, newStep ChunkStep) (*SkillCapsule, error) {
	hm.writeMu.Lock()
	defer hm.writeMu.Unlock()

	existing, ok := (*hm.cache.Load())[skillID]
	if !ok {
		return nil, fmt.Errorf("hivemind: skill %q not found", skillID)
	}
	if stepIdx < 0 || stepIdx >= len(existing.Steps) {
		return nil, fmt.Errorf("hivemind: step index %d out of range [0,%d)", stepIdx, len(existing.Steps))
	}

	updated := cloneCapsule(existing)
	updated.Version++
	updated.Steps[stepIdx].Gate = newAnchor
	updated.Steps[stepIdx].Action = newStep

	if err := hm.saveCapsuleLocked(updated); err != nil {
		return nil, err
	}
	return cloneCapsule(updated), nil
}

// RunSkill executes a SkillCapsule step-by-step using S0 visual gates, falling back when needed.
func (hm *HiveMind) RunSkill(
	ctx context.Context,
	skillID string,
	perceptor SkillPerceptor,
	actuator SkillActuator,
	fallbackFn SkillFallbackFunc,
) (completed int, fallbackUsed int, elapsedMS float64, err error) {
	start := time.Now()
	defer func() {
		elapsedMS = float64(time.Since(start).Microseconds()) / 1000.0
	}()

	cap, ok := hm.Get(skillID)
	if !ok {
		return 0, 0, 0, fmt.Errorf("hivemind: skill %q not found", skillID)
	}
	if perceptor == nil || actuator == nil {
		return 0, 0, 0, errors.New("hivemind: perceptor and actuator are required")
	}

	for idx, step := range cap.Steps {
		if err := ctx.Err(); err != nil {
			return completed, fallbackUsed, 0, err
		}

		retries := step.MaxRetries
		if retries <= 0 {
			retries = 1
		}

		var stepErr error
		for attempt := 0; attempt < retries; attempt++ {
			if attempt > 0 {
				// Avoid 0ms double-tap on transient UI lag.
				timer := time.NewTimer(80 * time.Millisecond)
				select {
				case <-ctx.Done():
					timer.Stop()
					return completed, fallbackUsed, 0, ctx.Err()
				case <-timer.C:
				}
			}
			preHash, matched, gateErr := verifyAnchor(ctx, perceptor, step.Gate)
			if gateErr != nil {
				stepErr = gateErr
				continue
			}
			if !matched {
				stepErr = fmt.Errorf("step %d (%s): gate mismatch", idx, step.Name)
				continue
			}

			if execErr := actuator.ExecuteStep(ctx, step.Action); execErr != nil {
				stepErr = fmt.Errorf("step %d (%s): execute: %w", idx, step.Name, execErr)
				continue
			}

			if step.PostMustChange {
				zone := step.PostZone
				if zone == "" {
					zone = step.Gate.Zone
				}
				var (
					postHash uint64
					postErr  error
				)
				// Poll briefly (up to ~120ms) for Android to present the post-action frame.
				for poll := 0; poll < 5; poll++ {
					if poll > 0 {
						t := time.NewTimer(30 * time.Millisecond)
						select {
						case <-ctx.Done():
							t.Stop()
							return completed, fallbackUsed, 0, ctx.Err()
						case <-t.C:
						}
					}
					postHash, postErr = perceptor.ZoneHash(ctx, zone, step.Gate.NormX, step.Gate.NormY, step.Gate.NormW, step.Gate.NormH)
					if postErr != nil || postHash != preHash {
						break
					}
				}
				if postErr != nil {
					stepErr = fmt.Errorf("step %d (%s): post hash: %w", idx, step.Name, postErr)
					continue
				}
				if postHash == preHash {
					stepErr = fmt.Errorf("step %d (%s): post zone unchanged", idx, step.Name)
					continue
				}
			}

			stepErr = nil
			break
		}

		if stepErr != nil {
			if fallbackFn == nil {
				return completed, fallbackUsed, 0, stepErr
			}
			fallbackUsed++
			newAnchor, newAction, fbErr := fallbackFn(ctx, idx, step, stepErr.Error())
			if fbErr != nil {
				return completed, fallbackUsed, 0, fmt.Errorf("hivemind: fallback failed at step %d: %w", idx, fbErr)
			}
			if newAction != nil {
				if execErr := actuator.ExecuteStep(ctx, *newAction); execErr != nil {
					return completed, fallbackUsed, 0, fmt.Errorf("hivemind: fallback execute step %d: %w", idx, execErr)
				}
				if newAnchor != nil {
					_, _ = hm.PatchStep(skillID, idx, *newAnchor, *newAction)
				}
			}
		}
		completed++
	}

	return completed, fallbackUsed, 0, nil
}

func verifyAnchor(ctx context.Context, p SkillPerceptor, a VisualAnchor) (uint64, bool, error) {
	var currHash uint64
	if a.ZoneHash != 0 {
		h, err := p.ZoneHash(ctx, a.Zone, a.NormX, a.NormY, a.NormW, a.NormH)
		if err != nil {
			return 0, false, err
		}
		currHash = h
		maxH := a.MaxHamming
		if maxH < 0 {
			maxH = 0
		}
		if bits.OnesCount64(h^a.ZoneHash) > maxH {
			return currHash, false, nil
		}
	}
	if len(a.Template) > 0 && a.TplW > 0 && a.TplH > 0 {
		ok, err := p.MatchTemplate(ctx, a.Template, a.TplW, a.TplH, a.NormX, a.NormY, a.NormW, a.NormH)
		if err != nil || !ok {
			return currHash, false, err
		}
	}
	if a.OCRText != "" {
		ok, err := p.MatchOCR(ctx, a.OCRText, a.NormX, a.NormY, a.NormW, a.NormH)
		if err != nil || !ok {
			return currHash, false, err
		}
	}
	return currHash, true, nil
}

func cloneCapsule(src *SkillCapsule) *SkillCapsule {
	if src == nil {
		return nil
	}
	cp := *src
	cp.Steps = slices.Clone(src.Steps)
	for i := range cp.Steps {
		if len(src.Steps[i].Gate.Template) > 0 {
			cp.Steps[i].Gate.Template = slices.Clone(src.Steps[i].Gate.Template)
		}
		if kp := src.Steps[i].Gate.Keypoints; kp != nil {
			kpCopy := *kp
			kpCopy.Points = slices.Clone(kp.Points)
			cp.Steps[i].Gate.Keypoints = &kpCopy
		}
	}
	cp.Tips = slices.Clone(src.Tips)
	return &cp
}

// Close closes the underlying HiveMind SQLite database.
func (hm *HiveMind) Close() error {
	if hm == nil || hm.db == nil {
		return nil
	}
	return hm.db.Close()
}
