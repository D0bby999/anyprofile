// SPDX-License-Identifier: AGPL-3.0-or-later

// SPDX-License-Identifier: AGPL-3.0-or-later

//go:build darwin

package realtime

/*
#include <fcntl.h>
#include <sys/mman.h>
#include <stdlib.h>

static int rt_shm_open_rdonly(const char *name) {
	return shm_open(name, O_RDONLY, 0);
}
*/
import "C"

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

// Start opens a persistent subscribe stream on ctrlSock and maps avo-vmm's
// POSIX shared memory triple-buffer for zero-allocation frame ingestion.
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
				if err := r.ensureSHMMapped(name); err == nil {
					r.readSHMFrame(hdr, 0)
				}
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

func (r *Ring) ensureSHMMapped(name string) error {
	r.shmMu.Lock()
	defer r.shmMu.Unlock()
	if r.shmName == name && len(r.shmMem) > 0 {
		return nil
	}
	r.unmapSHMLocked()

	cname := C.CString(name)
	defer C.free(unsafe.Pointer(cname))
	fd := int(C.rt_shm_open_rdonly(cname))
	if fd < 0 {
		return fmt.Errorf("shm_open(%s) failed", name)
	}
	var st syscall.Stat_t
	if err := syscall.Fstat(fd, &st); err != nil || st.Size < 16384 {
		_ = syscall.Close(fd)
		return errors.New("invalid shm size")
	}
	mem, err := syscall.Mmap(fd, 0, int(st.Size), syscall.PROT_READ, syscall.MAP_SHARED)
	_ = syscall.Close(fd)
	if err != nil {
		return err
	}
	r.shmName = name
	r.shmMem = mem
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
		// Downscale directly from SHM into the next pre-allocated slot.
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
		_ = syscall.Munmap(r.shmMem)
		r.shmMem = nil
	}
	r.shmName = ""
}
