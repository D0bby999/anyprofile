// SPDX-License-Identifier: AGPL-3.0-or-later

package avo

import (
	"context"
	"encoding/json"
	"os"
	"path/filepath"
	"strings"
	"testing"

	"github.com/D0bby999/anyprofile/internal/mobile/adb"
)

func TestAccountInstallWaitsAndRetriesBeforeLaunch(t *testing.T) {
	dir := t.TempDir()
	client := adb.Client{Bin: filepath.Join(dir, "adb"), Port: 1234}
	if err := os.WriteFile(client.Bin, []byte(`#!/bin/sh
cd "${0%/*}" || exit 1
echo "$*" >> calls
case "$*" in
 *"install -r"*) test -e ready || exit 1; echo Success ;;
esac
`), 0700); err != nil {
		t.Fatal(err)
	}
	spec := autoInstallSpec{Path: filepath.Join(dir, "game.apk"), Package: "com.example.game", AutoLaunch: true}
	marker := filepath.Join(dir, ".auto_install_apk")
	payload, _ := json.Marshal(spec)
	for path, data := range map[string][]byte{marker: payload, spec.Path: []byte("fixture")} {
		if err := os.WriteFile(path, data, 0600); err != nil {
			t.Fatal(err)
		}
	}
	ctx := context.Background()
	if err := applyAutoInstallAPK(ctx, client, dir, "com.example.other"); err == nil || exists(filepath.Join(dir, "calls")) {
		t.Fatal("accepted another account's package")
	}
	if err := applyAutoInstallAPK(ctx, client, dir, spec.Package); err == nil || !exists(marker) {
		t.Fatal("failed installer lost its retry marker")
	}
	if err := os.WriteFile(filepath.Join(dir, "ready"), nil, 0600); err != nil {
		t.Fatal(err)
	}
	for range 2 {
		if err := applyAutoInstallAPK(ctx, client, dir, spec.Package); err != nil || exists(marker) {
			t.Fatalf("install: %v", err)
		}
	}
	calls, _ := os.ReadFile(filepath.Join(dir, "calls"))
	if strings.Count(string(calls), "install -r") != 2 || strings.Contains(string(calls), "monkey") {
		t.Fatalf("reinstalled or raced the service's launch: %s", calls)
	}
}
