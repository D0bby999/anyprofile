// SPDX-License-Identifier: AGPL-3.0-or-later

//go:build darwin

package avo

/*
#include <fcntl.h>
#include <sys/mman.h>
#include <stdlib.h>

static int ap_shm_open_rdonly(const char *name) {
	return shm_open(name, O_RDONLY, 0);
}
*/
import "C"

import (
	"bufio"
	"bytes"
	"context"
	"encoding/binary"
	"errors"
	"fmt"
	"image"
	"image/jpeg"
	"net"
	"strconv"
	"strings"
	"sync/atomic"
	"syscall"
	"time"
	"unsafe"

	"github.com/D0bby999/anyprofile/internal/mobile"
	"github.com/D0bby999/anyprofile/internal/mobile/adb"
)

type shmHeader struct {
	name   string
	width  int
	height int
	stride int
	format uint32
	seq    uint64
}

// FastScreenshot reads the latest rendered Android frame directly from
// avo-vmm's POSIX shared memory triple-buffer (~8-15 ms), bypassing
// `adb exec-out screencap -p` (~300-600 ms).
func (d *Driver) FastScreenshot(ctx context.Context, dev mobile.Device) ([]byte, int, int, error) {
	p := d.proc(dev.ID)
	if p == nil || p.ctrlSock == "" {
		return nil, 0, 0, errors.New("device not running")
	}
	hdr, err := waitSHMHeader(ctx, p.ctrlSock, 0, true)
	if err != nil {
		return nil, 0, 0, err
	}
	d.mu.Lock()
	orientation, known := d.orientations[dev.ID]
	visible := p.view != nil
	d.mu.Unlock()
	rotation := orientation.Rotation
	if !visible || !known {
		c, cancel := context.WithTimeout(ctx, 800*time.Millisecond)
		defer cancel()
		out, err := p.adb.Shell(c, adb.DisplayRotationCommand)
		if err == nil {
			if r, err := strconv.Atoi(strings.TrimSpace(out)); err == nil && r >= 0 && r <= 3 {
				rotation = r
			}
		}
	} else if rotation == 0 && (orientation.W > orientation.H) != (hdr.width > hdr.height) {
		rotation = 1
	}
	return captureSHMToJPEG(hdr, rotation)
}

func readSHMHeader(ctx context.Context, ctrlSock string, scanout int) (shmHeader, error) {
	return waitSHMHeader(ctx, ctrlSock, scanout, false)
}

func waitSHMHeader(ctx context.Context, ctrlSock string, scanout int, fresh bool) (shmHeader, error) {
	var dialer net.Dialer
	dctx, cancel := context.WithTimeout(ctx, 800*time.Millisecond)
	defer cancel()
	c, err := dialer.DialContext(dctx, "unix", ctrlSock)
	if err != nil {
		return shmHeader{}, err
	}
	defer c.Close()
	deadline, _ := dctx.Deadline()
	_ = c.SetDeadline(deadline)
	stop := context.AfterFunc(dctx, func() { c.Close() })
	defer stop()
	if _, err := c.Write([]byte("subscribe\n")); err != nil {
		return shmHeader{}, err
	}
	sc := bufio.NewScanner(c)
	target := strconv.Itoa(scanout)
	var header shmHeader
	for sc.Scan() {
		parts := strings.Fields(sc.Text())
		if len(parts) < 2 || parts[1] != target {
			continue
		}
		if parts[0] == "frame" && len(parts) == 3 && header.name != "" {
			if seq, err := strconv.ParseUint(parts[2], 10, 64); err == nil && seq > 0 {
				header.seq = seq
				return header, nil
			}
		}
		if parts[0] != "frames" {
			continue
		}
		header = shmHeader{}
		if len(parts) >= 8 && strings.HasPrefix(parts[7], "shm:") {
			w, _ := strconv.Atoi(parts[3])
			h, _ := strconv.Atoi(parts[4])
			stride, _ := strconv.Atoi(parts[5])
			fmtVal, _ := strconv.ParseUint(parts[6], 10, 32)
			name := strings.TrimPrefix(parts[7], "shm:")
			if w > 0 && h > 0 && w <= 8192 && h <= 8192 && stride >= w*4 && stride <= 65536 && name != "" {
				header = shmHeader{name: name, width: w, height: h, stride: stride, format: uint32(fmtVal)}
				if !fresh {
					return header, nil
				}
			}
		}
	}
	if err := sc.Err(); err != nil {
		return shmHeader{}, err
	}
	return shmHeader{}, errors.New("no matching shm framebuffer from vmm")
}

