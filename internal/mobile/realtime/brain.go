// SPDX-License-Identifier: AGPL-3.0-or-later

package realtime

import (
	"bytes"
	"context"
	"encoding/base64"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"net/http"
	"strings"
	"sync"
	"time"

	"github.com/coder/websocket"
	"github.com/coder/websocket/wsjson"
)

// TierPolicy identifies the active VLM inference tier for Tier-1 grounding.
type TierPolicy int

const (
	TierLocal7B TierPolicy = iota
	TierLocal4BMLX
	TierLocalFastVLM
	TierCloudBurst
)

func (p TierPolicy) String() string {
	switch p {
	case TierLocal7B:
		return "local-7b"
	case TierLocal4BMLX:
		return "local-4b-mlx"
	case TierLocalFastVLM:
		return "local-fastvlm"
	case TierCloudBurst:
		return "cloud-burst"
	default:
		return "unknown"
	}
}

// SelectTierPolicy selects a VLM tier while enforcing 16 GiB wired-memory safety.
func SelectTierPolicy(hostRAMGiB float64, activeVMs int, localWorkerReady bool) TierPolicy {
	if !localWorkerReady || activeVMs < 0 {
		return TierCloudBurst
	}
	switch {
	case hostRAMGiB >= 32:
		if activeVMs <= 10 {
			return TierLocal7B
		}
		return TierCloudBurst
	case hostRAMGiB >= 16:
		if activeVMs <= 5 {
			return TierLocal4BMLX
		}
		if activeVMs == 6 {
			return TierLocalFastVLM
		}
		return TierCloudBurst
	default:
		return TierCloudBurst
	}
}

type loopEntry struct {
	screenHash uint64
	actionKey  string
}

type vmLoopState struct {
	window        []loopEntry
	lastHash      uint64
	hashSince     time.Time
	hasObserved   bool
}

// LoopBreaker detects repeated (screenHash, actionKey) loops or visual stalls per VM.
type LoopBreaker struct {
	mu           sync.Mutex
	vms          map[string]*vmLoopState
	repeatLimit  int
	windowSize   int
	stallTimeout time.Duration
	nowFn        func() time.Time
}

// NewLoopBreaker creates a LoopBreaker with defaults: >=3 repeats or >20s visual stall.
func NewLoopBreaker() *LoopBreaker {
	return &LoopBreaker{
		vms:          make(map[string]*vmLoopState),
		repeatLimit:  3,
		windowSize:   12,
		stallTimeout: 20 * time.Second,
		nowFn:        time.Now,
	}
}

// Check records (screenHash, actionKey) for vmID and returns true if repeated >=3 times or stalled >20s.
func (lb *LoopBreaker) Check(vmID string, screenHash uint64, actionKey string) bool {
	lb.mu.Lock()
	defer lb.mu.Unlock()

	now := lb.nowFn()
	st, ok := lb.vms[vmID]
	if !ok {
		st = &vmLoopState{
			window:      make([]loopEntry, 0, lb.windowSize),
			lastHash:    screenHash,
			hashSince:   now,
			hasObserved: true,
		}
		lb.vms[vmID] = st
	}

	if !st.hasObserved || st.lastHash != screenHash {
		st.lastHash = screenHash
		st.hashSince = now
		st.hasObserved = true
	}

	st.window = append(st.window, loopEntry{screenHash: screenHash, actionKey: actionKey})
	if len(st.window) > lb.windowSize {
		st.window = st.window[len(st.window)-lb.windowSize:]
	}

	repeats := 0
	for _, e := range st.window {
		if e.screenHash == screenHash && e.actionKey == actionKey {
			repeats++
		}
	}
	if repeats >= lb.repeatLimit {
		return true
	}
	if now.Sub(st.hashSince) > lb.stallTimeout {
		return true
	}
	return false
}

// Reset clears loop tracking state for vmID.
func (lb *LoopBreaker) Reset(vmID string) {
	lb.mu.Lock()
	delete(lb.vms, vmID)
	lb.mu.Unlock()
}

// Tier1Client performs visual grounding to produce executable action steps.
type Tier1Client interface {
	Ground(ctx context.Context, jpeg []byte, width, height int, goal string, ledgerCtx string) ([]ChunkStep, string, error)
	Name() string
}

type groundPayload struct {
	Model     string `json:"model,omitempty"`
	ImageB64  string `json:"image_b64"`
	Width     int    `json:"width"`
	Height    int    `json:"height"`
	MaxPixels int    `json:"max_pixels,omitempty"`
	Goal      string `json:"goal"`
	LedgerCtx string `json:"ledger_ctx,omitempty"`
}

