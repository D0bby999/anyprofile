// SPDX-License-Identifier: AGPL-3.0-or-later

package apk

import (
	"os"
	"testing"
)

func TestShortcutSameLabelKeepsSeparatePackages(t *testing.T) {
	t.Setenv("HOME", t.TempDir())
	create := func(pkg string) string {
		path, err := CreateShortcut(ShortcutSpec{Package: pkg, Label: "Game", AnyProfBin: "/tmp/qa"})
		if err != nil {
			t.Fatal(err)
		}
		return path
	}
	const a, b = "com.example.a", "com.example.b"
	first, second := create(a), create(b)
	if first == second || create(b) != second || !ownsDarwinBundle(first, a) || !ownsDarwinBundle(second, b) {
		t.Fatal("same label replaced a launcher")
	}
	if err := RemoveShortcut(first, b); err != nil || !ownsDarwinBundle(first, a) {
		t.Fatal("removed a different package's launcher", err)
	}
	if err := RemoveShortcut(second, b); err != nil {
		t.Fatal(err)
	}
	if _, err := os.Stat(second); !os.IsNotExist(err) {
		t.Fatal("launcher not removed", err)
	}
}
