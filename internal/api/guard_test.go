// SPDX-License-Identifier: AGPL-3.0-or-later

package api

import (
	"testing"
)

func TestCheckOriginAllowed(t *testing.T) {
	// No origins set -> allow anything.
	if err := checkOriginAllowed(nil, "https://anything.example.com/path"); err != nil {
		t.Fatalf("empty origins should allow all: %v", err)
	}

	allowed := parseAllowedOrigins("https://tiktok.com, *.shopee.vn")
	for _, okURL := range []string{
		"https://tiktok.com/login",
		"https://seller-vn.tiktok.com/dashboard",
		"https://shopee.vn/cart",
		"https://mall.shopee.vn/item",
		"about:blank",
	} {
		if err := checkOriginAllowed(allowed, okURL); err != nil {
			t.Fatalf("expected %s to be allowed, got: %v", okURL, err)
		}
	}
	for _, badURL := range []string{
		"https://evil-tiktok.com/phish",
		"https://tiktok.com.evil.org/",
		"https://mail.google.com/mail/u/0/",
	} {
		if err := checkOriginAllowed(allowed, badURL); err == nil {
			t.Fatalf("expected %s to be blocked by origins policy", badURL)
		}
	}
}

func TestParseSecretPlaceholder(t *testing.T) {
	cases := []struct {
		in    string
		site  string
		field string
		ok    bool
	}{
		{"vault:password", "", "password", true},
		{"vault:tiktok:password", "tiktok", "password", true},
		{"vault:gmail:login", "gmail", "login", true},
		{"vault:totp", "", "totp", true},
		{"totp:github", "github", "totp", true},
		{"hello world", "", "", false},
		{"vault:unknown", "", "", false},
	}
	for _, tc := range cases {
		s, f, ok := parseSecretPlaceholder(tc.in)
		if ok != tc.ok || s != tc.site || f != tc.field {
			t.Fatalf("parseSecretPlaceholder(%q) = (%q,%q,%v), want (%q,%q,%v)", tc.in, s, f, ok, tc.site, tc.field, tc.ok)
		}
	}
}
