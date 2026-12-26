// SPDX-License-Identifier: AGPL-3.0-or-later

package api

import (
	"context"
	"encoding/base64"
	"encoding/json"
	"errors"
	"net/http"
	"os"
	"path/filepath"
	"strconv"
	"strings"
	"time"

	"github.com/D0bby999/anyprofile/internal/agent"
	"github.com/D0bby999/anyprofile/internal/apperr"
	"github.com/D0bby999/anyprofile/internal/automation"
)

type actRequest struct {
	Profile string             `json:"profile,omitempty"`
	Device  string             `json:"device,omitempty"`
	Tab     string             `json:"tab,omitempty"`
	Action  string             `json:"action"`
	Ref     string             `json:"ref,omitempty"`
	Target  *automation.Target `json:"target,omitempty"`

	URL       string   `json:"url,omitempty"`
	Text      string   `json:"text,omitempty"`
	Key       string   `json:"key,omitempty"`
	Option    string   `json:"option,omitempty"`
	Direction string   `json:"direction,omitempty"`
	Package   string   `json:"package,omitempty"`
	Path      string   `json:"path,omitempty"`
	X         int      `json:"x,omitempty"`
	Y         int      `json:"y,omitempty"`
	X1        int      `json:"x1,omitempty"`
	Y1        int      `json:"y1,omitempty"`
	X2        int      `json:"x2,omitempty"`
	Y2        int      `json:"y2,omitempty"`
	MS        int      `json:"ms,omitempty"`
	Pages     float64  `json:"pages,omitempty"`
	Limit     int      `json:"limit,omitempty"`
	Seconds   int      `json:"seconds,omitempty"`
	Offset    int      `json:"offset,omitempty"`
	Keep      bool     `json:"keep,omitempty"`
	Submit    bool     `json:"submit,omitempty"`
	Gone      bool     `json:"gone,omitempty"`
	Links     bool     `json:"links,omitempty"`
	FromRef   string   `json:"fromRef,omitempty"`
	ToRef     string   `json:"toRef,omitempty"`
	Steps     int      `json:"steps,omitempty"`
	Files     []string `json:"files,omitempty"`
	RequestID string   `json:"requestId,omitempty"`
	Types     []string `json:"types,omitempty"`
	Session   string   `json:"session,omitempty"`
	Secret    bool     `json:"secret,omitempty"`
}

type actReply struct {
	OK     bool `json:"ok"`
	Result any  `json:"result,omitempty"`
}

func (s *Server) act(w http.ResponseWriter, r *http.Request) {
	var in actRequest

	if err := json.NewDecoder(http.MaxBytesReader(w, r.Body, 1<<20)).Decode(&in); err != nil {
		writeErr(w, http.StatusBadRequest, apperr.New("api_body", "the body is not JSON: "+err.Error()))
		return
	}
	owner, ttl, err := s.checkSession(in.Session, in)
	if err != nil {
		writeErr(w, actStatus(err), err)
		return
	}
	ctx, cancel := context.WithTimeout(r.Context(), 90*time.Second)
	defer cancel()
	res, err := s.doAct(ctx, in, owner, ttl)
	if err != nil {
		writeErr(w, actStatus(err), err)
		return
	}
	(&s.leases).recordStep(in.Session, in)
	writeJSON(w, http.StatusOK, actReply{OK: true, Result: res})
}

type runRequest struct {
	actRequest
	StopOnError *bool        `json:"stopOnError,omitempty"`
	Steps       []actRequest `json:"steps"`
}

