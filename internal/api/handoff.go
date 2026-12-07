// SPDX-License-Identifier: AGPL-3.0-or-later

package api

import (
	"sort"
	"strings"
	"sync"
	"time"
)

// Handoff is an active human-in-the-loop takeover on one running profile.
// While active, mutating MCP tools on that profile are blocked so the user
// and agent never fight over the mouse or keyboard.
type Handoff struct {
	ProfileID   string `json:"profileId"`
	ProfileName string `json:"profileName"`
	Reason      string `json:"reason"`
	URL         string `json:"url,omitempty"`
	StartedAt   int64  `json:"startedAt"`
}

type handoffResult struct {
	cancelled bool
	note      string
}

type handoffEntry struct {
	info   Handoff
	done   chan struct{}
	result handoffResult
}

type handoffStore struct {
	mu        sync.Mutex
	byProfile map[string]*handoffEntry
}

func (h *handoffStore) start(info Handoff) *handoffEntry {
	h.mu.Lock()
	defer h.mu.Unlock()
	if h.byProfile == nil {
		h.byProfile = map[string]*handoffEntry{}
	}
	if cur := h.byProfile[info.ProfileID]; cur != nil {
		if info.Reason != "" {
			cur.info.Reason = info.Reason
		}
		if info.URL != "" {
			cur.info.URL = info.URL
		}
		return cur
	}
	if info.StartedAt == 0 {
		info.StartedAt = time.Now().UnixMilli()
	}
	e := &handoffEntry{info: info, done: make(chan struct{})}
	h.byProfile[info.ProfileID] = e
	return e
}

func (h *handoffStore) resolve(profileID string, cancelled bool, note string) bool {
	h.mu.Lock()
	e := h.byProfile[profileID]
	if e != nil {
		delete(h.byProfile, profileID)
		e.result = handoffResult{cancelled: cancelled, note: note}
		close(e.done)
	}
	h.mu.Unlock()
	return e != nil
}

func (h *handoffStore) active(profileID string) (Handoff, bool) {
	h.mu.Lock()
	defer h.mu.Unlock()
	if e := h.byProfile[profileID]; e != nil {
		return e.info, true
	}
	return Handoff{}, false
}

func (h *handoffStore) list() []Handoff {
	h.mu.Lock()
	defer h.mu.Unlock()
	out := make([]Handoff, 0, len(h.byProfile))
	for _, e := range h.byProfile {
		out = append(out, e.info)
	}
	sort.Slice(out, func(i, j int) bool { return out[i].StartedAt < out[j].StartedAt })
	return out
}

// Handoffs returns every profile currently paused for human takeover.
func (s *Server) Handoffs() []Handoff {
	return (&s.handoffs).list()
}

// ResolveHandoff hands control back to the agent (cancelled=false) or cancels
// the pending human takeover (cancelled=true).
func (s *Server) ResolveHandoff(profileID string, cancelled bool, note string) bool {
	ok := (&s.handoffs).resolve(profileID, cancelled, strings.TrimSpace(note))
	if ok && s.OnHandoff != nil {
		s.OnHandoff()
	}
	return ok
}

func (s *Server) notifyHandoff() {
	if s.OnHandoff != nil {
		s.OnHandoff()
	}
}

func handoffBypassTool(name string) bool {
	switch name {
	case "close_profile", "show_profile", "request_human", "resume_from_human":
		return true
	}
	return false
}

