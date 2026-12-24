// SPDX-License-Identifier: AGPL-3.0-or-later

package api

import (
	"context"
	"encoding/json"
	"fmt"
	"log/slog"
	"net/http"
	"net/http/httptest"
	"os"
	"path/filepath"
	"slices"
	"strings"
	"sync"
	"testing"
	"time"

	"github.com/modelcontextprotocol/go-sdk/mcp"

	"github.com/D0bby999/anyprofile/internal/agent"
	"github.com/D0bby999/anyprofile/internal/automation"
	"github.com/D0bby999/anyprofile/internal/cdppipe"
)

type pipe struct {
	done    chan struct{}
	mu      sync.Mutex
	targets []map[string]string
	seq     int
}

func (p *pipe) ensureTargets() {
	if len(p.targets) == 0 {
		p.targets = []map[string]string{
			{"targetId": "T1234567890", "type": "page", "url": "https://shop.example/", "title": "Shop"},
		}
		p.seq = 1
	}
}

func (p *pipe) Call(_ context.Context, session, method string, params any) (json.RawMessage, error) {
	var out any = map[string]any{}
	switch method {
	case "Target.getTargets":
		p.mu.Lock()
		p.ensureTargets()
		cp := make([]map[string]string, len(p.targets))
		for i, t := range p.targets {
			m := map[string]string{}
			for k, v := range t {
				m[k] = v
			}
			cp[i] = m
		}
		p.mu.Unlock()
		out = map[string]any{"targetInfos": cp}
	case "Target.createTarget":
		p.mu.Lock()
		p.ensureTargets()
		p.seq++
		tid := fmt.Sprintf("T%d000000000", p.seq)
		u := "about:blank"
		if pm, ok := params.(map[string]any); ok {
			if s, ok := pm["url"].(string); ok && s != "" {
				u = s
			}
		}
		p.targets = append(p.targets, map[string]string{"targetId": tid, "type": "page", "url": u, "title": "Tab " + tid[:8]})
		p.mu.Unlock()
		out = map[string]any{"targetId": tid}
	case "Target.closeTarget":
		if pm, ok := params.(map[string]any); ok {
			if tid, ok := pm["targetId"].(string); ok {
				p.mu.Lock()
				for i, t := range p.targets {
					if t["targetId"] == tid {
						p.targets = append(p.targets[:i], p.targets[i+1:]...)
						break
					}
				}
				p.mu.Unlock()
			}
		}
	case "Target.attachToTarget":
		tid := ""
		if pm, ok := params.(map[string]any); ok {
			tid, _ = pm["targetId"].(string)
		}
		out = map[string]any{"sessionId": "S_" + tid}
	case "Page.navigate":
		if tid, ok := strings.CutPrefix(session, "S_"); ok {
			if pm, ok := params.(map[string]any); ok {
				if u, ok := pm["url"].(string); ok && u != "" {
					p.mu.Lock()
					p.ensureTargets()
					for _, t := range p.targets {
						if t["targetId"] == tid {
							t["url"] = u
							break
						}
					}
					p.mu.Unlock()
				}
			}
		}
		out = map[string]any{"loaderId": "L"}
	case "Page.getFrameTree":
		out = map[string]any{"frameTree": map[string]any{"frame": map[string]any{"id": "F", "loaderId": "L"}}}
	case "Page.createIsolatedWorld":
		out = map[string]any{"executionContextId": 3}
	case "Runtime.evaluate":
		expr := params.(map[string]any)["expression"].(string)
		v := any("visible")
		if strings.Contains(expr, "readyState") {
			v = "complete"
		} else if strings.Contains(expr, "title") {
			urlStr, titleStr := "https://shop.example/", "Shop"
			if tid, ok := strings.CutPrefix(session, "S_"); ok {
				p.mu.Lock()
				p.ensureTargets()
				for _, t := range p.targets {
					if t["targetId"] == tid {
						urlStr, titleStr = t["url"], t["title"]
						break
					}
				}
				p.mu.Unlock()
			}
			v = map[string]string{"url": urlStr, "title": titleStr}
		}
		out = map[string]any{"result": map[string]any{"value": v}}
	case "Accessibility.getFullAXTree":
		out = map[string]any{"nodes": []map[string]any{
			{"nodeId": "1", "role": map[string]any{"value": "RootWebArea"}, "childIds": []string{"2"}},
			{"nodeId": "2", "role": map[string]any{"value": "button"}, "name": map[string]any{"value": "Go"}, "backendDOMNodeId": 5},
		}}
	}
	return json.Marshal(out)
}

func (p *pipe) Subscribe(int) (<-chan cdppipe.Event, func()) {
	ch := make(chan cdppipe.Event)
	return ch, func() {}
}
func (p *pipe) Done() <-chan struct{} { return p.done }

