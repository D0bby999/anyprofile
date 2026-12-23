// SPDX-License-Identifier: AGPL-3.0-or-later

//go:build darwin

package avo

import (
	"bytes"
	"context"
	"encoding/binary"
	"os"
	"path/filepath"
	"strings"
	"testing"

	"github.com/D0bby999/anyprofile/internal/mobile"
)

func TestCloneDeviceClonesDisksAndMarksReinit(t *testing.T) {
	avoRoot := t.TempDir()
	for _, rel := range []string{
		"bin/anyprofile-vmm",
		"bin/anyprofile-view",
		"bin/adb",
		"gfxstream/lib64/libgfxstream_backend.dylib",
		"image/v1/boot.img",
		"image/v1/init_boot.img",
		"image/v1/vbmeta.img",
		"image/v1/vendor_boot.img",
		"image/v1/super.img",
		"image/v1/userdata.img",
	} {
		p := filepath.Join(avoRoot, rel)
		if err := os.MkdirAll(filepath.Dir(p), 0o755); err != nil {
			t.Fatal(err)
		}
		if err := os.WriteFile(p, []byte("x"), 0o755); err != nil {
			t.Fatal(err)
		}
	}
	if err := os.WriteFile(filepath.Join(avoRoot, "image/current"), []byte("v1\n"), 0o644); err != nil {
		t.Fatal(err)
	}

	devRoot := t.TempDir()
	d := New(filepath.Join(avoRoot, "qemu"), devRoot, nil)
	d.avoRoot = avoRoot

	src := mobile.Device{ID: "master1", Name: "Master"}
	dst := mobile.Device{ID: "clone1", Name: "Clone #1"}
	srcInst := d.instDir(src)
	if err := os.MkdirAll(srcInst, 0o700); err != nil {
		t.Fatal(err)
	}
	for _, f := range instanceDisks {
		if err := os.WriteFile(filepath.Join(srcInst, f), []byte("disk-"+f), 0o600); err != nil {
			t.Fatal(err)
		}
	}
	_ = os.WriteFile(filepath.Join(srcInst, ".gpu_layers_ready"), []byte("1\n"), 0o600)
	_ = os.WriteFile(filepath.Join(srcInst, "identity.prop"), []byte("ro.build.fingerprint=test/fp\n"), 0o600)

	ref, imgVer, err := d.CloneDevice(context.Background(), src, dst, true)
	if err != nil {
		t.Fatalf("CloneDevice: %v", err)
	}
	if ref != dst.ID || imgVer != "cuttlefish-v1" {
		t.Fatalf("got ref=%q imgVer=%q", ref, imgVer)
	}
	dstInst := d.instDir(dst)
	for _, f := range instanceDisks {
		got, err := os.ReadFile(filepath.Join(dstInst, f))
		if err != nil || string(got) != "disk-"+f {
			t.Fatalf("disk %s: got %q err %v", f, got, err)
		}
	}
	mark, err := os.ReadFile(filepath.Join(dstInst, cloneReinitMarker))
	if err != nil || strings.TrimSpace(string(mark)) != "full" {
		t.Fatalf("expected full reinit marker, got %q err %v", mark, err)
	}
	if !exists(filepath.Join(dstInst, ".gpu_layers_ready")) {
		t.Fatalf("expected .gpu_layers_ready copied")
	}
	if got := readIdentityProp(filepath.Join(dstInst, "identity.prop"), "ro.build.fingerprint"); got != "test/fp" {
		t.Fatalf("expected identity.prop copied to clone, got %q", got)
	}
	if _, _, err := d.CloneDevice(context.Background(), src, dst, false); err == nil {
		t.Fatal("overwrote existing clone")
	}
	if got, err := os.ReadFile(filepath.Join(dstInst, cloneReinitMarker)); err != nil || string(got) != "full\n" {
		t.Fatal("failed clone changed original destination")
	}
	cancelled, cancel := context.WithCancel(context.Background())
	cancel()
	other := mobile.Device{ID: "other"}
	if _, _, err := d.CloneDevice(cancelled, src, other, false); err == nil || exists(d.instDir(other)) {
		t.Fatal("cancelled clone left disks behind")
	}
	if err := os.Truncate(filepath.Join(srcInst, "userdata.img"), 0); err != nil {
		t.Fatal(err)
	}
	if _, _, err := d.CloneDevice(context.Background(), src, other, false); err == nil || exists(d.instDir(other)) {
		t.Fatal("cloned corrupt source disks")
	}
}

