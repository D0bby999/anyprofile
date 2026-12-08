// SPDX-License-Identifier: AGPL-3.0-or-later

package launcher

import (
	"os"
	"os/exec"
	"syscall"
)

func procAttr() *syscall.SysProcAttr { return &syscall.SysProcAttr{Setpgid: true} }

func passFiles(cmd *exec.Cmd, cdp, data []*os.File) error {
	if cdp != nil {
		cmd.ExtraFiles = append(append([]*os.File{cdp[0], cdp[1]}, data...), cdp[2], cdp[3])
		return nil
	}
	cmd.ExtraFiles = data
	return nil
}