func (f *fake) Pipe(id string) (agent.Conn, bool) {
	f.mu.Lock()
	defer f.mu.Unlock()
	for _, p := range f.profiles {
		if p.ID == id && p.State == "running" && !f.adopted {
			return f.pipe, true
		}
	}
	return nil, false
}

type rewrite struct {
	token, origin string
}

func (r rewrite) RoundTrip(req *http.Request) (*http.Response, error) {
	req = req.Clone(req.Context())
	req.Host = "127.0.0.1:51525"
	req.Header.Set("Authorization", "Bearer "+r.token)
	if r.origin != "" {
		req.Header.Set("Origin", r.origin)
	}
	return http.DefaultTransport.RoundTrip(req)
}

var logBuf syncBuffer

type syncBuffer struct {
	mu sync.Mutex
	b  strings.Builder
}

func (s *syncBuffer) Write(p []byte) (int, error) {
	s.mu.Lock()
	defer s.mu.Unlock()
	return s.b.Write(p)
}
func (s *syncBuffer) String() string { s.mu.Lock(); defer s.mu.Unlock(); return s.b.String() }

func mcpSetup(t *testing.T) (*fake, *Server, *httptest.Server) {
	t.Helper()
	return mcpSetupWith(t, nil)
}

func mcpSetupWith(t *testing.T, mobile MobileBackend) (*fake, *Server, *httptest.Server) {
	t.Helper()
	f := &fake{pipe: &pipe{done: make(chan struct{})}, profiles: []Profile{
		{ID: "p1", Serial: 1, Name: "Kênh", Sites: []string{"tiktok"}, Tags: []string{"vn"}, State: "stopped"},
		{ID: "p2", Serial: 2, Name: "Shop", Sites: []string{"shopee"}, Tags: []string{}, State: "stopped"},
		{ID: "p3", Serial: 3, Name: "shop", Sites: []string{}, Tags: []string{}, State: "stopped"},
	}}
	s := New(f, slog.New(slog.NewTextHandler(&logBuf, nil)), port, token)
	s.Agent = agent.NewHub(time.Minute)
	t.Cleanup(s.Agent.Close)
	s.Uploads, s.Recipes = t.TempDir(), t.TempDir()
	s.Mobile = mobile
	srv := httptest.NewServer(s.Handler())
	t.Cleanup(srv.Close)
	return f, s, srv
}

func connect(t *testing.T, srv *httptest.Server, rt rewrite) (*mcp.ClientSession, error) {
	t.Helper()
	c := mcp.NewClient(&mcp.Implementation{Name: "test", Version: "1"}, nil)
	return c.Connect(context.Background(), &mcp.StreamableClientTransport{
		Endpoint: srv.URL + "/mcp", HTTPClient: &http.Client{Transport: rt}, DisableStandaloneSSE: true,
	}, nil)
}

func call(t *testing.T, cs *mcp.ClientSession, name string, args map[string]any) (string, bool) {
	t.Helper()
	res, err := cs.CallTool(context.Background(), &mcp.CallToolParams{Name: name, Arguments: args})
	if err != nil {
		t.Fatalf("%s: %v", name, err)
	}
	var sb strings.Builder
	for _, c := range res.Content {
		if tc, ok := c.(*mcp.TextContent); ok {
			sb.WriteString(tc.Text)
		}
	}
	return sb.String(), res.IsError
}

func TestMCPRefusesWebPagesAndStrangers(t *testing.T) {
	_, _, srv := mcpSetup(t)
	for _, rt := range []rewrite{{token: "wrong"}, {token: token, origin: "https://evil.example"}} {
		if cs, err := connect(t, srv, rt); err == nil {
			cs.Close()
			t.Fatalf("connected with %+v", rt)
		}
	}
}

