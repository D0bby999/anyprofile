// SPDX-License-Identifier: AGPL-3.0-or-later

package paths

import (
	"fmt"
	"os"
	"path/filepath"
)

type Dirs struct {
	Root string
}

const EnvDataDir = "ANYPROFILE_DATA_DIR"

func Default() (Dirs, error) {
	if v := os.Getenv(EnvDataDir); v != "" && filepath.IsAbs(v) {
		return Dirs{Root: filepath.Clean(v)}, nil
	}
	base, err := os.UserConfigDir()
	if err != nil {
		return Dirs{}, err
	}
	return Dirs{Root: filepath.Join(base, "AnyProfile")}, nil
}

func (d Dirs) DB() string { return filepath.Join(d.Root, "anyprofile.db") }

func (d Dirs) Vault() string                { return filepath.Join(d.Root, "secrets.vault") }
func (d Dirs) Engines() string              { return filepath.Join(d.Root, "engines") }
func (d Dirs) Engine(id, ver string) string { return filepath.Join(d.Engines(), id, ver) }
func (d Dirs) Profiles() string             { return filepath.Join(d.Root, "profiles") }
func (d Dirs) Profile(id string) string     { return filepath.Join(d.Profiles(), id) }
func (d Dirs) Logs() string                 { return filepath.Join(d.Root, "logs") }
func (d Dirs) Backups() string              { return filepath.Join(d.Root, "backups") }
func (d Dirs) Snapshots() string            { return filepath.Join(d.Root, "snapshots") }
func (d Dirs) ProfileSnapshots(id string) string {
	return filepath.Join(d.Snapshots(), id)
}

func (d Dirs) Extensions() string         { return filepath.Join(d.Root, "extensions") }
func (d Dirs) Extension(id string) string { return filepath.Join(d.Extensions(), id) }

func (d Dirs) Uploads() string { return filepath.Join(d.Root, "uploads") }

func (d Dirs) Recipes() string { return filepath.Join(d.Root, "recipes") }

func (d Dirs) Pro() string { return filepath.Join(d.Root, "pro") }

func (d Dirs) Tools() string { return filepath.Join(d.Root, "tools") }

func (d Dirs) Mobile() string                { return filepath.Join(d.Root, "mobile") }
func (d Dirs) MobileDevices() string         { return filepath.Join(d.Mobile(), "devices") }
func (d Dirs) MobileDevice(id string) string { return filepath.Join(d.MobileDevices(), id) }
func (d Dirs) MobileBackups() string         { return filepath.Join(d.Mobile(), "backups") }
func (d Dirs) MobileBackup(id string) string { return filepath.Join(d.MobileBackups(), id) }
func (d Dirs) MobileRuntime() string         { return filepath.Join(d.Mobile(), "runtime") }
func (d Dirs) Purging() string               { return filepath.Join(d.Root, ".purging") }

func (d Dirs) Ensure() error {
	for _, p := range []string{d.Root, d.Engines(), d.Profiles(), d.Logs(), d.Backups(), d.Snapshots(), d.Extensions(), d.Uploads(), d.Recipes(), d.MobileDevices(), d.MobileBackups()} {
		if err := os.MkdirAll(p, 0o700); err != nil {
			return fmt.Errorf("create %s: %w", p, err)
		}
		if err := os.Chmod(p, 0o700); err != nil {
			return fmt.Errorf("chmod %s: %w", p, err)
		}
	}
	return nil
}