func (s *Server) run(w http.ResponseWriter, r *http.Request) {
	var in runRequest
	if err := json.NewDecoder(http.MaxBytesReader(w, r.Body, 2<<20)).Decode(&in); err != nil {
		writeErr(w, http.StatusBadRequest, apperr.New("api_body", "the body is not JSON: "+err.Error()))
		return
	}
	if len(in.Steps) == 0 {
		writeErr(w, http.StatusBadRequest, apperr.New("api_steps", "give at least one step"))
		return
	}
	if in.Profile != "" || in.Device != "" {
		if _, _, err := s.checkSession(in.Session, in.actRequest); err != nil {
			writeErr(w, actStatus(err), err)
			return
		}
	}
	stop := true
	if in.StopOnError != nil {
		stop = *in.StopOnError
	}
	ctx, cancel := context.WithTimeout(r.Context(), 10*time.Minute)
	defer cancel()
	runOwner := ephemeralOwner("run")
	ephemeralProfiles := map[string]bool{}
	defer func() {
		for pid := range ephemeralProfiles {
			(&s.leases).releaseProfileFor(pid, runOwner)
		}
	}()
	type stepReply struct {
		OK     bool   `json:"ok"`
		Result any    `json:"result,omitempty"`
		Error  string `json:"error,omitempty"`
	}
	out := make([]stepReply, 0, len(in.Steps))
	for i := range in.Steps {
		step := in.Steps[i]
		if step.Profile == "" {
			step.Profile = in.Profile
		}
		if step.Device == "" {
			step.Device = in.Device
		}
		if step.Session == "" {
			step.Session = in.Session
		}
		owner, ttl, err := s.checkSession(step.Session, step)
		if err != nil {
			out = append(out, stepReply{OK: false, Error: err.Error()})
			if stop {
				break
			}
			continue
		}
		if owner == "" && step.Profile != "" {
			if p, perr := s.profile(step.Profile); perr == nil {
				owner = runOwner
				ttl = 10 * time.Minute
				ephemeralProfiles[p.ID] = true
			}
		}
		res, err := s.doAct(ctx, step, owner, ttl)
		if err != nil {
			out = append(out, stepReply{OK: false, Error: err.Error()})
			if stop {
				break
			}
			continue
		}
		(&s.leases).recordStep(step.Session, step)
		out = append(out, stepReply{OK: true, Result: res})
	}
	writeJSON(w, http.StatusOK, map[string]any{"ok": true, "steps": out})
}

func (s *Server) findAct(w http.ResponseWriter, r *http.Request) {
	q := r.URL.Query()
	ref := q.Get("profile")
	if ref == "" {
		ref = q.Get("device")
	}
	target := automation.Target{
		Text: q.Get("text"), Role: q.Get("role"), Name: q.Get("name"),
		TestID: q.Get("testId"), Label: q.Get("label"), Desc: q.Get("desc"),
	}
	if target.Empty() {
		writeErr(w, http.StatusBadRequest, apperr.New("api_target", "give text, role, name, testId or label"))
		return
	}
	limit, _ := strconv.Atoi(q.Get("limit"))
	in := actRequest{Action: "find", Target: &target, Limit: limit}
	if q.Get("device") != "" {
		in.Device = ref
	} else {
		in.Profile = ref
	}
	ctx, cancel := context.WithTimeout(r.Context(), 30*time.Second)
	defer cancel()
	res, err := s.doAct(ctx, in, "", 0)
	if err != nil {
		writeErr(w, actStatus(err), err)
		return
	}
	writeJSON(w, http.StatusOK, map[string]any{"matches": res})
}

func (s *Server) traceTail(w http.ResponseWriter, r *http.Request) {
	if s.Traces == "" {
		writeErr(w, http.StatusNotFound, apperr.New("api_trace", "tracing is not configured"))
		return
	}
	n, _ := strconv.Atoi(r.URL.Query().Get("lines"))
	if n <= 0 || n > 500 {
		n = 50
	}
	b, err := os.ReadFile(filepath.Join(s.Traces, "mcp-"+time.Now().Format("2006-01-02")+".jsonl"))
	if err != nil {
		writeJSON(w, http.StatusOK, map[string]any{"lines": []string{}})
		return
	}
	all := strings.Split(strings.TrimSpace(string(b)), "\n")
	if len(all) > n {
		all = all[len(all)-n:]
	}
	writeJSON(w, http.StatusOK, map[string]any{"lines": all})
}

