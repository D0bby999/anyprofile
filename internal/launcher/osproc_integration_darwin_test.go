// SPDX-License-Identifier: AGPL-3.0-or-later

//go:build integration

package launcher

import (
	"os/exec"
	"strconv"
	"strings"
	"testing"
)

func shortTemp() string { return "/tmp" }

func listeningPorts(t *testing.T, pid int) string {
	out, _ := exec.Command("lsof", "-nP", "-a", "-iTCP", "-sTCP:LISTEN", "-g", strconv.Itoa(pid)).Output()
	return strings.TrimSpace(string(out))
}

func processesUsing(t *testing.T, dir string) string {
	out, _ := exec.Command("pgrep", "-f", dir).Output()
	return strings.TrimSpace(string(out))
}
