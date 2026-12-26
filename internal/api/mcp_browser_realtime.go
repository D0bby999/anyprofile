// SPDX-License-Identifier: AGPL-3.0-or-later

package api

import (
	"bytes"
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"image"
	"image/jpeg"
	"math"
	"math/bits"
	"slices"
	"strconv"
	"strings"
	"sync"
	"time"

	"github.com/D0bby999/anyprofile/internal/agent"
	"github.com/D0bby999/anyprofile/internal/apperr"
	"github.com/D0bby999/anyprofile/internal/automation"
	"github.com/D0bby999/anyprofile/internal/mobile/realtime"
	"github.com/modelcontextprotocol/go-sdk/mcp"
)

// processBrowserScreenshot decodes a JPEG screenshot, optionally crops to region
// (scaling CSS viewport coords to image pixels when vw>0 && vh>0), computes a
// 64-bit dHash (8x9 grayscale grid, 16-char hex), and skips re-encoding when
// ifChanged is set and the Hamming distance from sinceHash is <= 2.
func processBrowserScreenshot(rawJPEG []byte, vw, vh int, region *realtime.Rect, ifChanged bool, sinceHash string, quality int) (outJPEG []byte, hashHex string, changed bool, err error) {
	img, err := jpeg.Decode(bytes.NewReader(rawJPEG))
	if err != nil {
		return nil, "", false, fmt.Errorf("decode jpeg: %w", err)
	}

	cropped := false
	if region != nil && region.W > 0 && region.H > 0 {
		b := img.Bounds()
		sx, sy := 1.0, 1.0
		if vw > 0 && vh > 0 {
			sx = float64(b.Dx()) / float64(vw)
			sy = float64(b.Dy()) / float64(vh)
		}
		x0 := b.Min.X + int(math.Round(float64(region.X)*sx))
		y0 := b.Min.Y + int(math.Round(float64(region.Y)*sy))
		x1 := b.Min.X + int(math.Round(float64(region.X+region.W)*sx))
		y1 := b.Min.Y + int(math.Round(float64(region.Y+region.H)*sy))

		x0 = max(b.Min.X, min(x0, b.Max.X-1))
		y0 = max(b.Min.Y, min(y0, b.Max.Y-1))
		x1 = max(x0+1, min(x1, b.Max.X))
		y1 = max(y0+1, min(y1, b.Max.Y))

		img = cropImage(img, image.Rect(x0, y0, x1, y1))
		cropped = true
	}

	hash := computeDHash64(img)
	hashHex = fmt.Sprintf("%016x", hash)

	if ifChanged && sinceHash != "" {
		if prev, perr := strconv.ParseUint(strings.TrimPrefix(strings.TrimSpace(sinceHash), "0x"), 16, 64); perr == nil {
			if bits.OnesCount64(hash^prev) <= 2 {
				return nil, hashHex, false, nil
			}
		}
	}

	if !cropped && quality <= 0 {
		return rawJPEG, hashHex, true, nil
	}

	q := quality
	if q <= 0 {
		q = 75
	} else if q > 100 {
		q = 100
	}
	var buf bytes.Buffer
	if err := jpeg.Encode(&buf, img, &jpeg.Options{Quality: q}); err != nil {
		return nil, hashHex, true, fmt.Errorf("encode jpeg: %w", err)
	}
	return buf.Bytes(), hashHex, true, nil
}

func cropImage(src image.Image, r image.Rectangle) image.Image {
	type subImager interface {
		SubImage(r image.Rectangle) image.Image
	}
	if si, ok := src.(subImager); ok {
		return si.SubImage(r)
	}
	dst := image.NewRGBA(image.Rect(0, 0, r.Dx(), r.Dy()))
	for y := range r.Dy() {
		for x := range r.Dx() {
			dst.Set(x, y, src.At(r.Min.X+x, r.Min.Y+y))
		}
	}
	return dst
}

