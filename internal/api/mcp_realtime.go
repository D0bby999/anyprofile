// SPDX-License-Identifier: AGPL-3.0-or-later

package api

import (
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"math/bits"
	"net/http"
	"os"
	"path/filepath"
	"slices"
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
	dir := filepath.Join(os.TempDir(), "anyprofile-realtime")
	hub, err := realtime.NewHub(dir)
	if err != nil {
		hub, err = realtime.NewHub("")
		if err != nil {
			return nil, err
		}
	}
	s.Realtime = hub
	return s.Realtime, nil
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

func (s *Server) resolveRealtimeVM(target, account string) (vmID string, dev DeviceControl, err error) {
	resolveAPK := func() (string, DeviceControl, error) {
		t, aerr := s.resolveAPKTarget(target, account)
		if aerr != nil {
			return "", nil, aerr
		}
		d, cerr := s.apkTargetControl(t)
		if cerr != nil {
			return "", nil, cerr
		}
		id := t.TraceID
		if t.Account != nil && t.Account.ID != "" {
			id = t.Account.ID
		}
		return id, d, nil
	}
	if account != "" {
		return resolveAPK()
	}
	if s.APK != nil {
		if id, d, aerr := resolveAPK(); aerr == nil {
			return id, d, nil
		}
	}
	if s.Mobile == nil {
		return "", nil, apperr.New("mobile_unavailable", "mobile backend not configured")
	}
	d, err := s.device(target)
	if err != nil {
		return "", nil, err
	}
	dev, err = s.control(d)
	if err != nil {
		return "", nil, err
	}
	return d.ID, dev, nil
}

// mobileStreamWS handles GET /v1/mobile/{id}/stream WebSocket connections,
// streaming HUD FrameEvent updates and accepting ping / barge_in_cancel commands.
func (s *Server) mobileStreamWS(w http.ResponseWriter, r *http.Request) {
	vmID := r.PathValue("id")
	hub, sess, err := s.ensureRealtimeSession(vmID)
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
		return conn.Write(ctx, websocket.MessageText, payload)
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
	Steps           []realtime.ChunkStep `json:"steps" jsonschema:"2 to 6 atomic touch/wait primitives"`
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
	mcp.AddTool(srv, &mcp.Tool{
		Name:        "vm_subscribe_events",
		Description: "Snapshot current HUD zone hashes for a VM and return its realtime WebSocket event stream URL.",
	}, func(_ context.Context, _ *mcp.CallToolRequest, in vmSubscribeInput) (*mcp.CallToolResult, vmSubscribeOutput, error) {
		vmID, _, err := s.resolveRealtimeVM(in.Target, in.Account)
		if err != nil {
			return nil, vmSubscribeOutput{}, err
		}
		_, sess, err := s.ensureRealtimeSession(vmID)
		if err != nil {
			return nil, vmSubscribeOutput{}, err
		}
		ev := sess.SnapshotEvent()
		// Give a newly-started SHM subscriber up to 250ms to ingest its initial frame.
		for deadline := time.Now().Add(250 * time.Millisecond); ev.Seq == 0 && time.Now().Before(deadline); {
			time.Sleep(15 * time.Millisecond)
			ev = sess.SnapshotEvent()
		}
		return nil, vmSubscribeOutput{
			VMID:         vmID,
			StreamURL:    fmt.Sprintf("ws://127.0.0.1:%d/v1/mobile/%s/stream", s.port, vmID),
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
		Description: "Execute 2-6 atomic touch/wait primitives via the realtime actuator with visual preconditions and ledger receipts.",
	}, func(ctx context.Context, _ *mcp.CallToolRequest, in vmExecuteChunkInput) (*mcp.CallToolResult, vmExecuteChunkOutput, error) {
		if len(in.Steps) == 0 || len(in.Steps) > 6 {
			return nil, vmExecuteChunkOutput{}, errors.New("steps must contain between 1 and 6 primitives")
		}
		vmID, _, err := s.resolveRealtimeVM(in.Target, in.Account)
		if err != nil {
			return nil, vmExecuteChunkOutput{}, err
		}
		hub, sess, err := s.ensureRealtimeSession(vmID)
		if err != nil {
			return nil, vmExecuteChunkOutput{}, err
		}

		preEv := sess.SnapshotEvent()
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

		res := sess.Actuator.ExecuteChunk(ctx, in.ExpectedEpoch, in.Steps, in.AbortOnMismatch, checkPrecond)
		postEv := sess.SnapshotEvent()

		perStepMS := int64(res.ElapsedMS)
		if res.Completed > 0 {
			perStepMS = int64(res.ElapsedMS / float64(res.Completed))
		}
		for i := 0; i < res.Completed && i < len(in.Steps); i++ {
			actJSON, _ := json.Marshal(in.Steps[i])
			_ = hub.Ledger.AppendReceipt(realtime.Receipt{
				VMID:       vmID,
				Seq:        int64(postEv.Seq),
				StateEpoch: int64(res.StateEpoch),
				ScreenHash: preEv.ZoneHashes[realtime.ZoneFullHUD],
				ActionJSON: string(actJSON),
				PostHash:   postEv.ZoneHashes[realtime.ZoneFullHUD],
				OK:         true,
				ElapsedMS:  perStepMS,
			})
		}
		if res.Aborted && res.Completed < len(in.Steps) {
			actJSON, _ := json.Marshal(in.Steps[res.Completed])
			_ = hub.Ledger.AppendReceipt(realtime.Receipt{
				VMID:       vmID,
				Seq:        int64(postEv.Seq),
				StateEpoch: int64(res.StateEpoch),
				ScreenHash: preEv.ZoneHashes[realtime.ZoneFullHUD],
				ActionJSON: string(actJSON),
				PostHash:   postEv.ZoneHashes[realtime.ZoneFullHUD],
				OK:         false,
				ElapsedMS:  int64(res.ElapsedMS),
			})
		}

		hub.Metrics.RecordS0(time.Duration(res.ElapsedMS * float64(time.Millisecond)))
		return nil, vmExecuteChunkOutput{
			VMID:        vmID,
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
	}, func(_ context.Context, _ *mcp.CallToolRequest, in vmBargeInInput) (*mcp.CallToolResult, vmBargeInOutput, error) {
		vmID, _, err := s.resolveRealtimeVM(in.Target, in.Account)
		if err != nil {
			return nil, vmBargeInOutput{}, err
		}
		hub, sess, err := s.ensureRealtimeSession(vmID)
		if err != nil {
			return nil, vmBargeInOutput{}, err
		}
		mode := in.Mode
		if mode == "" {
			mode = "ACTION_CANCEL"
		}
		elapsedMS, err := sess.Actuator.BargeInCancel(mode)
		hub.Metrics.BargeInCount.Add(1)
		if err != nil {
			return nil, vmBargeInOutput{}, err
		}
		return nil, vmBargeInOutput{
			VMID:       vmID,
			Mode:       mode,
			ElapsedMS:  elapsedMS,
			StateEpoch: sess.Actuator.StateEpoch(),
		}, nil
	})

	mcp.AddTool(srv, &mcp.Tool{
		Name:        "hivemind_compile_skill",
		Description: "Compile recent successful ledger receipts from a source VM into a replayable HiveMind SkillCapsule.",
	}, func(_ context.Context, _ *mcp.CallToolRequest, in hiveMindCompileInput) (*mcp.CallToolResult, hiveMindCompileOutput, error) {
		vmID, _, err := s.resolveRealtimeVM(in.SourceTarget, in.Account)
		if err != nil {
			return nil, hiveMindCompileOutput{}, err
		}
		hub, err := s.realtimeHub()
		if err != nil {
			return nil, hiveMindCompileOutput{}, err
		}
		limit := in.Limit
		if limit <= 0 {
			limit = 20
		}
		receipts, err := hub.Ledger.RecentReceipts(vmID, limit)
		if err != nil {
			return nil, hiveMindCompileOutput{}, err
		}
		cap, err := hub.HiveMind.CompileFromReceipts(in.Name, in.AppPackage, receipts, in.Tips)
		if err != nil {
			return nil, hiveMindCompileOutput{}, err
		}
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
		Description: "Execute a compiled HiveMind SkillCapsule concurrently across one or more target VMs.",
	}, func(ctx context.Context, _ *mcp.CallToolRequest, in hiveMindRunInput) (*mcp.CallToolResult, hiveMindRunOutput, error) {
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

		results := make([]hiveMindRunTargetResult, len(in.Targets))
		var wg sync.WaitGroup
		for i, target := range in.Targets {
			wg.Add(1)
			go func(idx int, tgt string) {
				defer wg.Done()
				res := hiveMindRunTargetResult{Target: tgt}
				vmID, _, rerr := s.resolveRealtimeVM(tgt, in.Account)
				if rerr != nil {
					res.Error = rerr.Error()
					results[idx] = res
					return
				}
				res.VMID = vmID
				_, sess, serr := s.ensureRealtimeSession(vmID)
				if serr != nil {
					res.Error = serr.Error()
					results[idx] = res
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
				results[idx] = res
			}(i, target)
		}
		wg.Wait()

		latencies := make([]float64, 0, len(results))
		for _, r := range results {
			latencies = append(latencies, r.ElapsedMS)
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
