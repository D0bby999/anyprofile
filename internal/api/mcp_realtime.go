// SPDX-License-Identifier: AGPL-3.0-or-later

package api

import (
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"math/bits"
	"net/http"
	"net/url"
	"path/filepath"
	"slices"
	"strings"
	"sync"
	"time"

	"github.com/D0bby999/anyprofile/internal/apperr"
	"github.com/D0bby999/anyprofile/internal/mobile/realtime"
	"github.com/coder/websocket"
	"github.com/modelcontextprotocol/go-sdk/mcp"
)

// RealtimeDriver is optionally implemented by MobileBackend to expose low-latency
// shared-memory control sockets and raw touch injection.
type RealtimeDriver interface {
	RealtimeControlSocket(id string) (string, error)
	RealtimeRawTouch(ctx context.Context, id, pointers string) error
	RealtimeCancelTouch(ctx context.Context, id string) error
	RealtimeScreenSize(id string) (int, int)
}

var realtimeInitMu sync.Mutex

func (s *Server) realtimeHub() (*realtime.Hub, error) {
	realtimeInitMu.Lock()
	defer realtimeInitMu.Unlock()

	if s.Realtime != nil {
		return s.Realtime, nil
	}
	dir := ""
	if s.Flows != "" {
		dir = filepath.Join(filepath.Dir(s.Flows), "realtime")
	}
	hub, err := realtime.NewHub(dir)
	if err != nil {
		return nil, err
	}
	s.Realtime = hub
	return s.Realtime, nil
}

func (s *Server) removeRealtimeSession(vmID string) {
	if vmID == "" || s.Realtime == nil {
		return
	}
	s.Realtime.RemoveSession(vmID)
}

func (s *Server) apkHostVMID(pkg string) string {
	if s.APK != nil {
		if h, ok := s.APK.(interface{ APKHostDeviceID(string) string }); ok {
			if id := h.APKHostDeviceID(pkg); id != "" {
				return id
			}
		}
	}
	return pkg
}

type mobileTouchDriver struct {
	vmID string
	drv  RealtimeDriver
}

func (d *mobileTouchDriver) RawTouch(ctx context.Context, pointers string) error {
	if d.drv == nil {
		return errors.New("realtime touch driver unavailable")
	}
	return d.drv.RealtimeRawTouch(ctx, d.vmID, pointers)
}

func (d *mobileTouchDriver) CancelTouch(ctx context.Context) error {
	if d.drv == nil {
		return nil
	}
	return d.drv.RealtimeCancelTouch(ctx, d.vmID)
}

func (d *mobileTouchDriver) ScreenSize() (int, int) {
	if d.drv == nil {
		return 640, 360
	}
	return d.drv.RealtimeScreenSize(d.vmID)
}

func (s *Server) ensureRealtimeSession(vmID string) (*realtime.Hub, *realtime.VMSession, error) {
	hub, err := s.realtimeHub()
	if err != nil {
		return nil, nil, err
	}
	var ctrlSock string
	drv, _ := s.Mobile.(RealtimeDriver)
	if drv != nil {
		if sock, serr := drv.RealtimeControlSocket(vmID); serr == nil {
			ctrlSock = sock
		}
	}
	sess, err := hub.EnsureSession(vmID, ctrlSock, &mobileTouchDriver{vmID: vmID, drv: drv})
	if err != nil {
		return nil, nil, err
	}
	return hub, sess, nil
}

type realtimeTarget struct {
	vmID       string
	label      string
	leaseKey   string
	handoffKey string
	stopped    bool
}