type groundResponse struct {
	Steps     []ChunkStep `json:"steps"`
	Rationale string      `json:"rationale"`
	Thought   string      `json:"thought"`
	Error     string      `json:"error,omitempty"`
}

// CloudBurstClient calls a Gemini / gemini-app2api HTTP gateway with optional WebSocket proactive burst.
type CloudBurstClient struct {
	Endpoint   string
	WSEndpoint string
	APIKey     string
	Model      string
	HTTPClient *http.Client
}

// NewCloudBurstClient initializes a CloudBurstClient with sensible HTTP timeouts.
func NewCloudBurstClient(endpoint, apiKey, model string) *CloudBurstClient {
	if model == "" {
		model = "gemini-2.5-flash"
	}
	return &CloudBurstClient{
		Endpoint: strings.TrimRight(endpoint, "/"),
		APIKey:   apiKey,
		Model:    model,
		HTTPClient: &http.Client{
			Timeout: 25 * time.Second,
		},
	}
}

func (c *CloudBurstClient) Name() string {
	return "cloud-burst:" + c.Model
}

// Ground sends a frame and ledger context to the cloud HTTP gateway and returns grounded steps.
func (c *CloudBurstClient) Ground(ctx context.Context, jpeg []byte, width, height int, goal string, ledgerCtx string) ([]ChunkStep, string, error) {
	if c.Endpoint == "" {
		return nil, "", errors.New("cloud-burst: endpoint is empty")
	}
	payload := groundPayload{
		Model:     c.Model,
		ImageB64:  base64.StdEncoding.EncodeToString(jpeg),
		Width:     width,
		Height:    height,
		Goal:      goal,
		LedgerCtx: ledgerCtx,
	}
	body, err := json.Marshal(payload)
	if err != nil {
		return nil, "", fmt.Errorf("cloud-burst: marshal: %w", err)
	}

	req, err := http.NewRequestWithContext(ctx, http.MethodPost, c.Endpoint, bytes.NewReader(body))
	if err != nil {
		return nil, "", fmt.Errorf("cloud-burst: new request: %w", err)
	}
	req.Header.Set("Content-Type", "application/json")
	if c.APIKey != "" {
		req.Header.Set("Authorization", "Bearer "+c.APIKey)
	}

	client := c.HTTPClient
	if client == nil {
		client = http.DefaultClient
	}
	resp, err := client.Do(req)
	if err != nil {
		return nil, "", fmt.Errorf("cloud-burst: request: %w", err)
	}
	defer resp.Body.Close()

	raw, err := io.ReadAll(io.LimitReader(resp.Body, 4<<20))
	if err != nil {
		return nil, "", fmt.Errorf("cloud-burst: read body: %w", err)
	}
	if resp.StatusCode < 200 || resp.StatusCode >= 300 {
		return nil, "", fmt.Errorf("cloud-burst: status %d: %s", resp.StatusCode, truncateStr(string(raw), 256))
	}
	return parseGroundResponse(raw)
}

// ProactiveBurst streams grounded steps over WebSocket from WSEndpoint for low-latency speculative execution.
func (c *CloudBurstClient) ProactiveBurst(ctx context.Context, jpeg []byte, width, height int, goal, ledgerCtx string, onStep func(ChunkStep) error) (string, error) {
	wsURL := c.WSEndpoint
	if wsURL == "" {
		return "", errors.New("cloud-burst: ws_endpoint is empty")
	}
	var hdr http.Header
	if c.APIKey != "" {
		hdr = http.Header{"Authorization": []string{"Bearer " + c.APIKey}}
	}
	conn, _, err := websocket.Dial(ctx, wsURL, &websocket.DialOptions{HTTPHeader: hdr})
	if err != nil {
		return "", fmt.Errorf("cloud-burst: ws dial: %w", err)
	}
	defer conn.CloseNow()

	payload := groundPayload{
		Model:     c.Model,
		ImageB64:  base64.StdEncoding.EncodeToString(jpeg),
		Width:     width,
		Height:    height,
		Goal:      goal,
		LedgerCtx: ledgerCtx,
	}
	if err := wsjson.Write(ctx, conn, payload); err != nil {
		return "", fmt.Errorf("cloud-burst: ws write: %w", err)
	}

	var rationale strings.Builder
	for {
		var msg struct {
			Step      *ChunkStep `json:"step,omitempty"`
			Rationale string     `json:"rationale,omitempty"`
			Done      bool       `json:"done,omitempty"`
			Error     string     `json:"error,omitempty"`
		}
		if err := wsjson.Read(ctx, conn, &msg); err != nil {
			if websocket.CloseStatus(err) == websocket.StatusNormalClosure {
				break
			}
			return rationale.String(), fmt.Errorf("cloud-burst: ws read: %w", err)
		}
		if msg.Error != "" {
			return rationale.String(), errors.New("cloud-burst: ws error: " + msg.Error)
		}
		if msg.Rationale != "" {
			rationale.WriteString(msg.Rationale)
		}
		if msg.Step != nil && onStep != nil {
			if err := onStep(*msg.Step); err != nil {
				return rationale.String(), err
			}
		}
		if msg.Done {
			break
		}
	}
	_ = conn.Close(websocket.StatusNormalClosure, "done")
	return rationale.String(), nil
}

