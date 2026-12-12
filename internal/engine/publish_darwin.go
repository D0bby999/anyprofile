// SPDX-License-Identifier: AGPL-3.0-or-later

package engine

import (
	"os"

	"golang.org/x/sys/unix"
)

// PublishTree swaps a staged directory into place. The caller cleans up tree after success.
func PublishTree(tree, dir string) error {
	if _, err := os.Lstat(dir); os.IsNotExist(err) {
		return os.Rename(tree, dir)
	} else if err != nil {
		return err
	}
	return unix.RenameatxNp(unix.AT_FDCWD, tree, unix.AT_FDCWD, dir, unix.RENAME_SWAP)
}
