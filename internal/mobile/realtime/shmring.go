// SPDX-License-Identifier: AGPL-3.0-or-later

package realtime

import (
	"bytes"
	"context"
	"errors"
	"image"
	"image/jpeg"
	"sync"
	"sync/atomic"
	"time"
)

const (
	ringSlots    = 16
	defaultRingW = 640
	defaultRingH = 360
)

type shmHeader struct {
	name   string
	width  int
	height int
	stride int
	format uint32 // 0 = BGRA, non-zero = RGBA
}

type ringSlot struct {
	sample FrameSample
	yBuf   []byte
	rgba   []byte
}

// Ring maintains a pre-allocated 16-slot ring buffer of downscaled 640x360
// Y-plane and RGBA frames fed from avo-vmm's POSIX/Win32 shared memory.
type Ring struct {
	ctrlSock string
	scanout  int
	width    int
	height   int

	mu       sync.RWMutex
	slots    [ringSlots]ringSlot
	head     int
	count    int
	synthSeq uint64

	// Scratch buffers owned solely by the single ingestRaw producer goroutine
	// so pixel downscaling runs without holding r.mu.
	yScratch    []byte
	rgbaScratch []byte

	onFrameMu sync.RWMutex
	onFrame   func()

	closed atomic.Bool
	cancel context.CancelFunc
	done   chan struct{}

	// Platform-specific SHM mapping state.
	shmMu   sync.Mutex
	shmName string
	shmMem  []byte
	shmFD   uintptr
}

// NewRing creates a Ring attached to an avo-vmm control socket and scanout index.
func NewRing(ctrlSock string, scanout int) *Ring {
	return newRingSized(ctrlSock, scanout, defaultRingW, defaultRingH)
}

// NewMockRing creates an in-memory Ring for unit tests on any OS.
func NewMockRing(w, h int) *Ring {
	if w <= 0 {
		w = defaultRingW
	}
	if h <= 0 {
		h = defaultRingH
	}
	return newRingSized("", 0, w, h)
}

func newRingSized(ctrlSock string, scanout, w, h int) *Ring {
	r := &Ring{
		ctrlSock:    ctrlSock,
		scanout:     scanout,
		width:       w,
		height:      h,
		yScratch:    make([]byte, w*h),
		rgbaScratch: make([]byte, w*h*4),
	}
	yLen := w * h
	rgbaLen := yLen * 4
	for i := range r.slots {
		r.slots[i].yBuf = make([]byte, yLen)
		r.slots[i].rgba = make([]byte, rgbaLen)
		r.slots[i].sample = FrameSample{
			Width:  w,
			Height: h,
			YPlane: r.slots[i].yBuf,
			RGBA:   r.slots[i].rgba,
		}
	}
	return r
}

// SetOnFrame registers a callback invoked whenever a new frame is ingested.
func (r *Ring) SetOnFrame(fn func()) {
	r.onFrameMu.Lock()
	r.onFrame = fn
	r.onFrameMu.Unlock()
}

func (r *Ring) notifyFrame() {
	r.onFrameMu.RLock()
	fn := r.onFrame
	r.onFrameMu.RUnlock()
	if fn != nil {
		fn()
	}
}

// PushSynthetic appends a synthetic frame into the ring for testing.
func (r *Ring) PushSynthetic(yPlane []byte, rgba []byte) {
	r.mu.Lock()

	r.synthSeq++
	idx := r.head
	slot := &r.slots[idx]

	copy(slot.yBuf, yPlane)
	if len(rgba) > 0 {
		copy(slot.rgba, rgba)
		slot.sample.RGBA = slot.rgba
	} else {
		slot.sample.RGBA = nil
	}
	slot.sample.Seq = r.synthSeq
	slot.sample.PtsNS = time.Now().UnixNano()
	slot.sample.Width = r.width
	slot.sample.Height = r.height
	slot.sample.SrcW = r.width
	slot.sample.SrcH = r.height
	slot.sample.YPlane = slot.yBuf

	r.head = (r.head + 1) % ringSlots
	if r.count < ringSlots {
		r.count++
	}
	r.mu.Unlock()
	r.notifyFrame()
}

// ingestRaw downscales a raw BGRA/RGBA SHM buffer into scratch buffers outside
// the lock, then swaps pointers into the next ring slot under r.mu.
func (r *Ring) ingestRaw(seq uint64, ptsNS int64, raw []byte, srcW, srcH, stride int, isBGRA bool) {
	if srcW <= 0 || srcH <= 0 || stride < srcW*4 || len(raw) < stride*srcH {
		return
	}

	dstW, dstH := r.width, r.height
	yBuf := r.yScratch
	rgbaBuf := r.rgbaScratch

	for dy := 0; dy < dstH; dy++ {
		sy := (dy * srcH) / dstH
		srcRow := sy * stride
		dstYRow := dy * dstW
		dstRGBARow := dstYRow * 4
		for dx := 0; dx < dstW; dx++ {
			sx := (dx * srcW) / dstW
			si := srcRow + sx*4
			var cr, cg, cb byte
			if isBGRA {
				cb = raw[si]
				cg = raw[si+1]
				cr = raw[si+2]
			} else {
				cr = raw[si]
				cg = raw[si+1]
				cb = raw[si+2]
			}
			// BT.601 integer luma: (77*R + 150*G + 29*B) >> 8
			yBuf[dstYRow+dx] = byte((77*uint32(cr) + 150*uint32(cg) + 29*uint32(cb)) >> 8)
			di := dstRGBARow + dx*4
			rgbaBuf[di] = cr
			rgbaBuf[di+1] = cg
			rgbaBuf[di+2] = cb
			rgbaBuf[di+3] = 255
		}
	}

	r.mu.Lock()
	idx := r.head
	slot := &r.slots[idx]
	// Swap scratch slices with the slot's buffers (zero allocations, sub-microsecond lock hold).
	slot.yBuf, r.yScratch = yBuf, slot.yBuf
	slot.rgba, r.rgbaScratch = rgbaBuf, slot.rgba
	slot.sample.Seq = seq
	slot.sample.PtsNS = ptsNS
	slot.sample.Width = dstW
	slot.sample.Height = dstH
	slot.sample.SrcW = srcW
	slot.sample.SrcH = srcH
	slot.sample.YPlane = slot.yBuf
	slot.sample.RGBA = slot.rgba

	r.head = (r.head + 1) % ringSlots
	if r.count < ringSlots {
		r.count++
	}
	r.mu.Unlock()
	r.notifyFrame()
}

