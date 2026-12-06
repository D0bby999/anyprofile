// SPDX-License-Identifier: AGPL-3.0-or-later

package service

import (
	"encoding/binary"
	"io/fs"
	"os"
	"os/exec"
	"path/filepath"
	"sort"
	"strings"
	"sync"
	"syscall"
	"unsafe"

	"golang.org/x/sys/unix"
)

// fileDiskBytes returns the on-disk size for sparse files (such as 32 GiB
// Android userdata.img images) and the exact byte length for normal files.
func fileDiskBytes(info fs.FileInfo) int64 {
	if st, ok := info.Sys().(*syscall.Stat_t); ok {
		if allocated := st.Blocks * 512; allocated < info.Size() {
			return allocated
		}
	}
	return info.Size()
}

type physExtent struct {
	dev   int32
	start int64
	end   int64
}

// uniqueDirSize returns the true physical bytes consumed across roots on APFS,
// counting clonefile-shared extents of large disk images once instead of once
// per clone. Falls back to fileDiskBytes for small files or non-APFS volumes.
func uniqueDirSize(roots ...string) int64 {
	const extentThreshold = 4 << 20 // only extent-scan files >= 4 MiB
	type largeFile struct {
		path  string
		dev   int32
		bytes int64
	}
	var smallTotal int64
	var large []largeFile
	for _, root := range roots {
		_ = filepath.WalkDir(root, func(p string, d fs.DirEntry, err error) error {
			if err != nil || !d.Type().IsRegular() {
				return nil
			}
			info, err := d.Info()
			if err != nil {
				return nil
			}
			alloc := fileDiskBytes(info)
			if alloc < extentThreshold {
				smallTotal += alloc
				return nil
			}
			st, ok := info.Sys().(*syscall.Stat_t)
			if !ok {
				smallTotal += alloc
				return nil
			}
			large = append(large, largeFile{path: p, dev: st.Dev, bytes: alloc})
			return nil
		})
	}
	if len(large) == 0 {
		return smallTotal
	}

	const workers = 4
	jobs := make(chan largeFile, len(large))
	for _, lf := range large {
		jobs <- lf
	}
	close(jobs)

	var mu sync.Mutex
	var fallbackTotal int64
	var all []physExtent
	var wg sync.WaitGroup
	nWorkers := workers
	if len(large) < nWorkers {
		nWorkers = len(large)
	}
	for i := 0; i < nWorkers; i++ {
		wg.Add(1)
		go func() {
			defer wg.Done()
			for lf := range jobs {
				exts, ok := scanAPFSExtents(lf.path, lf.dev)
				mu.Lock()
				if ok {
					all = append(all, exts...)
				} else {
					fallbackTotal += lf.bytes
				}
				mu.Unlock()
			}
		}()
	}
	wg.Wait()

	return smallTotal + fallbackTotal + mergeExtentBytes(all)
}

func scanAPFSExtents(path string, dev int32) ([]physExtent, bool) {
	f, err := os.Open(path)
	if err != nil {
		return nil, false
	}
	defer f.Close()

	st, err := f.Stat()
	if err != nil {
		return nil, false
	}
	sz := st.Size()
	if sz == 0 {
		return nil, true
	}
	fd := int(f.Fd())
	var exts []physExtent
	var off int64
	// Darwin <sys/fcntl.h> struct log2phys uses #pragma pack(4):
	// uint32 l2p_flags (0..4), int64 l2p_contigbytes (4..12), int64 l2p_devoffset (12..20).
	var l2p [20]byte
	for off < sz {
		dataStart, err := unix.Seek(fd, off, unix.SEEK_DATA)
		if err != nil || dataStart >= sz {
			break
		}
		holeStart, err := unix.Seek(fd, dataStart, unix.SEEK_HOLE)
		if err != nil || holeStart > sz {
			holeStart = sz
		}
		for pos := dataStart; pos < holeStart; {
			want := holeStart - pos
			binary.LittleEndian.PutUint32(l2p[0:4], 0)
			binary.LittleEndian.PutUint64(l2p[4:12], uint64(want))
			binary.LittleEndian.PutUint64(l2p[12:20], uint64(pos))
			_, _, errno := unix.Syscall(unix.SYS_FCNTL, uintptr(fd), uintptr(unix.F_LOG2PHYS_EXT), uintptr(unsafe.Pointer(&l2p[0])))
			if errno != 0 {
				return nil, false
			}
			contig := int64(binary.LittleEndian.Uint64(l2p[4:12]))
			devOff := int64(binary.LittleEndian.Uint64(l2p[12:20]))
			if contig <= 0 {
				pos += 4096
				continue
			}
			if contig > want {
				contig = want
			}
			if devOff > 0 {
				exts = append(exts, physExtent{dev: dev, start: devOff, end: devOff + contig})
			}
			pos += contig
		}
		off = holeStart
	}
	return exts, true
}

func mergeExtentBytes(exts []physExtent) int64 {
	if len(exts) == 0 {
		return 0
	}
	sort.Slice(exts, func(i, j int) bool {
		if exts[i].dev != exts[j].dev {
			return exts[i].dev < exts[j].dev
		}
		if exts[i].start != exts[j].start {
			return exts[i].start < exts[j].start
		}
		return exts[i].end < exts[j].end
	})
	var total int64
	curDev := exts[0].dev
	curS, curE := exts[0].start, exts[0].end
	for _, e := range exts[1:] {
		if e.dev != curDev || e.start > curE {
			total += curE - curS
			curDev, curS, curE = e.dev, e.start, e.end
		} else if e.end > curE {
			curE = e.end
		}
	}
	total += curE - curS
	return total
}

// FileVaultOn reports whether the system volume is encrypted (FileVault on
// macOS, BitLocker on Windows). Profile data other than cookies (history,
// local storage) relies on it.
func FileVaultOn() bool {
	out, err := exec.Command("/usr/bin/fdesetup", "status").Output()
	return err == nil && strings.Contains(string(out), "FileVault is On")
}
