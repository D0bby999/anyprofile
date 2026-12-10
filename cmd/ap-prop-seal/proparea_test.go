// SPDX-License-Identifier: AGPL-3.0-or-later

package main

import (
	"encoding/binary"
	"strings"
	"testing"
)

func buildTestPropArea(t *testing.T, kvs map[string]string) []byte {
	t.Helper()
	buf := make([]byte, 8192)
	binary.LittleEndian.PutUint32(buf[4:8], 10)
	binary.LittleEndian.PutUint32(buf[8:12], propAreaMagic)
	binary.LittleEndian.PutUint32(buf[12:16], propAreaVersion)
	used := 24 // root prop_bt at data[0] (20 bytes + NUL aligned to 4)

	alloc := func(n int) int {
		n = (n + 3) &^ 3
		off := used
		used += n
		return off
	}
	newBT := func(seg string) int {
		off := alloc(20 + len(seg) + 1)
		base := propAreaHdrSize + off
		binary.LittleEndian.PutUint32(buf[base:base+4], uint32(len(seg)))
		copy(buf[base+20:], seg)
		return off
	}
	newInfo := func(name, val string) int {
		off := alloc(propInfoNameOff + len(name) + 1)
		base := propAreaHdrSize + off
		binary.LittleEndian.PutUint32(buf[base:base+4], uint32(len(val))<<serialLenShift|2)
		copy(buf[base+4:], val)
		copy(buf[base+propInfoNameOff:], name)
		return off
	}

	for name, val := range kvs {
		node := 0
		for _, seg := range strings.Split(name, ".") {
			childSlot := propAreaHdrSize + node + 16
			cur := int(binary.LittleEndian.Uint32(buf[childSlot : childSlot+4]))
			if cur == 0 {
				n := newBT(seg)
				binary.LittleEndian.PutUint32(buf[childSlot:childSlot+4], uint32(n))
				node = n
				continue
			}
			for {
				base := propAreaHdrSize + cur
				nlen := int(binary.LittleEndian.Uint32(buf[base : base+4]))
				curName := string(buf[base+20 : base+20+nlen])
				cmp := cmpPropName(seg, curName)
				if cmp == 0 {
					node = cur
					break
				}
				slot := base + 12
				if cmp < 0 {
					slot = base + 8
				}
				next := int(binary.LittleEndian.Uint32(buf[slot : slot+4]))
				if next == 0 {
					n := newBT(seg)
					binary.LittleEndian.PutUint32(buf[slot:slot+4], uint32(n))
					node = n
					break
				}
				cur = next
			}
		}
		info := newInfo(name, val)
		binary.LittleEndian.PutUint32(buf[propAreaHdrSize+node+4:propAreaHdrSize+node+8], uint32(info))
	}
	binary.LittleEndian.PutUint32(buf[0:4], uint32(used))
	return buf
}

func TestPatchPropInArea(t *testing.T) {
	area := buildTestPropArea(t, map[string]string{
		"ro.boot.verifiedbootstate":   "orange",
		"ro.boot.vbmeta.device_state": "unlocked",
		"ro.oem_unlock_supported":     "1",
		"ro.build.type":               "user",
	})

	if v, ok := readPropInArea(area, "ro.boot.verifiedbootstate"); !ok || v != "orange" {
		t.Fatalf("read before patch = %q ok=%v", v, ok)
	}
	changed, err := patchPropInArea(area, "ro.boot.verifiedbootstate", "green")
	if err != nil || !changed {
		t.Fatalf("patch verifiedbootstate: changed=%v err=%v", changed, err)
	}
	changed, err = patchPropInArea(area, "ro.boot.vbmeta.device_state", "locked")
	if err != nil || !changed {
		t.Fatalf("patch device_state: changed=%v err=%v", changed, err)
	}
	if ch, err := patchPropInArea(area, "ro.oem_unlock_supported", "0"); err != nil || !ch {
		t.Fatalf("patch ro.oem_unlock_supported: changed=%v err=%v", ch, err)
	}
	if v, ok := readPropInArea(area, "ro.oem_unlock_supported"); !ok || v != "0" {
		t.Fatalf("ro.oem_unlock_supported after patch = %q ok=%v", v, ok)
	}
	if v, ok := readPropInArea(area, "ro.boot.verifiedbootstate"); !ok || v != "green" {
		t.Fatalf("verifiedbootstate after patch = %q ok=%v", v, ok)
	}
	if v, ok := readPropInArea(area, "ro.boot.vbmeta.device_state"); !ok || v != "locked" {
		t.Fatalf("device_state after patch = %q ok=%v", v, ok)
	}
	if v, ok := readPropInArea(area, "ro.build.type"); !ok || v != "user" {
		t.Fatalf("neighbor property corrupted: %q ok=%v", v, ok)
	}
	// Idempotent on second run.
	if changed, err := patchPropInArea(area, "ro.boot.verifiedbootstate", "green"); err != nil || changed {
		t.Fatalf("expected idempotent no-op, got changed=%v err=%v", changed, err)
	}
	// Rejects longer replacement safely.
	if _, err := patchPropInArea(area, "ro.boot.verifiedbootstate", "longer-than-green"); err != errTooLong {
		t.Fatalf("expected errTooLong, got %v", err)
	}
	if binary.LittleEndian.Uint32(area[4:8]) != 13 {
		t.Fatalf("area serial = %d, want 13", binary.LittleEndian.Uint32(area[4:8]))
	}
}
