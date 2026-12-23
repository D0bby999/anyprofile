// SPDX-License-Identifier: AGPL-3.0-or-later

package adb

import (
	"bytes"
	"context"
	"errors"
	"fmt"
	"os"
	"os/exec"
	"path/filepath"
	"strconv"
	"strings"
	"time"

	"github.com/D0bby999/anyprofile/internal/engine"
)

const ServerPort = 5137

const DisplayRotationCommand = `dumpsys window displays 2>/dev/null | sed -n '/Display: mDisplayId=0 /,/^ *mRotation=/s/^ *mRotation=\([0-3]\) .*/\1/p'`

type Client struct {
	Bin        string
	Port       int
	VendorKeys string
}

func (a Client) Serial() string { return "127.0.0.1:" + strconv.Itoa(a.Port) }

func (a Client) Env() []string {
	env := append(os.Environ(), "ANDROID_ADB_SERVER_PORT="+strconv.Itoa(ServerPort))
	if a.VendorKeys != "" {
		env = append(env, "ADB_VENDOR_KEYS="+a.VendorKeys)
	}
	return env
}

func (a Client) command(ctx context.Context, args ...string) *exec.Cmd {
	cmd := exec.CommandContext(ctx, a.Bin, args...)
	cmd.Env = a.Env()
	cmd.SysProcAttr = hidden()
	return cmd
}

func (a Client) Run(ctx context.Context, args ...string) (string, error) {
	out, err := a.command(ctx, append([]string{"-s", a.Serial()}, args...)...).CombinedOutput()
	s := strings.TrimSpace(string(bytes.ReplaceAll(out, []byte("\r"), nil)))
	if err != nil {
		return s, fmt.Errorf("adb %s: %v: %s", strings.Join(args, " "), err, s)
	}
	return s, nil
}

func (a Client) Output(ctx context.Context, args ...string) ([]byte, error) {
	cmd := a.command(ctx, append([]string{"-s", a.Serial()}, args...)...)
	var stderr bytes.Buffer
	cmd.Stderr = &stderr
	out, err := cmd.Output()
	if err != nil {
		return nil, fmt.Errorf("adb %s: %v: %s", strings.Join(args, " "), err, bytes.TrimSpace(stderr.Bytes()))
	}
	return out, nil
}

func FetchAPK(ctx context.Context, dir, name, url, sha string) (string, error) {
	p := filepath.Join(dir, name)
	if engine.VerifySHA256(p, sha) == nil {
		return p, nil
	}
	if err := os.MkdirAll(dir, 0o700); err != nil {
		return "", err
	}
	tmp := p + ".part"
	if err := engine.Download(ctx, url, tmp, nil); err != nil {
		return "", err
	}
	if err := engine.VerifySHA256(tmp, sha); err != nil {
		os.Remove(tmp)
		return "", err
	}
	return p, os.Rename(tmp, p)
}

func (a Client) ShellWithInput(ctx context.Context, line string, input []byte) ([]byte, error) {
	cmd := a.command(ctx, "-s", a.Serial(), "shell", "-T", line)
	cmd.Stdin = bytes.NewReader(input)
	return cmd.Output()
}

func (a Client) Shell(ctx context.Context, line string) (string, error) {
	return a.Run(ctx, "shell", line)
}

func (a Client) Connect(ctx context.Context) { _ = a.command(ctx, "connect", a.Serial()).Run() }

func (a Client) Disconnect() {
	ctx, cancel := context.WithTimeout(context.Background(), 5*time.Second)
	defer cancel()
	_ = a.command(ctx, "disconnect", a.Serial()).Run()
}

func (a Client) WaitBoot(ctx context.Context, exited <-chan struct{}) error {
	for {
		select {
		case <-ctx.Done():
			return errors.New("Android did not finish starting in time")
		case <-exited:
			return errors.New("the device stopped while starting")
		default:
		}
		a.Connect(ctx)
		c, cancel := context.WithTimeout(ctx, 5*time.Second)
		out, err := a.Shell(c, "getprop sys.boot_completed")
		cancel()
		if err == nil && out == "1" {
			return nil
		}
		select {
		case <-ctx.Done():
		case <-exited:
		case <-time.After(2 * time.Second):
		}
	}
}