func (s *Server) doAct(ctx context.Context, in actRequest, owner string, ttl time.Duration) (any, error) {
	if in.Action == "" {
		return nil, apperr.New("api_action", "give an action, like click or find")
	}
	if in.Profile != "" && in.Device != "" {
		return nil, apperr.New("api_surface", "give profile or device, not both")
	}
	if in.Profile != "" {
		return s.browserAct(ctx, in, owner, ttl)
	}
	if in.Device != "" {
		return s.deviceAct(ctx, in)
	}
	return nil, apperr.New("api_surface", "give a profile or a device")
}

func (s *Server) resolveHTTPTab(ctx context.Context, p Profile, b *agent.Browser, owner, requestedTab string, createIfBusy bool, ttl time.Duration) (string, error) {
	if owner != "" {
		if ttl <= 0 {
			ttl = 60 * time.Second
		}
		if requestedTab != "" {
			tabID, err := b.ResolveTab(ctx, requestedTab)
			if err != nil {
				return "", err
			}
			if err := (&s.leases).claimTab(p.ID, tabID, owner, ttl); err != nil {
				var ae *apperr.Error
				if errors.As(err, &ae) && ae.Code == "tab_busy" {
					return "", apperr.Newf("tab_busy", "tab %q on %q is held by another agent session; open a new tab or use another tab", tabID, p.Name).Safe()
				}
				return "", err
			}
			return tabID, nil
		}
		return s.assignSessionTab(ctx, p, b, owner, createIfBusy, ttl)
	}
	if requestedTab != "" {
		tabID, err := b.ResolveTab(ctx, requestedTab)
		if err != nil {
			return "", err
		}
		if tabOwner := (&s.leases).tabOwner(p.ID, tabID); tabOwner != "" {
			return "", apperr.Newf("tab_busy", "tab %q on %q is held by another agent session; open a new tab or create a session", tabID, p.Name).Safe()
		}
		return tabID, nil
	}
	ts, err := b.Tabs(ctx)
	if err != nil {
		return "", err
	}
	live := make([]string, len(ts))
	preferred := ""
	for i, t := range ts {
		live[i] = t.ID
		if t.Current {
			preferred = t.ID
		}
	}
	if tabID := (&s.leases).unheldTab(p.ID, live, preferred); tabID != "" {
		return tabID, nil
	}
	if !createIfBusy {
		if len(ts) == 0 {
			return "", apperr.New("agent_no_tab", "the browser has no tab open; use open_tab")
		}
		return "", apperr.Newf("tab_busy", "all tabs on %q are held by other agent sessions; create a session via POST /v1/sessions, call open_tab, or pass a free tab", p.Name).Safe()
	}
	nt, err := b.OpenBlankTab(ctx)
	if err != nil {
		return "", err
	}
	return nt.ID, nil
}