// LatestSeq returns the sequence number of the newest frame without copying pixel buffers.
func (r *Ring) LatestSeq() uint64 {
	r.mu.RLock()
	defer r.mu.RUnlock()
	if r.count == 0 {
		return 0
	}
	idx := (r.head - 1 + ringSlots) % ringSlots
	return r.slots[idx].sample.Seq
}

// Latest returns a snapshot copy of the most recent frame in the ring.
func (r *Ring) Latest() (*FrameSample, bool) {
	r.mu.RLock()
	defer r.mu.RUnlock()
	if r.count == 0 {
		return nil, false
	}
	idx := (r.head - 1 + ringSlots) % ringSlots
	cp := cloneSample(&r.slots[idx].sample)
	return &cp, true
}

// SnapshotWindow returns up to n most recent frames ordered oldest to newest.
func (r *Ring) SnapshotWindow(n int) []*FrameSample {
	r.mu.RLock()
	defer r.mu.RUnlock()
	if r.count == 0 || n <= 0 {
		return nil
	}
	if n > r.count {
		n = r.count
	}
	out := make([]*FrameSample, n)
	start := (r.head - n + ringSlots) % ringSlots
	for i := 0; i < n; i++ {
		idx := (start + i) % ringSlots
		cp := cloneSample(&r.slots[idx].sample)
		out[i] = &cp
	}
	return out
}

// LatestJPEG encodes the latest ring frame as JPEG at the requested quality (1..100).
func (r *Ring) LatestJPEG(quality int) ([]byte, error) {
	if quality <= 0 || quality > 100 {
		quality = 75
	}
	f, ok := r.Latest()
	if !ok {
		return nil, errors.New("no frames available")
	}
	var img image.Image
	if len(f.RGBA) == f.Width*f.Height*4 {
		img = &image.RGBA{
			Pix:    f.RGBA,
			Stride: f.Width * 4,
			Rect:   image.Rect(0, 0, f.Width, f.Height),
		}
	} else {
		img = &image.Gray{
			Pix:    f.YPlane,
			Stride: f.Width,
			Rect:   image.Rect(0, 0, f.Width, f.Height),
		}
	}
	var buf bytes.Buffer
	if err := jpeg.Encode(&buf, img, &jpeg.Options{Quality: quality}); err != nil {
		return nil, err
	}
	return buf.Bytes(), nil
}

// CaptureRGBA crops a region from the latest frame's RGBA buffer.
func (r *Ring) CaptureRGBA(rect Rect) ([]byte, int, int, error) {
	r.mu.RLock()
	defer r.mu.RUnlock()
	if r.count == 0 {
		return nil, 0, 0, errors.New("no frames available")
	}
	idx := (r.head - 1 + ringSlots) % ringSlots
	s := &r.slots[idx].sample
	if len(s.RGBA) < s.Width*s.Height*4 {
		return nil, 0, 0, errors.New("rgba buffer unavailable")
	}

	x0 := max(0, rect.X)
	y0 := max(0, rect.Y)
	x1 := min(s.Width, rect.X+rect.W)
	y1 := min(s.Height, rect.Y+rect.H)
	if x1 <= x0 || y1 <= y0 {
		return nil, 0, 0, errors.New("crop region out of bounds")
	}
	cw, ch := x1-x0, y1-y0
	out := make([]byte, cw*ch*4)
	srcStride := s.Width * 4
	dstStride := cw * 4
	for y := 0; y < ch; y++ {
		srcOff := (y0+y)*srcStride + x0*4
		copy(out[y*dstStride:(y+1)*dstStride], s.RGBA[srcOff:srcOff+dstStride])
	}
	return out, cw, ch, nil
}

// Close stops background ingestion and unmaps any active shared memory.
func (r *Ring) Close() error {
	if !r.closed.CompareAndSwap(false, true) {
		return nil
	}
	r.mu.Lock()
	cancel := r.cancel
	done := r.done
	r.mu.Unlock()
	if cancel != nil {
		cancel()
	}
	if done != nil {
		<-done
	}
	r.unmapSHM()
	return nil
}

func cloneSample(src *FrameSample) FrameSample {
	cp := *src
	if len(src.YPlane) > 0 {
		cp.YPlane = make([]byte, len(src.YPlane))
		copy(cp.YPlane, src.YPlane)
	}
	if len(src.RGBA) > 0 {
		cp.RGBA = make([]byte, len(src.RGBA))
		copy(cp.RGBA, src.RGBA)
	}
	return cp
}
