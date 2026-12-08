// SPDX-License-Identifier: AGPL-3.0-or-later

package ldplayer

import (
	"bytes"
	"context"
	"fmt"
	"os/exec"
	"strconv"
	"strings"
)

type runFunc func(ctx context.Context, bin string, args ...string) (string, error)

func execRun(ctx context.Context, bin string, args ...string) (string, error) {
	cmd := exec.CommandContext(ctx, bin, args...)
	cmd.SysProcAttr = hidden()
	out, err := cmd.CombinedOutput()
	s := strings.TrimSpace(string(bytes.ReplaceAll(out, []byte("\r"), nil)))
	if err != nil {
		return s, fmt.Errorf("%s %s: %v: %s", "ldconsole", strings.Join(args, " "), err, s)
	}
	return s, nil
}

type console struct {
	bin string
	run runFunc
}

func (c console) do(ctx context.Context, args ...string) (string, error) {
	return c.run(ctx, c.bin, args...)
}

type Instance struct {
	Index   int
	Name    string
	Started bool
	PID     int
}

func parseList2(out string) []Instance {
	var all []Instance
	for _, line := range strings.Split(out, "\n") {
		f := strings.Split(strings.TrimSpace(line), ",")
		if len(f) < 6 {
			continue
		}
		idx, err := strconv.Atoi(f[0])
		if err != nil {
			continue
		}
		pid, _ := strconv.Atoi(f[5])
		all = append(all, Instance{Index: idx, Name: f[1], Started: f[4] == "1", PID: pid})
	}
	return all
}

func (c console) find(ctx context.Context, name string) (Instance, bool, error) {
	out, err := c.do(ctx, "list2")
	if err != nil {
		return Instance{}, false, err
	}
	for _, in := range parseList2(out) {
		if in.Name == name {
			return in, true, nil
		}
	}
	return Instance{}, false, nil
}

func (c console) running(ctx context.Context, name string) bool {
	out, err := c.do(ctx, "isrunning", "--name", name)
	return err == nil && strings.TrimSpace(out) == "running"
}

func adbPort(index int) int { return 5555 + 2*index }