func TestPunchZeroHolesPreservesData(t *testing.T) {
	p := filepath.Join(t.TempDir(), "userdata.img")
	f, err := os.Create(p)
	if err != nil {
		t.Fatal(err)
	}
	// Write 1 MiB non-zero, 4 MiB zeros, 1 MiB non-zero.
	data := make([]byte, 1<<20)
	for i := range data {
		data[i] = 0x5A
	}
	zeros := make([]byte, 4<<20)
	if _, err := f.Write(data); err != nil {
		t.Fatal(err)
	}
	if _, err := f.Write(zeros); err != nil {
		t.Fatal(err)
	}
	if _, err := f.Write(data); err != nil {
		t.Fatal(err)
	}
	_ = f.Close()

	if err := punchZeroHoles(p); err != nil {
		t.Fatalf("punchZeroHoles: %v", err)
	}
	raw, err := os.ReadFile(p)
	if err != nil {
		t.Fatal(err)
	}
	if len(raw) != 6<<20 {
		t.Fatalf("logical size changed: %d", len(raw))
	}
	if raw[0] != 0x5A || raw[(1<<20)-1] != 0x5A || raw[1<<20] != 0 || raw[(5<<20)] != 0x5A {
		t.Fatalf("data corrupted after punchZeroHoles")
	}
}

func TestUnsparseImageInPlaceAndCleanup(t *testing.T) {
	dir := t.TempDir()
	img := filepath.Join(dir, "super.img")
	var buf bytes.Buffer
	_ = binary.Write(&buf, binary.LittleEndian, uint32(0xed26ff3a)) // magic
	_ = binary.Write(&buf, binary.LittleEndian, uint16(1))          // major
	_ = binary.Write(&buf, binary.LittleEndian, uint16(0))          // minor
	_ = binary.Write(&buf, binary.LittleEndian, uint16(28))         // file hdr sz
	_ = binary.Write(&buf, binary.LittleEndian, uint16(12))         // chunk hdr sz
	_ = binary.Write(&buf, binary.LittleEndian, uint32(4096))       // blk sz
	_ = binary.Write(&buf, binary.LittleEndian, uint32(4))          // total blks
	_ = binary.Write(&buf, binary.LittleEndian, uint32(3))          // total chunks
	_ = binary.Write(&buf, binary.LittleEndian, uint32(0))          // checksum

	writeChunk := func(kind uint16, blks, total uint32) {
		_ = binary.Write(&buf, binary.LittleEndian, kind)
		_ = binary.Write(&buf, binary.LittleEndian, uint16(0))
		_ = binary.Write(&buf, binary.LittleEndian, blks)
		_ = binary.Write(&buf, binary.LittleEndian, total)
	}
	writeChunk(0xcac1, 1, 12+4096) // RAW
	buf.Write(bytes.Repeat([]byte{0x33}, 4096))
	writeChunk(0xcac3, 2, 12) // DONT_CARE
	writeChunk(0xcac2, 1, 16) // FILL
	buf.Write([]byte{1, 2, 3, 4})

	if err := os.WriteFile(img, buf.Bytes(), 0o600); err != nil {
		t.Fatal(err)
	}
	if err := unsparseImageInPlace(img); err != nil {
		t.Fatalf("unsparseImageInPlace: %v", err)
	}
	raw, err := os.ReadFile(img)
	if err != nil {
		t.Fatal(err)
	}
	if len(raw) != 4*4096 {
		t.Fatalf("raw len = %d, want %d", len(raw), 4*4096)
	}
	if raw[0] != 0x33 || raw[4096] != 0 || !bytes.Equal(raw[3*4096:3*4096+4], []byte{1, 2, 3, 4}) {
		t.Fatalf("unexpected raw contents after unsparse")
	}
	// Second call on already-raw file must be a fast no-op.
	if err := unsparseImageInPlace(img); err != nil {
		t.Fatalf("second unsparseImageInPlace: %v", err)
	}
}

