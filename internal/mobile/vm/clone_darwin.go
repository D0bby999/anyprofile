// SPDX-License-Identifier: AGPL-3.0-or-later

//go:build darwin

package vm

import "golang.org/x/sys/unix"

func cloneOrCopy(src, dst string) error {
	if err := unix.Clonefile(src, dst, unix.CLONE_NOFOLLOW); err == nil {
		return nil
	}
	return CopyFile(src, dst)
}
