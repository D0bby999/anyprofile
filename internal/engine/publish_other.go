// SPDX-License-Identifier: AGPL-3.0-or-later

//go:build !darwin

package engine

import (
	"errors"
	"os"
)

func PublishTree(tree, dir string) error {
	if _, err := os.Lstat(dir); os.IsNotExist(err) {
		return os.Rename(tree, dir)
	} else if err != nil {
		return err
	}
	old := dir + ".previous"
	if err := os.Rename(dir, old); err != nil {
		return err
	}
	if err := os.Rename(tree, dir); err != nil {
		return errors.Join(err, os.Rename(old, dir))
	}
	return os.RemoveAll(old)
}
