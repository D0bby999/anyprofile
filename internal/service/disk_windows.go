// SPDX-License-Identifier: AGPL-3.0-or-later

package service

import (
	"io/fs"
	"os"
	"os/exec"
	"strings"
	"syscall"
)

func fileDiskBytes(info fs.FileInfo) int64 { return info.Size() }

func uniqueDirSize(roots ...string) int64 {
	var total int64
	for _, r := range roots {
		total += dirSize(r)
	}
	return total
}

func FileVaultOn() bool {
	drive := os.Getenv("SystemDrive")
	if drive == "" {
		drive = "C:"
	}
	script := "(New-Object -ComObject Shell.Application).NameSpace($env:SystemDrive + '\\').Self.ExtendedProperty('System.Volume.BitLockerProtection')"
	cmd := exec.Command("powershell", "-NoProfile", "-NonInteractive", "-Command", script)
	cmd.Env = append(os.Environ(), "SystemDrive="+drive)
	cmd.SysProcAttr = &syscall.SysProcAttr{HideWindow: true, CreationFlags: 0x08000000}
	out, err := cmd.Output()
	v := strings.TrimSpace(string(out))
	return err == nil && (v == "1" || v == "6")
}
