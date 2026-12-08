// SPDX-License-Identifier: AGPL-3.0-or-later

package engine

import (
	"encoding/json"
	"errors"
	"fmt"
	"os"
	"path/filepath"
)

func EditPrefs(path string, edit func(m map[string]any) bool) error {
	m := map[string]any{}
	b, err := os.ReadFile(path)
	switch {
	case errors.Is(err, os.ErrNotExist):
		if err := os.MkdirAll(filepath.Dir(path), 0o700); err != nil {
			return err
		}
	case err != nil:
		return err
	default:
		if err := json.Unmarshal(b, &m); err != nil {
			return fmt.Errorf("read %s: %w", path, err)
		}
	}
	if !edit(m) {
		return nil
	}
	out, err := json.Marshal(m)
	if err != nil {
		return err
	}
	tmp := path + ".anyprofile-tmp"
	if err := os.WriteFile(tmp, out, 0o600); err != nil {
		return err
	}
	return os.Rename(tmp, path)
}

func PrefsDict(m map[string]any, key string) map[string]any {
	d, _ := m[key].(map[string]any)
	if d == nil {
		d = map[string]any{}
		m[key] = d
	}
	return d
}

func StayOutOfChromeSignIn(m map[string]any) bool {
	signin := PrefsDict(m, "signin")
	changed := false
	for _, k := range []string{"allowed", "allowed_on_next_startup"} {
		if v, ok := signin[k].(bool); !ok || v {
			signin[k] = false
			changed = true
		}
	}
	return changed
}
