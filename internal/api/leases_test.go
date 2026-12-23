// SPDX-License-Identifier: AGPL-3.0-or-later

package api

import (
	"bytes"
	"context"
	"encoding/json"
	"net/http"
	"testing"
	"time"

	"github.com/D0bby999/anyprofile/internal/automation"
)

func TestHTTPSessionLease(t *testing.T) {
	_, s, srv := mcpSetup(t)
	if err := s.backend.Start(context.Background(), "p1", false); err != nil {
		t.Fatal(err)
	}
	client := &http.Client{Transport: rewrite{token: token}}
	do := func(method, path string, body any, out any) int {
		var rd *bytes.Reader
		if body != nil {
			b, _ := json.Marshal(body)
			rd = bytes.NewReader(b)
		} else {
			rd = bytes.NewReader(nil)
		}
		req, _ := http.NewRequest(method, srv.URL+path, rd)
		if body != nil {
			req.Header.Set("Content-Type", "application/json")
		}
		res, err := client.Do(req)
		if err != nil {
			t.Fatal(err)
		}
		defer res.Body.Close()
		if out != nil {
			_ = json.NewDecoder(res.Body).Decode(out)
		}
		return res.StatusCode
	}

	var one, two struct {
		ID  string `json:"id"`
		Tab string `json:"tab"`
	}
	if code := do("POST", "/v1/sessions", map[string]any{"profile": "Kênh"}, &one); code != 201 || one.ID == "" || one.Tab == "" {
		t.Fatalf("create one = %d %+v", code, one)
	}
	// Second HTTP session on the same profile gets its own isolated tab instead of profile_busy.
	if code := do("POST", "/v1/sessions", map[string]any{"profile": "Kênh"}, &two); code != 201 || two.ID == "" || two.Tab == "" || two.Tab == one.Tab {
		t.Fatalf("create two = %d %+v (one=%+v)", code, two, one)
	}
	// Session two cannot touch session one's tab.
	if code := do("POST", "/v1/act", map[string]any{"profile": "Kênh", "session": two.ID, "tab": one.Tab, "action": "find", "target": map[string]any{"text": "Go"}}, nil); code != 409 {
		t.Fatalf("foreign tab act = %d, want 409", code)
	}
	// Each session can act on its own tab.
	if code := do("POST", "/v1/act", map[string]any{"profile": "Kênh", "session": one.ID, "action": "find", "target": map[string]any{"text": "Go"}}, nil); code != 200 {
		t.Fatalf("session one act = %d, want 200", code)
	}
	if code := do("POST", "/v1/act", map[string]any{"profile": "Kênh", "session": two.ID, "action": "find", "target": map[string]any{"text": "Go"}}, nil); code != 200 {
		t.Fatalf("session two act = %d, want 200", code)
	}
	if code := do("POST", "/v1/sessions/"+one.ID+"/heartbeat", nil, nil); code != 200 {
		t.Fatalf("heartbeat = %d", code)
	}
	if code := do("POST", "/v1/act", map[string]any{"profile": "p2", "session": one.ID, "action": "find", "target": map[string]any{"text": "Go"}}, nil); code != 400 {
		t.Fatalf("session on another profile = %d, want 400", code)
	}
	if code := do("DELETE", "/v1/sessions/"+one.ID, nil, nil); code != 200 {
		t.Fatalf("release one = %d", code)
	}
	// After releasing session one, its tab is free for another caller.
	if code := do("POST", "/v1/act", map[string]any{"profile": "Kênh", "tab": one.Tab, "action": "find", "target": map[string]any{"text": "Go"}}, nil); code != 200 {
		t.Fatalf("act on released tab = %d, want 200", code)
	}
	if code := do("DELETE", "/v1/sessions/"+two.ID, nil, nil); code != 200 {
		t.Fatalf("release two = %d", code)
	}

	var short struct {
		ID string `json:"id"`
	}
	if code := do("POST", "/v1/sessions", map[string]any{"profile": "Kênh", "ttlSeconds": 1}, &short); code != 201 {
		t.Fatalf("short create = %d", code)
	}
	time.Sleep(1100 * time.Millisecond)
	if code := do("POST", "/v1/sessions/"+short.ID+"/heartbeat", nil, nil); code != 404 {
		t.Fatalf("expired session heartbeat = %d, want 404", code)
	}

	// Device leases remain exclusive.
	if _, err := (&s.leases).acquire("device:d1", time.Minute); err != nil {
		t.Fatalf("acquire device: %v", err)
	}
	if _, err := (&s.leases).acquire("device:d1", time.Minute); err == nil {
		t.Fatal("second device acquire should fail")
	}

	var recording struct {
		ID string `json:"id"`
	}
	if code := do("POST", "/v1/sessions", map[string]any{"profile": "p3", "record": true}, &recording); code != 201 || recording.ID == "" {
		t.Fatalf("record session = %d %+v", code, recording)
	}
	s.leases.recordStep(recording.ID, actRequest{Action: "click", Target: &automation.Target{Text: "Lưu"}})
	s.leases.recordStep(recording.ID, actRequest{Action: "find", Target: &automation.Target{Text: "Lưu"}})
	s.leases.recordStep(recording.ID, actRequest{Action: "type", Text: "hunter2", Secret: true})
	var flow struct {
		Profile string       `json:"profile"`
		Steps   []actRequest `json:"steps"`
	}
	if code := do("GET", "/v1/sessions/"+recording.ID+"/record", nil, &flow); code != 200 {
		t.Fatalf("record = %d", code)
	}
	if flow.Profile != "p3" || len(flow.Steps) != 2 || flow.Steps[0].Action != "click" || flow.Steps[1].Text != "{{SECRET}}" {
		t.Fatalf("flow = %+v", flow)
	}
}
