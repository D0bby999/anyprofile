// SPDX-License-Identifier: AGPL-3.0-or-later

package main

import (
	"fmt"
	"os"
	"path/filepath"

	"github.com/D0bby999/anyprofile/internal/paths"
	"github.com/D0bby999/anyprofile/internal/secrets"
)

func main() {
	root := os.Getenv("ANYPROFILE_ROOT")
	if root == "" {
		home, err := os.UserHomeDir()
		if err != nil {
			fmt.Fprintln(os.Stderr, err)
			os.Exit(1)
		}
		root = filepath.Join(home, "Library", "Application Support", "AnyProfile")
	}
	dirs := paths.Dirs{Root: root}
	v := secrets.NewVault(dirs.Vault(), secrets.Keychain{})
	tok, err := v.Get(secrets.ServiceAPIToken, "app")
	if err != nil {
		fmt.Fprintln(os.Stderr, "apitoken:", err)
		os.Exit(1)
	}
	fmt.Print(string(tok))
}
