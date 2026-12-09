// SPDX-License-Identifier: AGPL-3.0-or-later

package main

import (
	"bytes"
	"encoding/binary"
	"errors"
	"strings"
)

const (
	propAreaMagic   uint32 = 0x504f5250
	propAreaVersion uint32 = 0xfc6ed0ab
	propAreaHdrSize        = 128
	propValueMax           = 92
	propInfoNameOff        = 4 + propValueMax
	serialDirtyBit  uint32 = 1 << 0
	serialLenShift         = 24
	serialValueMask uint32 = 0x00ffffff
)

var (
	errBadArea  = errors.New("invalid bionic prop_area header")
	errNotFound = errors.New("property not found")
	errTooLong  = errors.New("replacement value exceeds existing length")
)

func validPropArea(buf []byte) (bytesUsed uint32, err error) {
	if len(buf) < propAreaHdrSize {
		return 0, errBadArea
	}
	magic := binary.LittleEndian.Uint32(buf[8:12])
	ver := binary.LittleEndian.Uint32(buf[12:16])
	if magic != propAreaMagic || ver != propAreaVersion {
		return 0, errBadArea
	}
	used := binary.LittleEndian.Uint32(buf[0:4])
	if int(used) > len(buf)-propAreaHdrSize {
		used = uint32(len(buf) - propAreaHdrSize)
	}
	return used, nil
}

// cmpPropName matches Bionic's length-first BST ordering in prop_bt.
func cmpPropName(a, b string) int {
	if len(a) < len(b) {
		return -1
	}
	if len(a) > len(b) {
		return 1
	}
	return strings.Compare(a, b)
}

func findPropInfoOffset(buf []byte, name string) (int, error) {
	used, err := validPropArea(buf)
	if err != nil {
		return 0, err
	}
	data := buf[propAreaHdrSize : propAreaHdrSize+int(used)]
	if len(data) < 20 {
		return 0, errNotFound
	}
	parts := strings.Split(name, ".")
	nodeOff := 0 // root prop_bt at data[0]
	for _, seg := range parts {
		if nodeOff+20 > len(data) {
			return 0, errNotFound
		}
		cur := int(binary.LittleEndian.Uint32(data[nodeOff+16 : nodeOff+20]))
		found := -1
		for steps := 0; cur != 0 && steps < 4096; steps++ {
			if cur+20 > len(data) {
				return 0, errNotFound
			}
			nlen := int(binary.LittleEndian.Uint32(data[cur : cur+4]))
			if cur+20+nlen > len(data) {
				return 0, errNotFound
			}
			curName := string(data[cur+20 : cur+20+nlen])
			cmp := cmpPropName(seg, curName)
			if cmp == 0 {
				found = cur
				break
			}
			if cmp < 0 {
				cur = int(binary.LittleEndian.Uint32(data[cur+8 : cur+12]))
			} else {
				cur = int(binary.LittleEndian.Uint32(data[cur+12 : cur+16]))
			}
		}
		if found < 0 {
			return 0, errNotFound
		}
		nodeOff = found
	}
	if nodeOff+8 > len(data) {
		return 0, errNotFound
	}
	propOff := int(binary.LittleEndian.Uint32(data[nodeOff+4 : nodeOff+8]))
	if propOff == 0 || propOff+propInfoNameOff+len(name)+1 > len(data) {
		return 0, errNotFound
	}
	absOff := propAreaHdrSize + propOff
	gotName := buf[absOff+propInfoNameOff : absOff+propInfoNameOff+len(name)+1]
	if !bytes.Equal(gotName[:len(name)], []byte(name)) || gotName[len(name)] != 0 {
		return 0, errNotFound
	}
	return absOff, nil
}

func readPropInArea(buf []byte, name string) (string, bool) {
	off, err := findPropInfoOffset(buf, name)
	if err != nil {
		return "", false
	}
	serial := binary.LittleEndian.Uint32(buf[off : off+4])
	vlen := int(serial >> serialLenShift)
	if vlen >= propValueMax {
		return "", false
	}
	return string(buf[off+4 : off+4+vlen]), true
}

func patchPropInArea(buf []byte, name, value string) (bool, error) {
	if len(value) >= propValueMax {
		return false, errTooLong
	}
	off, err := findPropInfoOffset(buf, name)
	if err != nil {
		return false, err
	}
	serial := binary.LittleEndian.Uint32(buf[off : off+4])
	oldLen := int(serial >> serialLenShift)
	if oldLen >= propValueMax {
		// Long property indirection is not mutated in-place.
		return false, errTooLong
	}
	oldVal := string(buf[off+4 : off+4+oldLen])
	if oldVal == value {
		return false, nil
	}
	if len(value) > oldLen {
		return false, errTooLong
	}
	// Mark dirty (odd serial), write NUL-padded value, then publish new length + even counter.
	dirty := (serial & serialValueMask) | serialDirtyBit
	binary.LittleEndian.PutUint32(buf[off:off+4], dirty)
	for i := 0; i < propValueMax; i++ {
		buf[off+4+i] = 0
	}
	copy(buf[off+4:], value)
	nextCnt := ((serial & serialValueMask) + 2) &^ serialDirtyBit & serialValueMask
	binary.LittleEndian.PutUint32(buf[off:off+4], (uint32(len(value))<<serialLenShift)|nextCnt)
	areaSerial := binary.LittleEndian.Uint32(buf[4:8])
	binary.LittleEndian.PutUint32(buf[4:8], areaSerial+1)
	return true, nil
}