func (s *Server) resolveRealtimeTarget(target, account string, requireRunning bool) (realtimeTarget, error) {
	resolveAPK := func() (realtimeTarget, error) {
		t, aerr := s.resolveAPKTarget(target, account)
		if aerr != nil {
			return realtimeTarget{}, aerr
		}
		stopped := !t.App.Running
		vmID := s.apkHostVMID(t.Package)
		if t.Account != nil {
			stopped = t.Account.State == "stopped"
			if t.Account.ID != "" {
				vmID = t.Account.ID
			}
		}
		if requireRunning {
			if _, cerr := s.apkTargetControl(t); cerr != nil {
				return realtimeTarget{}, cerr
			}
		}
		return realtimeTarget{
			vmID:       vmID,
			label:      t.Label,
			leaseKey:   t.LeaseKey,
			handoffKey: t.HandoffKey,
			stopped:    stopped,
		}, nil
	}
	if account != "" {
		return resolveAPK()
	}
	if s.APK != nil {
		tgt, aerr := resolveAPK()
		if aerr == nil {
			return tgt, nil
		}
		// Only fall through to Mobile devices if no APK matched by name/package.
		var ae *apperr.Error
		if !errors.As(aerr, &ae) || ae.Code != "api_not_found" {
			return realtimeTarget{}, aerr
		}
	}
	if s.Mobile == nil {
		return realtimeTarget{}, apperr.New("mobile_unavailable", "mobile backend not configured")
	}
	d, err := s.device(target)
	if err != nil {
		return realtimeTarget{}, err
	}
	if requireRunning {
		if _, err = s.control(d); err != nil {
			return realtimeTarget{}, err
		}
	}
	return realtimeTarget{
		vmID:       d.ID,
		label:      d.Name,
		leaseKey:   "device:" + d.ID,
		handoffKey: "device:" + d.ID,
		stopped:    d.State == "stopped",
	}, nil
}

func (s *Server) checkRealtimeAccess(ctx context.Context, tgt realtimeTarget, readOnly bool) error {
	if sid := mcpSession(ctx); sid != "" {
		owner := "mcp:" + sid
		if o := (&s.leases).ownerOf(tgt.leaseKey); o != "" && o != owner {
			if tgt.stopped && strings.HasPrefix(o, "mcp:") {
				(&s.leases).releaseFor(tgt.leaseKey, o)
			} else {
				code := "device_busy"
				if strings.HasPrefix(tgt.leaseKey, "apk") {
					code = "apk_busy"
				}
				return apperr.Newf(code, "%q is held by another agent session", tgt.label).Safe()
			}
		}
	}
	if !readOnly {
		if h, ok := (&s.handoffs).active(tgt.handoffKey); ok {
			return apperr.Newf("human_takeover", "%q is handed off to the user (%s); wait for them to finish or call resume_from_human", tgt.label, h.Reason).Safe()
		}
	}
	return nil
}

