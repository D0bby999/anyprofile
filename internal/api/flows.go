// SPDX-License-Identifier: AGPL-3.0-or-later

package api

import (
	"context"
	"encoding/json"
	"fmt"
	"net/http"
	"strings"
	"time"

	"github.com/modelcontextprotocol/go-sdk/mcp"

	"github.com/D0bby999/anyprofile/internal/apperr"
	"github.com/D0bby999/anyprofile/internal/automation"
)

func (s *Server) flowStore() automation.FlowStore {
	return automation.FlowStore{Dir: s.Flows}
}

type flowRunResult struct {
	Target   string `json:"target"`
	OK       bool   `json:"ok"`
	Ran      int    `json:"ran"`
	Healed   int    `json:"healed"`
	FailedAt int    `json:"failedAt,omitempty"`
	Error    string `json:"error,omitempty"`
}

func (s *Server) runSavedFlow(ctx context.Context, f *automation.SavedFlow, profile, device string, selfHeal bool) flowRunResult {
	res := flowRunResult{Target: profile}
	if res.Target == "" {
		res.Target = device
	}
	flowOwner := ""
	flowPID := ""
	if profile != "" {
		if p, err := s.profile(profile); err == nil {
			if (&s.leases).hasExclusiveProfileLease(p.ID) {
				res.FailedAt = 1
				res.Error = fmt.Sprintf("%q is held by another session", p.Name)
				return res
			}
			if h, ok := (&s.handoffs).active(p.ID); ok {
				res.FailedAt = 1
				res.Error = fmt.Sprintf("human_takeover: %q is handed off to the user (%s)", p.Name, h.Reason)
				return res
			}
			flowOwner = ephemeralOwner("flow")
			flowPID = p.ID
			defer (&s.leases).releaseProfileFor(flowPID, flowOwner)
		}
	} else if device != "" && s.Mobile != nil {
		if d, err := s.device(device); err == nil {
			if h, ok := (&s.handoffs).active("device:" + d.ID); ok {
				res.FailedAt = 1
				res.Error = fmt.Sprintf("human_takeover: %q is handed off to the user (%s)", d.Name, h.Reason)
				return res
			}
		}
	}
	dirty := false
	for i, raw := range f.Steps {
		var step actRequest
		if err := json.Unmarshal(raw, &step); err != nil {
			res.FailedAt = i + 1
			res.Error = "invalid step JSON: " + err.Error()
			return res
		}
		if profile != "" {
			step.Profile, step.Device = profile, ""
		} else if device != "" {
			step.Device, step.Profile = device, ""
		}
		_, err := s.doAct(ctx, step, flowOwner, 10*time.Minute)
		if err != nil && selfHeal && step.Target != nil && !step.Target.Empty() {
			if healedRef, healedName, ok := s.tryHealStep(ctx, step, flowOwner, flowPID); ok {
				healed := step
				healed.Ref = healedRef
				healed.Target = nil
				if _, herr := s.doAct(ctx, healed, flowOwner, 10*time.Minute); herr == nil {
					err = nil
					res.Healed++
					f.Heals++
					if healedName != "" && step.Target.Text != "" && !strings.EqualFold(step.Target.Text, healedName) {
						step.Target.Text = healedName
						if updated, merr := json.Marshal(step); merr == nil {
							f.Steps[i] = updated
							dirty = true
						}
					}
				}
			}
		}
		if err != nil {
			res.FailedAt = i + 1
			res.Error = err.Error()
			return res
		}
		res.Ran++
	}
	f.Runs++
	if dirty || f.Runs > 0 {
		_, _ = s.flowStore().Save(*f)
	}
	res.OK = true
	return res
}

