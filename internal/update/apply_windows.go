// SPDX-License-Identifier: AGPL-3.0-or-later

package update

import (
	"os"
	"os/exec"
	"path/filepath"
	"strconv"
	"syscall"
	"unsafe"
)

var procGetCurrentPackageFullName = syscall.NewLazyDLL("kernel32.dll").NewProc("GetCurrentPackageFullName")

func StoreManaged() bool {
	if procGetCurrentPackageFullName.Find() != nil {
		return false
	}
	var length uint32
	r1, _, _ := procGetCurrentPackageFullName.Call(uintptr(unsafe.Pointer(&length)), 0)
	return r1 == 0 || r1 == 122
}

func Apply(pkg string, pid int) error {
	exe, err := os.Executable()
	if err != nil {
		return err
	}
	script := `Wait-Process -Id $env:AP_PID -ErrorAction SilentlyContinue
Start-Process -Wait -FilePath $env:AP_INSTALLER -ArgumentList ('/S /D=' + $env:AP_DIR)
Remove-Item -LiteralPath $env:AP_INSTALLER -ErrorAction SilentlyContinue
Start-Process -FilePath $env:AP_EXE`
	cmd := exec.Command("powershell", "-NoProfile", "-NonInteractive", "-WindowStyle", "Hidden", "-Command", script)
	cmd.Env = append(os.Environ(), "AP_PID="+strconv.Itoa(pid), "AP_INSTALLER="+pkg,
		"AP_DIR="+filepath.Dir(exe), "AP_EXE="+exe)
	cmd.SysProcAttr = &syscall.SysProcAttr{HideWindow: true, CreationFlags: 0x08000000}
	return cmd.Start()
}

func CleanStale() {}
