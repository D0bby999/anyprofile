// SPDX-License-Identifier: AGPL-3.0-or-later

//go:build darwin || windows

package vm

import (
	"strings"
	"testing"
)

func TestDefaultMindTheGappsForArch(t *testing.T) {
	name, rawURL, sha, err := defaultMindTheGappsForArch("arm64")
	if err != nil {
		t.Fatalf("arm64 default gapps: %v", err)
	}
	if !strings.Contains(name, "arm64") || !strings.Contains(rawURL, "16.0.0-arm64") || len(sha) != 64 {
		t.Fatalf("unexpected arm64 gapps spec: name=%q url=%q sha=%q", name, rawURL, sha)
	}
	if _, _, _, err := defaultMindTheGappsForArch("amd64"); err == nil {
		t.Fatal("expected amd64 without custom override to reject arm64 MindTheGapps")
	}
}
