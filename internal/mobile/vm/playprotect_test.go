// SPDX-License-Identifier: AGPL-3.0-or-later

package vm

import (
	"encoding/base64"
	"strings"
	"testing"
)

func TestParsePlayProtectCompliance(t *testing.T) {
	realUncertified := "CpQGCtcCCAESBgiyguPYBhoGCLyGj9kGIgoI7ovCyOzu/+czKvEBClBYaWFvbWkvdmVudXNfZ2xvYmFsL3ZlbnVzOjEzL1RLUTEuMjIwODI5LjAwMi9WMTQuMC40LjAuVEtCTUlYTTp1c2VyL3JlbGVhc2Uta2V5cxIGWGlhb21pGgx2ZW51c19nbG9iYWwiBXZlbnVzKgZYaWFvbWkyCE0yMDExSzJHOgBAJUpgZ2VuZXJpYy9hb3NwX2NmX2FybTY0X29ubHlfcGhvbmUvdnNvY19hcm02NF9vbmx5OjE3L0NQMkEuMjYwNjA1LjAxNi8xNjk2ODcwNjp1c2VyZGVidWcvdGVzdC1rZXlzWAFiBm9yYW5nZTIdChZjb20uZ29vZ2xlLmFuZHJvaWQuZ21zEMvvmX46JGI1MDMwNjhmLTNhMDMtNDAwOC05YTNiLTdjODM1OTM0MzM3ZiK5AQp1CnMI7MLsrQ8SawpfCjd0eXBlLmdvb2dsZWFwaXMuY29tL2dvb2dsZS5jcnlwdG8udGluay5FZDI1NTE5UHVibGljS2V5EiISIBEfgDPt1GsYldPUKVu2RyiMixYAir6OicDOlNolGlFWGAMQARjswuytDyADEkDc3n3n063vIBM46gixSFLeQv3/AdtkUI+xrOFrLRMgcsghUJT2O+FuenI/WuykLCeKe4tKLXU8l8WsSVwCZioCIrkBCnUKcwiAgPC4BRJrCl8KN3R5cGUuZ29vZ2xlYXBpcy5jb20vZ29vZ2xlLmNyeXB0by50aW5rLkVkMjU1MTlQdWJsaWNLZXkSIhIg1XICP1GJXg3YUQrB9QXkdStXH0sRiNWnkv4jNx1U/18YAxABGICA8LgFIAMSQEqysdypa0glrRHZBiefVu3WiK01sCzC5hRVfpRJFO2gfUDRi5MStNvRAJCqfl+1DV1mTm/9LECHUcsccVFHWQ8qQIO2VW4V74V4hxzU3MUW+xRgmbxk8CcW3OR4TIlHy/JaXKMQ4WOde4FlLPY/TS/usdBXD9IuabHZW3muEn7NBwM="
	realCertified := "CoQGCscCCAISBgiKiuPYBhoGCJrJ6NgGIgoIid+ckor8v/A1KuEBClBYaWFvbWkvdmVudXNfZ2xvYmFsL3ZlbnVzOjEzL1RLUTEuMjIwODI5LjAwMi9WMTQuMC40LjAuVEtCTUlYTTp1c2VyL3JlbGVhc2Uta2V5cxIGWGlhb21pGgx2ZW51c19nbG9iYWwiBXZlbnVzKgZYaWFvbWkyCE0yMDExSzJHOgBAJUpQWGlhb21pL3ZlbnVzX2dsb2JhbC92ZW51czoxMy9US1ExLjIyMDgyOS4wMDIvVjE0LjAuNC4wLlRLQk1JWE06dXNlci9yZWxlYXNlLWtleXNYAWIGb3JhbmdlMh0KFmNvbS5nb29nbGUuYW5kcm9pZC5nbXMQk8eEeTokN2ZlN2RhYWUtOWI2MS00ODY0LWEwMjItMmVmOTcxZTBkMDM2IrkBCnUKcwjswuytDxJrCl8KN3R5cGUuZ29vZ2xlYXBpcy5jb20vZ29vZ2xlLmNyeXB0by50aW5rLkVkMjU1MTlQdWJsaWNLZXkSIhIgER+AM+3UaxiV09QpW7ZHKIyLFgCKvo6JwM6U2iUaUVYYAxABGOzC7K0PIAMSQNzefefTre8gEzjqCLFIUt5C/f8B22RQj7Gs4WstEyByyCFQlPY74W56cj9a7KQsJ4p7i0otdTyXxaxJXAJmKgIiuQEKdQpzCICA8LgFEmsKXwo3dHlwZS5nb29nbGVhcGlzLmNvbS9nb29nbGUuY3J5cHRvLnRpbmsuRWQyNTUxOVB1YmxpY0tleRIiEiDVcgI/UYleDdhRCsH1BeR1K1cfSxGI1aeS/iM3HVT/XxgDEAEYgIDwuAUgAxJASrKx3KlrSCWtEdkGJ59W7daIrTWwLMLmFFV+lEkU7aB9QNGLkxK029EAkKp+X7UNXWZOb/0sQIdRyxxxUUdZDypAZOPqsqTOyHxWXvNtq0IURenzOwrV3NZBdsqJ6ow72ZOvN8xG0/hl2VKYR6MgTE+DFTi1gEpkLk48gBCvWLtUCQ=="

	uRaw, err := base64.StdEncoding.DecodeString(realUncertified)
	if err != nil {
		t.Fatal(err)
	}
	uInfo, uStatus, ok := ParsePlayProtectCompliance(uRaw)
	if !ok || uStatus != ComplianceStatusUncertified || uInfo.Status != "uncertified" {
		t.Fatalf("uncertified = (%+v, %d, %v)", uInfo, uStatus, ok)
	}
	if uInfo.GSFID == "" || ParseGSFID(uInfo.GSFID) != uInfo.GSFID {
		t.Fatalf("uncertified GSFID = %q", uInfo.GSFID)
	}
	if uInfo.IssuedAt <= 0 || uInfo.ExpiresAt <= uInfo.IssuedAt {
		t.Fatalf("uncertified timestamps invalid: issued=%d expires=%d", uInfo.IssuedAt, uInfo.ExpiresAt)
	}
	if uInfo.RegistrationURL != PlayProtectUncertifiedURL {
		t.Fatalf("registration url = %q", uInfo.RegistrationURL)
	}
	if uInfo.Kind != "uncertified" {
		t.Fatalf("uncertified kind = %q", uInfo.Kind)
	}

	cRaw, err := base64.StdEncoding.DecodeString(realCertified)
	if err != nil {
		t.Fatal(err)
	}
	cInfo, cStatus, ok := ParsePlayProtectCompliance(cRaw)
	if !ok || cStatus != ComplianceStatusCertified || cInfo.Status != "certified" {
		t.Fatalf("certified = (%+v, %d, %v)", cInfo, cStatus, ok)
	}
	if cInfo.Kind != "temporary" {
		t.Fatalf("25h certified kind = %q, want temporary", cInfo.Kind)
	}
	if cInfo.GSFID == "" || cInfo.GSFID == uInfo.GSFID {
		t.Fatalf("certified GSFID = %q (same as uncertified=%q)", cInfo.GSFID, uInfo.GSFID)
	}

	if got := ClassifyPlayProtectKind("certified", 1000, 1000+90000); got != "temporary" {
		t.Fatalf("25h kind = %q", got)
	}
	if got := ClassifyPlayProtectKind("certified", 1000, 1000+172800); got != "temporary" {
		t.Fatalf("48h kind = %q", got)
	}
	if got := ClassifyPlayProtectKind("certified", 1000, 1000+771494); got != "temporary" {
		t.Fatalf("9d kind = %q", got)
	}
	if got := ParsePlayProtectJSON(`{"status":"certified","kind":"permanent","gsfId":"123","issuedAt":1000,"expiresAt":800000}`, 1001); got == nil || got.Kind != "temporary" || got.RegistrationURL != PlayProtectUncertifiedURL {
		t.Fatalf("ParsePlayProtectJSON = %+v", got)
	}
	if ParsePlayProtectJSON("", 1001) != nil || ParsePlayProtectJSON("{bad", 1001) != nil {
		t.Fatal("ParsePlayProtectJSON accepted empty/invalid JSON")
	}

	if _, _, ok := ParsePlayProtectCompliance(uRaw[:20]); ok {
		t.Fatal("truncated protobuf unexpectedly succeeded")
	}
	if _, _, ok := ParsePlayProtectCompliance([]byte("not-a-proto")); ok {
		t.Fatal("garbage input unexpectedly succeeded")
	}
}

