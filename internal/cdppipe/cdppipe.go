// SPDX-License-Identifier: AGPL-3.0-or-later

package cdppipe

import (
	"bufio"
	"bytes"
	"context"
	"encoding/json"
	"fmt"
	"os"
	"sync"
)

type Event struct {
	Method    string
	SessionID string
	Params    json.RawMessage
}

type wireMsg struct {
	ID        int             `json:"id,omitempty"`
	Method    string          `json:"method,omitempty"`
	Params    json.RawMessage `json:"params,omitempty"`
	SessionID string          `json:"sessionId,omitempty"`
	Result    json.RawMessage `json:"result,omitempty"`
	Error     json.RawMessage `json:"error,omitempty"`
}

type Conn struct {
	w      *os.File
	wmu    sync.Mutex
	mu     sync.Mutex
	next   int
	wait   map[int]chan wireMsg
	subs   map[chan Event]struct{}
	gone   bool
	closed chan struct{}
}

func New(w, r *os.File) *Conn {
	c := &Conn{w: w, wait: map[int]chan wireMsg{}, subs: map[chan Event]struct{}{}, closed: make(chan struct{})}
	go c.readLoop(r)
	return c
}

func (c *Conn) readLoop(r *os.File) {
	defer r.Close()
	br := bufio.NewReader(r)
	for {
		b, err := br.ReadBytes(0)
		if err != nil {
			c.mu.Lock()
			c.gone = true
			for ch := range c.subs {
				close(ch)
			}
			c.subs = nil
			c.mu.Unlock()
			close(c.closed)
			return
		}
		var m wireMsg
		if json.Unmarshal(bytes.TrimSuffix(b, []byte{0}), &m) != nil {
			continue
		}
		if m.ID != 0 {
			c.mu.Lock()
			ch := c.wait[m.ID]
			delete(c.wait, m.ID)
			c.mu.Unlock()
			if ch != nil {
				ch <- m
			}
			continue
		}
		ev := Event{Method: m.Method, SessionID: m.SessionID, Params: m.Params}
		c.mu.Lock()
		for ch := range c.subs {
			select {
			case ch <- ev:
			default:
			}
		}
		c.mu.Unlock()
	}
}

func (c *Conn) Call(ctx context.Context, session, method string, params any) (json.RawMessage, error) {
	c.mu.Lock()
	c.next++
	id := c.next
	ch := make(chan wireMsg, 1)
	c.wait[id] = ch
	c.mu.Unlock()
	p, _ := json.Marshal(params)
	b, _ := json.Marshal(wireMsg{ID: id, Method: method, Params: p, SessionID: session})
	c.wmu.Lock()
	_, err := c.w.Write(append(b, 0))
	c.wmu.Unlock()
	if err != nil {
		return nil, err
	}
	select {
	case m := <-ch:
		if len(m.Error) > 0 {
			return nil, fmt.Errorf("%s: %s", method, m.Error)
		}
		return m.Result, nil
	case <-ctx.Done():
		return nil, ctx.Err()
	case <-c.closed:
		return nil, fmt.Errorf("%s: pipe closed", method)
	}
}

func (c *Conn) Subscribe(size int) (events <-chan Event, cancel func()) {
	ch := make(chan Event, size)
	c.mu.Lock()
	defer c.mu.Unlock()
	if c.gone {
		close(ch)
		return ch, func() {}
	}
	c.subs[ch] = struct{}{}
	return ch, func() {
		c.mu.Lock()
		defer c.mu.Unlock()
		if _, ok := c.subs[ch]; ok {
			delete(c.subs, ch)
			close(ch)
		}
	}
}

func (c *Conn) Done() <-chan struct{} { return c.closed }

func (c *Conn) Close() error { return c.w.Close() }
