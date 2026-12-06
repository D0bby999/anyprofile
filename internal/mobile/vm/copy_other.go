// SPDX-License-Identifier: AGPL-3.0-or-later

//go:build !darwin && !windows

package vm

import (
	"io"
	"os"
)

// CopyFile copies src to dst on non-macOS platforms.
func CopyFile(src, dst string) error {
	in, err := os.Open(src)
	if err != nil {
		return err
	}
	defer in.Close()
	out, err := os.OpenFile(dst, os.O_CREATE|os.O_WRONLY|os.O_TRUNC, 0o600)
	if err != nil {
		return err
	}
	if _, err := io.Copy(out, in); err != nil {
		out.Close()
		os.Remove(dst)
		return err
	}
	return out.Close()
}