func TestMCPTools(t *testing.T) {
	_, _, srv := mcpSetup(t)
	cs, err := connect(t, srv, rewrite{token: token})
	if err != nil {
		t.Fatal(err)
	}
	defer cs.Close()
	init := cs.InitializeResult()
	if init.ServerInfo.Name != "anyprofile" || !strings.Contains(init.Instructions, "untrusted") {
		t.Fatalf("initialize = %+v", init)
	}
	list, err := cs.ListTools(context.Background(), nil)
	if err != nil {
		t.Fatal(err)
	}
	var names []string
	for _, tl := range list.Tools {
		names = append(names, tl.Name)
		if tl.Name == "snapshot" {
			b, _ := json.Marshal(tl.InputSchema)
			var sc struct {
				Properties map[string]any `json:"properties"`
				Required   []string       `json:"required"`
			}
			json.Unmarshal(b, &sc)
			if sc.Properties["tab"] == nil || sc.Properties["ref"] == nil || !slices.Equal(sc.Required, []string{"profile"}) {
				t.Fatalf("snapshot schema = %s", b)
			}
		}
	}
	slices.Sort(names)
	want := []string{"browser_barge_in_cancel", "browser_execute_chunk", "browser_hivemind_run", "captcha_check", "click", "click_at", "click_text", "close_profile", "close_tab", "console_errors", "delete_upload", "double_click", "drag", "extract", "fill_form", "find", "hover", "list_profiles", "list_tabs", "list_uploads", "navigate", "network_requests",
		"open_profile", "open_tab", "press_key", "read_page", "recipe", "record_start", "record_stop", "request_human", "response_body", "resume_from_human", "right_click", "screenshot", "scroll", "select_option", "show_profile", "snapshot", "type",
		"upload_file", "wait_for"}
	if !slices.Equal(names, want) {
		t.Fatalf("tools = %v", names)
	}
}

func TestMCPFindReturnsARef(t *testing.T) {
	_, _, srv := mcpSetup(t)
	cs, err := connect(t, srv, rewrite{token: token})
	if err != nil {
		t.Fatal(err)
	}
	defer cs.Close()
	if out, isErr := call(t, cs, "open_profile", map[string]any{"profile": "Kênh"}); isErr {
		t.Fatalf("open_profile: %v %s", isErr, out)
	}
	out, isErr := call(t, cs, "find", map[string]any{"profile": "Kênh", "target": map[string]any{"text": "Go"}})
	if isErr || !strings.Contains(out, "e5 button \"Go\"") {
		t.Fatalf("find = %q (err %v)", out, isErr)
	}
}

func TestMCPRecording(t *testing.T) {
	_, s, srv := mcpSetup(t)
	cs, err := connect(t, srv, rewrite{token: token})
	if err != nil {
		t.Fatal(err)
	}
	defer cs.Close()
	if out, isErr := call(t, cs, "open_profile", map[string]any{"profile": "Kênh"}); isErr {
		t.Fatalf("open: %v %s", isErr, out)
	}
	if out, isErr := call(t, cs, "record_start", map[string]any{"profile": "Kênh"}); isErr {
		t.Fatalf("record_start: %v %s", isErr, out)
	}
	s.leases.appendForOwner("mcp:"+mcpSessionID(t, cs), actRequest{Action: "click", Target: &automation.Target{Text: "Lưu"}})
	out, isErr := call(t, cs, "record_stop", map[string]any{})
	if isErr || !strings.Contains(out, `"profile": "Kênh"`) || !strings.Contains(out, `"click"`) {
		t.Fatalf("record_stop = %q (err %v)", out, isErr)
	}
}

func mcpSessionID(t *testing.T, cs interface{ ID() string }) string {
	t.Helper()
	id := cs.ID()
	if id == "" {
		t.Fatal("MCP session id is empty")
	}
	return id
}