// computeDHash64 computes a 64-bit difference hash on an 8x9 grayscale grid.
func computeDHash64(img image.Image) uint64 {
	b := img.Bounds()
	w, h := b.Dx(), b.Dy()
	if w <= 0 || h <= 0 {
		return 0
	}
	const cols, rows = 8, 9
	var lum [rows][cols]uint32
	for ry := range rows {
		y := b.Min.Y + (ry*h)/rows
		for rx := range cols {
			x := b.Min.X + (rx*w)/cols
			r, g, bl, _ := img.At(x, y).RGBA()
			lum[ry][rx] = (299*r + 587*g + 114*bl) / 1000
		}
	}
	var hash uint64
	var bit uint
	for ry := range rows - 1 {
		for rx := range cols {
			if lum[ry][rx] < lum[ry+1][rx] {
				hash |= 1 << bit
			}
			bit++
		}
	}
	return hash
}

type browserCancelEntry struct {
	epoch  uint64
	cancel context.CancelFunc
	active bool
}

type browserCancelRegistry struct {
	mu      sync.Mutex
	entries map[string]*browserCancelEntry
}

var browserCancels = &browserCancelRegistry{
	entries: make(map[string]*browserCancelEntry),
}

func (r *browserCancelRegistry) begin(profileID string, parent context.Context) (context.Context, uint64, func()) {
	r.mu.Lock()
	e, ok := r.entries[profileID]
	if !ok {
		e = &browserCancelEntry{}
		r.entries[profileID] = e
	}
	if e.active && e.cancel != nil {
		e.cancel()
	}
	e.epoch++
	epoch := e.epoch
	ctx, cancel := context.WithCancel(parent)
	e.cancel = cancel
	e.active = true
	r.mu.Unlock()

	done := func() {
		cancel()
		r.mu.Lock()
		if cur, ok := r.entries[profileID]; ok && cur.epoch == epoch {
			cur.active = false
			cur.cancel = nil
		}
		r.mu.Unlock()
	}
	return ctx, epoch, done
}

func browserCancelKey(profileID, tabID string) string {
	if tabID != "" {
		return profileID + ":" + tabID
	}
	return profileID
}

func (r *browserCancelRegistry) cancel(key string) (bool, uint64) {
	r.mu.Lock()
	defer r.mu.Unlock()
	e, ok := r.entries[key]
	if !ok {
		e = &browserCancelEntry{}
		r.entries[key] = e
	}
	wasActive := e.active
	if e.cancel != nil {
		e.cancel()
		e.cancel = nil
	}
	e.active = false
	e.epoch++
	return wasActive, e.epoch
}

func (r *browserCancelRegistry) cancelPrefix(profileID string) (bool, uint64) {
	r.mu.Lock()
	defer r.mu.Unlock()
	prefix := profileID + ":"
	matched := false
	wasActive := false
	var maxEpoch uint64
	for k, e := range r.entries {
		if k != profileID && !strings.HasPrefix(k, prefix) {
			continue
		}
		matched = true
		if e.active {
			wasActive = true
		}
		if e.cancel != nil {
			e.cancel()
			e.cancel = nil
		}
		e.active = false
		e.epoch++
		if e.epoch > maxEpoch {
			maxEpoch = e.epoch
		}
	}
	if !matched {
		e := &browserCancelEntry{epoch: 1}
		r.entries[profileID] = e
		maxEpoch = 1
	}
	return wasActive, maxEpoch
}

func (r *browserCancelRegistry) epoch(key string) uint64 {
	r.mu.Lock()
	defer r.mu.Unlock()
	if e, ok := r.entries[key]; ok {
		return e.epoch
	}
	return 0
}

