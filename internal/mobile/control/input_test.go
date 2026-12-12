// SPDX-License-Identifier: AGPL-3.0-or-later

//go:build !windows

package control

import (
	"bytes"
	"encoding/base64"
	"encoding/binary"
	"os"
	"path/filepath"
	"strings"
	"testing"
	"time"

	"github.com/D0bby999/anyprofile/internal/mobile/adb"
)

func TestTypeTextStdin(t *testing.T) {
	dir := t.TempDir()
	t.Setenv("CAPTURE", dir)
	bin := filepath.Join(dir, "adb")
	if err := os.WriteFile(bin, []byte(`#!/bin/sh
printf '%s\n' "$@" >> "$CAPTURE/args"
[ "$3" = shell ] && [ "$4" = -T ] || exit 1
cat > "$CAPTURE/input"
echo "$STATUS"
`), 0700); err != nil {
		t.Fatal(err)
	}
	d := &Device{ADB: adb.Client{Bin: bin, Port: 1234}, wokeAt: time.Now()}
	defer d.Close()
	const text = "Xin chào 👋 %s ' $(id)\n$HOME"
	for _, tc := range []struct{ status, want string }{
		{"ok", ""}, {"protected", "mobile_input_protected"}, {"focus", "mobile_input_focus"},
		{"selection", "mobile_input_selection"}, {"unconfirmed", "mobile_input_unsupported"},
		{text, "mobile_input_unsupported"},
	} {
		t.Setenv("STATUS", tc.status)
		err := d.TypeText(t.Context(), "", text, true, tc.want != "")
		if (err == nil) != (tc.want == "") || code(err) != tc.want || (err != nil && strings.Contains(err.Error(), text)) {
			t.Fatalf("status %q: %v", tc.status, err)
		}
	}
	args, err := os.ReadFile(filepath.Join(dir, "args"))
	if err != nil || strings.Contains(string(args), "👋") || strings.Contains(string(args), "keyevent") || strings.Contains(string(args), "install") {
		t.Fatal("text in argv, unexpected submit or package install", err)
	}
	raw, err := os.ReadFile(filepath.Join(dir, "input"))
	first, body, ok := bytes.Cut(raw, []byte{'\n'})
	dex, decodeErr := base64.StdEncoding.DecodeString(string(first))
	if err != nil || !ok || decodeErr != nil || !bytes.Equal(dex, fieldInput) || len(body) < 5 || body[0] != 1 || int(binary.BigEndian.Uint32(body[1:])) != len(text) || string(body[5:]) != text {
		t.Fatal("invalid helper or UTF-8 frame")
	}
}
