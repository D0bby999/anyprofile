// SPDX-License-Identifier: AGPL-3.0-or-later

package api

import (
	"testing"
)

func TestCheckOriginAllowed(t *testing.T) {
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
		"file:///etc/passwd",
		"data:text/html,<script>alert(1)</script>",
		"javascript:alert(1)",
		"view-source:https://evil.com",
		"chrome://newtab-evil",
	} {
		if err := checkOriginAllowed(allowed, badURL); err == nil {
			t.Fatalf("expected %s to be blocked by origins policy", badURL)
		}
	}
}

func TestRegistrableSiteLabelPreventsSubdomainPhishing(t *testing.T) {
	cases := []struct {
		url  string
		want string
	}{
		{"https://login.github.com/session", "github"},
		{"https://github.evil.com/phish", "evil"},
		{"https://shop.shopee.com.vn/item", "shopee"},
		{"https://www.amazon.co.uk/dp/123", "amazon"},
		{"http://localhost:8080/login", "localhost"},
	}
	for _, tc := range cases {
		if got := registrableSiteLabel(tc.url); got != tc.want {
			t.Fatalf("registrableSiteLabel(%q) = %q, want %q", tc.url, got, tc.want)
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