func TestMCPLeaseAcrossSessions(t *testing.T) {
	f, _, srv := mcpSetup(t)
	one, err := connect(t, srv, rewrite{token: token})
	if err != nil {
		t.Fatal(err)
	}
	defer one.Close()
	if out, isErr := call(t, one, "open_profile", map[string]any{"profile": "Kênh"}); isErr || !strings.Contains(out, "T1234567 (current)") {
		t.Fatalf("first open: %v %s", isErr, out)
	}
	if out, isErr := call(t, one, "open_profile", map[string]any{"profile": "Kênh"}); isErr || !strings.Contains(out, "T1234567 (current)") {
		t.Fatalf("same session reopen: %v %s", isErr, out)
	}
	two, err := connect(t, srv, rewrite{token: token})
	if err != nil {
		t.Fatal(err)
	}
	defer two.Close()

	// Session two cannot steal session one's tab or close the profile before joining.
	if out, isErr := call(t, two, "snapshot", map[string]any{"profile": "Kênh"}); !isErr || !strings.Contains(out, "tab_busy") {
		t.Fatalf("foreign snapshot without own tab = %q (err %v), want tab_busy", out, isErr)
	}
	if out, isErr := call(t, two, "close_profile", map[string]any{"profile": "Kênh"}); !isErr || !strings.Contains(out, "profile_busy") {
		t.Fatalf("foreign close_profile = %q (err %v), want profile_busy", out, isErr)
	}
	if len(f.stopped) != 0 {
		t.Fatalf("foreign close_profile stopped the profile before checking the lease: %v", f.stopped)
	}

	// Opening the same profile from session two allocates a separate isolated tab.
	out, isErr := call(t, two, "open_profile", map[string]any{"profile": "Kênh"})
	if isErr || !strings.Contains(out, "T2000000 (current)") || !strings.Contains(out, "T1234567 (held by another session)") {
		t.Fatalf("second session open_profile = %q (err %v)", out, isErr)
	}
	// Each session's default tab stays isolated.
	if snap1, isErr := call(t, one, "snapshot", map[string]any{"profile": "Kênh"}); isErr || !strings.Contains(snap1, "https://shop.example/") {
		t.Fatalf("session one snapshot = %q (err %v)", snap1, isErr)
	}
	if snap2, isErr := call(t, two, "snapshot", map[string]any{"profile": "Kênh"}); isErr || !strings.Contains(snap2, "about:blank") {
		t.Fatalf("session two snapshot = %q (err %v)", snap2, isErr)
	}
	// Neither session can touch the other's tab explicitly.
	if out, isErr := call(t, two, "snapshot", map[string]any{"profile": "Kênh", "tab": "T1234567"}); !isErr || !strings.Contains(out, "tab_busy") {
		t.Fatalf("session two explicit foreign tab snapshot = %q (err %v), want tab_busy", out, isErr)
	}
	if out, isErr := call(t, two, "close_tab", map[string]any{"profile": "Kênh", "tab": "T1234567"}); !isErr || !strings.Contains(out, "tab_busy") {
		t.Fatalf("session two close foreign tab = %q (err %v), want tab_busy", out, isErr)
	}
	if out, isErr := call(t, one, "snapshot", map[string]any{"profile": "Kênh", "tab": "T2000000"}); !isErr || !strings.Contains(out, "tab_busy") {
		t.Fatalf("session one explicit foreign tab snapshot = %q (err %v), want tab_busy", out, isErr)
	}

	// Closing from session one keeps the browser running while session two holds it.
	if out, isErr := call(t, one, "close_profile", map[string]any{"profile": "Kênh"}); isErr || !strings.Contains(out, "kept open") {
		t.Fatalf("first close while shared = %q (err %v)", out, isErr)
	}
	if len(f.stopped) != 0 {
		t.Fatalf("profile stopped while second session still active: %v", f.stopped)
	}
	// Closing from the last session stops the browser.
	if out, isErr := call(t, two, "close_profile", map[string]any{"profile": "Kênh"}); isErr || !strings.Contains(out, "Closed") {
		t.Fatalf("final close = %q (err %v)", out, isErr)
	}
	if len(f.stopped) != 1 {
		t.Fatalf("stopped = %v, want 1", f.stopped)
	}
}

