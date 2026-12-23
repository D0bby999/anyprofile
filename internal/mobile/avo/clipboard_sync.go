// SPDX-License-Identifier: AGPL-3.0-or-later

//go:build darwin || windows

package avo

import (
	"bufio"
	"context"
	"crypto/sha256"
	"encoding/base64"
	"encoding/hex"
	"fmt"
	"os"
	"os/exec"
	"runtime"
	"strings"
	"sync"
	"time"
	"unicode/utf8"
)

const (
	maxClipboardBytes = 1 << 20 // 1 MiB
	clipEchoWindow    = 750 * time.Millisecond
	guestClipWatchSh  = `prev=""
while true; do
  if dumpsys power 2>/dev/null | grep -q 'mWakefulness=Awake'; then
    b64=$((cmd clipboard get-text 2>/dev/null || cmd clipboard get 2>/dev/null) | head -c 1048576 | base64 | tr -d '\r\n')
    if [ -n "$b64" ]; then
      h=$(printf '%s' "$b64" | md5sum 2>/dev/null | cut -d' ' -f1)
      [ -z "$h" ] && h="$b64"
      if [ "$h" != "$prev" ]; then
        prev="$h"
        printf 'ACLP %s\n' "$b64"
      fi
    fi
  fi
  sleep 0.4
done`
)

type clipboardSync struct {
	devID  string
	adbBin string
	port   int
	exited <-chan struct{}
	onText func(text string)

	cancel context.CancelFunc
	done   chan struct{}

	mu           sync.Mutex
	paused       bool
	lastGuestHex string
	lastHostHex  string
	lastHostAt   time.Time
}

// SetGuestClipboardHandler registers an optional callback (e.g. for viewer IPC).
func (d *Driver) SetGuestClipboardHandler(fn func(deviceID, text string)) {
	d.mu.Lock()
	d.onGuestClipboard = fn
	d.mu.Unlock()
}

// SetClipboardHostSync controls whether Guest->Host clipboard updates also write
// directly to the macOS/Windows system clipboard.
func (d *Driver) SetClipboardHostSync(enabled bool) {
	d.mu.Lock()
	d.clipSyncHost = enabled
	d.mu.Unlock()
}

// NotifyHostClipboard records a Host->Guest paste so the watcher suppresses echoes.
func (d *Driver) NotifyHostClipboard(devID, text string) {
	p := d.proc(devID)
	if p == nil {
		return
	}
	d.mu.Lock()
	cs := p.clip
	d.mu.Unlock()
	if cs != nil {
		cs.RecordHostPaste(text)
	}
}

func (d *Driver) startClipboardSync(devID string, p *proc) {
	if os.Getenv("ANYPROFILE_AVO_CLIPBOARD_SYNC") == "host2guest" {
		return
	}
	ctx, cancel := context.WithCancel(context.Background())
	cs := &clipboardSync{
		devID:  devID,
		adbBin: p.adb.Bin,
		port:   p.adb.Port,
		exited: p.exited,
		cancel: cancel,
		done:   make(chan struct{}),
		onText: func(text string) {
			d.mu.Lock()
			cb := d.onGuestClipboard
			writeHost := d.clipSyncHost
			d.mu.Unlock()
			if writeHost {
				wctx, wcancel := context.WithTimeout(context.Background(), 2*time.Second)
				_ = writeHostClipboard(wctx, text)
				wcancel()
			}
			if cb != nil {
				cb(devID, text)
			}
		},
	}
	d.mu.Lock()
	if p.clip != nil {
		p.clip.Stop()
	}
	p.clip = cs
	d.mu.Unlock()

	go cs.run(ctx)
}

func (c *clipboardSync) RecordHostPaste(text string) {
	sum := sha256.Sum256([]byte(text))
	c.mu.Lock()
	c.lastHostHex = hex.EncodeToString(sum[:])
	c.lastHostAt = time.Now()
	c.mu.Unlock()
}

