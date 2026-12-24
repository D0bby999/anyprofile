// SPDX-License-Identifier: AGPL-3.0-or-later

package launcher

import (
	"errors"
	"fmt"
	"os"
	"os/exec"
	"path/filepath"
	"strconv"
	"strings"
	"syscall"

	"github.com/D0bby999/anyprofile/internal/cdppipe"
	"golang.org/x/sys/unix"
)

func pidStartTime(pid int) (string, error) {
	kp, err := unix.SysctlKinfoProc("kern.proc.pid", pid)
	if err != nil {
		return "", err
	}
	if kp.Proc.P_pid != int32(pid) {
		return "", fmt.Errorf("pid %d not found", pid)
	}
	tv := kp.Proc.P_starttime
	return strconv.FormatInt(tv.Sec, 10) + "." + strconv.FormatInt(int64(tv.Usec), 10), nil
}

func alive(pid int) bool {
	err := unix.Kill(pid, 0)
	return err == nil || errors.Is(err, unix.EPERM)
}

func singletonPID(userDataDir string) int {
	target, err := os.Readlink(filepath.Join(userDataDir, "SingletonLock"))
	if err != nil {
		return 0
	}
	i := strings.LastIndexByte(target, '-')
	if i < 0 {
		return 0
	}
	pid, _ := strconv.Atoi(target[i+1:])
	return pid
}

func isHeadlessPID(pid int) bool {
	if pid <= 0 {
		return false
	}
	out, err := exec.Command("ps", "-p", strconv.Itoa(pid), "-o", "args=").Output()
	if err != nil {
		return false
	}
	return strings.Contains(string(out), "--headless")
}

func sameProcess(pid int, startTime string) bool {
	if !alive(pid) {
		return false
	}
	st, err := pidStartTime(pid)
	return err == nil && st == startTime
}

func askQuit(pid int, cdp *cdppipe.Conn) {
	closeOverPipe(cdp)
	unix.Kill(pid, unix.SIGHUP)
}

func killTree(pid int) { signalGroup(pid, unix.SIGKILL) }

func signalGroup(pid int, sig syscall.Signal) {
	if err := unix.Kill(-pid, sig); err != nil {
		unix.Kill(pid, sig)
	}
}