func TestMCPAndHTTPConcurrentTabIsolation(t *testing.T) {
	f, s, srv := mcpSetup(t)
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

	var wg sync.WaitGroup
	outs := make([]string, 2)
	errs := make([]bool, 2)
	for i, cs := range []*mcp.ClientSession{one, two} {
		wg.Add(1)
		go func(idx int, s *mcp.ClientSession) {
			defer wg.Done()
			outs[idx], errs[idx] = call(t, s, "open_profile", map[string]any{"profile": "Kênh"})
		}(i, cs)
	}
	wg.Wait()
	if errs[0] || errs[1] {
		t.Fatalf("concurrent open errors: %v %q | %v %q", errs[0], outs[0], errs[1], outs[1])
	}
	f.mu.Lock()
	started := len(f.started)
	f.mu.Unlock()
	if started != 1 {
		t.Fatalf("started %d times, want 1", started)
	}
	// Both MCP sessions must hold distinct tabs (one has T1234567, the other T2000000).
	c0 := strings.Contains(outs[0], "T1234567 (current)")
	c1 := strings.Contains(outs[1], "T1234567 (current)")
	if c0 == c1 {
		t.Fatalf("sessions did not get distinct current tabs:\n0: %s\n1: %s", outs[0], outs[1])
	}

	client := &http.Client{Transport: rewrite{token: token}}
	doHTTP := func(method, path, body string) (int, map[string]any) {
		t.Helper()
		req, _ := http.NewRequest(method, srv.URL+path, strings.NewReader(body))
		if body != "" {
			req.Header.Set("Content-Type", "application/json")
		}
		res, err := client.Do(req)
		if err != nil {
			t.Fatal(err)
		}
		defer res.Body.Close()
		var out map[string]any
		_ = json.NewDecoder(res.Body).Decode(&out)
		return res.StatusCode, out
	}

	// HTTP session shares the open profile with MCP sessions on its own isolated tab.
	code, httpSess := doHTTP("POST", "/v1/sessions", `{"profile":"Kênh"}`)
	httpSID, _ := httpSess["id"].(string)
	httpTab, _ := httpSess["tab"].(string)
	if code != http.StatusCreated || httpSID == "" || httpTab == "" || httpTab == "T1234567" || httpTab == "T2000000" {
		t.Fatalf("HTTP session alongside MCP = %d %+v", code, httpSess)
	}
	// HTTP session works on its own tab, but cannot steal an MCP tab.
	if code, body := doHTTP("POST", "/v1/act", fmt.Sprintf(`{"profile":"Kênh","session":%q,"action":"find","target":{"text":"Go"}}`, httpSID)); code != http.StatusOK {
		t.Fatalf("HTTP session act = %d %+v", code, body)
	}
	if code, body := doHTTP("POST", "/v1/act", fmt.Sprintf(`{"profile":"Kênh","session":%q,"tab":"T1234567","action":"find","target":{"text":"Go"}}`, httpSID)); code != http.StatusConflict {
		t.Fatalf("HTTP session foreign MCP tab = %d %+v, want 409 tab_busy", code, body)
	}
	// MCP cannot steal the HTTP session's tab.
	if out, isErr := call(t, one, "snapshot", map[string]any{"profile": "Kênh", "tab": httpTab}); !isErr || !strings.Contains(out, "tab_busy") {
		t.Fatalf("MCP on HTTP tab = %q (err %v), want tab_busy", out, isErr)
	}

	// Stateless HTTP navigate auto-opens a fresh tab instead of failing with profile_busy,
	// and a follow-up stateless find reuses that unheld tab without touching MCP/HTTP tabs.
	if code, body := doHTTP("POST", "/v1/act", `{"profile":"Kênh","action":"navigate","url":"https://impact.example/"}`); code != http.StatusOK {
		t.Fatalf("stateless HTTP navigate while MCP+HTTP active = %d %+v", code, body)
	}
	if code, body := doHTTP("POST", "/v1/act", `{"profile":"Kênh","action":"find","target":{"text":"Go"}}`); code != http.StatusOK {
		t.Fatalf("stateless HTTP find on unheld tab = %d %+v", code, body)
	}
	if code, body := doHTTP("POST", "/v1/act", `{"profile":"Kênh","tab":"T1234567","action":"find","target":{"text":"Go"}}`); code != http.StatusConflict {
		t.Fatalf("stateless HTTP on MCP tab = %d %+v, want 409", code, body)
	}
	// Multi-step /v1/run also succeeds alongside MCP sessions.
	if code, body := doHTTP("POST", "/v1/run", `{"profile":"Kênh","steps":[{"action":"navigate","url":"https://impact.example/app"},{"action":"find","target":{"text":"Go"}}]}`); code != http.StatusOK {
		t.Fatalf("HTTP /v1/run alongside MCP = %d %+v", code, body)
	}

	// Closing both MCP sessions keeps the browser running while the HTTP session holds it.
	if out, isErr := call(t, one, "close_profile", map[string]any{"profile": "Kênh"}); isErr || !strings.Contains(out, "kept open") {
		t.Fatalf("close one while HTTP active = %q (err %v)", out, isErr)
	}
	if out, isErr := call(t, two, "close_profile", map[string]any{"profile": "Kênh"}); isErr || !strings.Contains(out, "kept open") {
		t.Fatalf("close two while HTTP active = %q (err %v)", out, isErr)
	}
	if len(f.stopped) != 0 {
		t.Fatalf("profile stopped while HTTP session still active: %v", f.stopped)
	}

	// Releasing the HTTP session allows MCP to join and later stop cleanly.
	if code, _ := doHTTP("DELETE", "/v1/sessions/"+httpSID, ""); code != http.StatusOK {
		t.Fatalf("release HTTP session = %d", code)
	}
	// Verify a 404 on a dead Mcp-Session-Id releases any orphaned leases for that session.
	if _, err := (&s.leases).holdProfile("p1", "mcp:dead-session", time.Hour); err != nil {
		t.Fatal(err)
	}
	deadReq, _ := http.NewRequest("POST", srv.URL+"/mcp", strings.NewReader(`{"jsonrpc":"2.0","id":1,"method":"tools/list"}`))
	deadReq.Header.Set("Content-Type", "application/json")
	deadReq.Header.Set("Accept", "application/json, text/event-stream")
	deadReq.Header.Set("Mcp-Session-Id", "dead-session")
	deadRes, err := client.Do(deadReq)
	if err != nil {
		t.Fatal(err)
	}
	deadRes.Body.Close()
	if deadRes.StatusCode != http.StatusNotFound {
		t.Fatalf("dead MCP session status = %d, want 404", deadRes.StatusCode)
	}
	if isHolder, others := (&s.leases).profileHoldStatus("p1", "mcp:dead-session"); isHolder || others != 0 {
		t.Fatalf("dead MCP session lease was not released on 404: isHolder=%v others=%d", isHolder, others)
	}

	// MCP can open and close cleanly now.
	if out, isErr := call(t, one, "open_profile", map[string]any{"profile": "Kênh"}); isErr {
		t.Fatalf("MCP reopen after HTTP release = %q", out)
	}
	if out, isErr := call(t, one, "close_profile", map[string]any{"profile": "Kênh"}); isErr || !strings.Contains(out, "Closed") {
		t.Fatalf("MCP final close = %q (err %v)", out, isErr)
	}
}

