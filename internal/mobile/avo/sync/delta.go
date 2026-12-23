package sync

import (
	"crypto/sha256"
	"encoding/hex"
	"errors"
	"fmt"
	"io"
	"os"
	"path/filepath"
)

const (
	minChunk = 16 << 10  // 16 KiB
	avgChunk = 64 << 10  // 64 KiB
	maxChunk = 256 << 10 // 256 KiB
	maskS    = uint64(0x0003590703530011)
	maskL    = uint64(0x0000d90303530000)
)

var gearTable [256]uint64

func init() {
	s := uint64(0x243f6a8885a308d3)
	for i := range gearTable {
		s += 0x9e3779b97f4a7c15
		z := (s ^ (s >> 30)) * 0xbf58476d1ce4e5b9
		z = (z ^ (z >> 27)) * 0x94d049bb133111eb
		gearTable[i] = z ^ (z >> 31)
	}
}

// ChunkRef describes a single content-defined chunk within an image.
type ChunkRef struct {
	Hash   string `json:"hash"`
	Offset int64  `json:"offset"`
	Size   int64  `json:"size"`
}

// Manifest describes a chunked disk image.
type Manifest struct {
	TotalSize int64      `json:"total_size"`
	Chunks    []ChunkRef `json:"chunks"`
}

func cutPoint(buf []byte) int {
	n := len(buf)
	if n <= minChunk {
		return n
	}
	if n > maxChunk {
		n = maxChunk
	}
	var fp uint64
	norm := avgChunk
	if norm > n {
		norm = n
	}
	for i := minChunk; i < norm; i++ {
		fp = (fp << 1) + gearTable[buf[i]]
		if (fp & maskS) == 0 {
			return i + 1
		}
	}
	for i := norm; i < n; i++ {
		fp = (fp << 1) + gearTable[buf[i]]
		if (fp & maskL) == 0 {
			return i + 1
		}
	}
	return n
}

func hashBytes(b []byte) string {
	sum := sha256.Sum256(b)
	return hex.EncodeToString(sum[:])
}

// ChunkFile streams path using Gear-hash FastCDC without loading the file into RAM.
func ChunkFile(path string) (Manifest, error) {
	f, err := os.Open(path)
	if err != nil {
		return Manifest{}, err
	}
	defer f.Close()

	buf := make([]byte, maxChunk)
	var m Manifest
	valid, eof := 0, false

	for !eof || valid > 0 {
		for !eof && valid < maxChunk {
			n, rerr := f.Read(buf[valid:])
			valid += n
			if errors.Is(rerr, io.EOF) {
				eof = true
			} else if rerr != nil {
				return Manifest{}, rerr
			}
		}
		if valid == 0 {
			break
		}
		cut := cutPoint(buf[:valid])
		m.Chunks = append(m.Chunks, ChunkRef{
			Hash:   hashBytes(buf[:cut]),
			Offset: m.TotalSize,
			Size:   int64(cut),
		})
		m.TotalSize += int64(cut)
		copy(buf, buf[cut:valid])
		valid -= cut
	}
	return m, nil
}

// DiffManifests returns unique target chunks missing from local.
func DiffManifests(local, remote Manifest) []ChunkRef {
	have := make(map[string]struct{}, len(local.Chunks))
	for _, c := range local.Chunks {
		have[c.Hash] = struct{}{}
	}
	seen := make(map[string]struct{})
	var missing []ChunkRef
	for _, c := range remote.Chunks {
		if _, ok := have[c.Hash]; ok {
			continue
		}
		if _, dup := seen[c.Hash]; dup {
			continue
		}
		seen[c.Hash] = struct{}{}
		missing = append(missing, c)
	}
	return missing
}

// ApplyDelta reconstructs outPath by reusing local chunks from basePath and fetching missing ones.
func ApplyDelta(basePath, outPath string, target Manifest, fetchChunk func(hash string) ([]byte, error)) error {
	localIdx := make(map[string]ChunkRef)
	var baseFile *os.File
	if basePath != "" {
		if lm, err := ChunkFile(basePath); err == nil {
			for _, c := range lm.Chunks {
				localIdx[c.Hash] = c
			}
			if bf, err := os.Open(basePath); err == nil {
				baseFile = bf
				defer baseFile.Close()
			}
		}
	}

	tmp, err := os.CreateTemp(filepath.Dir(outPath), ".delta-*.tmp")
	if err != nil {
		return err
	}
	tmpName := tmp.Name()
	cleanup := true
	defer func() {
		if cleanup {
			_ = tmp.Close()
			_ = os.Remove(tmpName)
		}
	}()

	scratch := make([]byte, maxChunk)
	for _, ref := range target.Chunks {
		if ref.Size <= 0 || ref.Size > maxChunk {
			return fmt.Errorf("invalid chunk size %d for %s", ref.Size, ref.Hash)
		}
		var chunk []byte
		if lref, ok := localIdx[ref.Hash]; ok && baseFile != nil && lref.Size == ref.Size {
			buf := scratch[:ref.Size]
			if _, err := baseFile.ReadAt(buf, lref.Offset); err == nil && hashBytes(buf) == ref.Hash {
				chunk = buf
			}
		}
		if chunk == nil {
			if fetchChunk == nil {
				return fmt.Errorf("missing chunk %s and fetchChunk is nil", ref.Hash)
			}
			fetched, err := fetchChunk(ref.Hash)
			if err != nil {
				return fmt.Errorf("fetch chunk %s: %w", ref.Hash, err)
			}
			if int64(len(fetched)) != ref.Size || hashBytes(fetched) != ref.Hash {
				return fmt.Errorf("sha256 or size mismatch for chunk %s", ref.Hash)
			}
			chunk = fetched
		}
		if _, err := tmp.Write(chunk); err != nil {
			return err
		}
	}
	if baseFile != nil {
		_ = baseFile.Close()
	}
	if err := tmp.Close(); err != nil {
		return err
	}
	if err := os.Rename(tmpName, outPath); err != nil {
		return err
	}
	cleanup = false
	return nil
}
