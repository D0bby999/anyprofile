// SPDX-License-Identifier: AGPL-3.0-or-later

package realtime

import (
	"errors"
	"fmt"
	"slices"
	"sync"
	"sync/atomic"
	"time"
)

// ErrBudgetExceeded is returned when daily estimated cloud spend reaches or exceeds the cap.
var ErrBudgetExceeded = errors.New("realtime: daily cost budget exceeded")

const latencyRingSize = 256

type latencyRing struct {
	mu      sync.Mutex
	samples [latencyRingSize]float64
	idx     int
	count   int
}

func (r *latencyRing) add(ms float64) {
	r.mu.Lock()
	r.samples[r.idx] = ms
	r.idx = (r.idx + 1) % latencyRingSize
	if r.count < latencyRingSize {
		r.count++
	}
	r.mu.Unlock()
}

func (r *latencyRing) summary() map[string]any {
	r.mu.Lock()
	n := r.count
	if n == 0 {
		r.mu.Unlock()
		return map[string]any{"count": 0, "avg_ms": 0.0, "p50_ms": 0.0, "p95_ms": 0.0, "max_ms": 0.0}
	}
	buf := make([]float64, n)
	copy(buf, r.samples[:n])
	r.mu.Unlock()

	slices.Sort(buf)
	var sum float64
	for _, v := range buf {
		sum += v
	}
	p50 := buf[(n-1)*50/100]
	p95 := buf[(n-1)*95/100]
	return map[string]any{
		"count":  n,
		"avg_ms": sum / float64(n),
		"p50_ms": p50,
		"p95_ms": p95,
		"max_ms": buf[n-1],
	}
}

// Metrics tracks realtime tier hit counts, token usage, cost, and ring-buffered latency stats.
type Metrics struct {
	S0Hits                atomic.Int64
	S1Hits                atomic.Int64
	S2Hits                atomic.Int64
	BargeInCount          atomic.Int64
	FalseWakes            atomic.Int64
	TokensIn              atomic.Int64
	TokensOut             atomic.Int64
	EstimatedCostMicroUSD atomic.Int64

	s0Latency latencyRing
	s1Latency latencyRing
	s2Latency latencyRing

	budgetMu          sync.Mutex
	budgetDay         string
	dailyCostMicroUSD int64
}

// NewMetrics creates a new Metrics collector.
func NewMetrics() *Metrics {
	return &Metrics{
		budgetDay: time.Now().UTC().Format("2006-01-02"),
	}
}

// RecordS0 records an S0 hit and its execution latency.
func (m *Metrics) RecordS0(d time.Duration) {
	m.S0Hits.Add(1)
	m.s0Latency.add(float64(d.Microseconds()) / 1000.0)
}

// RecordS1 records an S1 hit and its grounding/execution latency.
func (m *Metrics) RecordS1(d time.Duration) {
	m.S1Hits.Add(1)
	m.s1Latency.add(float64(d.Microseconds()) / 1000.0)
}

// RecordS2 records an S2 escalation hit and its latency.
func (m *Metrics) RecordS2(d time.Duration) {
	m.S2Hits.Add(1)
	m.s2Latency.add(float64(d.Microseconds()) / 1000.0)
}

// RecordUsage records token counts and estimated cost in micro-USD ($1e-6).
func (m *Metrics) RecordUsage(tokensIn, tokensOut, costMicroUSD int64) {
	if tokensIn > 0 {
		m.TokensIn.Add(tokensIn)
	}
	if tokensOut > 0 {
		m.TokensOut.Add(tokensOut)
	}
	if costMicroUSD > 0 {
		m.EstimatedCostMicroUSD.Add(costMicroUSD)
		m.budgetMu.Lock()
		today := time.Now().UTC().Format("2006-01-02")
		if m.budgetDay != today {
			m.budgetDay = today
			m.dailyCostMicroUSD = 0
		}
		m.dailyCostMicroUSD += costMicroUSD
		m.budgetMu.Unlock()
	}
}

// CheckBudget returns ErrBudgetExceeded if today's UTC spend has reached dailyCapMicroUSD.
func (m *Metrics) CheckBudget(dailyCapMicroUSD int64) error {
	if dailyCapMicroUSD <= 0 {
		return nil
	}
	m.budgetMu.Lock()
	today := time.Now().UTC().Format("2006-01-02")
	if m.budgetDay != today {
		m.budgetDay = today
		m.dailyCostMicroUSD = 0
	}
	spent := m.dailyCostMicroUSD
	m.budgetMu.Unlock()

	if spent >= dailyCapMicroUSD {
		return fmt.Errorf("%w: spent=%d cap=%d microUSD", ErrBudgetExceeded, spent, dailyCapMicroUSD)
	}
	return nil
}

// Snapshot returns a JSON-friendly point-in-time map of all counters and latency rings.
func (m *Metrics) Snapshot() map[string]any {
	m.budgetMu.Lock()
	today := time.Now().UTC().Format("2006-01-02")
	dailyCost := m.dailyCostMicroUSD
	if m.budgetDay != today {
		dailyCost = 0
	}
	m.budgetMu.Unlock()

	return map[string]any{
		"s0_hits":                  m.S0Hits.Load(),
		"s1_hits":                  m.S1Hits.Load(),
		"s2_hits":                  m.S2Hits.Load(),
		"barge_in_count":           m.BargeInCount.Load(),
		"false_wakes":              m.FalseWakes.Load(),
		"tokens_in":                m.TokensIn.Load(),
		"tokens_out":               m.TokensOut.Load(),
		"estimated_cost_micro_usd": m.EstimatedCostMicroUSD.Load(),
		"daily_cost_micro_usd":     dailyCost,
		"latency": map[string]any{
			"s0": m.s0Latency.summary(),
			"s1": m.s1Latency.summary(),
			"s2": m.s2Latency.summary(),
		},
	}
}