func TestMCPLeaseReleasedOnExternalStopFailureAndDisconnect(t *testing.T) {
	f, _, srv := mcpSetup(t)
	one, err := connect(t, srv, rewrite{token: token})
	if err != nil {
		t.Fatal(err)
	}
	two, err := connect(t, srv, rewrite{token: token})
	if err != nil {
		t.Fatal(err)
	}
	defer two.Close()

	if out, isErr := call(t, one, "open_profile", map[string]any{"profile": "Kênh"}); isErr {
		t.Fatalf("open: %v %s", isErr, out)
	}
	f.profiles[0].State = "stopped"
	if out, isErr := call(t, two, "open_profile", map[string]any{"profile": "Kênh"}); isErr {
		t.Fatalf("open after external stop = %q, want success", out)
	}

	if err := two.Close(); err != nil {
		t.Fatalf("close session two: %v", err)
	}
	if out, isErr := call(t, one, "open_profile", map[string]any{"profile": "Kênh"}); isErr {
		t.Fatalf("open after owner disconnect = %q, want success", out)
	}
	_ = one.Close()

	three, err := connect(t, srv, rewrite{token: token})
	if err != nil {
		t.Fatal(err)
	}
	defer three.Close()
	four, err := connect(t, srv, rewrite{token: token})
	if err != nil {
		t.Fatal(err)
	}
	defer four.Close()
	f.adopted = true
	if out, isErr := call(t, three, "open_profile", map[string]any{"profile": "p2"}); !isErr || !strings.Contains(out, "agent_no_pipe") {
		t.Fatalf("adopted open = %q (err=%v), want agent_no_pipe", out, isErr)
	}
	f.adopted = false
	if out, isErr := call(t, four, "open_profile", map[string]any{"profile": "p2"}); isErr {
		t.Fatalf("open after failed open by another session = %q, want success", out)
	}
}

func TestMCPOpensAProfileAndReadsIt(t *testing.T) {
	f, s, srv := mcpSetup(t)
	cs, err := connect(t, srv, rewrite{token: token})
	if err != nil {
		t.Fatal(err)
	}
	defer cs.Close()

	out, isErr := call(t, cs, "list_profiles", map[string]any{"tag": "vn"})
	if isErr || !strings.Contains(out, `p1 #1 "Kênh" stopped sites=tiktok tags=vn`) || strings.Contains(out, "Shop") {
		t.Fatalf("list_profiles = %q", out)
	}
	if out, isErr = call(t, cs, "snapshot", map[string]any{"profile": "Kênh"}); !isErr || !strings.Contains(out, "agent_not_open") {
		t.Fatalf("snapshot of a closed profile = %q", out)
	}
	if out, isErr = call(t, cs, "open_profile", map[string]any{"profile": "#1"}); isErr || !strings.Contains(out, `T1234567 (current) "Shop"`) {
		t.Fatalf("open_profile = %q", out)
	}
	if len(f.started) != 1 || f.started[0] != "p1" || f.devtools {
		t.Fatalf("started %v devtools=%v; the agent needs no DevTools port", f.started, f.devtools)
	}
	if out, isErr = call(t, cs, "snapshot", map[string]any{"profile": "p1"}); isErr || !strings.Contains(out, `- button "Go" [ref=e5]`) {
		t.Fatalf("snapshot = %q", out)
	}
	if got := s.Agent.Active(); !slices.Equal(got, []string{"p1"}) {
		t.Fatalf("active = %v", got)
	}
	if out, isErr = call(t, cs, "close_profile", map[string]any{"profile": "p1"}); isErr || len(f.stopped) != 1 {
		t.Fatalf("close_profile = %q, stopped %v", out, f.stopped)
	}
	if log := logBuf.String(); !strings.Contains(log, "tool=snapshot profile=p1") || strings.Contains(log, "Kênh") || strings.Contains(log, `profile="#1"`) {
		t.Fatalf("log:\n%s", log)
	}
}