type browserChunkStep struct {
	Action    string  `json:"action" jsonschema:"click, click_text, click_at, type, press_key, scroll, navigate, wait_for, or sleep"`
	Ref       string  `json:"ref,omitempty" jsonschema:"Element ref for click or type"`
	Text      string  `json:"text,omitempty" jsonschema:"Text for click_text, type, or wait_for"`
	X         float64 `json:"x,omitempty" jsonschema:"X coordinate for click_at"`
	Y         float64 `json:"y,omitempty" jsonschema:"Y coordinate for click_at"`
	Key       string  `json:"key,omitempty" jsonschema:"Key name for press_key"`
	Direction string  `json:"direction,omitempty" jsonschema:"Scroll direction (up, down, left, right)"`
	Amount    int     `json:"amount,omitempty" jsonschema:"Scroll pixels (default 500)"`
	URL       string  `json:"url,omitempty" jsonschema:"Target URL for navigate"`
	WaitMS    int     `json:"wait_ms,omitempty" jsonschema:"Duration in ms for sleep or timeout for wait_for"`
}

type browserChunkIn struct {
	Profile           string             `json:"profile" jsonschema:"Browser profile name or ID"`
	Tab               string             `json:"tab,omitempty" jsonschema:"Optional tab ID"`
	Steps             []browserChunkStep `json:"steps" jsonschema:"1 to 15 chained browser actions"`
	ExpectedEpoch     uint64             `json:"expected_epoch,omitempty" jsonschema:"Expected barge-in epoch; 0 skips check"`
	ExpectURLContains string             `json:"expect_url_contains,omitempty" jsonschema:"Optional URL substring precondition"`
	HaltOnCaptcha     *bool              `json:"halt_on_captcha,omitempty" jsonschema:"Abort if a CAPTCHA/challenge is detected (default true)"`
	AbortOnMismatch   *bool              `json:"abort_on_mismatch,omitempty" jsonschema:"Abort chunk on error or precondition mismatch (default true)"`
	ReturnDiff        bool               `json:"return_diff,omitempty" jsonschema:"Return compact snapshot diff at end of chunk"`
}

func (in browserChunkIn) who() string { return in.Profile }

type browserChunkOut struct {
	Profile     string  `json:"profile"`
	Completed   int     `json:"completed"`
	Aborted     bool    `json:"aborted"`
	AbortReason string  `json:"abort_reason,omitempty"`
	StateEpoch  uint64  `json:"state_epoch,omitempty"`
	ElapsedMS   float64 `json:"elapsed_ms"`
	Diff        string  `json:"diff,omitempty"`
}

type browserBargeInIn struct {
	Profile string `json:"profile" jsonschema:"Browser profile name or ID"`
	Tab     string `json:"tab,omitempty" jsonschema:"Optional tab ID to cancel; defaults to your current session tab if set"`
}

func (in browserBargeInIn) who() string { return in.Profile }

type browserHiveMindIn struct {
	Profiles          []string           `json:"profiles" jsonschema:"1 to 20 browser profiles to fan out concurrently"`
	Steps             []browserChunkStep `json:"steps" jsonschema:"1 to 15 chained browser actions"`
	ExpectURLContains string             `json:"expect_url_contains,omitempty" jsonschema:"Optional URL substring precondition"`
	AbortOnMismatch   *bool              `json:"abort_on_mismatch,omitempty" jsonschema:"Abort a profile on first error or mismatch (default true)"`
}

func (browserHiveMindIn) who() string { return "" }

type browserHiveMindTargetResult struct {
	Profile     string  `json:"profile"`
	Completed   int     `json:"completed"`
	Aborted     bool    `json:"aborted"`
	AbortReason string  `json:"abort_reason,omitempty"`
	ElapsedMS   float64 `json:"elapsed_ms"`
}

