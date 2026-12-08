// SPDX-License-Identifier: AGPL-3.0-or-later

package launcher

import (
	"errors"
	"fmt"
	"os"
	"os/exec"
	"syscall"

	"golang.org/x/sys/windows"
)

func procAttr() *syscall.SysProcAttr {
	return &syscall.SysProcAttr{CreationFlags: windows.CREATE_NEW_PROCESS_GROUP}
}

func passFiles(cmd *exec.Cmd, cdp, data []*os.File) error {
	if len(data) > 0 {
		return errors.New("this engine needs data pipes, which AnyProfile does not support on Windows")
	}
	if cdp == nil {
		return nil
	}
	handles := make([]syscall.Handle, len(cdp))
	for i, f := range cdp {
		h := windows.Handle(f.Fd())
		if err := windows.SetHandleInformation(h, windows.HANDLE_FLAG_INHERIT, windows.HANDLE_FLAG_INHERIT); err != nil {
			return err
		}
		handles[i] = syscall.Handle(h)
	}
	cmd.SysProcAttr.AdditionalInheritedHandles = handles
	cmd.Args = append(cmd.Args, fmt.Sprintf("--remote-debugging-io-pipes=%d,%d", handles[0], handles[1]))
	return nil
}
