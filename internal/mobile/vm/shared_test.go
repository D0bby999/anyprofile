// SPDX-License-Identifier: AGPL-3.0-or-later

//go:build darwin || windows

package vm

import (
	"strings"
	"testing"
)

func TestDefaultMindTheGappsForImage(t *testing.T) {
	name, rawURL, sha, err := defaultMindTheGappsForImage("arm64", "a12-20261222")
	if err != nil || !strings.Contains(name, "12.1.0-arm64") || !strings.Contains(rawURL, "12.1.0-arm64") || len(sha) != 64 {
		t.Fatalf("unexpected arm64 a12 gapps spec: name=%q url=%q sha=%q err=%v", name, rawURL, sha, err)
	}
	name, rawURL, sha, err = defaultMindTheGappsForImage("amd64", "a12-20261222")
	if err != nil || !strings.Contains(name, "12.1.0-x86_64") || !strings.Contains(rawURL, "12.1.0-x86_64") || len(sha) != 64 {
		t.Fatalf("unexpected amd64 a12 gapps spec: name=%q url=%q sha=%q err=%v", name, rawURL, sha, err)
	}
	name, rawURL, sha, err = defaultMindTheGappsForImage("arm64", "16968706")
	if err != nil || !strings.Contains(name, "16.0.0-arm64") || !strings.Contains(rawURL, "16.0.0-arm64") || len(sha) != 64 {
		t.Fatalf("unexpected arm64 a17 gapps spec: name=%q url=%q sha=%q err=%v", name, rawURL, sha, err)
	}
	if _, _, _, err := defaultMindTheGappsForImage("amd64", "16968706"); err == nil {
		t.Fatal("expected amd64 Android 17 without custom override to reject arm64 MindTheGapps")
	}
}
