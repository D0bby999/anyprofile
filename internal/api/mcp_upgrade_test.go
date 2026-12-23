// SPDX-License-Identifier: AGPL-3.0-or-later

package api

import (
	"context"
	"net/http"
	"slices"
	"strings"
	"sync"
	"testing"
	"time"

	"github.com/modelcontextprotocol/go-sdk/mcp"
)

type fakeAPKWithAccounts struct {
	*fakeAPK
	accMu    sync.Mutex
	accounts []APKAccount
	ctls     map[string]*fakeControl
}

func (f *fakeAPKWithAccounts) APKAccounts(pkg string) ([]APKAccount, error) {
	f.accMu.Lock()
	defer f.accMu.Unlock()
	var out []APKAccount
	for _, a := range f.accounts {
		if pkg == "" || a.Package == pkg {
			out = append(out, a)
		}
	}
	return out, nil
}

func (f *fakeAPKWithAccounts) CreateAPKAccounts(_ context.Context, pkg, baseName string, count int, _ bool, _ string, _ bool) ([]APKAccount, error) {
	return nil, nil
}

func (f *fakeAPKWithAccounts) OpenAPKAccount(_ context.Context, id string, _ bool) error {
	f.accMu.Lock()
	defer f.accMu.Unlock()
	for i := range f.accounts {
		if f.accounts[i].ID == id {
			f.accounts[i].State = "running"
		}
	}
	return nil
}

func (f *fakeAPKWithAccounts) CloseAPKAccount(_ context.Context, id string) error {
	f.accMu.Lock()
	defer f.accMu.Unlock()
	for i := range f.accounts {
		if f.accounts[i].ID == id {
			f.accounts[i].State = "stopped"
		}
	}
	return nil
}

func (f *fakeAPKWithAccounts) APKAccountControl(id string) (DeviceControl, error) {
	f.accMu.Lock()
	defer f.accMu.Unlock()
	return f.ctls[id], nil
}

type swipeCaptureControl struct {
	*fakeControl
	swipes [][4]int
}

func (s *swipeCaptureControl) Swipe(_ context.Context, _ string, x1, y1, x2, y2 int) error {
	s.swipes = append(s.swipes, [4]int{x1, y1, x2, y2})
	return nil
}

func TestMCPToolTimeoutFor(t *testing.T) {
	if got := toolTimeoutFor("open_apk_account"); got != 300*time.Second {
		t.Fatalf("open_apk_account timeout = %v, want 300s", got)
	}
	if got := toolTimeoutFor("open_device"); got != 300*time.Second {
		t.Fatalf("open_device timeout = %v, want 300s", got)
	}
	if got := toolTimeoutFor("apk_tap"); got != toolTimeout {
		t.Fatalf("apk_tap timeout = %v, want %v", got, toolTimeout)
	}
}

func TestMCPBatch25AndSwipeCoords(t *testing.T) {
	c := &swipeCaptureControl{fakeControl: &fakeControl{}}
	steps := make([]deviceBatchStep, 25)
	for i := range steps {
		steps[i] = deviceBatchStep{Action: "swipe", X: 100, Y: 200, X2: 500, Y2: 600}
	}
	out, err := runDeviceBatch(context.Background(), c, steps)
	if err != nil {
		t.Fatalf("25-step batch failed: %v", err)
	}
	if !strings.Contains(out, "25 steps") || len(c.swipes) != 25 {
		t.Fatalf("unexpected batch result: out=%q swipes=%d", out, len(c.swipes))
	}
	if c.swipes[0] != [4]int{100, 200, 500, 600} {
		t.Fatalf("swipe coords not forwarded: got %v", c.swipes[0])
	}
	tooMany := append(steps, deviceBatchStep{Action: "tap", X: 1, Y: 1})
	if _, err := runDeviceBatch(context.Background(), c, tooMany); err == nil {
		t.Fatal("expected 26-step batch to fail")
	}
}