func TestRestoreFailureKeepsOriginalDisks(t *testing.T) {
	d := New(t.TempDir(), t.TempDir(), nil)
	dev := mobile.Device{ID: "restore"}
	inst, backup := d.instDir(dev), t.TempDir()
	if err := os.MkdirAll(inst, 0o700); err != nil {
		t.Fatal(err)
	}
	for _, f := range instanceDisks {
		for dir, value := range map[string]string{inst: "original", backup: "new"} {
			if err := os.WriteFile(filepath.Join(dir, f), []byte(value), 0o600); err != nil {
				t.Fatal(err)
			}
		}
	}
	if err := os.Truncate(filepath.Join(backup, "frp.img"), 0); err != nil {
		t.Fatal(err)
	}
	if err := d.Restore(context.Background(), dev, backup); err == nil {
		t.Fatal("accepted a truncated backup")
	}
	for _, f := range instanceDisks {
		if got, err := os.ReadFile(filepath.Join(inst, f)); err != nil || string(got) != "original" {
			t.Fatalf("restore changed %s before validation: %v", f, err)
		}
	}
}

func TestRestoreLegacyBackupWithSuper(t *testing.T) {
	devRoot := t.TempDir()
	d := New(filepath.Join(t.TempDir(), "qemu"), devRoot, nil)
	dev := mobile.Device{ID: "dev1", Name: "Dev1"}
	bdir := filepath.Join(t.TempDir(), "backup")
	if err := os.MkdirAll(bdir, 0o700); err != nil {
		t.Fatal(err)
	}
	for _, f := range append([]string{"super.img"}, instanceDisks...) {
		if err := os.WriteFile(filepath.Join(bdir, f), []byte("data-"+f), 0o600); err != nil {
			t.Fatal(err)
		}
	}
	if err := d.Restore(context.Background(), dev, bdir); err != nil {
		t.Fatalf("Restore legacy backup: %v", err)
	}
	if exists(filepath.Join(d.instDir(dev), "super.img")) {
		t.Fatalf("Restore should not copy legacy super.img into device inst dir")
	}
	for _, f := range instanceDisks {
		got, err := os.ReadFile(filepath.Join(d.instDir(dev), f))
		if err != nil || string(got) != "data-"+f {
			t.Fatalf("restored %s: got %q err %v", f, got, err)
		}
	}
}

func TestVMMSupportsSuperCapability(t *testing.T) {
	dir := t.TempDir()
	bin := filepath.Join(dir, "anyprofile-vmm")
	if err := os.WriteFile(bin, []byte("#!/bin/sh\necho 'usage: avo-vmm [--userdata FILE]'\n"), 0o700); err != nil {
		t.Fatal(err)
	}
	if vmmSupportsSuper(bin) {
		t.Fatal("legacy binary without --super reported as supported")
	}
	if err := os.WriteFile(bin, []byte("#!/bin/sh\necho 'usage: avo-vmm [--userdata FILE] [--super FILE]'\n"), 0o700); err != nil {
		t.Fatal(err)
	}
	if !vmmSupportsSuper(bin) {
		t.Fatal("upgraded binary with --super not detected after rewrite")
	}
}