func (s *Server) executeBrowserChunk(ctx context.Context, in browserChunkIn) browserChunkOut {
	start := time.Now()
	out := browserChunkOut{Profile: in.Profile}

	haltOnCaptcha := true
	if in.HaltOnCaptcha != nil {
		haltOnCaptcha = *in.HaltOnCaptcha
	}
	abortOnMismatch := true
	if in.AbortOnMismatch != nil {
		abortOnMismatch = *in.AbortOnMismatch
	}

	p, b, tab, err := s.sessionTab(ctx, in.Profile, in.Tab)
	if err != nil {
		out.Aborted = true
		out.AbortReason = err.Error()
		out.ElapsedMS = float64(time.Since(start).Microseconds()) / 1000.0
		return out
	}
	if (&s.leases).hasExclusiveProfileLease(p.ID) {
		out.Aborted = true
		out.AbortReason = fmt.Sprintf("%q is held by another session", p.Name)
		out.ElapsedMS = float64(time.Since(start).Microseconds()) / 1000.0
		return out
	}
	if h, ok := (&s.handoffs).active(p.ID); ok {
		out.Aborted = true
		out.AbortReason = fmt.Sprintf("human_takeover: %q is handed off to the user (%s)", p.Name, h.Reason)
		out.ElapsedMS = float64(time.Since(start).Microseconds()) / 1000.0
		return out
	}
	allowedOrigins := allowedOriginsFromCtx(ctx)

	cancelKey := browserCancelKey(p.ID, tab)
	if in.ExpectedEpoch != 0 {
		if cur := browserCancels.epoch(cancelKey); cur != in.ExpectedEpoch {
			out.StateEpoch = cur
			if abortOnMismatch {
				out.Aborted = true
				out.AbortReason = fmt.Sprintf("epoch mismatch: expected %d, got %d", in.ExpectedEpoch, cur)
				out.ElapsedMS = float64(time.Since(start).Microseconds()) / 1000.0
				return out
			}
		}
	}

	runCtx, epoch, done := browserCancels.begin(cancelKey, ctx)
	defer done()
	out.StateEpoch = epoch

	if in.ExpectURLContains != "" {
		tabs, terr := b.Tabs(runCtx)
		if terr != nil {
			out.Aborted = true
			out.AbortReason = "tabs check failed: " + terr.Error()
			out.ElapsedMS = float64(time.Since(start).Microseconds()) / 1000.0
			return out
		}
		matched := false
		for _, t := range tabs {
			if (tab == "" || t.ID == tab) && strings.Contains(t.URL, in.ExpectURLContains) {
				matched = true
				break
			}
		}
		if !matched && abortOnMismatch {
			out.Aborted = true
			out.AbortReason = fmt.Sprintf("url does not contain %q", in.ExpectURLContains)
			out.ElapsedMS = float64(time.Since(start).Microseconds()) / 1000.0
			return out
		}
	}

	var beforeSnap string
	if in.ReturnDiff {
		beforeSnap, _ = b.Snapshot(runCtx, tab, "")
	}

	// Hold foreground lock across contiguous interactive steps so another session on the
	// same profile cannot steal focus mid-sequence; release during passive waits.
	var (
		stepCtx  = runCtx
		fgUnlock func()
	)
	releaseFG := func() {
		if fgUnlock != nil {
			fgUnlock()
			fgUnlock = nil
			stepCtx = runCtx
		}
	}
	defer releaseFG()
	acquireFG := func() error {
		if fgUnlock != nil {
			return nil
		}
		lockedCtx, unlock, lerr := b.LockForeground(runCtx)
		if lerr != nil {
			return lerr
		}
		stepCtx = lockedCtx
		fgUnlock = unlock
		return nil
	}

	for i, step := range in.Steps {
		if runCtx.Err() != nil {
			out.Aborted = true
			out.AbortReason = "barge_in_cancelled"
			break
		}
		if haltOnCaptcha {
			if kind, err := b.Challenge(runCtx, tab); err == nil && kind != "" {
				out.Aborted = true
				out.AbortReason = "captcha_detected: " + kind
				break
			}
		}

		action := strings.ToLower(strings.TrimSpace(step.Action))
		var stepErr error
		switch action {
		case "click", "click_text", "click_at", "type", "press_key", "scroll":
			if stepErr = acquireFG(); stepErr != nil {
				break
			}
			switch action {
			case "click":
				_, stepErr = b.Click(stepCtx, tab, step.Ref)
			case "click_text":
				m, ferr := b.FindOne(stepCtx, tab, automation.Target{Text: step.Text})
				if ferr != nil {
					stepErr = ferr
				} else {
					_, stepErr = b.Click(stepCtx, tab, m.Ref)
				}
			case "click_at":
				_, stepErr = b.ClickAt(stepCtx, tab, step.X, step.Y, "left", false)
			case "type":
				val, _, verr := s.resolveSecretText(p.ID, s.tabURL(stepCtx, b, tab), step.Text)
				if verr != nil {
					stepErr = verr
				} else {
					_, stepErr = b.Type(stepCtx, tab, step.Ref, val, true, false)
				}
			case "press_key":
				_, stepErr = b.PressKey(stepCtx, tab, step.Key)
			case "scroll":
				pages := float64(step.Amount)
				if pages == 0 {
					pages = 1
				} else if pages > 10 || pages < -10 {
					pages = pages / 500.0
				}
				if strings.EqualFold(step.Direction, "up") && pages > 0 {
					pages = -pages
				}
				_, stepErr = b.Scroll(stepCtx, tab, step.Ref, pages)
			}
		case "navigate":
			releaseFG()
			if oerr := checkOriginAllowed(allowedOrigins, step.URL); oerr != nil {
				stepErr = oerr
				break
			}
			var nt agent.Tab
			nt, stepErr = b.Navigate(runCtx, tab, step.URL, "")
			if stepErr == nil {
				stepErr = checkOriginAllowed(allowedOrigins, nt.URL)
			}
		case "wait_for":
			releaseFG()
			timeout := time.Duration(step.WaitMS) * time.Millisecond
			if timeout <= 0 {
				timeout = 5 * time.Second
			} else if timeout > 30*time.Second {
				timeout = 30 * time.Second
			}
			_, stepErr = b.WaitFor(runCtx, tab, step.Text, false, "", timeout)
		case "sleep":
			releaseFG()
			ms := min(step.WaitMS, 30_000)
			dur := time.Duration(ms) * time.Millisecond
			if dur > 0 {
				timer := time.NewTimer(dur)
				select {
				case <-runCtx.Done():
					timer.Stop()
					stepErr = runCtx.Err()
				case <-timer.C:
				}
			}
		default:
			stepErr = fmt.Errorf("unknown step action %q", step.Action)
		}

		if stepErr != nil {
			if errors.Is(stepErr, context.Canceled) {
				out.Aborted = true
				out.AbortReason = "barge_in_cancelled"
				break
			}
			if abortOnMismatch {
				out.Aborted = true
				out.AbortReason = fmt.Sprintf("step %d (%s): %v", i+1, step.Action, stepErr)
				break
			}
			continue
		}
		out.Completed++
	}
	releaseFG()

	if in.ReturnDiff && ctx.Err() == nil {
		snapCtx, snapCancel := context.WithTimeout(ctx, 2*time.Second)
		afterSnap, serr := b.Snapshot(snapCtx, tab, "")
		snapCancel()
		if serr == nil {
			out.Diff = snapshotLineDiff(beforeSnap, afterSnap)
		}
	}

	elapsed := time.Since(start)
	out.ElapsedMS = float64(elapsed.Microseconds()) / 1000.0

	if hub, herr := s.realtimeHub(); herr == nil && hub != nil {
		if hub.Ledger != nil {
			actJSON, _ := json.Marshal(redactBrowserSteps(in.Steps))
			_ = hub.Ledger.AppendReceipt(realtime.Receipt{
				VMID:       "browser:" + p.ID,
				StateEpoch: int64(epoch),
				ActionJSON: string(actJSON),
				OK:         !out.Aborted,
				ElapsedMS:  elapsed.Milliseconds(),
			})
		}
		hub.Metrics.RecordS0(elapsed)
	}

	return out
}

