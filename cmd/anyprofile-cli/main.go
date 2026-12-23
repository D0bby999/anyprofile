// SPDX-License-Identifier: AGPL-3.0-or-later

package main

import (
	"bytes"
	"encoding/base64"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"net/http"
	"os"
	"path/filepath"
	"strconv"
	"strings"
	"time"
)

type client struct {
	url   string
	auth  string
	sid   string
	http  *http.Client
	sidFn string
}

func loadConfig() (url, auth string, err error) {
	url = strings.TrimSpace(os.Getenv("ANYPROFILE_URL"))
	tok := strings.TrimSpace(os.Getenv("ANYPROFILE_TOKEN"))
	if url != "" && tok != "" {
		if !strings.HasPrefix(tok, "Bearer ") {
			tok = "Bearer " + tok
		}
		return url, tok, nil
	}
	home, _ := os.UserHomeDir()
	candidates := []string{
		filepath.Join(home, ".gemini", "config", "mcp_config.json"),
		filepath.Join(home, ".cursor", "mcp.json"),
	}
	for _, p := range candidates {
		b, rerr := os.ReadFile(p)
		if rerr != nil {
			continue
		}
		var cfg struct {
			MCPServers map[string]struct {
				URL       string            `json:"url"`
				ServerURL string            `json:"serverUrl"`
				Headers   map[string]string `json:"headers"`
			} `json:"mcpServers"`
		}
		if json.Unmarshal(b, &cfg) != nil {
			continue
		}
		if ap, ok := cfg.MCPServers["anyprofile"]; ok {
			u := ap.ServerURL
			if u == "" {
				u = ap.URL
			}
			a := ap.Headers["Authorization"]
			if u != "" && a != "" {
				return u, a, nil
			}
		}
	}
	return "", "", errors.New("set ANYPROFILE_URL and ANYPROFILE_TOKEN (or configure anyprofile in ~/.gemini/config/mcp_config.json)")
}

func newClient() (*client, error) {
	u, a, err := loadConfig()
	if err != nil {
		return nil, err
	}
	sidName := "anyprofile-cli.sid"
	if scope := strings.TrimSpace(os.Getenv("ANYPROFILE_SESSION")); scope != "" {
		safe := strings.Map(func(r rune) rune {
			if (r >= 'a' && r <= 'z') || (r >= 'A' && r <= 'Z') || (r >= '0' && r <= '9') || r == '-' || r == '_' {
				return r
			}
			return '_'
		}, scope)
		sidName = "anyprofile-cli-" + safe + ".sid"
	}
	sidFn := filepath.Join(os.TempDir(), sidName)
	sidBytes, _ := os.ReadFile(sidFn)
	return &client{
		url:   u,
		auth:  a,
		sid:   strings.TrimSpace(string(sidBytes)),
		http:  &http.Client{Timeout: 120 * time.Second},
		sidFn: sidFn,
	}, nil
}

func (c *client) rpc(method string, params any) (map[string]any, int, error) {
	body, _ := json.Marshal(map[string]any{"jsonrpc": "2.0", "id": 1, "method": method, "params": params})
	req, err := http.NewRequest("POST", c.url, bytes.NewReader(body))
	if err != nil {
		return nil, 0, err
	}
	req.Header.Set("Content-Type", "application/json")
	req.Header.Set("Accept", "application/json, text/event-stream")
	req.Header.Set("Authorization", c.auth)
	if c.sid != "" {
		req.Header.Set("Mcp-Session-Id", c.sid)
	}
	resp, err := c.http.Do(req)
	if err != nil {
		return nil, 0, err
	}
	defer resp.Body.Close()
	if s := resp.Header.Get("Mcp-Session-Id"); s != "" && s != c.sid {
		c.sid = s
		_ = os.WriteFile(c.sidFn, []byte(s), 0o600)
	}
	raw, err := io.ReadAll(resp.Body)
	if err != nil {
		return nil, resp.StatusCode, err
	}
	var out map[string]any
	if err := json.Unmarshal(raw, &out); err != nil {
		return nil, resp.StatusCode, fmt.Errorf("HTTP %d: %s", resp.StatusCode, strings.TrimSpace(string(raw)))
	}
	return out, resp.StatusCode, nil
}

