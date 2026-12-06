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

// StoreManaged reports whether the app is running inside a Windows MSIX
// package (e.g. Microsoft Store), where the Store owns app updates and the
// install directory is read-only.
func StoreManaged() bool {
	if procGetCurrentPackageFullName.Find() != nil {
		return false
	}
	var length uint32
	r1, _, _ := procGetCurrentPackageFullName.Call(uintptr(unsafe.Pointer(&length)), 0)
	// ERROR_SUCCESS (0) or ERROR_INSUFFICIENT_BUFFER (122) means packaged;
	// APPMODEL_ERROR_NO_PACKAGE (15700) means a normal desktop install.
	return r1 == 0 || r1 == 122
}

// Apply runs the verified NSIS installer pkg silently into the folder this
// app is installed in, once pid (this app) has exited, then starts the app
// again. A hidden PowerShell does the waiting; the caller quits right after.
// Paths travel in environment variables, never through a quoted command line.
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
	// Windowless; a Windows child outlives the parent that started it.
	cmd.SysProcAttr = &syscall.SysProcAttr{HideWindow: true, CreationFlags: 0x08000000} // CREATE_NO_WINDOW
	return cmd.Start()
}

// CleanStale has nothing to clean on Windows: the installer replaces files
// in place and the downloaded installer deletes itself.
func CleanStale() {}