// mobileStreamWS handles GET /v1/mobile/{id}/stream WebSocket connections,
// streaming HUD FrameEvent updates and accepting ping / barge_in_cancel commands.
func (s *Server) mobileStreamWS(w http.ResponseWriter, r *http.Request) {
	rawID := r.PathValue("id")
	tgt, err := s.resolveRealtimeTarget(rawID, "", false)
	if err != nil {
		status := actStatus(err)
		var ae *apperr.Error
		if errors.As(err, &ae) && (ae.Code == "api_not_found" || ae.Code == "mobile_not_found" || ae.Code == "apk_account_not_found") {
			status = http.StatusNotFound
		}
		writeErr(w, status, err)
		return
	}
	hub, sess, err := s.ensureRealtimeSession(tgt.vmID)
	if err != nil {
		writeErr(w, http.StatusInternalServerError, err)
		return
	}

	conn, err := websocket.Accept(w, r, nil)
	if err != nil {
		return
	}
	defer conn.CloseNow()

	ctx, cancel := context.WithCancel(r.Context())
	defer cancel()

	var writeMu sync.Mutex
	writeMsg := func(v any) error {
		payload, merr := json.Marshal(v)
		if merr != nil {
			return merr
		}
		writeMu.Lock()
		defer writeMu.Unlock()
		wctx, wcancel := context.WithTimeout(ctx, 5*time.Second)
		defer wcancel()
		return conn.Write(wctx, websocket.MessageText, payload)
	}

	evCh, unsub := sess.Subscribe()
	defer unsub()

	go func() {
		for {
			select {
			case <-ctx.Done():
				return
			case ev, ok := <-evCh:
				if !ok {
					return
				}
				if len(ev.ChangedZones) == 0 && !ev.PopupAlert {
					continue
				}
				if werr := writeMsg(ev); werr != nil {
					cancel()
					return
				}
			}
		}
	}()

	wsSession := strings.TrimSpace(r.URL.Query().Get("session"))
	for {
		_, data, rerr := conn.Read(ctx)
		if rerr != nil {
			cancel()
			return
		}
		var cmd struct {
			Cmd  string `json:"cmd"`
			Mode string `json:"mode"`
		}
		if uerr := json.Unmarshal(data, &cmd); uerr != nil {
			_ = writeMsg(map[string]any{"ok": false, "error": "invalid json"})
			continue
		}
		switch cmd.Cmd {
		case "ping":
			_ = writeMsg(map[string]any{
				"ok":          true,
				"cmd":         "ping",
				"state_epoch": sess.Actuator.StateEpoch(),
			})
		case "barge_in_cancel":
			if h, ok := (&s.handoffs).active(tgt.handoffKey); ok {
				_ = writeMsg(map[string]any{"ok": false, "cmd": "barge_in_cancel", "error": "human_takeover: " + h.Reason})
				continue
			}
			if owner := (&s.leases).ownerOf(tgt.leaseKey); owner != "" {
				if wsSession == "" || (owner != wsSession && owner != "mcp:"+wsSession && owner != "http:"+wsSession) {
					_ = writeMsg(map[string]any{"ok": false, "cmd": "barge_in_cancel", "error": "held by another session"})
					continue
				}
			}
			mode := cmd.Mode
			if mode == "" {
				mode = "ACTION_CANCEL"
			}
			elapsedMS, cerr := sess.Actuator.BargeInCancel(mode)
			hub.Metrics.BargeInCount.Add(1)
			resp := map[string]any{
				"ok":          cerr == nil,
				"cmd":         "barge_in_cancel",
				"mode":        mode,
				"elapsed_ms":  elapsedMS,
				"state_epoch": sess.Actuator.StateEpoch(),
			}
			if cerr != nil {
				resp["error"] = cerr.Error()
			}
			_ = writeMsg(resp)
		default:
			_ = writeMsg(map[string]any{"ok": false, "error": "unknown cmd: " + cmd.Cmd})
		}
	}
}

type vmSubscribeInput struct {
	Target  string `json:"target" jsonschema:"VM ID, device name, or APK name"`
	Account string `json:"account,omitempty" jsonschema:"Optional account name for APK target resolution"`
}

type vmSubscribeOutput struct {
	VMID         string             `json:"vm_id"`
	StreamURL    string             `json:"stream_url"`
	StateEpoch   uint64             `json:"state_epoch"`
	Seq          uint64             `json:"seq"`
	ZoneHashes   map[string]uint64  `json:"zone_hashes"`
	RedBadges    map[string]float32 `json:"red_badges,omitempty"`
	ChangedZones []string           `json:"changed_zones,omitempty"`
	PopupAlert   bool               `json:"popup_alert"`
}

type vmExecuteChunkInput struct {
	Target          string               `json:"target" jsonschema:"VM ID, device name, or APK name"`
	Account         string               `json:"account,omitempty" jsonschema:"Optional account name for APK target resolution"`
	ExpectedEpoch   uint64               `json:"expected_epoch,omitempty" jsonschema:"Expected actuator state epoch; 0 skips epoch check"`
	AbortOnMismatch bool                 `json:"abort_on_mismatch,omitempty" jsonschema:"Abort chunk if state epoch mismatches"`
	Steps           []realtime.ChunkStep `json:"steps" jsonschema:"1 to 6 atomic touch/wait primitives"`
}

type vmExecuteChunkOutput struct {
	VMID        string  `json:"vm_id"`
	Completed   int     `json:"completed"`
	Aborted     bool    `json:"aborted"`
	AbortReason string  `json:"abort_reason,omitempty"`
	StateEpoch  uint64  `json:"state_epoch"`
	ElapsedMS   float64 `json:"elapsed_ms"`
}