func (c *client) ensureInit() error {
	if c.sid != "" {
		return nil
	}
	_, code, err := c.rpc("initialize", map[string]any{
		"protocolVersion": "2025-03-26",
		"capabilities":    map[string]any{},
		"clientInfo":      map[string]any{"name": "anyprofile-cli", "version": "1.0"},
	})
	if err != nil {
		return err
	}
	if code >= 400 {
		return fmt.Errorf("initialize failed: HTTP %d", code)
	}
	return nil
}

func (c *client) callTool(name string, args map[string]any, saveImgPath string) error {
	if err := c.ensureInit(); err != nil {
		return err
	}
	res, code, err := c.rpc("tools/call", map[string]any{"name": name, "arguments": args})
	if err != nil || code == 400 || code == 404 {
		c.sid = ""
		_ = os.Remove(c.sidFn)
		if ierr := c.ensureInit(); ierr != nil {
			return ierr
		}
		res, _, err = c.rpc("tools/call", map[string]any{"name": name, "arguments": args})
		if err != nil {
			return err
		}
	}
	if e, ok := res["error"]; ok && e != nil {
		b, _ := json.Marshal(e)
		return errors.New(string(b))
	}
	result, _ := res["result"].(map[string]any)
	isErr, _ := result["isError"].(bool)
	contents, _ := result["content"].([]any)
	var texts []string
	for _, item := range contents {
		m, _ := item.(map[string]any)
		switch m["type"] {
		case "text":
			if s, _ := m["text"].(string); s != "" {
				texts = append(texts, s)
			}
		case "image":
			if b64, _ := m["data"].(string); b64 != "" {
				data, derr := base64.StdEncoding.DecodeString(b64)
				if derr == nil {
					out := saveImgPath
					if out == "" {
						out = filepath.Join(os.TempDir(), fmt.Sprintf("anyprofile-shot-%d.jpg", time.Now().UnixMilli()))
					}
					if werr := os.WriteFile(out, data, 0o644); werr == nil {
						texts = append(texts, "Saved image: "+out)
					}
				}
			}
		}
	}
	joined := strings.TrimRight(strings.Join(texts, "\n"), "\n")
	if isErr {
		return errors.New(joined)
	}
	if joined != "" {
		fmt.Println(joined)
	}
	return nil
}

func parseTarget(raw string) (kind, id string) {
	if s, ok := strings.CutPrefix(raw, "dev:"); ok {
		return "mobile", s
	}
	if s, ok := strings.CutPrefix(raw, "apk:"); ok {
		return "apk", s
	}
	return "web", raw
}

func usage() {
	fmt.Fprintln(os.Stderr, `anyprofile-cli — zero-schema CLI for AnyProfile Web, Mobile (dev:<id>) & APK (apk:<name>)

Commands:
  profiles | devices | apks
  open <target> [--show]
  close <target>
  goto <profile> <url>
  snap <target> [--diff|--interactive]
  click <target> <ref|x,y> [--diff]
  type <target> <ref> <text> [--clear] [--submit] [--diff]
  extract <profile> <css> [--attrs href,src]
  shot <target> [--annotate] [-o out.jpg]
  download <url> [--profile <p>] [--out <dir>] [--format best|mp4|audio|<sel>] [--playlist]
  rotate <dev:id|apk:name> [landscape|portrait|toggle]
  afk <dev:id> [--hide] [--mode normal|eco|afk]
  flow list | run <name> --on <t1,t2> | delete <name>
  call <mcp-tool> '<json-args>'`)
}

func main() {
	if len(os.Args) < 2 {
		usage()
		os.Exit(2)
	}
	c, err := newClient()
	if err != nil {
		fmt.Fprintln(os.Stderr, "error:", err)
		os.Exit(1)
	}
	cmd := os.Args[1]
	rest := os.Args[2:]
	if err := dispatch(c, cmd, rest); err != nil {
		fmt.Fprintln(os.Stderr, "error:", err)
		os.Exit(1)
	}
}

func hasFlag(args []string, name string) bool {
	for _, a := range args {
		if a == name {
			return true
		}
	}
	return false
}

func flagValue(args []string, name string) string {
	for i := 0; i < len(args)-1; i++ {
		if args[i] == name {
			return args[i+1]
		}
	}
	return ""
}

