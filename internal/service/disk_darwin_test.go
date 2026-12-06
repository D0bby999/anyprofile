// SPDX-License-Identifier: AGPL-3.0-or-later

package service

import (
	"bytes"
	"os"
	"path/filepath"
	"testing"

	"golang.org/x/sys/unix"
)

func TestUniqueDirSizeDeduplicatesAPFSClones(t *testing.T) {
	dir := t.TempDir()
	const fileSize = 8 << 20 // 8 MiB (>= 4 MiB threshold)
	src := filepath.Join(dir, "base.img")
	if err := os.WriteFile(src, bytes.Repeat([]byte{0x42}, fileSize), 0o600); err != nil {
		t.Fatal(err)
	}
	for _, name := range []string{"clone1.img", "clone2.img"} {
		dst := filepath.Join(dir, name)
		if err := unix.Clonefile(src, dst, 0); err != nil {
			t.Skipf("APFS clonefile unavailable in %s: %v", dir, err)
		}
	}

	naive := dirSize(dir)
	unique := uniqueDirSize(dir)
	if naive < 3*fileSize {
		t.Fatalf("expected naive dirSize >= %d, got %d", 3*fileSize, naive)
	}
	// All 3 files share the same 8 MiB of physical APFS extents.
	if unique < fileSize || unique > fileSize+(1<<20) {
		t.Fatalf("expected uniqueDirSize around %d, got %d (naive=%d)", fileSize, unique, naive)
	}
}