func captureSHMToJPEG(hdr shmHeader, rotation int) ([]byte, int, int, error) {
	cname := C.CString(hdr.name)
	defer C.free(unsafe.Pointer(cname))
	fd := int(C.ap_shm_open_rdonly(cname))
	if fd < 0 {
		return nil, 0, 0, fmt.Errorf("shm_open(%s) failed", hdr.name)
	}
	defer syscall.Close(fd)

	var st syscall.Stat_t
	if err := syscall.Fstat(fd, &st); err != nil || st.Size < 16384 {
		return nil, 0, 0, errors.New("invalid shm size")
	}
	mem, err := syscall.Mmap(fd, 0, int(st.Size), syscall.PROT_READ, syscall.MAP_SHARED)
	if err != nil {
		return nil, 0, 0, err
	}
	defer syscall.Munmap(mem)

	bufOffset := int(binary.LittleEndian.Uint32(mem[32:36]))
	bufSize := int(binary.LittleEndian.Uint32(mem[36:40]))
	if bufOffset < 64 || bufSize <= 0 {
		return nil, 0, 0, errors.New("invalid shm layout")
	}
	bytesNeeded := hdr.stride * hdr.height
	for attempt := 0; attempt < 3; attempt++ {
		seq1 := atomic.LoadUint64((*uint64)(unsafe.Pointer(&mem[48])))
		if seq1 == 0 || seq1 < hdr.seq {
			return nil, 0, 0, errors.New("no fresh frame written yet")
		}
		idx := int(atomic.LoadUint32((*uint32)(unsafe.Pointer(&mem[40]))))
		if idx < 0 || idx >= 3 {
			return nil, 0, 0, errors.New("invalid shm slot")
		}
		off := bufOffset + idx*bufSize
		if off+bytesNeeded > len(mem) {
			return nil, 0, 0, errors.New("shm frame out of bounds")
		}
		// Copy raw pixels while checking seqlock so tearing is rejected.
		snap := make([]byte, bytesNeeded)
		copy(snap, mem[off:off+bytesNeeded])
		seq2 := atomic.LoadUint64((*uint64)(unsafe.Pointer(&mem[48])))
		if seq2 <= seq1+1 {
			if isBlankSHMFrame(snap, hdr.width, hdr.height, hdr.stride) {
				return nil, 0, 0, errors.New("shm frame is blank")
			}
			return encodeSHMFrame(snap, hdr.width, hdr.height, hdr.stride, hdr.format, rotation)
		}
	}
	return nil, 0, 0, errors.New("shm frame busy")
}

// isBlankSHMFrame detects an unrendered all-black SHM buffer on headless VMs so
// callers fall back to `adb screencap`.
func isBlankSHMFrame(raw []byte, w, h, stride int) bool {
	stepY := max(1, h/16)
	stepX := max(1, w/16)
	for y := 0; y < h; y += stepY {
		row := y * stride
		for x := 0; x < w; x += stepX {
			i := row + x*4
			if i+2 < len(raw) && (raw[i] != 0 || raw[i+1] != 0 || raw[i+2] != 0) {
				return false
			}
		}
	}
	return true
}

func encodeSHMFrame(raw []byte, w, h, stride int, format uint32, rotation int) ([]byte, int, int, error) {
	if w <= 0 || h <= 0 || stride < w*4 || len(raw) < stride*h {
		return nil, 0, 0, errors.New("invalid frame dimensions")
	}
	outW, outH := w, h
	if rotation%2 != 0 {
		outW, outH = h, w
	}
	dst := image.NewRGBA(image.Rect(0, 0, outW, outH))
	isBGRA := format == 0

	if rotation == 0 {
		for y := 0; y < h; y++ {
			srcRow := raw[y*stride : y*stride+w*4]
			dstRow := dst.Pix[y*dst.Stride : y*dst.Stride+w*4]
			if !isBGRA {
				copy(dstRow, srcRow)
				for x := 3; x < w*4; x += 4 {
					dstRow[x] = 255
				}
			} else {
				for x := 0; x < w*4; x += 4 {
					dstRow[x] = srcRow[x+2]
					dstRow[x+1] = srcRow[x+1]
					dstRow[x+2] = srcRow[x]
					dstRow[x+3] = 255
				}
			}
		}
	} else {
		for ly := 0; ly < outH; ly++ {
			dstRow := dst.Pix[ly*dst.Stride:]
			for lx := 0; lx < outW; lx++ {
				px, py := w-1-ly, lx
				switch rotation {
				case 2:
					px, py = w-1-lx, h-1-ly
				case 3:
					px, py = ly, h-1-lx
				}
				si := py*stride + px*4
				di := lx * 4
				if isBGRA {
					dstRow[di] = raw[si+2]
					dstRow[di+1] = raw[si+1]
					dstRow[di+2] = raw[si]
				} else {
					dstRow[di] = raw[si]
					dstRow[di+1] = raw[si+1]
					dstRow[di+2] = raw[si+2]
				}
				dstRow[di+3] = 255
			}
		}
	}

	var buf bytes.Buffer
	if err := jpeg.Encode(&buf, dst, &jpeg.Options{Quality: 75}); err != nil {
		return nil, 0, 0, err
	}
	return buf.Bytes(), outW, outH, nil
}