func (s *Server) tryHealStep(ctx context.Context, step actRequest, owner, pid string) (ref, name string, ok bool) {
	if step.Target == nil {
		return "", "", false
	}
	var outline string
	if step.Profile != "" && s.Agent != nil {
		if _, b, err := s.browser(step.Profile); err == nil {
			tab := step.Tab
			if tab == "" && owner != "" && pid != "" {
				tab = (&s.leases).currentTab(owner, pid)
			}
			outline, _ = b.SnapshotMode(ctx, tab, "", "interactive")
		}
	} else if step.Device != "" && s.Mobile != nil {
		if d, err := s.device(step.Device); err == nil {
			if c, err := s.control(d); err == nil {
				outline, _ = snapshotWithMode(ctx, c, "interactive")
			}
		}
	}
	if outline == "" {
		return "", "", false
	}
	m, _, matched := automation.HealMatch(outline, *step.Target)
	if !matched {
		return "", "", false
	}
	return m.Ref, m.Name, true
}

func (s *Server) listFlows(w http.ResponseWriter, _ *http.Request) {
	list, err := s.flowStore().List()
	if err != nil {
		writeErr(w, http.StatusInternalServerError, err)
		return
	}
	if list == nil {
		list = []automation.SavedFlow{}
	}
	writeJSON(w, http.StatusOK, map[string]any{"flows": list})
}

func (s *Server) saveFlow(w http.ResponseWriter, r *http.Request) {
	var in automation.SavedFlow
	if err := json.NewDecoder(http.MaxBytesReader(w, r.Body, 2<<20)).Decode(&in); err != nil {
		writeErr(w, http.StatusBadRequest, apperr.New("api_body", "the body is not JSON: "+err.Error()))
		return
	}
	saved, err := s.flowStore().Save(in)
	if err != nil {
		writeErr(w, http.StatusBadRequest, apperr.New("flow_save", err.Error()))
		return
	}
	writeJSON(w, http.StatusOK, saved)
}

func (s *Server) deleteFlow(w http.ResponseWriter, r *http.Request) {
	if err := s.flowStore().Delete(r.PathValue("name")); err != nil {
		writeErr(w, http.StatusNotFound, apperr.New("flow_not_found", err.Error()))
		return
	}
	writeJSON(w, http.StatusOK, map[string]any{"ok": true})
}

func (s *Server) runFlowHTTP(w http.ResponseWriter, r *http.Request) {
	f, err := s.flowStore().Load(r.PathValue("name"))
	if err != nil {
		writeErr(w, http.StatusNotFound, apperr.New("flow_not_found", err.Error()))
		return
	}
	var in struct {
		Profile  string   `json:"profile,omitempty"`
		Device   string   `json:"device,omitempty"`
		Profiles []string `json:"profiles,omitempty"`
		Devices  []string `json:"devices,omitempty"`
		SelfHeal *bool    `json:"selfHeal,omitempty"`
	}
	_ = json.NewDecoder(http.MaxBytesReader(w, r.Body, 1<<20)).Decode(&in)
	heal := true
	if in.SelfHeal != nil {
		heal = *in.SelfHeal
	}
	profiles := in.Profiles
	if in.Profile != "" {
		profiles = append([]string{in.Profile}, profiles...)
	}
	devices := in.Devices
	if in.Device != "" {
		devices = append([]string{in.Device}, devices...)
	}
	if len(profiles) == 0 && len(devices) == 0 {
		writeErr(w, http.StatusBadRequest, apperr.New("api_surface", "give profile(s) or device(s)"))
		return
	}
	ctx, cancel := context.WithTimeout(r.Context(), 10*time.Minute)
	defer cancel()
	var results []flowRunResult
	for _, p := range profiles {
		results = append(results, s.runSavedFlow(ctx, &f, p, "", heal))
	}
	for _, d := range devices {
		results = append(results, s.runSavedFlow(ctx, &f, "", d, heal))
	}
	writeJSON(w, http.StatusOK, map[string]any{"ok": true, "flow": f.Name, "results": results})
}

type flowSaveIn struct {
	Name    string           `json:"name" jsonschema:"flow name (letters, digits, ., _, -)"`
	Surface string           `json:"surface,omitempty" jsonschema:"web or mobile"`
	Steps   []map[string]any `json:"steps" jsonschema:"step objects from record_stop"`
}

func (flowSaveIn) who() string { return "" }

type flowNameIn struct {
	Name string `json:"name" jsonschema:"saved flow name"`
}

func (flowNameIn) who() string { return "" }

