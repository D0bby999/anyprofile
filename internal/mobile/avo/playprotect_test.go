// SPDX-License-Identifier: AGPL-3.0-or-later

//go:build darwin || windows

package avo

import (
	"bytes"
	"encoding/base64"
	"os"
	"path/filepath"
	"testing"
)

func TestParseComplianceStatus(t *testing.T) {
	// Real full GMS cache.pb payloads captured from Google's GmsCompliance server.
	realUncertified := "CpQGCtcCCAESBgiyguPYBhoGCLyGj9kGIgoI7ovCyOzu/+czKvEBClBYaWFvbWkvdmVudXNfZ2xvYmFsL3ZlbnVzOjEzL1RLUTEuMjIwODI5LjAwMi9WMTQuMC40LjAuVEtCTUlYTTp1c2VyL3JlbGVhc2Uta2V5cxIGWGlhb21pGgx2ZW51c19nbG9iYWwiBXZlbnVzKgZYaWFvbWkyCE0yMDExSzJHOgBAJUpgZ2VuZXJpYy9hb3NwX2NmX2FybTY0X29ubHlfcGhvbmUvdnNvY19hcm02NF9vbmx5OjE3L0NQMkEuMjYwNjA1LjAxNi8xNjk2ODcwNjp1c2VyZGVidWcvdGVzdC1rZXlzWAFiBm9yYW5nZTIdChZjb20uZ29vZ2xlLmFuZHJvaWQuZ21zEMvvmX46JGI1MDMwNjhmLTNhMDMtNDAwOC05YTNiLTdjODM1OTM0MzM3ZiK5AQp1CnMI7MLsrQ8SawpfCjd0eXBlLmdvb2dsZWFwaXMuY29tL2dvb2dsZS5jcnlwdG8udGluay5FZDI1NTE5UHVibGljS2V5EiISIBEfgDPt1GsYldPUKVu2RyiMixYAir6OicDOlNolGlFWGAMQARjswuytDyADEkDc3n3n063vIBM46gixSFLeQv3/AdtkUI+xrOFrLRMgcsghUJT2O+FuenI/WuykLCeKe4tKLXU8l8WsSVwCZioCIrkBCnUKcwiAgPC4BRJrCl8KN3R5cGUuZ29vZ2xlYXBpcy5jb20vZ29vZ2xlLmNyeXB0by50aW5rLkVkMjU1MTlQdWJsaWNLZXkSIhIg1XICP1GJXg3YUQrB9QXkdStXH0sRiNWnkv4jNx1U/18YAxABGICA8LgFIAMSQEqysdypa0glrRHZBiefVu3WiK01sCzC5hRVfpRJFO2gfUDRi5MStNvRAJCqfl+1DV1mTm/9LECHUcsccVFHWQ8qQIO2VW4V74V4hxzU3MUW+xRgmbxk8CcW3OR4TIlHy/JaXKMQ4WOde4FlLPY/TS/usdBXD9IuabHZW3muEn7NBwM="
	realCertified := "CoQGCscCCAISBgiKiuPYBhoGCJrJ6NgGIgoIid+ckor8v/A1KuEBClBYaWFvbWkvdmVudXNfZ2xvYmFsL3ZlbnVzOjEzL1RLUTEuMjIwODI5LjAwMi9WMTQuMC40LjAuVEtCTUlYTTp1c2VyL3JlbGVhc2Uta2V5cxIGWGlhb21pGgx2ZW51c19nbG9iYWwiBXZlbnVzKgZYaWFvbWkyCE0yMDExSzJHOgBAJUpQWGlhb21pL3ZlbnVzX2dsb2JhbC92ZW51czoxMy9US1ExLjIyMDgyOS4wMDIvVjE0LjAuNC4wLlRLQk1JWE06dXNlci9yZWxlYXNlLWtleXNYAWIGb3JhbmdlMh0KFmNvbS5nb29nbGUuYW5kcm9pZC5nbXMQk8eEeTokN2ZlN2RhYWUtOWI2MS00ODY0LWEwMjItMmVmOTcxZTBkMDM2IrkBCnUKcwjswuytDxJrCl8KN3R5cGUuZ29vZ2xlYXBpcy5jb20vZ29vZ2xlLmNyeXB0by50aW5rLkVkMjU1MTlQdWJsaWNLZXkSIhIgER+AM+3UaxiV09QpW7ZHKIyLFgCKvo6JwM6U2iUaUVYYAxABGOzC7K0PIAMSQNzefefTre8gEzjqCLFIUt5C/f8B22RQj7Gs4WstEyByyCFQlPY74W56cj9a7KQsJ4p7i0otdTyXxaxJXAJmKgIiuQEKdQpzCICA8LgFEmsKXwo3dHlwZS5nb29nbGVhcGlzLmNvbS9nb29nbGUuY3J5cHRvLnRpbmsuRWQyNTUxOVB1YmxpY0tleRIiEiDVcgI/UYleDdhRCsH1BeR1K1cfSxGI1aeS/iM3HVT/XxgDEAEYgIDwuAUgAxJASrKx3KlrSCWtEdkGJ59W7daIrTWwLMLmFFV+lEkU7aB9QNGLkxK029EAkKp+X7UNXWZOb/0sQIdRyxxxUUdZDypAZOPqsqTOyHxWXvNtq0IURenzOwrV3NZBdsqJ6ow72ZOvN8xG0/hl2VKYR6MgTE+DFTi1gEpkLk48gBCvWLtUCQ=="

	uRaw, err := base64.StdEncoding.DecodeString(realUncertified)
	if err != nil {
		t.Fatal(err)
	}
	if got, ok := parseComplianceStatus(uRaw); !ok || got != complianceStatusUncertified {
		t.Fatalf("realUncertified = (%d, %v), want (1, true)", got, ok)
	}
	cRaw, err := base64.StdEncoding.DecodeString(realCertified)
	if err != nil {
		t.Fatal(err)
	}
	if got, ok := parseComplianceStatus(cRaw); !ok || got != complianceStatusCertified {
		t.Fatalf("realCertified = (%d, %v), want (2, true)", got, ok)
	}
	if _, ok := parseComplianceStatus(uRaw[:20]); ok {
		t.Fatal("truncated protobuf unexpectedly succeeded")
	}
	if _, ok := parseComplianceStatus([]byte("not-a-proto")); ok {
		t.Fatal("garbage input unexpectedly succeeded")
	}
}

func TestStagePropSeal(t *testing.T) {
	dir := t.TempDir()
	if err := stagePropSeal(dir); err != nil {
		t.Fatalf("stagePropSeal: %v", err)
	}
	binPath := filepath.Join(dir, "product", "bin", "ap-prop-seal")
	data, err := os.ReadFile(binPath)
	if err != nil {
		t.Fatalf("read staged binary: %v", err)
	}
	if !bytes.HasPrefix(data, []byte{0x7f, 'E', 'L', 'F'}) {
		t.Fatalf("staged ap-prop-seal is not an ELF binary (header=%x)", data[:min(8, len(data))])
	}
	rcPath := filepath.Join(dir, "product", "etc", "init", "ap-prop-seal.rc")
	rc, err := os.ReadFile(rcPath)
	if err != nil || !bytes.Contains(rc, []byte("exec_start ap_prop_seal")) {
		t.Fatalf("bad init rc: err=%v content=%q", err, rc)
	}
}