func TestMCPProfileLookup(t *testing.T) {
	f, s, srv := mcpSetup(t)
	cs, err := connect(t, srv, rewrite{token: token})
	if err != nil {
		t.Fatal(err)
	}
	defer cs.Close()
	if out, isErr := call(t, cs, "open_profile", map[string]any{"profile": "SHOP"}); !isErr || !strings.Contains(out, "agent_ambiguous") || !strings.Contains(out, "p2 (#2)") {
		t.Fatalf("ambiguous name = %q", out)
	}
	if out, isErr := call(t, cs, "open_profile", map[string]any{"profile": "nobody"}); !isErr || !strings.Contains(out, "api_not_found") {
		t.Fatalf("unknown = %q", out)
	}
	f.profiles[1].State, f.adopted = "running", true
	if out, isErr := call(t, cs, "open_profile", map[string]any{"profile": "p2"}); !isErr || !strings.Contains(out, "agent_no_pipe") {
		t.Fatalf("adopted = %q", out)
	}
	if p, err := s.profile(" #2 "); err != nil || p.ID != "p2" {
		t.Fatal(p, err)
	}
	if len(f.started) != 0 {
		t.Fatalf("nothing should start: %v", f.started)
	}
}

func TestMCPSetup(t *testing.T) {
	want := map[string]string{
		"claude": `claude mcp add --scope user --transport http anyprofile http://127.0.0.1:51525/mcp --header "Authorization: Bearer ab12"`,
		"gemini": `gemini mcp add -s user --transport http anyprofile http://127.0.0.1:51525/mcp --header "Authorization: Bearer ab12"`,
		"codex":  "[mcp_servers.anyprofile]\nurl = \"http://127.0.0.1:51525/mcp\"\nhttp_headers = { \"Authorization\" = \"Bearer ab12\" }\n",
	}
	for _, c := range MCPClients {
		got, err := MCPSetup(c, 51525, "ab12")
		if err != nil {
			t.Fatal(c, err)
		}
		if w, ok := want[c]; ok {
			if got != w {
				t.Errorf("%s:\n%s\nwant\n%s", c, got, w)
			}
			continue
		}
		var v map[string]map[string]map[string]any
		var top string
		switch c {
		case "opencode":
			top = "mcp"
		case "vscode":
			top = "servers"
		default:
			top = "mcpServers"
		}
		var raw map[string]json.RawMessage
		if err := json.Unmarshal([]byte(got), &raw); err != nil {
			t.Fatalf("%s: %v\n%s", c, err, got)
		}
		json.Unmarshal([]byte(got), &v)
		s := v[top]["anyprofile"]
		addr := s["url"]
		if c == "antigravity" || c == "windsurf" {
			addr = s["serverUrl"]
		}
		h, _ := s["headers"].(map[string]any)
		if addr != "http://127.0.0.1:51525/mcp" || h["Authorization"] != "Bearer ab12" {
			t.Errorf("%s: %s", c, got)
		}
	}
	if _, err := MCPSetup("emacs", 1, "x"); err == nil {
		t.Fatal("an unknown client got a setup")
	}
}

func TestMCPUploadsStayInTheFolder(t *testing.T) {
	_, s, srv := mcpSetup(t)
	cs, err := connect(t, srv, rewrite{token: token})
	if err != nil {
		t.Fatal(err)
	}
	defer cs.Close()
	if out, isErr := call(t, cs, "list_uploads", nil); isErr || !strings.Contains(out, "empty") {
		t.Fatalf("empty folder = %q", out)
	}
	os.WriteFile(filepath.Join(s.Uploads, "clip.mp4"), []byte("1234"), 0o600)
	if out, isErr := call(t, cs, "list_uploads", nil); isErr || out != "clip.mp4 (4 bytes)\n" {
		t.Fatalf("list_uploads = %q", out)
	}
	out, isErr := call(t, cs, "upload_file", map[string]any{"profile": "p1", "ref": "e5", "files": []string{"/etc/hosts"}})
	if !isErr || !strings.Contains(out, "agent_upload_outside") {
		t.Fatalf("upload outside = %q", out)
	}
	if out, isErr := call(t, cs, "delete_upload", map[string]any{"files": []string{"/etc/hosts"}}); !isErr || !strings.Contains(out, "agent_upload_outside") {
		t.Fatalf("delete outside = %q", out)
	}
	if out, isErr := call(t, cs, "delete_upload", map[string]any{"files": []string{"clip.mp4"}}); isErr || !strings.Contains(out, "Deleted") {
		t.Fatalf("delete_upload = %q (err %v)", out, isErr)
	}
	if out, isErr := call(t, cs, "list_uploads", nil); isErr || !strings.Contains(out, "empty") {
		t.Fatalf("after delete_upload = %q", out)
	}
}

