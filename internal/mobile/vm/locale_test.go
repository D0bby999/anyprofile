// SPDX-License-Identifier: AGPL-3.0-or-later

//go:build darwin || windows

package vm

import (
	"strings"
	"testing"
)

func TestLocaleScriptGuardsPreAPI33(t *testing.T) {
	line, err := localeScript("Asia/Ho_Chi_Minh", "en-US", []string{"com.aurora.store", "org.lineageos.jelly"})
	if err != nil {
		t.Fatalf("localeScript: %v", err)
	}
	if !strings.Contains(line, "cmd alarm set-timezone Asia/Ho_Chi_Minh") {
		t.Fatalf("missing timezone command: %q", line)
	}
	if !strings.Contains(line, `if [ "$(getprop ro.build.version.sdk 0)" -ge 33 ]`) {
		t.Fatalf("expected API 33 guard around cmd locale: %q", line)
	}
	if !strings.Contains(line, "cmd locale set-app-locales com.aurora.store --locales en-US") {
		t.Fatalf("missing app locale command: %q", line)
	}
}