type vmBargeInInput struct {
	Target  string `json:"target" jsonschema:"VM ID, device name, or APK name"`
	Account string `json:"account,omitempty" jsonschema:"Optional account name for APK target resolution"`
	Mode    string `json:"mode,omitempty" jsonschema:"Cancel mode (default ACTION_CANCEL)"`
}

type vmBargeInOutput struct {
	VMID       string  `json:"vm_id"`
	Mode       string  `json:"mode"`
	ElapsedMS  float64 `json:"elapsed_ms"`
	StateEpoch uint64  `json:"state_epoch"`
}

type hiveMindCompileInput struct {
	Name         string   `json:"name" jsonschema:"Skill name"`
	AppPackage   string   `json:"app_package,omitempty" jsonschema:"Android app package name"`
	SourceTarget string   `json:"source_target" jsonschema:"Source VM ID, device name, or APK name"`
	Account      string   `json:"account,omitempty" jsonschema:"Optional account name for APK target resolution"`
	Limit        int      `json:"limit,omitempty" jsonschema:"Max recent receipts to compile (default 20)"`
	Tips         []string `json:"tips,omitempty" jsonschema:"Optional skill tips"`
}

type hiveMindCompileOutput struct {
	SkillID    string `json:"skill_id"`
	Name       string `json:"name"`
	AppPackage string `json:"app_package"`
	Version    int    `json:"version"`
	StepsCount int    `json:"steps_count"`
}

type hiveMindRunInput struct {
	SkillID string   `json:"skill_id" jsonschema:"Compiled SkillCapsule ID"`
	Targets []string `json:"targets" jsonschema:"Target VMs, devices, or APKs"`
	Account string   `json:"account,omitempty" jsonschema:"Optional account name for APK target resolution"`
}

type hiveMindRunTargetResult struct {
	Target       string  `json:"target"`
	VMID         string  `json:"vm_id,omitempty"`
	Completed    int     `json:"completed"`
	FallbackUsed int     `json:"fallback_used"`
	ElapsedMS    float64 `json:"elapsed_ms"`
	Error        string  `json:"error,omitempty"`
}

type hiveMindRunOutput struct {
	SkillID         string                    `json:"skill_id"`
	Results         []hiveMindRunTargetResult `json:"results"`
	MedianLatencyMS float64                   `json:"median_latency_ms"`
}