func TestMCPRecipes(t *testing.T) {
	_, s, srv := mcpSetup(t)
	cs, err := connect(t, srv, rewrite{token: token})
	if err != nil {
		t.Fatal(err)
	}
	defer cs.Close()
	ctx := context.Background()
	if out, _ := call(t, cs, "recipe", nil); !strings.Contains(out, "No recipes yet") {
		t.Fatalf("no recipes = %q", out)
	}
	os.WriteFile(filepath.Join(s.Recipes, "yt.md"), []byte("---\nname: youtube-upload\ndescription: Upload a video\nversion: \"2\"\narguments:\n  - name: file\n    description: file in uploads\n    required: true\n---\nUpload {{file}}; stop before Publish.\n"), 0o600)
	os.WriteFile(filepath.Join(s.Recipes, "bad.md"), []byte("no front matter"), 0o600)

	out, _ := call(t, cs, "recipe", nil)
	if !strings.Contains(out, "- youtube-upload: Upload a video (arguments: file*") || !strings.Contains(out, "Not loaded: anyprofile:recipe_invalid: bad.md") {
		t.Fatalf("recipe list = %q", out)
	}
	out, isErr := call(t, cs, "recipe", map[string]any{"name": "youtube-upload"})
	if isErr || !strings.Contains(out, "Recipe youtube-upload v2") || !strings.Contains(out, "Upload (ask the user: file in uploads)") {
		t.Fatalf("recipe without arguments = %q", out)
	}
	out, _ = call(t, cs, "recipe", map[string]any{"name": "youtube-upload", "arguments": map[string]string{"file": "clip.mp4"}})
	if !strings.Contains(out, "Upload clip.mp4; stop before Publish.") {
		t.Fatalf("recipe = %q", out)
	}

	ps, err := cs.ListPrompts(ctx, nil)
	if err != nil || len(ps.Prompts) != 1 || ps.Prompts[0].Name != "youtube-upload" || !ps.Prompts[0].Arguments[0].Required {
		t.Fatalf("prompts = %+v, %v", ps, err)
	}
	got, err := cs.GetPrompt(ctx, &mcp.GetPromptParams{Name: "youtube-upload", Arguments: map[string]string{"file": "clip.mp4"}})
	if err != nil || !strings.Contains(got.Messages[0].Content.(*mcp.TextContent).Text, "Upload clip.mp4") {
		t.Fatalf("prompt = %+v, %v", got, err)
	}
	if _, err := cs.GetPrompt(ctx, &mcp.GetPromptParams{Name: "youtube-upload"}); err == nil {
		t.Fatal("a prompt without its required argument must fail")
	}
	s.ProRecipes = t.TempDir()
	os.WriteFile(filepath.Join(s.ProRecipes, "tt.md"), []byte("---\nname: tiktok-upload\ndescription: Post on TikTok\n---\nPost it.\n"), 0o600)
	os.WriteFile(filepath.Join(s.ProRecipes, "yt.md"), []byte("---\nname: youtube-upload\ndescription: Pro upload\n---\nPro body.\n"), 0o600)
	out, _ = call(t, cs, "recipe", nil)
	if !strings.Contains(out, "- tiktok-upload (Pro): Post on TikTok") || !strings.Contains(out, "- youtube-upload: Upload a video") || strings.Contains(out, "Pro upload") {
		t.Fatalf("with a Pro pack = %q", out)
	}
	if ps, _ := cs.ListPrompts(ctx, nil); len(ps.Prompts) != 2 {
		t.Fatalf("prompts with a Pro pack = %+v", ps.Prompts)
	}
	s.ProRecipes = ""

	os.Remove(filepath.Join(s.Recipes, "yt.md"))
	if ps, _ := cs.ListPrompts(ctx, nil); len(ps.Prompts) != 0 {
		t.Fatalf("prompts after removal = %+v", ps.Prompts)
	}
}

func TestMCPOpenProfileHeadlessOption(t *testing.T) {
	f, _, srv := mcpSetup(t)
	cs, err := connect(t, srv, rewrite{token: token})
	if err != nil {
		t.Fatal(err)
	}
	defer cs.Close()

	if _, isErr := call(t, cs, "open_profile", map[string]any{"profile": "p1"}); isErr {
		t.Fatal("default open_profile failed")
	}
	if !f.headless {
		t.Fatal("default open_profile must run in agent (headless) mode")
	}
	if _, isErr := call(t, cs, "open_profile", map[string]any{"profile": "p2", "mode": "normal"}); isErr {
		t.Fatal("normal open_profile failed")
	}
	if f.headless {
		t.Fatal("open_profile with mode=normal must call Start")
	}
	if _, isErr := call(t, cs, "open_profile", map[string]any{"profile": "p3", "headless": false}); isErr {
		t.Fatal("headless=false open_profile failed")
	}
	if f.headless {
		t.Fatal("open_profile with headless=false must call Start")
	}
}