func (s *Server) browserAct(ctx context.Context, in actRequest, owner string, ttl time.Duration) (any, error) {
	if s.Agent == nil {
		return nil, apperr.New("api_agent", "agent support is not available")
	}
	p, b, err := s.browser(in.Profile)
	if err != nil {
		return nil, err
	}
	action := strings.ToLower(in.Action)
	allowedOrigins := allowedOriginsFromCtx(ctx)
	if !browserActReadOnly(action) {
		if h, ok := (&s.handoffs).active(p.ID); ok {
			return nil, apperr.Newf("human_takeover", "%q is handed off to the user (%s); wait for them to finish or call resume_from_human", p.Name, h.Reason).Safe()
		}
	}
	switch action {
	case "tabs", "list_tabs":
		ts, err := b.Tabs(ctx)
		if err != nil {
			return nil, err
		}
		type tabView struct {
			agent.Tab
			Held bool `json:"held,omitempty"`
		}
		cur := ""
		if owner != "" {
			cur = (&s.leases).currentTab(owner, p.ID)
		}
		out := make([]tabView, len(ts))
		for i, t := range ts {
			v := tabView{Tab: t}
			if owner != "" {
				v.Current = t.ID == cur
			}
			if to := (&s.leases).tabOwner(p.ID, t.ID); to != "" && to != owner {
				v.Held = true
			}
			out[i] = v
		}
		return out, nil
	case "open_tab":
		var (
			t   agent.Tab
			err error
		)
		rawURL := strings.TrimSpace(in.URL)
		if rawURL != "" {
			if err := checkOriginAllowed(allowedOrigins, rawURL); err != nil {
				return nil, err
			}
		}
		if owner != "" {
			if ttl <= 0 {
				ttl = 60 * time.Second
			}
			if rawURL != "" {
				if err := agent.CheckURL(rawURL); err != nil {
					return nil, err
				}
			}
			t, err = b.OpenBlankTab(ctx)
			if err != nil {
				return nil, err
			}
			if err := (&s.leases).claimTab(p.ID, t.ID, owner, ttl); err != nil {
				_ = b.CloseTab(ctx, t.ID)
				return nil, err
			}
			if rawURL != "" {
				t, err = b.Navigate(ctx, t.ID, rawURL, "")
				if err != nil {
					return nil, err
				}
				if oerr := checkOriginAllowed(allowedOrigins, t.URL); oerr != nil {
					_ = b.CloseTab(ctx, t.ID)
					(&s.leases).releaseTab(p.ID, t.ID, owner)
					return nil, oerr
				}
			}
			return t, nil
		}
		if rawURL == "" {
			t, err = b.OpenBlankTab(ctx)
		} else {
			t, err = b.OpenTab(ctx, rawURL)
		}
		if err != nil {
			return nil, err
		}
		if oerr := checkOriginAllowed(allowedOrigins, t.URL); oerr != nil {
			_ = b.CloseTab(ctx, t.ID)
			return nil, oerr
		}
		return t, nil
	case "close_tab":
		tab, err := s.resolveHTTPTab(ctx, p, b, owner, in.Tab, false, ttl)
		if err != nil {
			return nil, err
		}
		if err := b.CloseTab(ctx, tab); err != nil {
			return nil, err
		}
		if owner != "" {
			(&s.leases).releaseTab(p.ID, tab, owner)
		}
		return map[string]any{"closed": tab}, nil
	}
	createIfBusy := action == "navigate" || action == "goto"
	tab, err := s.resolveHTTPTab(ctx, p, b, owner, in.Tab, createIfBusy, ttl)
	if err != nil {
		return nil, err
	}
	switch action {
	case "navigate", "goto":
		if err := checkOriginAllowed(allowedOrigins, in.URL); err != nil {
			return nil, err
		}
		t, err := b.Navigate(ctx, tab, in.URL, "")
		if err != nil {
			return nil, err
		}
		if oerr := checkOriginAllowed(allowedOrigins, t.URL); oerr != nil {
			return nil, oerr
		}
		return t, nil
	case "find":
		if oerr := s.checkTabOrigin(ctx, b, tab); oerr != nil {
			return nil, oerr
		}
		if in.Target == nil {
			return nil, apperr.New("api_target", "find needs a target")
		}
		return b.Find(ctx, tab, *in.Target, in.Limit)
	default:
		if oerr := s.checkTabOrigin(ctx, b, tab); oerr != nil {
			return nil, oerr
		}
	}
	switch action {
	case "click":
		ref, err := s.targetRef(ctx, b, tab, in.Ref, in.Target)
		if err != nil {
			return nil, err
		}
		return b.Click(ctx, tab, ref)
	case "click_text":
		t := automation.Target{Text: in.Text}
		if in.Target != nil {
			t = *in.Target
		}
		m, err := b.FindOne(ctx, tab, t)
		if err != nil {
			return nil, err
		}
		return b.Click(ctx, tab, m.Ref)
	case "click_first":
		if in.Target == nil {
			return nil, apperr.New("api_target", "click_first needs a target")
		}
		matches, err := b.Find(ctx, tab, *in.Target, 0)
		if err != nil {
			return nil, err
		}
		if len(matches) == 0 {
			return nil, apperr.Newf("target_not_found", "no element matches %q after 5s", in.Target.String()).Safe()
		}
		pick := matches[0]
		for _, m := range matches {
			if strings.EqualFold(strings.TrimSpace(m.Name), strings.TrimSpace(in.Target.Name)) && in.Target.Name != "" {
				pick = m
				break
			}
			if strings.EqualFold(strings.TrimSpace(m.Name), strings.TrimSpace(in.Target.Text)) && in.Target.Text != "" {
				pick = m
				break
			}
		}
		return b.Click(ctx, tab, pick.Ref)
	case "type":
		ref, err := s.targetRef(ctx, b, tab, in.Ref, in.Target)
		if err != nil {
			return nil, err
		}
		return b.Type(ctx, tab, ref, in.Text, !in.Keep, in.Submit)
	case "read":
		ref := in.Ref
		if in.Target != nil {
			r, err := s.targetRef(ctx, b, tab, "", in.Target)
			if err != nil {
				return nil, err
			}
			ref = r
		}
		return b.ReadPage(ctx, tab, ref, in.Offset, in.Links)
	case "press", "press_key":
		return b.PressKey(ctx, tab, in.Key)
	case "scroll":
		return b.Scroll(ctx, tab, in.Ref, in.Pages)
	case "select", "select_option":
		ref, err := s.targetRef(ctx, b, tab, in.Ref, in.Target)
		if err != nil {
			return nil, err
		}
		return b.SelectOption(ctx, tab, ref, in.Option)
	case "wait":
		secs := in.Seconds
		if secs <= 0 || secs > 60 {
			secs = 10
		}
		return b.WaitFor(ctx, tab, in.Text, in.Gone, in.URL, time.Duration(secs)*time.Second)
	case "hover":
		ref, err := s.targetRef(ctx, b, tab, in.Ref, in.Target)
		if err != nil {
			return nil, err
		}
		return b.Hover(ctx, tab, ref)
	case "double_click":
		ref, err := s.targetRef(ctx, b, tab, in.Ref, in.Target)
		if err != nil {
			return nil, err
		}
		return b.DoubleClick(ctx, tab, ref)
	case "right_click":
		ref, err := s.targetRef(ctx, b, tab, in.Ref, in.Target)
		if err != nil {
			return nil, err
		}
		return b.RightClick(ctx, tab, ref)
	case "drag":
		return b.Drag(ctx, tab, in.FromRef, in.ToRef, in.X1, in.Y1, in.X2, in.Y2, in.Steps)
	case "upload":
		if len(in.Files) == 0 {
			return nil, apperr.New("api_upload", "give files from the uploads folder")
		}
		files, err := agent.ResolveUploads(s.Uploads, in.Files)
		if err != nil {
			return nil, err
		}
		ref, err := s.targetRef(ctx, b, tab, in.Ref, in.Target)
		if err != nil {
			return nil, err
		}
		return b.UploadFile(ctx, tab, ref, files)
	case "network":
		return b.Requests(ctx, tab, in.URL, in.Types, in.Limit)
	case "body":
		return b.ResponseBody(ctx, tab, in.RequestID, in.Offset)
	case "screenshot":
		img, err := b.Screenshot(ctx, tab)
		if err != nil {
			return nil, err
		}
		return map[string]string{"base64": base64.StdEncoding.EncodeToString(img), "contentType": "image/jpeg"}, nil
	default:
		return nil, apperr.Newf("api_action", "unknown browser action %q", in.Action)
	}
}