type flowRunIn struct {
	Name     string   `json:"name" jsonschema:"saved flow name"`
	Profiles []string `json:"profiles,omitempty" jsonschema:"1+ web profiles to replay on (0 LLM tokens)"`
	Devices  []string `json:"devices,omitempty" jsonschema:"1+ mobile devices to replay on (0 LLM tokens)"`
	SelfHeal *bool    `json:"self_heal,omitempty" jsonschema:"auto-heal shifted labels (default true)"`
}

func (flowRunIn) who() string { return "" }

func (s *Server) addFlowTools(srv *mcp.Server) {
	if s.Flows == "" {
		return
	}
	add(s, srv, "flow_list", "List cached replay flows (name, surface, steps, runs, heals).", true,
		func(_ context.Context, _ noArgs) (*mcp.CallToolResult, error) {
			list, err := s.flowStore().List()
			if err != nil {
				return nil, err
			}
			if len(list) == 0 {
				return text("No saved flows. Record one with record_start -> record_stop(save_as='...')."), nil
			}
			var sb strings.Builder
			for _, f := range list {
				fmt.Fprintf(&sb, "%s surface=%s steps=%d runs=%d heals=%d\n", f.Name, f.Surface, len(f.Steps), f.Runs, f.Heals)
			}
			return text(sb.String()), nil
		})

	add(s, srv, "flow_save", "Save a reusable action flow for 0-token deterministic replay with self-healing.", false,
		func(_ context.Context, in flowSaveIn) (*mcp.CallToolResult, error) {
			if len(in.Steps) == 0 {
				return nil, apperr.New("flow_empty", "give at least one step").Never()
			}
			rawSteps := make([]json.RawMessage, 0, len(in.Steps))
			for _, st := range in.Steps {
				b, err := json.Marshal(st)
				if err != nil {
					return nil, err
				}
				rawSteps = append(rawSteps, b)
			}
			saved, err := s.flowStore().Save(automation.SavedFlow{Name: in.Name, Surface: in.Surface, Steps: rawSteps})
			if err != nil {
				return nil, err
			}
			return text(fmt.Sprintf("Saved flow %q (%d steps).", saved.Name, len(saved.Steps))), nil
		})

	add(s, srv, "flow_run", "Replay a saved flow on 1+ profiles or mobile devices with 0 LLM tokens and automatic self-healing.", false,
		func(ctx context.Context, in flowRunIn) (*mcp.CallToolResult, error) {
			f, err := s.flowStore().Load(in.Name)
			if err != nil {
				return nil, apperr.Newf("flow_not_found", "no flow %q; see flow_list", in.Name)
			}
			if len(in.Profiles) == 0 && len(in.Devices) == 0 {
				return nil, apperr.New("api_surface", "give profiles or devices to replay on").Never()
			}
			heal := true
			if in.SelfHeal != nil {
				heal = *in.SelfHeal
			}
			var sb strings.Builder
			for _, p := range in.Profiles {
				r := s.runSavedFlow(ctx, &f, p, "", heal)
				fmt.Fprintf(&sb, "profile=%s ok=%v ran=%d healed=%d", r.Target, r.OK, r.Ran, r.Healed)
				if !r.OK {
					fmt.Fprintf(&sb, " failed_step=%d err=%s", r.FailedAt, r.Error)
				}
				sb.WriteByte('\n')
			}
			for _, d := range in.Devices {
				r := s.runSavedFlow(ctx, &f, "", d, heal)
				fmt.Fprintf(&sb, "device=%s ok=%v ran=%d healed=%d", r.Target, r.OK, r.Ran, r.Healed)
				if !r.OK {
					fmt.Fprintf(&sb, " failed_step=%d err=%s", r.FailedAt, r.Error)
				}
				sb.WriteByte('\n')
			}
			return text(sb.String()), nil
		})

	addD(s, srv, "flow_delete", "Delete a saved replay flow.",
		func(_ context.Context, in flowNameIn) (*mcp.CallToolResult, error) {
			if err := s.flowStore().Delete(in.Name); err != nil {
				return nil, apperr.Newf("flow_not_found", "no flow %q", in.Name)
			}
			return text(fmt.Sprintf("Deleted flow %q.", in.Name)), nil
		})
}