func TestMCPAPKAccountConcurrentLeasesAndWhoIsolation(t *testing.T) {
	c1 := &fakeControl{}
	c2 := &fakeControl{}
	fa := &fakeAPKWithAccounts{
		fakeAPK: &fakeAPK{
			apps: []APKApp{{Package: "com.igg.android.lordsmobile", Label: "Lords Mobile"}},
			ctl:  &fakeControl{},
		},
		accounts: []APKAccount{
			{ID: "acc-1", Name: "Lords-1", Package: "com.igg.android.lordsmobile", State: "stopped"},
			{ID: "acc-2", Name: "Lords-2", Package: "com.igg.android.lordsmobile", State: "stopped"},
		},
		ctls: map[string]*fakeControl{"acc-1": c1, "acc-2": c2},
	}
	s, ts := apkSetup(t, fa.fakeAPK, false)
	s.APK = fa
	// Lock a browser profile whose name matches acc-1 to prove APK account tools
	// do not touch browser profile leases via who().
	if _, err := (&s.leases).acquireFor("profile:p1", "exclusive-other", time.Hour); err != nil {
		t.Fatalf("acquire profile lease: %v", err)
	}

	connectScope := func() *mcp.ClientSession {
		client := mcp.NewClient(&mcp.Implementation{Name: "test", Version: "1"}, nil)
		cs, err := client.Connect(context.Background(), &mcp.StreamableClientTransport{
			Endpoint:   ts.URL + "/mcp?scope=apk",
			HTTPClient: &http.Client{Transport: rewrite{token: token}},
		}, nil)
		if err != nil {
			t.Fatalf("connect: %v", err)
		}
		return cs
	}

	s1 := connectScope()
	defer s1.Close()
	s2 := connectScope()
	defer s2.Close()

	// Session 1 opens and taps acc-1 (even though browser profile "Lords-1" is locked!).
	if out, isErr := call(t, s1, "open_apk_account", map[string]any{"account": "Lords-1"}); isErr {
		t.Fatalf("s1 open_apk_account Lords-1 failed: %s", out)
	}
	if out, isErr := call(t, s1, "apk_tap", map[string]any{"account": "Lords-1", "x": 450, "y": 454}); isErr {
		t.Fatalf("s1 apk_tap Lords-1 failed: %s", out)
	}

	// Session 2 concurrently opens and taps acc-2 with zero apk_busy conflict.
	if out, isErr := call(t, s2, "open_apk_account", map[string]any{"account": "Lords-2"}); isErr {
		t.Fatalf("s2 open_apk_account Lords-2 failed: %s", out)
	}
	if out, isErr := call(t, s2, "apk_tap", map[string]any{"account": "Lords-2", "x": 300, "y": 400}); isErr {
		t.Fatalf("s2 apk_tap Lords-2 failed: %s", out)
	}

	// Session 2 trying to touch Session 1's acc-1 must be rejected as held by another session.
	if out, isErr := call(t, s2, "apk_tap", map[string]any{"account": "Lords-1", "x": 10, "y": 10}); !isErr || !strings.Contains(out, "another agent session") {
		t.Fatalf("expected s2 tap on acc-1 to fail with busy lease, got isErr=%v out=%q", isErr, out)
	}

	// Verify ?scope=apk includes shared record/recipe/handoff tools.
	tools, err := s1.ListTools(context.Background(), nil)
	if err != nil {
		t.Fatalf("list tools: %v", err)
	}
	names := make([]string, 0, len(tools.Tools))
	for _, tl := range tools.Tools {
		names = append(names, tl.Name)
	}
	for _, want := range []string{"record_start", "record_stop", "recipe", "request_human", "resume_from_human", "apk_afk", "apk_logs", "apk_metrics"} {
		if !slices.Contains(names, want) {
			t.Fatalf("scope=apk missing expected tool %q", want)
		}
	}
}