func browserActReadOnly(action string) bool {
	switch action {
	case "tabs", "list_tabs", "find", "snapshot", "read", "read_page", "extract", "console_errors", "network", "body", "screenshot", "wait", "wait_for":
		return true
	}
	return false
}

func deviceActReadOnly(action string) bool {
	switch action {
	case "find", "snapshot", "screenshot", "wait", "wait_for", "clipboard_get", "notifications":
		return true
	}
	return false
}

func (s *Server) deviceAct(ctx context.Context, in actRequest) (any, error) {
	if s.Mobile == nil {
		return nil, apperr.New("mobile_unsupported", "this app has no mobile driver")
	}
	d, err := s.device(in.Device)
	if err != nil {
		return nil, err
	}
	action := strings.ToLower(in.Action)
	if !deviceActReadOnly(action) {
		if h, ok := (&s.handoffs).active("device:" + d.ID); ok {
			return nil, apperr.Newf("human_takeover", "%q is handed off to the user (%s); wait for them to finish or call resume_from_human", d.Name, h.Reason).Safe()
		}
	}
	c, err := s.control(d)
	if err != nil {
		return nil, err
	}
	switch action {
	case "find":
		if in.Target == nil {
			return nil, apperr.New("api_target", "find needs a target")
		}
		f, ok := c.(interface {
			Find(context.Context, automation.Target, int) ([]automation.Match, error)
		})
		if !ok {
			return nil, apperr.New("mobile_find", "finding is not supported by this driver")
		}
		return f.Find(ctx, *in.Target, in.Limit)
	case "tap":
		ref, err := deviceRef(ctx, c, in.Ref, in.Target)
		if err != nil {
			return nil, err
		}
		if ref == "" && in.X == 0 && in.Y == 0 {
			return nil, apperr.New("mobile_point", "give a ref, a target, or x and y")
		}
		if err := c.Tap(ctx, ref, in.X, in.Y); err != nil {
			return nil, err
		}
		return map[string]any{"ok": true}, nil
	case "tap_text":
		f, ok := c.(interface {
			FindOne(context.Context, automation.Target) (automation.Match, error)
		})
		if !ok {
			return nil, apperr.New("mobile_find", "finding is not supported by this driver")
		}
		m, err := f.FindOne(ctx, automation.Target{Text: in.Text})
		if err != nil {
			return nil, err
		}
		if err := c.Tap(ctx, m.Ref, 0, 0); err != nil {
			return nil, err
		}
		return m, nil
	case "type":
		ref, err := deviceRef(ctx, c, in.Ref, in.Target)
		if err != nil {
			return nil, err
		}
		return map[string]any{"ok": true}, c.Type(ctx, ref, in.Text, in.Submit)
	case "key", "press_key":
		return map[string]any{"ok": true}, c.PressKey(ctx, in.Key)
	case "swipe":
		return map[string]any{"ok": true}, c.Swipe(ctx, in.Direction, in.X1, in.Y1, in.X2, in.Y2)
	case "long_press":
		ref, err := deviceRef(ctx, c, in.Ref, in.Target)
		if err != nil {
			return nil, err
		}
		return map[string]any{"ok": true}, c.LongPress(ctx, ref, in.X, in.Y, in.MS)
	case "drag":
		return map[string]any{"ok": true}, c.Drag(ctx, in.X1, in.Y1, in.X2, in.Y2, in.MS)
	case "launch":
		return map[string]any{"ok": true}, c.Launch(ctx, in.Package)
	case "open_url":
		return map[string]any{"ok": true}, c.OpenURL(ctx, in.URL)
	case "screenshot":
		img, err := c.Screenshot(ctx)
		if err != nil {
			return nil, err
		}
		return map[string]string{"base64": base64.StdEncoding.EncodeToString(img), "contentType": "image/jpeg"}, nil
	case "pull":
		path, err := c.Pull(ctx, in.Path)
		if err != nil {
			return nil, err
		}
		return map[string]string{"path": path}, nil
	default:
		return nil, apperr.Newf("api_action", "unknown device action %q", in.Action)
	}
}

func actStatus(err error) int {
	var ae *apperr.Error
	if errors.As(err, &ae) {
		switch ae.Code {
		case "api_body", "api_action", "api_steps", "api_surface", "api_target",
			"target_not_found", "target_ambiguous", "target_disabled", "mobile_ref",
			"mobile_point", "mobile_find", "agent_bad_ref", "agent_bad_target",
			"session_not_found", "session_surface":
			return http.StatusBadRequest
		default:
			return http.StatusConflict
		}
	}
	return http.StatusInternalServerError
}
