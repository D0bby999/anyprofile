// SPDX-License-Identifier: AGPL-3.0-or-later

package realtime

import (
	"context"
	"errors"
	"os"
	"path/filepath"
	"sync"
)

const eventSubBuffer = 32

// VMSession bundles per-VM realtime perception, actuation, and event fan-out.
type VMSession struct {
	VMID      string
	Ring      *Ring
	Perceptor *Perceptor
	Actuator  *Actuator

	subMu     sync.RWMutex
	subs      map[uint64]chan FrameEvent
	nextSubID uint64
	closed    bool
	closeOnce sync.Once
}

// Subscribe registers a buffered FrameEvent listener and returns an idempotent unsubscribe function.
func (s *VMSession) Subscribe() (<-chan FrameEvent, func()) {
	ch := make(chan FrameEvent, eventSubBuffer)

	s.subMu.Lock()
	if s.closed {
		s.subMu.Unlock()
		close(ch)
		return ch, func() {}
	}
	s.nextSubID++
	id := s.nextSubID
	s.subs[id] = ch
	s.subMu.Unlock()

	var once sync.Once
	unsub := func() {
		once.Do(func() {
			s.subMu.Lock()
			if c, ok := s.subs[id]; ok {
				delete(s.subs, id)
				close(c)
			}
			s.subMu.Unlock()
		})
	}
	return ch, unsub
}

func (s *VMSession) hasSubscribers() bool {
	s.subMu.RLock()
	n := len(s.subs)
	closed := s.closed
	s.subMu.RUnlock()
	return !closed && n > 0
}

// PushEvent broadcasts a FrameEvent non-blockingly to all active subscribers.
func (s *VMSession) PushEvent(ev FrameEvent) {
	s.subMu.RLock()
	defer s.subMu.RUnlock()
	if s.closed {
		return
	}
	for _, ch := range s.subs {
		select {
		case ch <- ev:
		default:
		}
	}
}

// SnapshotEvent evaluates the latest temporal ring window and returns the resulting FrameEvent.
func (s *VMSession) SnapshotEvent() FrameEvent {
	frames := s.Ring.SnapshotWindow(defaultWindowN)
	return s.Perceptor.Process(frames, s.Actuator.StateEpoch(), 0)
}

// Close releases the actuator, shared-memory ring, and all event subscriber channels.
func (s *VMSession) Close() error {
	var ringErr error
	s.closeOnce.Do(func() {
		s.subMu.Lock()
		s.closed = true
		for id, ch := range s.subs {
			delete(s.subs, id)
			close(ch)
		}
		s.subMu.Unlock()

		if s.Actuator != nil {
			s.Actuator.Close()
		}
		if s.Ring != nil {
			ringErr = s.Ring.Close()
		}
	})
	return ringErr
}

// Hub manages per-VM realtime sessions alongside shared Ledger, HiveMind, and Metrics stores.
type Hub struct {
	Ledger   *Ledger
	HiveMind *HiveMind
	Metrics  *Metrics

	mu       sync.RWMutex
	sessions map[string]*VMSession
	closed   bool
}

// NewHub opens the ledger and hivemind SQLite databases under dataDir and returns a Hub.
func NewHub(dataDir string) (*Hub, error) {
	ledgerPath := ":memory:"
	hivePath := ":memory:"
	if dataDir != "" {
		if err := os.MkdirAll(dataDir, 0o700); err != nil {
			return nil, err
		}
		ledgerPath = filepath.Join(dataDir, "realtime_ledger.db")
		hivePath = filepath.Join(dataDir, "realtime_hivemind.db")
	}

	ledger, err := OpenLedger(ledgerPath)
	if err != nil {
		return nil, err
	}
	hive, err := OpenHiveMind(hivePath)
	if err != nil {
		_ = ledger.Close()
		return nil, err
	}

	return &Hub{
		Ledger:   ledger,
		HiveMind: hive,
		Metrics:  NewMetrics(),
		sessions: make(map[string]*VMSession),
	}, nil
}

// EnsureSession returns an existing VMSession for vmID or lazily creates one.
func (h *Hub) EnsureSession(vmID, ctrlSock string, drv TouchDriver) (*VMSession, error) {
	if vmID == "" {
		return nil, errors.New("realtime: vm_id is required")
	}
	if drv == nil {
		return nil, errors.New("realtime: touch driver is required")
	}

	h.mu.RLock()
	if h.closed {
		h.mu.RUnlock()
		return nil, errors.New("realtime: hub is closed")
	}
	if sess, ok := h.sessions[vmID]; ok && sess.Ring != nil && sess.Ring.ctrlSock == ctrlSock {
		h.mu.RUnlock()
		return sess, nil
	}
	h.mu.RUnlock()

	h.mu.Lock()
	if h.closed {
		h.mu.Unlock()
		return nil, errors.New("realtime: hub is closed")
	}
	var stale *VMSession
	if sess, ok := h.sessions[vmID]; ok {
		if sess.Ring != nil && sess.Ring.ctrlSock == ctrlSock {
			h.mu.Unlock()
			return sess, nil
		}
		stale = sess
		delete(h.sessions, vmID)
	}

	var ring *Ring
	if ctrlSock != "" {
		ring = NewRing(ctrlSock, 0)
		if err := ring.Start(context.Background()); err != nil {
			_ = ring.Close()
			h.mu.Unlock()
			if stale != nil {
				_ = stale.Close()
			}
			return nil, err
		}
	} else {
		ring = NewMockRing(0, 0)
	}

	sess := &VMSession{
		VMID:      vmID,
		Ring:      ring,
		Perceptor: NewPerceptor(vmID, 0, 0),
		Actuator:  NewActuator(vmID, drv, ring),
		subs:      make(map[uint64]chan FrameEvent),
	}
	// Pump live HUD change events to WebSocket subscribers only when someone is listening.
	ring.SetOnFrame(func() {
		if sess.hasSubscribers() {
			sess.PushEvent(sess.SnapshotEvent())
		}
	})
	h.sessions[vmID] = sess
	h.mu.Unlock()
	if stale != nil {
		_ = stale.Close()
	}
	return sess, nil
}

// GetSession looks up an active VMSession by vmID.
func (h *Hub) GetSession(vmID string) (*VMSession, bool) {
	h.mu.RLock()
	defer h.mu.RUnlock()
	sess, ok := h.sessions[vmID]
	return sess, ok
}

// RemoveSession closes and removes the VMSession for vmID if present.
func (h *Hub) RemoveSession(vmID string) {
	h.mu.Lock()
	sess, ok := h.sessions[vmID]
	if ok {
		delete(h.sessions, vmID)
	}
	h.mu.Unlock()

	if ok {
		_ = sess.Close()
	}
}

// Close shuts down all VM sessions and closes the Ledger and HiveMind databases.
func (h *Hub) Close() error {
	h.mu.Lock()
	if h.closed {
		h.mu.Unlock()
		return nil
	}
	h.closed = true
	sessions := make([]*VMSession, 0, len(h.sessions))
	for id, sess := range h.sessions {
		sessions = append(sessions, sess)
		delete(h.sessions, id)
	}
	h.mu.Unlock()

	var errs []error
	for _, sess := range sessions {
		if err := sess.Close(); err != nil {
			errs = append(errs, err)
		}
	}
	if h.Ledger != nil {
		if err := h.Ledger.Close(); err != nil {
			errs = append(errs, err)
		}
	}
	if h.HiveMind != nil {
		if err := h.HiveMind.Close(); err != nil {
			errs = append(errs, err)
		}
	}
	return errors.Join(errs...)
}
