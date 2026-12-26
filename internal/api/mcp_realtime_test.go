// SPDX-License-Identifier: AGPL-3.0-or-later

package api

import (
	"bytes"
	"context"
	"encoding/json"
	"image"
	"image/color"
	"image/jpeg"
	"net/http"
	"strings"
	"sync"
	"testing"
	"time"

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

func TestBrowserChunkConcurrentSessionsIsolated(t *testing.T) {
	_, _, srv := mcpSetup(t)
	one, err := connect(t, srv, rewrite{token: token})
	if err != nil {
		t.Fatal(err)
	}
	defer one.Close()
	two, err := connect(t, srv, rewrite{token: token})
	if err != nil {
		t.Fatal(err)
	}
	defer two.Close()

	if out, isErr := call(t, one, "open_profile", map[string]any{"profile": "Kênh"}); isErr {
		t.Fatalf("one open_profile: %s", out)
	}
	if out, isErr := call(t, two, "open_profile", map[string]any{"profile": "Kênh"}); isErr {
		t.Fatalf("two open_profile: %s", out)
	}

	// 1. Concurrent browser_execute_chunk on two isolated tabs of the same profile
	// (even mixing profile name and ID) must NOT cancel each other.
	var wg sync.WaitGroup
	outs := make([]browserChunkOut, 2)
	callErrs := make([]string, 2)
	profiles := []string{"Kênh", "p1"}
	for i, cs := range []*mcp.ClientSession{one, two} {
		wg.Add(1)
		go func(idx int, sess *mcp.ClientSession, prof string) {
			defer wg.Done()
			raw, isErr := call(t, sess, "browser_execute_chunk", map[string]any{
				"profile":         prof,
				"halt_on_captcha": false,
				"steps":           []map[string]any{{"action": "sleep", "wait_ms": 120}},
			})
			if isErr {
				callErrs[idx] = raw
				return
			}
			_ = json.Unmarshal([]byte(raw), &outs[idx])
		}(i, cs, profiles[i])
	}
	wg.Wait()
	for i := range 2 {
		if callErrs[i] != "" {
			t.Fatalf("session %d chunk tool error: %s", i, callErrs[i])
		}
		if outs[i].Aborted || outs[i].Completed != 1 {
			t.Fatalf("session %d chunk unexpectedly aborted: %+v", i, outs[i])
		}
	}

	// 2. Session two calling browser_barge_in_cancel must NOT cancel session one's chunk,
	// and explicitly targeting session one's tab must fail with tab_busy.
	done1 := make(chan browserChunkOut, 1)
	go func() {
		raw, _ := call(t, one, "browser_execute_chunk", map[string]any{
			"profile":         "Kênh",
			"halt_on_captcha": false,
			"steps":           []map[string]any{{"action": "sleep", "wait_ms": 2000}},
		})
		var o browserChunkOut
		_ = json.Unmarshal([]byte(raw), &o)
		done1 <- o
	}()
	time.Sleep(80 * time.Millisecond)

	if out, isErr := call(t, two, "browser_barge_in_cancel", map[string]any{"profile": "Kênh"}); isErr || strings.Contains(out, `"cancelled":true`) {
		t.Fatalf("session two barge-in should not cancel session one: isErr=%v out=%s", isErr, out)
	}
	if out, isErr := call(t, two, "browser_barge_in_cancel", map[string]any{"profile": "Kênh", "tab": "T1234567"}); !isErr || !strings.Contains(out, "tab_busy") {
		t.Fatalf("session two cancelling foreign tab = isErr=%v out=%s, want tab_busy", isErr, out)
	}

	// 3. Session one cancelling via canonical ID alias "p1" cancels its own chunk started on "Kênh".
	if out, isErr := call(t, one, "browser_barge_in_cancel", map[string]any{"profile": "p1"}); isErr || !strings.Contains(out, `"cancelled":true`) {
		t.Fatalf("session one canonical barge-in failed: isErr=%v out=%s", isErr, out)
	}
	res1 := <-done1
	if !res1.Aborted || res1.AbortReason != "barge_in_cancelled" {
		t.Fatalf("expected session one chunk to abort via barge_in_cancelled, got %+v", res1)
	}
}

func TestRealtimeOwnershipHandoffAndWSRejectUnknown(t *testing.T) {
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
	ctx := context.Background()

	// 1. Unknown VM ID over WebSocket must be rejected and NOT allocate a VMSession.
	badWS := "ws" + strings.TrimPrefix(ts.URL, "http") + "/v1/mobile/nonexistent-id/stream"
	if _, resp, err := websocket.Dial(ctx, badWS, &websocket.DialOptions{
		Host:       "127.0.0.1:51525",
		HTTPHeader: http.Header{"Authorization": []string{"Bearer " + token}},
	}); err == nil {
		t.Fatal("expected unknown VM WS dial to fail")
	} else if resp != nil && resp.StatusCode != http.StatusNotFound {
		t.Fatalf("want 404 for unknown VM, got %d", resp.StatusCode)
	}
	if _, exists := hub.GetSession("nonexistent-id"); exists {
		t.Fatal("unknown VM WS request leaked a VMSession")
	}

	// 2. Two mobile MCP sessions: A holds vm1 via open_device -> B is blocked on vm_barge_in_cancel & vm_execute_chunk.
	clientA := mcp.NewClient(&mcp.Implementation{Name: "a", Version: "1"}, nil)
	sessA, err := clientA.Connect(ctx, &mcp.StreamableClientTransport{
		Endpoint:   ts.URL + "/mcp?scope=mobile",
		HTTPClient: &http.Client{Transport: rewrite{token: token}},
	}, nil)
	if err != nil {
		t.Fatal(err)
	}
	defer sessA.Close()
	clientB := mcp.NewClient(&mcp.Implementation{Name: "b", Version: "1"}, nil)
	sessB, err := clientB.Connect(ctx, &mcp.StreamableClientTransport{
		Endpoint:   ts.URL + "/mcp?scope=mobile",
		HTTPClient: &http.Client{Transport: rewrite{token: token}},
	}, nil)
	if err != nil {
		t.Fatal(err)
	}
	defer sessB.Close()

	if out, isErr := call(t, sessA, "open_device", map[string]any{"device": "vm1"}); isErr {
		t.Fatalf("A open_device: %s", out)
	}
	if out, isErr := call(t, sessB, "vm_barge_in_cancel", map[string]any{"target": "vm1"}); !isErr || !strings.Contains(out, "held by another agent session") {
		t.Fatalf("B vm_barge_in_cancel should fail with device_busy, got isErr=%v out=%s", isErr, out)
	}
	if out, isErr := call(t, sessB, "vm_execute_chunk", map[string]any{
		"target": "vm1",
		"steps":  []map[string]any{{"action": "wait", "duration_ms": 10}},
	}); !isErr || !strings.Contains(out, "held by another agent session") {
		t.Fatalf("B vm_execute_chunk should fail with device_busy, got isErr=%v out=%s", isErr, out)
	}

	// 3. Human takeover blocks even lease holder A on vm_execute_chunk.
	(&s.handoffs).start(Handoff{ProfileID: "device:vm1", ProfileName: "Lords1", Reason: "2FA"})
	if out, isErr := call(t, sessA, "vm_execute_chunk", map[string]any{
		"target": "vm1",
		"steps":  []map[string]any{{"action": "wait", "duration_ms": 10}},
	}); !isErr || !strings.Contains(out, "handed off to the user") {
		t.Fatalf("A vm_execute_chunk should fail during handoff, got isErr=%v out=%s", isErr, out)
	}
	s.ResolveHandoff("device:vm1", false, "done")

	// 4. Create session via vm_execute_chunk, then close_device must clean up hub VMSession.
	if out, isErr := call(t, sessA, "vm_execute_chunk", map[string]any{
		"target": "vm1",
		"steps":  []map[string]any{{"action": "wait", "duration_ms": 10}},
	}); isErr {
		t.Fatalf("A vm_execute_chunk after handoff: %s", out)
	}
	if _, ok := hub.GetSession("vm1"); !ok {
		t.Fatal("expected realtime session for vm1 to exist")
	}
	if out, isErr := call(t, sessA, "close_device", map[string]any{"device": "vm1"}); isErr {
		t.Fatalf("A close_device: %s", out)
	}
	if _, ok := hub.GetSession("vm1"); ok {
		t.Fatal("close_device leaked realtime VMSession for vm1")
	}
}

func TestBrowserChunkEnforcesOriginsHandoffAndRedactsLedger(t *testing.T) {
	_, s, srv := mcpSetup(t)
	hub, err := realtime.NewHub(t.TempDir())
	if err != nil {
		t.Fatal(err)
	}
	defer hub.Close()
	s.Realtime = hub

	ctx := context.Background()
	c := mcp.NewClient(&mcp.Implementation{Name: "test", Version: "1"}, nil)
	cs, err := c.Connect(ctx, &mcp.StreamableClientTransport{
		Endpoint:   srv.URL + "/mcp?origins=shop.example",
		HTTPClient: &http.Client{Transport: rewrite{token: token}},
	}, nil)
	if err != nil {
		t.Fatal(err)
	}
	defer cs.Close()

	if out, isErr := call(t, cs, "open_profile", map[string]any{"profile": "Kênh"}); isErr {
		t.Fatalf("open_profile: %s", out)
	}

	// 1. Navigate to disallowed origin inside browser_execute_chunk must abort with origin_blocked.
	raw, isErr := call(t, cs, "browser_execute_chunk", map[string]any{
		"profile":         "Kênh",
		"halt_on_captcha": false,
		"steps":           []map[string]any{{"action": "navigate", "url": "https://evil.com/steal"}},
	})
	if isErr {
		t.Fatalf("unexpected tool error: %s", raw)
	}
	var out browserChunkOut
	_ = json.Unmarshal([]byte(raw), &out)
	if !out.Aborted || !strings.Contains(out.AbortReason, "outside allowed origins") {
		t.Fatalf("expected origin_blocked abort, got %+v", out)
	}

	// 2. Redaction helper must scrub literal type text while keeping vault:* placeholders.
	redacted := redactBrowserSteps([]browserChunkStep{
		{Action: "type", Ref: "e1", Text: "SuperSecretPassword123!"},
		{Action: "type", Ref: "e2", Text: "vault:password"},
	})
	if redacted[0].Text != "[redacted]" || redacted[1].Text != "vault:password" {
		t.Fatalf("unexpected redaction result: %+v", redacted)
	}

	// 3. Human takeover blocks browser_hivemind_run too.
	(&s.handoffs).start(Handoff{ProfileID: "p1", ProfileName: "Kênh", Reason: "CAPTCHA"})
	defer s.ResolveHandoff("p1", false, "done")
	hraw, hisErr := call(t, cs, "browser_hivemind_run", map[string]any{
		"profiles": []string{"Kênh"},
		"steps":    []map[string]any{{"action": "sleep", "wait_ms": 10}},
	})
	if hisErr {
		t.Fatalf("unexpected tool error: %s", hraw)
	}
	if !strings.Contains(hraw, "human_takeover") {
		t.Fatalf("expected browser_hivemind_run to abort with human_takeover, got %s", hraw)
	}
}
