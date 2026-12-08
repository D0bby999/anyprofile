// SPDX-License-Identifier: AGPL-3.0-or-later

package launcher

import (
	"os"
	"os/exec"
	"path/filepath"
	"strconv"
	"strings"
	"time"

	"github.com/D0bby999/anyprofile/internal/cdppipe"
	"github.com/D0bby999/anyprofile/internal/engine"
)

func filteredEnv(env, unset []string) []string {
	out := make([]string, 0, len(env))
	for _, entry := range env {
		name, _, ok := strings.Cut(entry, "=")
		drop := false
		if ok {
			for _, key := range unset {
				if strings.EqualFold(name, key) {
					drop = true
					break
				}
			}
		}
		if !drop {
			out = append(out, entry)
		}
	}
	return out
}

func spawn(spec engine.LaunchSpec, udd, logPath string) (int, <-chan error, *cdppipe.Conn, error) {
	os.Remove(filepath.Join(udd, "DevToolsActivePort"))
	logf, err := os.OpenFile(logPath, os.O_CREATE|os.O_TRUNC|os.O_WRONLY, 0o600)
	if err != nil {
		return 0, nil, nil, err
	}
	defer logf.Close()

	cmd := exec.Command(spec.Binary, spec.Args...)
	cmd.Env = append(filteredEnv(os.Environ(), spec.EnvUnset), spec.Env...)
	cmd.Stdout, cmd.Stderr = logf, logf
	cmd.SysProcAttr = procAttr()

	var readers, writers []*os.File
	var cmdR, cmdW, respR, respW *os.File
	var conn *cdppipe.Conn
	closeAll := func() {
		for _, f := range readers {
			f.Close()
		}
		for _, f := range writers {
			f.Close()
		}
		for _, f := range []*os.File{cmdR, cmdW, respR, respW} {
			if f != nil {
				f.Close()
			}
		}
	}

	if spec.CDPPipe {
		if cmdR, cmdW, err = os.Pipe(); err != nil {
			return 0, nil, nil, err
		}
		if respR, respW, err = os.Pipe(); err != nil {
			closeAll()
			return 0, nil, nil, err
		}
	}

	for range spec.Pipes {
		r, w, err := os.Pipe()
		if err != nil {
			closeAll()
			return 0, nil, nil, err
		}
		readers, writers = append(readers, r), append(writers, w)
	}

	var cdp []*os.File
	if spec.CDPPipe {
		cdp = []*os.File{cmdR, respW, cmdW, respR}
	}
	if err := passFiles(cmd, cdp, readers); err != nil {
		closeAll()
		return 0, nil, nil, err
	}
	if err := cmd.Start(); err != nil {
		closeAll()
		return 0, nil, nil, err
	}
	for _, f := range readers {
		f.Close()
	}
	readers = nil
	if spec.CDPPipe {
		cmdR.Close()
		respW.Close()
		cmdR, respW = nil, nil
		conn = cdppipe.New(cmdW, respR)
	}
	for i, w := range writers {
		go func(w *os.File, data []byte) {
			w.Write(data)
			w.Close()
		}(w, spec.Pipes[i])
	}
	wait := make(chan error, 1)
	go func() { wait <- cmd.Wait() }()
	return cmd.Process.Pid, wait, conn, nil
}

func isDir(p string) bool {
	st, err := os.Stat(p)
	return err == nil && st.IsDir()
}

func hasSession(udd string) bool {
	entries, err := os.ReadDir(filepath.Join(udd, "Default", "Sessions"))
	return err == nil && len(entries) > 0
}

func readDevToolsPort(udd string, timeout time.Duration) int {
	deadline := time.Now().Add(timeout)
	for time.Now().Before(deadline) {
		if b, err := os.ReadFile(filepath.Join(udd, "DevToolsActivePort")); err == nil {
			if line, _, _ := strings.Cut(string(b), "\n"); line != "" {
				if port, err := strconv.Atoi(line); err == nil {
					return port
				}
			}
		}
		time.Sleep(100 * time.Millisecond)
	}
	return 0
}
