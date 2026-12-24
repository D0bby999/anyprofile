// SPDX-License-Identifier: AGPL-3.0-or-later

package api

import (
	"bytes"
	"context"
	"image"
	"image/color"
	"image/jpeg"
	"net/http"
	"strings"
	"testing"

	"github.com/D0bby999/anyprofile/internal/mobile/realtime"
	"github.com/coder/websocket"
	"github.com/modelcontextprotocol/go-sdk/mcp"
)

type fakeRealtimeMobile struct {
	*fakeMobile
	cancelled int
	touches   []string
}

func (f *fakeRealtimeMobile) RealtimeControlSocket(string) (string, error) { return "", nil }
func (f *fakeRealtimeMobile) RealtimeRawTouch(_ context.Context, _, p string) error {
	f.touches = append(f.touches, p)
	return nil
}
func (f *fakeRealtimeMobile) RealtimeCancelTouch(_ context.Context, _ string) error {
	f.cancelled++
	return nil
}
func (f *fakeRealtimeMobile) RealtimeScreenSize(string) (int, int) { return 640, 360 }

func TestRealtimeMCPToolsAndWSAuth(t *testing.T) {
	hub, err := realtime.NewHub(t.TempDir())
	if err != nil {
		t.Fatal(err)
	}
	defer hub.Close()

	fm := &fakeRealtimeMobile{fakeMobile: &fakeMobile{
		devices: []MobileDevice{{ID: "vm1", Name: "Lords1", State: "running"}},
		ctl:     &fakeControl{},
	}}
	s, ts := apkSetup(t, &fakeAPK{}, false)
	s.Mobile = fm
	s.Realtime = hub

	// 1. WebSocket stream must enforce Bearer token auth via s.refuse(r).
	wsURL := "ws" + strings.TrimPrefix(ts.URL, "http") + "/v1/mobile/vm1/stream"
	ctx := context.Background()
	if _, resp, err := websocket.Dial(ctx, wsURL, &websocket.DialOptions{
		Host: "127.0.0.1:51525",
	}); err == nil {
		t.Fatal("expected unauthenticated WS dial to fail")
	} else if resp != nil && resp.StatusCode != http.StatusUnauthorized {
		t.Fatalf("want 401 unauthorized, got %d", resp.StatusCode)
	}

	conn, _, err := websocket.Dial(ctx, wsURL, &websocket.DialOptions{
		Host:       "127.0.0.1:51525",
		HTTPHeader: http.Header{"Authorization": []string{"Bearer " + token}},
	})
	if err != nil {
		t.Fatalf("authenticated WS dial failed: %v", err)
	}
	if err := conn.Write(ctx, websocket.MessageText, []byte(`{"cmd":"ping"}`)); err != nil {
		t.Fatalf("ws write ping: %v", err)
	}
	_, msg, err := conn.Read(ctx)
	if err != nil {
		t.Fatalf("ws read pong: %v", err)
	}
	if !strings.Contains(string(msg), `"ok":true`) {
		t.Fatalf("expected ok reply, got %s", string(msg))
	}
	_ = conn.Close(websocket.StatusNormalClosure, "done")

	// 2. Verify all 5 realtime MCP tools are registered on ?scope=mobile.
	client := mcp.NewClient(&mcp.Implementation{Name: "test", Version: "1"}, nil)
	cSess, err := client.Connect(ctx, &mcp.StreamableClientTransport{
		Endpoint:   ts.URL + "/mcp?scope=mobile",
		HTTPClient: &http.Client{Transport: rewrite{token: token}},
	}, nil)
	if err != nil {
		t.Fatal(err)
	}
	defer cSess.Close()

	tools, err := cSess.ListTools(ctx, nil)
	if err != nil {
		t.Fatal(err)
	}
	want := map[string]bool{
		"vm_subscribe_events":    false,
		"vm_execute_chunk":       false,
		"vm_barge_in_cancel":     false,
		"hivemind_compile_skill": false,
		"hivemind_run_skill":     false,
	}
	for _, tl := range tools.Tools {
		if _, ok := want[tl.Name]; ok {
			want[tl.Name] = true
		}
	}
	for name, seen := range want {
		if !seen {
			t.Fatalf("missing realtime MCP tool: %s", name)
		}
	}

	// 3. Call vm_barge_in_cancel and verify CancelTouch fires.
	res, err := cSess.CallTool(ctx, &mcp.CallToolParams{
		Name:      "vm_barge_in_cancel",
		Arguments: map[string]any{"target": "vm1", "mode": "ACTION_CANCEL"},
	})
	if err != nil || res.IsError {
		t.Fatalf("vm_barge_in_cancel failed: err=%v res=%+v", err, res)
	}
	if fm.cancelled == 0 {
		t.Fatalf("expected RealtimeCancelTouch to be called")
	}
}

func TestBrowserRealtimeDeltaAndTools(t *testing.T) {
	// 1. Test ROI crop + dHash delta skip (0 vision tokens on unchanged frame).
	img := image.NewRGBA(image.Rect(0, 0, 200, 100))
	for y := 0; y < 100; y++ {
		for x := 0; x < 200; x++ {
			img.Set(x, y, color.RGBA{R: uint8(x), G: uint8(y * 2), B: 120, A: 255})
		}
	}
	var buf bytes.Buffer
	if err := jpeg.Encode(&buf, img, &jpeg.Options{Quality: 85}); err != nil {
		t.Fatal(err)
	}
	roi := &realtime.Rect{X: 20, Y: 10, W: 80, H: 40}
	out1, h1, changed1, err := processBrowserScreenshot(buf.Bytes(), 200, 100, roi, true, "", 75)
	if err != nil || !changed1 || len(out1) == 0 || len(h1) != 16 {
		t.Fatalf("first shot unexpected: err=%v changed=%v len=%d hash=%q", err, changed1, len(out1), h1)
	}
	out2, h2, changed2, err := processBrowserScreenshot(buf.Bytes(), 200, 100, roi, true, h1, 75)
	if err != nil || changed2 || len(out2) != 0 || h2 != h1 {
		t.Fatalf("unchanged delta skip failed: err=%v changed=%v len=%d h2=%q", err, changed2, len(out2), h2)
	}

	// 2. Verify all 3 browser realtime MCP tools are registered on default web scope.
	_, ts := apkSetup(t, &fakeAPK{}, false)
	ctx := context.Background()
	client := mcp.NewClient(&mcp.Implementation{Name: "test", Version: "1"}, nil)
	cSess, err := client.Connect(ctx, &mcp.StreamableClientTransport{
		Endpoint:   ts.URL + "/mcp",
		HTTPClient: &http.Client{Transport: rewrite{token: token}},
	}, nil)
	if err != nil {
		t.Fatal(err)
	}
	defer cSess.Close()

	tools, err := cSess.ListTools(ctx, nil)
	if err != nil {
		t.Fatal(err)
	}
	want := map[string]bool{
		"browser_execute_chunk":   false,
		"browser_barge_in_cancel": false,
		"browser_hivemind_run":    false,
	}
	for _, tl := range tools.Tools {
		if _, ok := want[tl.Name]; ok {
			want[tl.Name] = true
		}
	}
	for name, seen := range want {
		if !seen {
			t.Fatalf("missing browser realtime MCP tool: %s", name)
		}
	}
}
