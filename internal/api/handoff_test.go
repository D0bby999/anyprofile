// SPDX-License-Identifier: AGPL-3.0-or-later

package api

import (
	"context"
	"strings"
	"sync/atomic"
	"testing"
	"time"

	"github.com/modelcontextprotocol/go-sdk/mcp"
)

func TestHandoffLocksMutationsAndResumes(t *testing.T) {
	_, s, srv := mcpSetup(t)
	var notified atomic.Int32
	s.OnHandoff = func() { notified.Add(1) }

	c, err := connect(t, srv, rewrite{token: token})
	if err != nil {
		t.Fatal(err)
	}
	ctx := context.Background()

	if _, err := c.CallTool(ctx, &mcp.CallToolParams{
		Name:      "open_profile",
		Arguments: map[string]any{"profile": "Kênh"},
	}); err != nil {
		t.Fatalf("open_profile: %v", err)
	}

	res, err := c.CallTool(ctx, &mcp.CallToolParams{
		Name: "request_human",
		Arguments: map[string]any{
			"profile": "Kênh",
			"reason":  "Solve reCAPTCHA",
			"wait":    false,
		},
	})
	if err != nil || res.IsError {
		t.Fatalf("request_human(wait=false): err=%v res=%+v", err, res)
	}
	if len(s.Handoffs()) != 1 || s.Handoffs()[0].Reason != "Solve reCAPTCHA" {
		t.Fatalf("expected 1 active handoff, got %+v", s.Handoffs())
	}
	if notified.Load() < 1 {
		t.Fatalf("expected OnHandoff callback")
	}

	// Mutating tool must be blocked while human has control.
	clickRes, err := c.CallTool(ctx, &mcp.CallToolParams{
		Name:      "click",
		Arguments: map[string]any{"profile": "Kênh", "ref": "e1"},
	})
	if err == nil && (clickRes == nil || !clickRes.IsError) {
		t.Fatalf("expected click to be blocked during human handoff, got %+v", clickRes)
	}

	// Read-only tool stays allowed.
	tabsRes, err := c.CallTool(ctx, &mcp.CallToolParams{
		Name:      "list_tabs",
		Arguments: map[string]any{"profile": "Kênh"},
	})
	if err != nil || tabsRes.IsError {
		t.Fatalf("list_tabs should succeed during handoff: err=%v res=%+v", err, tabsRes)
	}

	// Resuming releases the lock.
	resumeRes, err := c.CallTool(ctx, &mcp.CallToolParams{
		Name:      "resume_from_human",
		Arguments: map[string]any{"profile": "Kênh"},
	})
	if err != nil || resumeRes.IsError {
		t.Fatalf("resume_from_human: err=%v res=%+v", err, resumeRes)
	}
	if len(s.Handoffs()) != 0 {
		t.Fatalf("expected 0 active handoffs after resume, got %+v", s.Handoffs())
	}
}

func TestHandoffBlockingWaitAndResolve(t *testing.T) {
	_, s, srv := mcpSetup(t)
	c, err := connect(t, srv, rewrite{token: token})
	if err != nil {
		t.Fatal(err)
	}
	ctx := context.Background()

	if _, err := c.CallTool(ctx, &mcp.CallToolParams{
		Name:      "open_profile",
		Arguments: map[string]any{"profile": "Kênh"},
	}); err != nil {
		t.Fatalf("open_profile: %v", err)
	}

	// Resolve from the UI side shortly after request_human starts waiting.
	go func() {
		deadline := time.Now().Add(2 * time.Second)
		for time.Now().Before(deadline) {
			if len(s.Handoffs()) == 1 {
				s.ResolveHandoff("p1", false, "")
				return
			}
			time.Sleep(10 * time.Millisecond)
		}
	}()

	res, err := c.CallTool(ctx, &mcp.CallToolParams{
		Name: "request_human",
		Arguments: map[string]any{
			"profile":         "Kênh",
			"reason":          "Verify 2FA",
			"wait":            true,
			"timeout_seconds": 5,
		},
	})
	if err != nil || res.IsError {
		t.Fatalf("request_human(wait=true): err=%v res=%+v", err, res)
	}
	got := res.Content[0].(*mcp.TextContent).Text
	if !strings.Contains(got, "completed the handoff") {
		t.Fatalf("unexpected handoff text: %q", got)
	}
	if len(s.Handoffs()) != 0 {
		t.Fatalf("expected handoff cleared after resolve")
	}
}
