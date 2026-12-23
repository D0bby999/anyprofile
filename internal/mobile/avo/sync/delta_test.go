package sync

import (
	"bytes"
	"crypto/rand"
	"errors"
	"os"
	"path/filepath"
	"testing"
)

func TestDeltaSyncReuseAndReconstruction(t *testing.T) {
	const imageSize = 8 << 20 // 8 MiB
	dir := t.TempDir()
	basePath := filepath.Join(dir, "base_userdata.img")
	targetPath := filepath.Join(dir, "target_userdata.img")
	outPath := filepath.Join(dir, "synced_userdata.img")

	baseData := make([]byte, imageSize)
	if _, err := rand.Read(baseData); err != nil {
		t.Fatal(err)
	}
	if err := os.WriteFile(basePath, baseData, 0o600); err != nil {
		t.Fatal(err)
	}

	// Mutate 16 KiB in the middle of the 8 MiB image.
	targetData := append([]byte(nil), baseData...)
	mutOffset := imageSize / 2
	mutLen := 16 << 10
	if _, err := rand.Read(targetData[mutOffset : mutOffset+mutLen]); err != nil {
		t.Fatal(err)
	}
	if err := os.WriteFile(targetPath, targetData, 0o600); err != nil {
		t.Fatal(err)
	}

	localM, err := ChunkFile(basePath)
	if err != nil {
		t.Fatalf("ChunkFile(base): %v", err)
	}
	remoteM, err := ChunkFile(targetPath)
	if err != nil {
		t.Fatalf("ChunkFile(target): %v", err)
	}

	missing := DiffManifests(localM, remoteM)
	var missingBytes int64
	for _, c := range missing {
		missingBytes += c.Size
	}
	reuseRatio := float64(remoteM.TotalSize-missingBytes) / float64(remoteM.TotalSize)
	if reuseRatio < 0.95 {
		t.Fatalf("chunk reuse %.2f%% < 95%% (missing %d/%d chunks)", reuseRatio*100, len(missing), len(remoteM.Chunks))
	}

	// Serve only the missing chunks from remoteStore to prove local reuse.
	remoteStore := make(map[string][]byte, len(missing))
	for _, c := range missing {
		remoteStore[c.Hash] = append([]byte(nil), targetData[c.Offset:c.Offset+c.Size]...)
	}
	fetchedCount := 0
	fetch := func(hash string) ([]byte, error) {
		data, ok := remoteStore[hash]
		if !ok {
			return nil, errors.New("unexpected fetch of reusable chunk")
		}
		fetchedCount++
		return data, nil
	}

	if err := ApplyDelta(basePath, outPath, remoteM, fetch); err != nil {
		t.Fatalf("ApplyDelta: %v", err)
	}
	if fetchedCount != len(missing) {
		t.Fatalf("fetched %d chunks, want %d", fetchedCount, len(missing))
	}

	got, err := os.ReadFile(outPath)
	if err != nil {
		t.Fatal(err)
	}
	if !bytes.Equal(got, targetData) {
		t.Fatal("reconstructed image differs from target image")
	}
}