const (
	defaultLocalMLXURL = "http://127.0.0.1:18991"
	maxLocalPixels     = 1024
)

// LocalMLXClient talks to a persistent local MLX VLM HTTP worker with max_pixels<=1024 and bounded concurrency.
type LocalMLXClient struct {
	BaseURL    string
	MaxPixels  int
	HTTPClient *http.Client
	sem        chan struct{}
}

// NewLocalMLXClient creates a LocalMLXClient targeting 127.0.0.1:18991 with a bounded semaphore.
func NewLocalMLXClient(baseURL string, maxConcurrent int) *LocalMLXClient {
	if baseURL == "" {
		baseURL = defaultLocalMLXURL
	}
	if maxConcurrent <= 0 {
		maxConcurrent = 2
	}
	tr := &http.Transport{
		MaxIdleConns:        maxConcurrent * 2,
		MaxIdleConnsPerHost: maxConcurrent * 2,
		IdleConnTimeout:     90 * time.Second,
	}
	return &LocalMLXClient{
		BaseURL:   strings.TrimRight(baseURL, "/"),
		MaxPixels: maxLocalPixels,
		HTTPClient: &http.Client{
			Transport: tr,
			Timeout:   15 * time.Second,
		},
		sem: make(chan struct{}, maxConcurrent),
	}
}

func (c *LocalMLXClient) Name() string {
	return "local-mlx"
}

// Ready probes the local worker health endpoint.
func (c *LocalMLXClient) Ready(ctx context.Context) bool {
	req, err := http.NewRequestWithContext(ctx, http.MethodGet, c.BaseURL+"/health", nil)
	if err != nil {
		return false
	}
	resp, err := c.HTTPClient.Do(req)
	if err != nil {
		return false
	}
	_ = resp.Body.Close()
	return resp.StatusCode == http.StatusOK
}

// Ground executes local VLM grounding under the bounded semaphore and max_pixels<=1024 guardrail.
func (c *LocalMLXClient) Ground(ctx context.Context, jpeg []byte, width, height int, goal string, ledgerCtx string) ([]ChunkStep, string, error) {
	select {
	case c.sem <- struct{}{}:
		defer func() { <-c.sem }()
	case <-ctx.Done():
		return nil, "", ctx.Err()
	}

	maxPx := c.MaxPixels
	if maxPx <= 0 || maxPx > maxLocalPixels {
		maxPx = maxLocalPixels
	}

	payload := groundPayload{
		ImageB64:  base64.StdEncoding.EncodeToString(jpeg),
		Width:     width,
		Height:    height,
		MaxPixels: maxPx,
		Goal:      goal,
		LedgerCtx: ledgerCtx,
	}
	body, err := json.Marshal(payload)
	if err != nil {
		return nil, "", fmt.Errorf("local-mlx: marshal: %w", err)
	}

	req, err := http.NewRequestWithContext(ctx, http.MethodPost, c.BaseURL+"/ground", bytes.NewReader(body))
	if err != nil {
		return nil, "", fmt.Errorf("local-mlx: new request: %w", err)
	}
	req.Header.Set("Content-Type", "application/json")

	resp, err := c.HTTPClient.Do(req)
	if err != nil {
		return nil, "", fmt.Errorf("local-mlx: request: %w", err)
	}
	defer resp.Body.Close()

	raw, err := io.ReadAll(io.LimitReader(resp.Body, 2<<20))
	if err != nil {
		return nil, "", fmt.Errorf("local-mlx: read body: %w", err)
	}
	if resp.StatusCode < 200 || resp.StatusCode >= 300 {
		return nil, "", fmt.Errorf("local-mlx: status %d: %s", resp.StatusCode, truncateStr(string(raw), 256))
	}
	return parseGroundResponse(raw)
}

func parseGroundResponse(raw []byte) ([]ChunkStep, string, error) {
	var gr groundResponse
	if err := json.Unmarshal(raw, &gr); err != nil {
		return nil, "", fmt.Errorf("ground: decode response: %w", err)
	}
	if gr.Error != "" {
		return nil, "", errors.New("ground: remote error: " + gr.Error)
	}
	note := gr.Rationale
	if note == "" {
		note = gr.Thought
	}
	return gr.Steps, note, nil
}
