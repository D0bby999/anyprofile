// SPDX-License-Identifier: AGPL-3.0-or-later

// SPDX-License-Identifier: AGPL-3.0-or-later

//go:build windows

package realtime

import (
	"bufio"
	"context"
	"encoding/binary"
	"errors"
	"fmt"
	"net"
	"strconv"
	"strings"
	"sync/atomic"
	"syscall"
	"time"
	"unsafe"
)

var (
	kernel32            = syscall.NewLazyDLL("kernel32.dll")
	procOpenFileMapping = kernel32.NewProc("OpenFileMappingW")
	procMapViewOfFile   = kernel32.NewProc("MapViewOfFile")
	procUnmapViewOfFile = kernel32.NewProc("UnmapViewOfFile")
)

const fileMapRead = 0x0004

// Start opens a persistent subscribe stream on ctrlSock and maps avo-vmm's
// Windows shared memory triple-buffer for zero-allocation frame ingestion.
func (r *Ring) Start(ctx context.Context) error {
	if r.ctrlSock == "" {
		return errors.New("ctrlSock is empty")
	}
	if r.closed.Load() {
		return errors.New("ring is closed")
	}
	runCtx, cancel := context.WithCancel(ctx)
	done := make(chan struct{})
	r.mu.Lock()
	r.cancel = cancel
	r.done = done
	r.mu.Unlock()

	go func() {
		defer close(done)
		defer r.unmapSHM()
		r.subscribeLoop(runCtx)
	}()
	return nil
}

func (r *Ring) subscribeLoop(ctx context.Context) {
	target := strconv.Itoa(r.scanout)
	for {
		if ctx.Err() != nil || r.closed.Load() {
			return
		}
		_ = r.runSubscribeOnce(ctx, target)
		select {
		case <-ctx.Done():
			return
		case <-time.After(200 * time.Millisecond):
		}
	}
}

func (r *Ring) runSubscribeOnce(ctx context.Context, target string) error {
	var dialer net.Dialer
	dctx, cancel := context.WithTimeout(ctx, 2*time.Second)
	c, err := dialer.DialContext(dctx, "unix", r.ctrlSock)
	cancel()
	if err != nil {
		return err
	}
	defer c.Close()

	stop := context.AfterFunc(ctx, func() { _ = c.Close() })
	defer stop()

	if _, err := c.Write([]byte("subscribe\n")); err != nil {
		return err
	}

	sc := bufio.NewScanner(c)
	var hdr shmHeader
	for sc.Scan() {
		parts := strings.Fields(sc.Text())
		if len(parts) < 2 || parts[1] != target {
			continue
		}
		switch parts[0] {
		case "frames":
			if len(parts) < 8 || !strings.HasPrefix(parts[7], "shm:") {
				continue
			}
			w, _ := strconv.Atoi(parts[3])
			h, _ := strconv.Atoi(parts[4])
			stride, _ := strconv.Atoi(parts[5])
			fmtVal, _ := strconv.ParseUint(parts[6], 10, 32)
			name := strings.TrimPrefix(parts[7], "shm:")
			if w > 0 && h > 0 && w <= 8192 && h <= 8192 && stride >= w*4 && stride <= 65536 && name != "" {
				hdr = shmHeader{name: name, width: w, height: h, stride: stride, format: uint32(fmtVal)}
				mapBytes := 64 + 3*stride*h
				_ = r.ensureSHMMapped(name, mapBytes)
			}
		case "frame":
			if len(parts) != 3 || hdr.name == "" {
				continue
			}
			seq, err := strconv.ParseUint(parts[2], 10, 64)
			if err != nil || seq == 0 {
				continue
			}
			r.readSHMFrame(hdr, seq)
		}
	}
	return sc.Err()
}

func (r *Ring) ensureSHMMapped(name string, minSize int) error {
	r.shmMu.Lock()
	defer r.shmMu.Unlock()
	if r.shmName == name && len(r.shmMem) >= minSize {
		return nil
	}
	r.unmapSHMLocked()

	winName := strings.TrimPrefix(name, "/")
	ptrName, err := syscall.UTF16PtrFromString(winName)
	if err != nil {
		return err
	}
	hMap, _, callErr := procOpenFileMapping.Call(
		uintptr(fileMapRead),
		0,
		uintptr(unsafe.Pointer(ptrName)),
	)
	if hMap == 0 {
		return fmt.Errorf("OpenFileMappingW(%s): %w", winName, callErr)
	}
	addr, _, callErr := procMapViewOfFile.Call(hMap, uintptr(fileMapRead), 0, 0, 0)
	if addr == 0 {
		_ = syscall.CloseHandle(syscall.Handle(hMap))
		return fmt.Errorf("MapViewOfFile(%s): %w", winName, callErr)
	}
	// Read header to determine full triple-buffer size.
	base := *(*unsafe.Pointer)(unsafe.Pointer(&addr))
	hdrSlice := unsafe.Slice((*byte)(base), 64)
	bufOffset := int(binary.LittleEndian.Uint32(hdrSlice[32:36]))
	bufSize := int(binary.LittleEndian.Uint32(hdrSlice[36:40]))
	total := max(minSize, bufOffset+3*bufSize)
	r.shmFD = hMap
	r.shmMem = unsafe.Slice((*byte)(base), total)
	r.shmName = name
	return nil
}

func (r *Ring) readSHMFrame(hdr shmHeader, minSeq uint64) {
	r.shmMu.Lock()
	mem := r.shmMem
	r.shmMu.Unlock()
	if len(mem) < 64 {
		return
	}

	bufOffset := int(binary.LittleEndian.Uint32(mem[32:36]))
	bufSize := int(binary.LittleEndian.Uint32(mem[36:40]))
	if bufOffset < 64 || bufSize <= 0 {
		return
	}
	bytesNeeded := hdr.stride * hdr.height
	for attempt := 0; attempt < 3; attempt++ {
		seq1 := atomic.LoadUint64((*uint64)(unsafe.Pointer(&mem[48])))
		if seq1 == 0 || seq1 < minSeq {
			return
		}
		idx := int(atomic.LoadUint32((*uint32)(unsafe.Pointer(&mem[40]))))
		if idx < 0 || idx >= 3 {
			return
		}
		off := bufOffset + idx*bufSize
		if off+bytesNeeded > len(mem) {
			return
		}
		pts := time.Now().UnixNano()
		r.ingestRaw(seq1, pts, mem[off:off+bytesNeeded], hdr.width, hdr.height, hdr.stride, hdr.format == 0)
		seq2 := atomic.LoadUint64((*uint64)(unsafe.Pointer(&mem[48])))
		if seq2 <= seq1+1 {
			return
		}
	}
}

func (r *Ring) unmapSHM() {
	r.shmMu.Lock()
	defer r.shmMu.Unlock()
	r.unmapSHMLocked()
}

func (r *Ring) unmapSHMLocked() {
	if len(r.shmMem) > 0 {
		_, _, _ = procUnmapViewOfFile.Call(uintptr(unsafe.Pointer(&r.shmMem[0])))
		r.shmMem = nil
	}
	if r.shmFD != 0 {
		_ = syscall.CloseHandle(syscall.Handle(r.shmFD))
		r.shmFD = 0
	}
	r.shmName = ""
}