func (s *Server) addRealtimeTools(srv *mcp.Server) {
	no := false
	mcp.AddTool(srv, &mcp.Tool{
		Name:        "vm_subscribe_events",
		Description: "Snapshot current HUD zone hashes for a VM and return its realtime WebSocket event stream URL.",
		Annotations: &mcp.ToolAnnotations{ReadOnlyHint: true, OpenWorldHint: &yes},
	}, func(ctx context.Context, req *mcp.CallToolRequest, in vmSubscribeInput) (*mcp.CallToolResult, vmSubscribeOutput, error) {
		if req != nil && req.Session != nil {
			ctx = withMCPSession(ctx, req.Session.ID())
		}
		ctx, cancel := context.WithTimeout(ctx, toolTimeoutFor("vm_subscribe_events"))
		defer cancel()
		start := time.Now()
		tgt, err := s.resolveRealtimeTarget(in.Target, in.Account, true)
		if err != nil {
			return nil, vmSubscribeOutput{}, retryHint(err)
		}
		if err := s.checkRealtimeAccess(ctx, tgt, true); err != nil {
			return nil, vmSubscribeOutput{}, retryHint(err)
		}
		_, sess, err := s.ensureRealtimeSession(tgt.vmID)
		if err != nil {
			return nil, vmSubscribeOutput{}, err
		}
		ev := sess.SnapshotEvent()
		// Give a newly-started SHM subscriber up to 250ms to ingest its initial frame.
		for deadline := time.Now().Add(250 * time.Millisecond); ev.Seq == 0 && time.Now().Before(deadline); {
			select {
			case <-ctx.Done():
				return nil, vmSubscribeOutput{}, ctx.Err()
			case <-time.After(15 * time.Millisecond):
			}
			ev = sess.SnapshotEvent()
		}
		s.log.Info("mcp", "tool", "vm_subscribe_events", "vm", tgt.vmID, "ms", time.Since(start).Milliseconds(), "ok", true)
		return nil, vmSubscribeOutput{
			VMID:         tgt.vmID,
			StreamURL:    fmt.Sprintf("ws://127.0.0.1:%d/v1/mobile/%s/stream", s.port, url.PathEscape(tgt.vmID)),
			StateEpoch:   sess.Actuator.StateEpoch(),
			Seq:          ev.Seq,
			ZoneHashes:   ev.ZoneHashes,
			RedBadges:    ev.RedBadges,
			ChangedZones: ev.ChangedZones,
			PopupAlert:   ev.PopupAlert,
		}, nil
	})

	mcp.AddTool(srv, &mcp.Tool{
		Name:        "vm_execute_chunk",
		Description: "Execute 1-6 atomic touch/wait primitives via the realtime actuator with visual preconditions and per-step ledger receipts.",
		Annotations: &mcp.ToolAnnotations{ReadOnlyHint: false, DestructiveHint: &no, OpenWorldHint: &yes},
	}, func(ctx context.Context, req *mcp.CallToolRequest, in vmExecuteChunkInput) (*mcp.CallToolResult, vmExecuteChunkOutput, error) {
		if req != nil && req.Session != nil {
			ctx = withMCPSession(ctx, req.Session.ID())
		}
		ctx, cancel := context.WithTimeout(ctx, toolTimeoutFor("vm_execute_chunk"))
		defer cancel()
		start := time.Now()
		if len(in.Steps) == 0 || len(in.Steps) > 6 {
			return nil, vmExecuteChunkOutput{}, errors.New("steps must contain between 1 and 6 primitives")
		}
		tgt, err := s.resolveRealtimeTarget(in.Target, in.Account, true)
		if err != nil {
			return nil, vmExecuteChunkOutput{}, retryHint(err)
		}
		if err := s.checkRealtimeAccess(ctx, tgt, false); err != nil {
			return nil, vmExecuteChunkOutput{}, retryHint(err)
		}
		hub, sess, err := s.ensureRealtimeSession(tgt.vmID)
		if err != nil {
			return nil, vmExecuteChunkOutput{}, err
		}

		checkPrecond := func(step realtime.ChunkStep) bool {
			if step.PrecondZone == "" || step.PrecondHash == 0 {
				return true
			}
			ev := sess.SnapshotEvent()
			cur, ok := ev.ZoneHashes[step.PrecondZone]
			if !ok {
				return false
			}
			maxH := max(0, step.MaxHamming)
			return bits.OnesCount64(cur^step.PrecondHash) <= maxH
		}

		type stepTrace struct {
			preHash uint64
			preSeq  uint64
			start   time.Time
		}
		traces := make([]stepTrace, len(in.Steps))
		observer := func(stepIdx int, step realtime.ChunkStep, before bool, stepErr error) {
			if stepIdx < 0 || stepIdx >= len(traces) {
				return
			}
			if before {
				preEv := sess.SnapshotEvent()
				traces[stepIdx] = stepTrace{
					preHash: preEv.ZoneHashes[realtime.ZoneFullHUD],
					preSeq:  preEv.Seq,
					start:   time.Now(),
				}
				return
			}
			// Give the VM briefly (up to 40ms) to emit a fresh frame after an action when live.
			tr := traces[stepIdx]
			if tr.preSeq > 0 && sess.Ring != nil {
				for dl := time.Now().Add(40 * time.Millisecond); sess.Ring.LatestSeq() == tr.preSeq && time.Now().Before(dl); {
					time.Sleep(8 * time.Millisecond)
				}
			}
			postEv := sess.SnapshotEvent()
			actJSON, _ := json.Marshal(step)
			_ = hub.Ledger.AppendReceipt(realtime.Receipt{
				VMID:       tgt.vmID,
				Seq:        int64(postEv.Seq),
				StateEpoch: int64(sess.Actuator.StateEpoch()),
				ScreenHash: tr.preHash,
				ActionJSON: string(actJSON),
				PostHash:   postEv.ZoneHashes[realtime.ZoneFullHUD],
				OK:         stepErr == nil,
				ElapsedMS:  time.Since(tr.start).Milliseconds(),
			})
		}

		res := sess.Actuator.ExecuteChunkObserved(ctx, in.ExpectedEpoch, in.Steps, in.AbortOnMismatch, checkPrecond, observer)
		hub.Metrics.RecordS0(time.Duration(res.ElapsedMS * float64(time.Millisecond)))
		s.log.Info("mcp", "tool", "vm_execute_chunk", "vm", tgt.vmID, "completed", res.Completed, "aborted", res.Aborted, "ms", time.Since(start).Milliseconds(), "ok", !res.Aborted)
		return nil, vmExecuteChunkOutput{
			VMID:        tgt.vmID,
			Completed:   res.Completed,
			Aborted:     res.Aborted,
			AbortReason: res.AbortReason,
			StateEpoch:  res.StateEpoch,
			ElapsedMS:   res.ElapsedMS,
		}, nil
	})

	mcp.AddTool(srv, &mcp.Tool{
		Name:        "vm_barge_in_cancel",
		Description: "Immediately bump state epoch and cancel any active touch gesture on a VM.",
		Annotations: &mcp.ToolAnnotations{ReadOnlyHint: false, DestructiveHint: &no, OpenWorldHint: &yes},
	}, func(ctx context.Context, req *mcp.CallToolRequest, in vmBargeInInput) (*mcp.CallToolResult, vmBargeInOutput, error) {
		if req != nil && req.Session != nil {
			ctx = withMCPSession(ctx, req.Session.ID())
		}
		ctx, cancel := context.WithTimeout(ctx, toolTimeoutFor("vm_barge_in_cancel"))
		defer cancel()
		start := time.Now()
		tgt, err := s.resolveRealtimeTarget(in.Target, in.Account, true)
		if err != nil {
			return nil, vmBargeInOutput{}, retryHint(err)
		}
		if err := s.checkRealtimeAccess(ctx, tgt, false); err != nil {
			return nil, vmBargeInOutput{}, retryHint(err)
		}
		hub, sess, err := s.ensureRealtimeSession(tgt.vmID)
		if err != nil {
			return nil, vmBargeInOutput{}, err
		}
		mode := in.Mode
		if mode == "" {
			mode = "ACTION_CANCEL"
		}
		elapsedMS, err := sess.Actuator.BargeInCancel(mode)
		hub.Metrics.BargeInCount.Add(1)
		s.log.Info("mcp", "tool", "vm_barge_in_cancel", "vm", tgt.vmID, "ms", time.Since(start).Milliseconds(), "ok", err == nil)
		if err != nil {
			return nil, vmBargeInOutput{}, err
		}
		return nil, vmBargeInOutput{
			VMID:       tgt.vmID,
			Mode:       mode,
			ElapsedMS:  elapsedMS,
			StateEpoch: sess.Actuator.StateEpoch(),
		}, nil
	})

	mcp.AddTool(srv, &mcp.Tool{
		Name:        "hivemind_compile_skill",
		Description: "Prune no-ops/detours and compile recent successful ledger receipts from a source VM into a replayable HiveMind SkillCapsule.",
		Annotations: &mcp.ToolAnnotations{ReadOnlyHint: false, DestructiveHint: &no, OpenWorldHint: &yes},
	}, func(ctx context.Context, req *mcp.CallToolRequest, in hiveMindCompileInput) (*mcp.CallToolResult, hiveMindCompileOutput, error) {
		if req != nil && req.Session != nil {
			ctx = withMCPSession(ctx, req.Session.ID())
		}
		ctx, cancel := context.WithTimeout(ctx, toolTimeoutFor("hivemind_compile_skill"))
		defer cancel()
		start := time.Now()
		tgt, err := s.resolveRealtimeTarget(in.SourceTarget, in.Account, false)
		if err != nil {
			return nil, hiveMindCompileOutput{}, retryHint(err)
		}
		if err := s.checkRealtimeAccess(ctx, tgt, true); err != nil {
			return nil, hiveMindCompileOutput{}, retryHint(err)
		}
		hub, err := s.realtimeHub()
		if err != nil {
			return nil, hiveMindCompileOutput{}, err
		}
		limit := in.Limit
		if limit <= 0 {
			limit = 20
		}
		receipts, err := hub.Ledger.RecentReceipts(tgt.vmID, limit)
		if err != nil {
			return nil, hiveMindCompileOutput{}, err
		}
		cap, err := hub.HiveMind.PruneAndCompile(ctx, in.Name, in.AppPackage, receipts, in.Tips, nil)
		if err != nil {
			// Fall back to raw receipts only when all frames were mock/unhashed (hash == 0).
			allZero := len(receipts) > 0
			for _, r := range receipts {
				if r.ScreenHash != 0 || r.PostHash != 0 {
					allZero = false
					break
				}
			}
			if allZero {
				cap, err = hub.HiveMind.CompileFromReceipts(in.Name, in.AppPackage, receipts, in.Tips)
			}
			if err != nil {
				return nil, hiveMindCompileOutput{}, err
			}
		}
		s.log.Info("mcp", "tool", "hivemind_compile_skill", "vm", tgt.vmID, "skill", cap.ID, "steps", len(cap.Steps), "ms", time.Since(start).Milliseconds(), "ok", true)
		return nil, hiveMindCompileOutput{
			SkillID:    cap.ID,
			Name:       cap.Name,
			AppPackage: cap.AppPackage,
			Version:    cap.Version,
			StepsCount: len(cap.Steps),
		}, nil
	})

	mcp.AddTool(srv, &mcp.Tool{
		Name:        "hivemind_run_skill",
		Description: "Execute a compiled HiveMind SkillCapsule concurrently across one or more target VMs (max 6 in flight).",
		Annotations: &mcp.ToolAnnotations{ReadOnlyHint: false, DestructiveHint: &no, OpenWorldHint: &yes},
	}, func(ctx context.Context, req *mcp.CallToolRequest, in hiveMindRunInput) (*mcp.CallToolResult, hiveMindRunOutput, error) {
		if req != nil && req.Session != nil {
			ctx = withMCPSession(ctx, req.Session.ID())
		}
		ctx, cancel := context.WithTimeout(ctx, toolTimeoutFor("hivemind_run_skill"))
		defer cancel()
		start := time.Now()
		if in.SkillID == "" {
			return nil, hiveMindRunOutput{}, errors.New("skill_id is required")
		}
		if len(in.Targets) == 0 {
			return nil, hiveMindRunOutput{}, errors.New("at least one target is required")
		}
		hub, err := s.realtimeHub()
		if err != nil {
			return nil, hiveMindRunOutput{}, err
		}

		// Resolve & deduplicate by vmID before fan-out so two aliases of the same VM never collide.
		type workItem struct {
			idx    int
			target string
			tgt    realtimeTarget
			err    error
		}
		results := make([]hiveMindRunTargetResult, 0, len(in.Targets))
		seenVM := make(map[string]bool, len(in.Targets))
		var work []workItem
		for _, target := range in.Targets {
			tgt, rerr := s.resolveRealtimeTarget(target, in.Account, true)
			if rerr == nil {
				if seenVM[tgt.vmID] {
					continue
				}
				seenVM[tgt.vmID] = true
				rerr = s.checkRealtimeAccess(ctx, tgt, false)
			}
			idx := len(results)
			results = append(results, hiveMindRunTargetResult{Target: target, VMID: tgt.vmID})
			work = append(work, workItem{idx: idx, target: target, tgt: tgt, err: rerr})
		}

		sem := make(chan struct{}, 6)
		var wg sync.WaitGroup
		for _, item := range work {
			if item.err != nil {
				results[item.idx].Error = item.err.Error()
				continue
			}
			wg.Add(1)
			go func(w workItem) {
				defer wg.Done()
				sem <- struct{}{}
				defer func() { <-sem }()

				res := results[w.idx]
				_, sess, serr := s.ensureRealtimeSession(w.tgt.vmID)
				if serr != nil {
					res.Error = serr.Error()
					results[w.idx] = res
					return
				}
				completed, fbUsed, elapsedMS, runErr := hub.HiveMind.RunSkill(
					ctx,
					in.SkillID,
					&sessionSkillPerceptor{sess: sess},
					&sessionSkillActuator{sess: sess},
					nil,
				)
				res.Completed = completed
				res.FallbackUsed = fbUsed
				res.ElapsedMS = elapsedMS
				if runErr != nil {
					res.Error = runErr.Error()
				} else {
					hub.Metrics.RecordS0(time.Duration(elapsedMS * float64(time.Millisecond)))
				}
				results[w.idx] = res
			}(item)
		}
		wg.Wait()

		latencies := make([]float64, 0, len(results))
		for _, r := range results {
			if r.ElapsedMS > 0 {
				latencies = append(latencies, r.ElapsedMS)
			}
		}
		slices.Sort(latencies)
		var median float64
		if n := len(latencies); n > 0 {
			if n%2 == 1 {
				median = latencies[n/2]
			} else {
				median = (latencies[n/2-1] + latencies[n/2]) / 2.0
			}
		}
		s.log.Info("mcp", "tool", "hivemind_run_skill", "skill", in.SkillID, "targets", len(results), "ms", time.Since(start).Milliseconds(), "ok", true)
		return nil, hiveMindRunOutput{
			SkillID:         in.SkillID,
			Results:         results,
			MedianLatencyMS: median,
		}, nil
	})
}

