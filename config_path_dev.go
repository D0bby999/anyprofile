// SPDX-License-Identifier: AGPL-3.0-or-later

//go:build dev

package main

import (
	"path/filepath"
	"runtime"
)

func devConfigCandidates(exeDir string) []string {
	if runtime.GOOS == "windows" {
		return []string{filepath.Join(exeDir, "../../tools/fury-config/target/release/fury-config.exe")}
	}
	return []string{filepath.Join(exeDir, "../../../../../tools/fury-config/target/release/fury-config")}
}
