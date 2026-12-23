// SPDX-License-Identifier: AGPL-3.0-or-later

package vm

import (
	"encoding/json"
	"strconv"
	"strings"
)

const (
	PlayProtectUncertifiedURL = "https://www.google.com/android/uncertified/"

	ComplianceStatusUncertified uint64 = 1
	ComplianceStatusCertified   uint64 = 2

	// Non-destructive compliance & Play Store cache refresh: preserves Google accounts and GSF ID.
	PlayProtectRefreshScript = `am force-stop com.android.vending; am force-stop com.google.android.gms; rm -f /data/data/com.google.android.gms/files/gmscompliance/shared/cache.pb /data/data/com.android.vending/cache/gmscompliance.pb; rm -rf /data/data/com.android.vending/cache/* /data/data/com.android.vending/code_cache/*; am broadcast -a android.server.checkin.CHECKIN >/dev/null 2>&1 || true`
)

type PlayProtectInfo struct {
	Status          string `json:"status"`
	Kind            string `json:"kind"`
	GSFID           string `json:"gsfId"`
	IssuedAt        int64  `json:"issuedAt,omitempty"`
	ExpiresAt       int64  `json:"expiresAt,omitempty"`
	CheckedAt       int64  `json:"checkedAt,omitempty"`
	RegistrationURL string `json:"registrationUrl"`
}

func ClassifyPlayProtectKind(status string, issuedAt, expiresAt int64) string {
	switch status {
	case "uncertified":
		return "uncertified"
	case "certified":
		if issuedAt <= 0 || expiresAt <= issuedAt {
			return "unknown"
		}
		return "temporary"
	default:
		return "unknown"
	}
}

func (info PlayProtectInfo) At(now int64) PlayProtectInfo {
	info.RegistrationURL = PlayProtectUncertifiedURL
	info.Kind = ClassifyPlayProtectKind(info.Status, info.IssuedAt, info.ExpiresAt)
	switch {
	case info.IssuedAt <= 0 || info.IssuedAt > now || info.ExpiresAt <= info.IssuedAt || info.CheckedAt > now:
		info.Status, info.Kind = "unknown", "unknown"
	case info.ExpiresAt <= now:
		info.Status, info.Kind = "unknown", "expired"
	case info.Kind == "unknown":
		info.Status = "unknown"
	}
	return info
}

func ParsePlayProtectJSON(raw string, now int64) *PlayProtectInfo {
	if strings.TrimSpace(raw) == "" {
		return nil
	}
	var info PlayProtectInfo
	if err := json.Unmarshal([]byte(raw), &info); err != nil {
		return nil
	}
	info = info.At(now)
	return &info
}

// ParsePlayProtectCompliance decodes GMS gmscompliance/shared/cache.pb
// (outer field 1 -> inner field 1 -> status=1, issued=2.1, expires=3.1, gsfId=4.1).
func ParsePlayProtectCompliance(raw []byte) (PlayProtectInfo, uint64, bool) {
	info := PlayProtectInfo{
		Status:          "unknown",
		Kind:            "unknown",
		RegistrationURL: PlayProtectUncertifiedURL,
	}
	outer, ok := protoBytesField(raw, 1)
	if !ok {
		return info, 0, false
	}
	inner, ok := protoBytesField(outer, 1)
	if !ok {
		return info, 0, false
	}
	status, ok := protoVarintField(inner, 1)
	if !ok {
		return info, 0, false
	}
	switch status {
	case ComplianceStatusCertified:
		info.Status = "certified"
	case ComplianceStatusUncertified:
		info.Status = "uncertified"
	}
	if b, ok := protoBytesField(inner, 2); ok {
		if v, ok := protoVarintField(b, 1); ok {
			info.IssuedAt = int64(v)
		}
	}
	if b, ok := protoBytesField(inner, 3); ok {
		if v, ok := protoVarintField(b, 1); ok {
			info.ExpiresAt = int64(v)
		}
	}
	if b, ok := protoBytesField(inner, 4); ok {
		if v, ok := protoVarintField(b, 1); ok && v > 0 {
			info.GSFID = strconv.FormatUint(v, 10)
		}
	}
	info.Kind = ClassifyPlayProtectKind(info.Status, info.IssuedAt, info.ExpiresAt)
	return info, status, true
}

func ParseGSFID(raw string) string {
	s := strings.TrimSpace(raw)
	if s == "" {
		return ""
	}
	for i := 0; i < len(s); i++ {
		if s[i] < '0' || s[i] > '9' {
			return ""
		}
	}
	return s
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