func redactBrowserSteps(steps []browserChunkStep) []browserChunkStep {
	out := make([]browserChunkStep, len(steps))
	copy(out, steps)
	for i := range out {
		if strings.EqualFold(strings.TrimSpace(out[i].Action), "type") && out[i].Text != "" {
			if _, _, isVault := parseSecretPlaceholder(out[i].Text); !isVault {
				out[i].Text = "[redacted]"
			}
		}
	}
	return out
}

func snapshotLineDiff(before, after string) string {
	if before == after {
		return "(no change)"
	}
	oldSet := make(map[string]int)
	for _, line := range strings.Split(before, "\n") {
		if s := strings.TrimSpace(line); s != "" {
			oldSet[s]++
		}
	}
	newLines := strings.Split(after, "\n")
	newSet := make(map[string]int)
	var sb strings.Builder
	written := 0
	const maxLines = 80
	for _, line := range newLines {
		s := strings.TrimSpace(line)
		if s == "" {
			continue
		}
		newSet[s]++
		if oldSet[s] < newSet[s] {
			if written < maxLines {
				sb.WriteString("+ ")
				sb.WriteString(s)
				sb.WriteByte('\n')
			}
			written++
		}
	}
	for _, line := range strings.Split(before, "\n") {
		s := strings.TrimSpace(line)
		if s == "" {
			continue
		}
		if newSet[s] < oldSet[s] {
			newSet[s]++
			if written < maxLines {
				sb.WriteString("- ")
				sb.WriteString(s)
				sb.WriteByte('\n')
			}
			written++
		}
	}
	if written > maxLines {
		fmt.Fprintf(&sb, "... (%d more changed lines)\n", written-maxLines)
	}
	if sb.Len() == 0 {
		return "(no change)"
	}
	return strings.TrimRight(sb.String(), "\n")
}