func TestBackupRestoreSyncsBakedGMSMarker(t *testing.T) {
	devRoot := t.TempDir()
	d := New(filepath.Join(t.TempDir(), "qemu"), devRoot, nil)
	dev := mobile.Device{ID: "dev-gms", Name: "GMS"}
	inst := d.instDir(dev)
	if err := os.MkdirAll(inst, 0o700); err != nil {
		t.Fatal(err)
	}
	for _, f := range instanceDisks {
		if err := os.WriteFile(filepath.Join(inst, f), []byte("d-"+f), 0o600); err != nil {
			t.Fatal(err)
		}
	}
	if err := os.WriteFile(filepath.Join(inst, bakedGMSMarker), []byte("1\n"), 0o600); err != nil {
		t.Fatal(err)
	}
	bdir := filepath.Join(t.TempDir(), "bak-baked")
	if err := d.Backup(context.Background(), dev, bdir); err != nil {
		t.Fatalf("Backup: %v", err)
	}
	if !exists(filepath.Join(bdir, bakedGMSMarker)) {
		t.Fatal("Backup dropped .baked_gms marker")
	}

	// Restore baked backup into fresh device dir.
	_ = os.RemoveAll(inst)
	if err := d.Restore(context.Background(), dev, bdir); err != nil {
		t.Fatalf("Restore baked: %v", err)
	}
	if !exists(filepath.Join(inst, bakedGMSMarker)) {
		t.Fatal("Restore did not restore .baked_gms marker")
	}

	// Restore legacy (non-baked) backup over baked device must clear .baked_gms.
	_ = os.Remove(filepath.Join(bdir, bakedGMSMarker))
	if err := d.Restore(context.Background(), dev, bdir); err != nil {
		t.Fatalf("Restore legacy: %v", err)
	}
	if exists(filepath.Join(inst, bakedGMSMarker)) {
		t.Fatal("Restore of legacy backup left stale .baked_gms marker")
	}
}

func TestLegacyGMSDeviceMigratesToSharedSuperGMS(t *testing.T) {
	imgDir := t.TempDir()
	gmsDir := filepath.Join(imgDir, "gms")
	instDir := t.TempDir()
	if err := os.MkdirAll(gmsDir, 0o700); err != nil {
		t.Fatal(err)
	}
	// Raw (non-sparse) super.img and super-gms.img + distinct vbmeta.img.
	if err := os.WriteFile(filepath.Join(imgDir, "super.img"), []byte("RAW-BASE-SUPER"), 0o600); err != nil {
		t.Fatal(err)
	}
	if err := os.WriteFile(filepath.Join(imgDir, superGMSName), []byte("RAW-GMS-SUPER"), 0o600); err != nil {
		t.Fatal(err)
	}
	if err := os.WriteFile(filepath.Join(gmsDir, "vbmeta.img"), []byte("VBMETA-FLAGS-0x3"), 0o600); err != nil {
		t.Fatal(err)
	}
	if err := os.WriteFile(filepath.Join(instDir, "vbmeta.img"), []byte("LEGACY-FLAGS-0x1"), 0o600); err != nil {
		t.Fatal(err)
	}

	d := New(filepath.Join(t.TempDir(), "qemu"), t.TempDir(), nil)
	rt := Runtime{ImageDir: imgDir}

	// Non-GMS device stays on clean super.img and leaves vbmeta untouched.
	nonGMSInst := t.TempDir()
	if err := os.WriteFile(filepath.Join(nonGMSInst, "vbmeta.img"), []byte("STOCK-0x0"), 0o600); err != nil {
		t.Fatal(err)
	}
	gotClean, err := d.sharedSuperFor(rt, nonGMSInst, false)
	if err != nil {
		t.Fatalf("sharedSuperFor(non-GMS): %v", err)
	}
	if filepath.Base(gotClean) != "super.img" {
		t.Fatalf("non-GMS got %s, want super.img", gotClean)
	}
	if exists(filepath.Join(nonGMSInst, bakedGMSMarker)) {
		t.Fatal("non-GMS device unexpectedly got .baked_gms")
	}

	// Legacy GMS device (no .baked_gms yet) must select super-gms.img, sync
	// patched vbmeta.img, and stamp .baked_gms.
	gotGMS, err := d.sharedSuperFor(rt, instDir, true)
	if err != nil {
		t.Fatalf("sharedSuperFor(legacy GMS): %v", err)
	}
	if filepath.Base(gotGMS) != superGMSName {
		t.Fatalf("legacy GMS got %s, want %s", gotGMS, superGMSName)
	}
	if !exists(filepath.Join(instDir, bakedGMSMarker)) {
		t.Fatal("legacy GMS device did not get .baked_gms stamped")
	}
	vb, err := os.ReadFile(filepath.Join(instDir, "vbmeta.img"))
	if err != nil || string(vb) != "VBMETA-FLAGS-0x3" {
		t.Fatalf("legacy GMS vbmeta.img = %q err=%v, want VBMETA-FLAGS-0x3", vb, err)
	}
}