func TestPlayProtectFreshness(t *testing.T) {
	for _, status := range []string{"certified", "uncertified"} {
		info := PlayProtectInfo{Status: status, GSFID: "123", IssuedAt: 100, ExpiresAt: 200, CheckedAt: 110}
		if info.At(199).Status != status || info.At(99).Status != "unknown" || info.At(109).Status != "unknown" {
			t.Fatalf("invalid time window for %s", status)
		}
		if got := info.At(200); got.Status != "unknown" || got.Kind != "expired" || got.GSFID != "123" || got.CheckedAt != 110 {
			t.Fatalf("expiry: %+v", got)
		}
		info.ExpiresAt = 0
		if info.At(150).Status != "unknown" {
			t.Fatal("trusted a missing expiry")
		}
	}
}

func TestPlayProtectRefreshScriptNonDestructive(t *testing.T) {
	if strings.Contains(PlayProtectRefreshScript, "'") {
		t.Fatalf("PlayProtectRefreshScript must not contain single quotes: %s", PlayProtectRefreshScript)
	}
	for _, want := range []string{
		"gmscompliance/shared/cache.pb",
		"com.android.vending/cache/gmscompliance.pb",
		"android.server.checkin.CHECKIN",
	} {
		if !strings.Contains(PlayProtectRefreshScript, want) {
			t.Fatalf("PlayProtectRefreshScript missing %q", want)
		}
	}
	for _, forbid := range []string{"pm clear", "checkin_id_token", "accounts_ce.db", "accounts_de.db", "com.google.android.gsf"} {
		if strings.Contains(PlayProtectRefreshScript, forbid) {
			t.Fatalf("PlayProtectRefreshScript must NOT contain destructive %q", forbid)
		}
	}
	if ParseGSFID(" 4255678537152397276\n") != "4255678537152397276" {
		t.Fatal("ParseGSFID failed on valid numeric ID")
	}
	if ParseGSFID("Error: no such table") != "" || ParseGSFID("") != "" {
		t.Fatal("ParseGSFID accepted invalid string")
	}
}