type sessionSkillPerceptor struct {
	sess *realtime.VMSession
}

func (p *sessionSkillPerceptor) ZoneHash(_ context.Context, zone string, _, _, _, _ float64) (uint64, error) {
	ev := p.sess.SnapshotEvent()
	if zone == "" || zone == "full" {
		zone = realtime.ZoneFullHUD
	}
	h, ok := ev.ZoneHashes[zone]
	if !ok {
		return 0, fmt.Errorf("unknown zone %q", zone)
	}
	return h, nil
}

func (p *sessionSkillPerceptor) MatchTemplate(_ context.Context, tpl []byte, tplW, tplH int, normX, normY, normW, normH float64) (bool, error) {
	f, ok := p.sess.Ring.Latest()
	if !ok {
		return false, errors.New("no frames available")
	}
	roi := realtime.Rect{X: 0, Y: 0, W: f.Width, H: f.Height}
	if normW > 0 && normH > 0 {
		roi = realtime.Rect{
			X: int(normX * float64(f.Width)),
			Y: int(normY * float64(f.Height)),
			W: max(1, int(normW*float64(f.Width))),
			H: max(1, int(normH*float64(f.Height))),
		}
	}
	_, _, score := realtime.MatchTemplate(f.YPlane, f.Width, f.Height, roi, tpl, tplW, tplH)
	return score >= 0.80, nil
}

func (p *sessionSkillPerceptor) MatchOCR(_ context.Context, _ string, _, _, _, _ float64) (bool, error) {
	return false, realtime.ErrOCRUnavailable
}

type sessionSkillActuator struct {
	sess *realtime.VMSession
}

func (a *sessionSkillActuator) ExecuteStep(ctx context.Context, step realtime.ChunkStep) error {
	res := a.sess.Actuator.ExecuteChunk(ctx, 0, []realtime.ChunkStep{step}, false, nil)
	if res.Aborted {
		return errors.New(res.AbortReason)
	}
	return nil
}