func dispatch(c *client, cmd string, args []string) error {
	switch cmd {
	case "profiles":
		return c.callTool("list_profiles", map[string]any{}, "")
	case "devices":
		return c.callTool("list_devices", map[string]any{}, "")
	case "apks":
		return c.callTool("list_apks", map[string]any{}, "")
	case "open":
		if len(args) < 1 {
			return errors.New("usage: open <target> [--show]")
		}
		kind, id := parseTarget(args[0])
		show := hasFlag(args[1:], "--show")
		switch kind {
		case "mobile":
			if err := c.callTool("open_device", map[string]any{"device": id}, ""); err != nil {
				return err
			}
			if show {
				return c.callTool("device_show", map[string]any{"device": id}, "")
			}
			return nil
		case "apk":
			return c.callTool("open_apk", map[string]any{"apk": id, "show": show}, "")
		default:
			m := map[string]any{"profile": id}
			if show {
				m["mode"] = "normal"
			}
			return c.callTool("open_profile", m, "")
		}
	case "close":
		if len(args) < 1 {
			return errors.New("usage: close <target>")
		}
		kind, id := parseTarget(args[0])
		switch kind {
		case "mobile":
			return c.callTool("close_device", map[string]any{"device": id}, "")
		case "apk":
			return c.callTool("close_apk", map[string]any{"apk": id}, "")
		default:
			return c.callTool("close_profile", map[string]any{"profile": id}, "")
		}
	case "goto":
		if len(args) < 2 {
			return errors.New("usage: goto <profile> <url>")
		}
		return c.callTool("navigate", map[string]any{"profile": args[0], "url": args[1]}, "")
	case "snap":
		if len(args) < 1 {
			return errors.New("usage: snap <target> [--diff|--interactive]")
		}
		kind, id := parseTarget(args[0])
		mode := ""
		if hasFlag(args[1:], "--diff") {
			mode = "diff"
		} else if hasFlag(args[1:], "--interactive") {
			mode = "interactive"
		}
		switch kind {
		case "mobile":
			return c.callTool("device_snapshot", map[string]any{"device": id, "mode": mode}, "")
		case "apk":
			return c.callTool("apk_snapshot", map[string]any{"apk": id, "mode": mode}, "")
		default:
			return c.callTool("snapshot", map[string]any{"profile": id, "mode": mode}, "")
		}
	case "click":
		if len(args) < 2 {
			return errors.New("usage: click <target> <ref|x,y> [--diff]")
		}
		kind, id := parseTarget(args[0])
		diff := hasFlag(args[2:], "--diff")
		xs, ys, isXY := strings.Cut(args[1], ",")
		if isXY {
			x, err1 := strconv.Atoi(xs)
			y, err2 := strconv.Atoi(ys)
			if err1 == nil && err2 == nil {
				switch kind {
				case "mobile":
					return c.callTool("device_tap", map[string]any{"device": id, "x": x, "y": y, "return_diff": diff}, "")
				case "apk":
					return c.callTool("apk_tap", map[string]any{"apk": id, "x": x, "y": y, "return_diff": diff}, "")
				default:
					return c.callTool("click_at", map[string]any{"profile": id, "x": x, "y": y, "return_diff": diff}, "")
				}
			}
		}
		switch kind {
		case "mobile":
			return c.callTool("device_tap", map[string]any{"device": id, "ref": args[1], "return_diff": diff}, "")
		case "apk":
			return c.callTool("apk_tap", map[string]any{"apk": id, "ref": args[1], "return_diff": diff}, "")
		default:
			return c.callTool("click", map[string]any{"profile": id, "ref": args[1], "return_diff": diff}, "")
		}
	case "type":
		if len(args) < 3 {
			return errors.New("usage: type <target> <ref> <text> [--clear] [--submit] [--diff]")
		}
		kind, id := parseTarget(args[0])
		clear := hasFlag(args[3:], "--clear")
		submit := hasFlag(args[3:], "--submit")
		diff := hasFlag(args[3:], "--diff")
		switch kind {
		case "mobile":
			return c.callTool("device_type", map[string]any{"device": id, "ref": args[1], "text": args[2], "clear": clear, "submit": submit, "return_diff": diff}, "")
		case "apk":
			return c.callTool("apk_type", map[string]any{"apk": id, "ref": args[1], "text": args[2], "clear": clear, "submit": submit, "return_diff": diff}, "")
		default:
			return c.callTool("type", map[string]any{"profile": id, "ref": args[1], "text": args[2], "keep": !clear, "submit": submit, "return_diff": diff}, "")
		}
	case "extract":
		if len(args) < 2 {
			return errors.New("usage: extract <profile> <css> [--attrs href,src]")
		}
		m := map[string]any{"profile": args[0], "selector": args[1]}
		if attrs := flagValue(args[2:], "--attrs"); attrs != "" {
			m["attrs"] = strings.Split(attrs, ",")
		}
		return c.callTool("extract", m, "")
	case "shot":
		if len(args) < 1 {
			return errors.New("usage: shot <target> [--annotate] [-o out.jpg]")
		}
		kind, id := parseTarget(args[0])
		ann := hasFlag(args[1:], "--annotate")
		out := flagValue(args[1:], "-o")
		switch kind {
		case "mobile":
			return c.callTool("device_screenshot", map[string]any{"device": id, "annotate": ann}, out)
		case "apk":
			return c.callTool("apk_screenshot", map[string]any{"apk": id, "annotate": ann}, out)
		default:
			return c.callTool("screenshot", map[string]any{"profile": id, "annotate": ann}, out)
		}
	case "download":
		if len(args) < 1 {
			return errors.New("usage: download <url> [--profile <p>] [--out <dir>] [--format best|mp4|audio|<sel>] [--playlist]")
		}
		m := map[string]any{"url": args[0]}
		rest := args[1:]
		if p := flagValue(rest, "--profile"); p != "" {
			m["profile"] = p
		} else if p := flagValue(rest, "-p"); p != "" {
			m["profile"] = p
		}
		if o := flagValue(rest, "--out"); o != "" {
			m["out_dir"] = o
		} else if o := flagValue(rest, "-o"); o != "" {
			m["out_dir"] = o
		}
		if f := flagValue(rest, "--format"); f != "" {
			m["format"] = f
		} else if f := flagValue(rest, "-f"); f != "" {
			m["format"] = f
		}
		if hasFlag(rest, "--playlist") {
			m["playlist"] = true
		}
		c.http.Timeout = 10 * time.Minute
		return c.callTool("download_media", m, "")
	case "rotate":
		if len(args) < 1 {
			return errors.New("usage: rotate <dev:id|apk:name> [landscape|portrait|toggle]")
		}
		kind, id := parseTarget(args[0])
		ori := "toggle"
		if len(args) >= 2 {
			ori = args[1]
		}
		if kind == "apk" {
			return c.callTool("apk_rotate", map[string]any{"apk": id, "orientation": ori}, "")
		}
		return c.callTool("device_rotate", map[string]any{"device": id, "orientation": ori}, "")
	case "afk":
		if len(args) < 1 {
			return errors.New("usage: afk <dev:id> [--hide] [--mode normal|eco|afk]")
		}
		_, id := parseTarget(args[0])
		m := map[string]any{"device": id, "keep_alive": true, "hide_to_afk": hasFlag(args[1:], "--hide")}
		if mode := flagValue(args[1:], "--mode"); mode != "" {
			m["perf_mode"] = mode
		}
		return c.callTool("device_afk", m, "")
	case "flow":
		if len(args) < 1 {
			return errors.New("usage: flow list | run <name> --on <t1,t2> | delete <name>")
		}
		switch args[0] {
		case "list":
			return c.callTool("flow_list", map[string]any{}, "")
		case "delete":
			if len(args) < 2 {
				return errors.New("usage: flow delete <name>")
			}
			return c.callTool("flow_delete", map[string]any{"name": args[1]}, "")
		case "run":
			if len(args) < 2 {
				return errors.New("usage: flow run <name> --on <t1,t2>")
			}
			on := flagValue(args[2:], "--on")
			if on == "" {
				return errors.New("missing --on <target1,target2>")
			}
			var profiles, devices []string
			for _, tok := range strings.Split(on, ",") {
				k, tid := parseTarget(strings.TrimSpace(tok))
				if k == "mobile" {
					devices = append(devices, tid)
				} else {
					profiles = append(profiles, tid)
				}
			}
			return c.callTool("flow_run", map[string]any{"name": args[1], "profiles": profiles, "devices": devices}, "")
		default:
			return fmt.Errorf("unknown flow subcommand %q", args[0])
		}
	case "call":
		if len(args) < 1 {
			return errors.New("usage: call <mcp-tool> '<json-args>'")
		}
		m := map[string]any{}
		if len(args) >= 2 {
			if err := json.Unmarshal([]byte(args[1]), &m); err != nil {
				return fmt.Errorf("invalid JSON args: %w", err)
			}
		}
		return c.callTool(args[0], m, "")
	default:
		usage()
		return fmt.Errorf("unknown command %q", cmd)
	}
}