func (s *Server) addBrowserRealtimeTools(srv *mcp.Server) {
	add(s, srv, "browser_execute_chunk",
		"Execute 1-15 chained browser actions in one realtime call with barge-in cancellation, CAPTCHA guard, and optional snapshot diff.",
		false,
		func(ctx context.Context, in browserChunkIn) (*mcp.CallToolResult, error) {
			if len(in.Steps) == 0 || len(in.Steps) > 15 {
				return nil, apperr.New("chunk_steps", "steps must contain between 1 and 15 actions").Never()
			}
			out := s.executeBrowserChunk(ctx, in)
			b, err := json.Marshal(out)
			if err != nil {
				return nil, err
			}
			return text(string(b)), nil
		})

	add(s, srv, "browser_barge_in_cancel",
		"Immediately cancel any in-flight browser_execute_chunk on a profile (scoped to your session's tab when sharing a profile) and bump its state_epoch.",
		false,
		func(ctx context.Context, in browserBargeInIn) (*mcp.CallToolResult, error) {
			if in.Profile == "" {
				return nil, apperr.New("profile_required", "profile is required").Never()
			}
			profileID := in.Profile
			if p, err := s.profile(in.Profile); err == nil {
				profileID = p.ID
			}
			var (
				cancelled bool
				epoch     uint64
				tab       string
			)
			sid := mcpSession(ctx)
			switch {
			case in.Tab != "":
				if p, _, resolvedTab, err := s.sessionTabUnchecked(ctx, in.Profile, in.Tab); err == nil {
					profileID = p.ID
					tab = resolvedTab
				} else if sid != "" {
					var ae *apperr.Error
					if errors.As(err, &ae) && (ae.Code == "tab_busy" || ae.Code == "profile_busy") {
						return nil, err
					}
					if _, b, berr := s.browser(in.Profile); berr == nil {
						if rt, rerr := b.ResolveTab(ctx, in.Tab); rerr == nil {
							tab = rt
						} else {
							tab = in.Tab
						}
					} else {
						tab = in.Tab
					}
				} else {
					if _, b, berr := s.browser(in.Profile); berr == nil {
						if rt, rerr := b.ResolveTab(ctx, in.Tab); rerr == nil {
							tab = rt
						} else {
							tab = in.Tab
						}
					} else {
						tab = in.Tab
					}
				}
				cancelled, epoch = browserCancels.cancel(browserCancelKey(profileID, tab))
			case sid != "":
				owner := "mcp:" + sid
				if curTab := (&s.leases).currentTab(owner, profileID); curTab != "" {
					tab = curTab
					cancelled, epoch = browserCancels.cancel(browserCancelKey(profileID, curTab))
				} else {
					isHolder, others := (&s.leases).profileHoldStatus(profileID, owner)
					if !isHolder && others > 0 {
						return nil, apperr.Newf("profile_busy", "%q is held by another agent session", in.Profile).Safe()
					}
					cancelled, epoch = browserCancels.cancelPrefix(profileID)
				}
			default:
				cancelled, epoch = browserCancels.cancelPrefix(profileID)
			}
			if hub, err := s.realtimeHub(); err == nil && hub != nil {
				hub.Metrics.BargeInCount.Add(1)
			}
			resp := map[string]any{
				"profile":     in.Profile,
				"cancelled":   cancelled,
				"state_epoch": epoch,
			}
			if tab != "" {
				resp["tab"] = tab
			}
			b, err := json.Marshal(resp)
			if err != nil {
				return nil, err
			}
			return text(string(b)), nil
		})

	add(s, srv, "browser_hivemind_run",
		"Fan out a chained browser action chunk concurrently across 1-20 profiles (max 6 in flight) with CAPTCHA halt at 0 LLM tokens.",
		false,
		func(ctx context.Context, in browserHiveMindIn) (*mcp.CallToolResult, error) {
			if len(in.Profiles) == 0 || len(in.Profiles) > 20 {
				return nil, apperr.New("hivemind_profiles", "profiles must contain between 1 and 20 entries").Never()
			}
			if len(in.Steps) == 0 || len(in.Steps) > 15 {
				return nil, apperr.New("chunk_steps", "steps must contain between 1 and 15 actions").Never()
			}

			// Deduplicate resolved profile IDs so aliases of the same profile don't self-cancel.
			seenPID := make(map[string]bool, len(in.Profiles))
			uniqueProfiles := make([]string, 0, len(in.Profiles))
			for _, prof := range in.Profiles {
				key := strings.TrimSpace(prof)
				if p, perr := s.profile(prof); perr == nil {
					key = p.ID
				}
				if seenPID[key] {
					continue
				}
				seenPID[key] = true
				uniqueProfiles = append(uniqueProfiles, prof)
			}

			results := make([]browserHiveMindTargetResult, len(uniqueProfiles))
			sem := make(chan struct{}, 6)
			var wg sync.WaitGroup
			halt := true

			for i, prof := range uniqueProfiles {
				wg.Add(1)
				go func(idx int, profile string) {
					defer wg.Done()
					sem <- struct{}{}
					defer func() { <-sem }()

					res := s.executeBrowserChunk(ctx, browserChunkIn{
						Profile:           profile,
						Steps:             in.Steps,
						ExpectURLContains: in.ExpectURLContains,
						HaltOnCaptcha:     &halt,
						AbortOnMismatch:   in.AbortOnMismatch,
					})
					results[idx] = browserHiveMindTargetResult{
						Profile:     res.Profile,
						Completed:   res.Completed,
						Aborted:     res.Aborted,
						AbortReason: res.AbortReason,
						ElapsedMS:   res.ElapsedMS,
					}
				}(i, prof)
			}
			wg.Wait()

			latencies := make([]float64, len(results))
			for i, r := range results {
				latencies[i] = r.ElapsedMS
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

			b, err := json.Marshal(map[string]any{
				"results":           results,
				"median_latency_ms": median,
			})
			if err != nil {
				return nil, err
			}
			return text(string(b)), nil
		})
}
