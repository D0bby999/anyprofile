// SPDX-License-Identifier: AGPL-3.0-or-later

//go:build darwin || windows

package avo

const (
	complianceStatusUncertified uint64 = 1
	complianceStatusCertified   uint64 = 2
)

// parseComplianceStatus extracts the Play Protect verdict from GMS's
// gmscompliance/shared/cache.pb (outer field 1 -> inner field 1 -> field 1 varint).
func parseComplianceStatus(raw []byte) (uint64, bool) {
	outer, ok := protoBytesField(raw, 1)
	if !ok {
		return 0, false
	}
	inner, ok := protoBytesField(outer, 1)
	if !ok {
		return 0, false
	}
	return protoVarintField(inner, 1)
}

func readVarint(b []byte) (uint64, int) {
	var v uint64
	for i := 0; i < len(b) && i < 10; i++ {
		c := b[i]
		v |= uint64(c&0x7f) << (7 * i)
		if c&0x80 == 0 {
			return v, i + 1
		}
	}
	return 0, 0
}

func skipProtoValue(b []byte, wt uint64) int {
	switch wt {
	case 0:
		_, n := readVarint(b)
		return n
	case 1:
		if len(b) < 8 {
			return 0
		}
		return 8
	case 2:
		ln, n := readVarint(b)
		if n == 0 || ln > uint64(len(b)-n) {
			return 0
		}
		return n + int(ln)
	case 5:
		if len(b) < 4 {
			return 0
		}
		return 4
	default:
		return 0
	}
}

func protoBytesField(b []byte, field uint64) ([]byte, bool) {
	for len(b) > 0 {
		tag, n := readVarint(b)
		if n == 0 {
			return nil, false
		}
		b = b[n:]
		fn, wt := tag>>3, tag&7
		if fn == field && wt == 2 {
			ln, m := readVarint(b)
			if m == 0 || ln > uint64(len(b)-m) {
				return nil, false
			}
			return b[m : m+int(ln)], true
		}
		skip := skipProtoValue(b, wt)
		if skip == 0 {
			return nil, false
		}
		b = b[skip:]
	}
	return nil, false
}

func protoVarintField(b []byte, field uint64) (uint64, bool) {
	for len(b) > 0 {
		tag, n := readVarint(b)
		if n == 0 {
			return 0, false
		}
		b = b[n:]
		fn, wt := tag>>3, tag&7
		if fn == field && wt == 0 {
			v, m := readVarint(b)
			if m == 0 {
				return 0, false
			}
			return v, true
		}
		skip := skipProtoValue(b, wt)
		if skip == 0 {
			return 0, false
		}
		b = b[skip:]
	}
	return 0, false
}