func (c *clipboardSync) SetPaused(paused bool) {
	c.mu.Lock()
	c.paused = paused
	c.mu.Unlock()
}

func (c *clipboardSync) Stop() {
	c.cancel()
	<-c.done
}

func (c *clipboardSync) run(ctx context.Context) {
	defer close(c.done)
	serial := fmt.Sprintf("127.0.0.1:%d", c.port)
	backoff := time.Second
	baselineDone := false

	for {
		select {
		case <-ctx.Done():
			return
		case <-c.exited:
			return
		default:
		}
		if c.isPaused() {
			select {
			case <-ctx.Done():
				return
			case <-c.exited:
				return
			case <-time.After(500 * time.Millisecond):
				continue
			}
		}

		subCtx, subCancel := context.WithCancel(ctx)
		cmd := exec.CommandContext(subCtx, c.adbBin, "-s", serial, "shell", guestClipWatchSh)
		stdout, err := cmd.StdoutPipe()
		if err != nil || cmd.Start() != nil {
			subCancel()
			select {
			case <-ctx.Done():
				return
			case <-c.exited:
				return
			case <-time.After(backoff):
				backoff = min(backoff*2, 5*time.Second)
				continue
			}
		}
		backoff = time.Second

		stopMon := make(chan struct{})
		go func() {
			t := time.NewTicker(400 * time.Millisecond)
			defer t.Stop()
			for {
				select {
				case <-stopMon:
					return
				case <-c.exited:
					subCancel()
					return
				case <-t.C:
					if c.isPaused() {
						subCancel()
						return
					}
				}
			}
		}()

		sc := bufio.NewScanner(stdout)
		sc.Buffer(make([]byte, 16*1024), 2<<20)
		for sc.Scan() {
			line := sc.Text()
			if !strings.HasPrefix(line, "ACLP ") {
				continue
			}
			raw, err := base64.StdEncoding.DecodeString(strings.TrimSpace(line[5:]))
			if err != nil || len(raw) == 0 || len(raw) > maxClipboardBytes || !utf8.Valid(raw) {
				continue
			}
			text := string(raw)
			if !baselineDone {
				baselineDone = true
				sum := sha256.Sum256(raw)
				c.mu.Lock()
				c.lastGuestHex = hex.EncodeToString(sum[:])
				c.mu.Unlock()
				continue
			}
			c.handleGuestText(text)
		}
		close(stopMon)
		subCancel()
		_ = cmd.Wait()
	}
}

func (c *clipboardSync) isPaused() bool {
	c.mu.Lock()
	defer c.mu.Unlock()
	return c.paused
}

func (c *clipboardSync) handleGuestText(text string) {
	sum := sha256.Sum256([]byte(text))
	h := hex.EncodeToString(sum[:])

	c.mu.Lock()
	if h == c.lastGuestHex {
		c.mu.Unlock()
		return
	}
	if h == c.lastHostHex && time.Since(c.lastHostAt) < clipEchoWindow {
		c.lastGuestHex = h
		c.mu.Unlock()
		return
	}
	c.lastGuestHex = h
	c.mu.Unlock()

	if c.onText != nil {
		c.onText(text)
	}
}

func writeHostClipboard(ctx context.Context, text string) error {
	switch runtime.GOOS {
	case "darwin":
		cmd := exec.CommandContext(ctx, "pbcopy")
		cmd.Env = append(os.Environ(), "LANG=en_US.UTF-8")
		cmd.Stdin = strings.NewReader(text)
		return cmd.Run()
	case "windows":
		cmd := exec.CommandContext(ctx, "powershell", "-NoProfile", "-NonInteractive", "-Command",
			"[Console]::InputEncoding=[System.Text.Encoding]::UTF8; Set-Clipboard -Value ([Console]::In.ReadToEnd())")
		cmd.Stdin = strings.NewReader(text)
		return cmd.Run()
	default:
		return nil
	}
}
