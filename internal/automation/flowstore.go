// SPDX-License-Identifier: AGPL-3.0-or-later

package automation

import (
	"encoding/json"
	"errors"
	"os"
	"path/filepath"
	"regexp"
	"sort"
	"strings"
	"time"
)

// SavedFlow is a reusable cached workflow (Web or Mobile/APK) that replays
// deterministically with 0 LLM tokens and self-heals when UI labels shift.
type SavedFlow struct {
	Name      string            `json:"name"`
	Surface   string            `json:"surface,omitempty"` // "web", "mobile", or "apk"
	CreatedAt string            `json:"createdAt"`
	UpdatedAt string            `json:"updatedAt"`
	Runs      int               `json:"runs,omitempty"`
	Heals     int               `json:"heals,omitempty"`
	Steps     []json.RawMessage `json:"steps"`
}

// FlowStore persists SavedFlows as atomic JSON files under Dir.
type FlowStore struct {
	Dir string
}

var validFlowName = regexp.MustCompile(`^[a-zA-Z0-9][a-zA-Z0-9._-]{0,63}$`)

func (fs FlowStore) path(name string) (string, error) {
	name = strings.TrimSpace(name)
	if !validFlowName.MatchString(name) {
		return "", errors.New("flow name must be 1-64 characters of letters, digits, ., _, -")
	}
	if fs.Dir == "" {
		return "", errors.New("flow storage directory is not configured")
	}
	return filepath.Join(fs.Dir, name+".json"), nil
}

// Save writes a flow atomically to disk, preserving CreatedAt if updating.
func (fs FlowStore) Save(f SavedFlow) (SavedFlow, error) {
	p, err := fs.path(f.Name)
	if err != nil {
		return SavedFlow{}, err
	}
	if err := os.MkdirAll(fs.Dir, 0o700); err != nil {
		return SavedFlow{}, err
	}
	now := time.Now().UTC().Format(time.RFC3339)
	if prev, err := fs.Load(f.Name); err == nil {
		if f.CreatedAt == "" {
			f.CreatedAt = prev.CreatedAt
		}
		if f.Runs == 0 {
			f.Runs = prev.Runs
		}
		if f.Heals == 0 {
			f.Heals = prev.Heals
		}
	}
	if f.CreatedAt == "" {
		f.CreatedAt = now
	}
	f.UpdatedAt = now
	b, err := json.MarshalIndent(f, "", "  ")
	if err != nil {
		return SavedFlow{}, err
	}
	tmp := p + ".part"
	if err := os.WriteFile(tmp, b, 0o600); err != nil {
		return SavedFlow{}, err
	}
	if err := os.Rename(tmp, p); err != nil {
		_ = os.Remove(tmp)
		return SavedFlow{}, err
	}
	return f, nil
}

// Load reads one flow by name.
func (fs FlowStore) Load(name string) (SavedFlow, error) {
	p, err := fs.path(name)
	if err != nil {
		return SavedFlow{}, err
	}
	b, err := os.ReadFile(p)
	if err != nil {
		return SavedFlow{}, err
	}
	var f SavedFlow
	if err := json.Unmarshal(b, &f); err != nil {
		return SavedFlow{}, err
	}
	return f, nil
}

// List returns all saved flows sorted by name.
func (fs FlowStore) List() ([]SavedFlow, error) {
	if fs.Dir == "" {
		return nil, nil
	}
	ents, err := os.ReadDir(fs.Dir)
	if err != nil {
		if os.IsNotExist(err) {
			return nil, nil
		}
		return nil, err
	}
	var out []SavedFlow
	for _, e := range ents {
		if e.IsDir() || !strings.HasSuffix(e.Name(), ".json") {
			continue
		}
		name := strings.TrimSuffix(e.Name(), ".json")
		if f, err := fs.Load(name); err == nil {
			out = append(out, f)
		}
	}
	sort.Slice(out, func(i, j int) bool { return out[i].Name < out[j].Name })
	return out, nil
}

// Delete removes a saved flow.
func (fs FlowStore) Delete(name string) error {
	p, err := fs.path(name)
	if err != nil {
		return err
	}
	return os.Remove(p)
}
