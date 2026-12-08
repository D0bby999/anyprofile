// SPDX-License-Identifier: AGPL-3.0-or-later

package api

import (
	"net/url"
	"strings"

	"github.com/D0bby999/anyprofile/internal/apperr"
)

type VaultResolver interface {
	ResolveSecret(profileID, site, field string) (string, error)
}

func parseAllowedOrigins(raw string) []string {
	if strings.TrimSpace(raw) == "" {
		return nil
	}
	var out []string
	for _, part := range strings.Split(raw, ",") {
		p := strings.ToLower(strings.TrimSpace(part))
		if p == "" {
			continue
		}
		if strings.Contains(p, "://") {
			if u, err := url.Parse(p); err == nil && u.Hostname() != "" {
				p = strings.ToLower(u.Hostname())
			}
		} else if i := strings.IndexAny(p, ":/"); i >= 0 {
			p = p[:i]
		}
		p = strings.TrimPrefix(p, "*.")
		p = strings.Trim(p, ".")
		if p != "" {
			out = append(out, p)
		}
	}
	return out
}

func checkOriginAllowed(allowed []string, rawURL string) error {
	if len(allowed) == 0 {
		return nil
	}
	rawURL = strings.TrimSpace(rawURL)
	if rawURL == "" || strings.HasPrefix(rawURL, "about:") || strings.HasPrefix(rawURL, "chrome://newtab") {
		return nil
	}
	u, err := url.Parse(rawURL)
	if err != nil {
		return apperr.Newf("origin_blocked", "URL %q blocked by session origins policy", rawURL).Never()
	}
	host := strings.ToLower(strings.TrimSuffix(u.Hostname(), "."))
	if host == "" {
		return nil
	}
	for _, dom := range allowed {
		if host == dom || strings.HasSuffix(host, "."+dom) {
			return nil
		}
	}
	return apperr.Newf("origin_blocked", "origin %q is outside allowed origins (%s)", host, strings.Join(allowed, ", ")).Never()
}

func parseSecretPlaceholder(raw string) (site, field string, ok bool) {
	s := strings.TrimSpace(raw)
	low := strings.ToLower(s)
	if low == "totp" || low == "vault:totp" {
		return "", "totp", true
	}
	if strings.HasPrefix(low, "totp:") {
		rest := strings.TrimSpace(s[len("totp:"):])
		if rest != "" {
			return strings.ToLower(rest), "totp", true
		}
		return "", "totp", true
	}
	if !strings.HasPrefix(low, "vault:") {
		return "", "", false
	}
	parts := strings.Split(s[len("vault:"):], ":")
	switch len(parts) {
	case 1:
		f := strings.ToLower(strings.TrimSpace(parts[0]))
		if f == "password" || f == "login" || f == "totp" {
			return "", f, true
		}
	case 2:
		st := strings.ToLower(strings.TrimSpace(parts[0]))
		f := strings.ToLower(strings.TrimSpace(parts[1]))
		if f == "password" || f == "login" || f == "totp" {
			return st, f, true
		}
	}
	return "", "", false
}

func (s *Server) resolveSecretText(profileID, pageURL, raw string) (string, bool, error) {
	site, field, ok := parseSecretPlaceholder(raw)
	if !ok {
		return raw, false, nil
	}
	vr, hasVault := s.backend.(VaultResolver)
	if !hasVault {
		return "", true, apperr.New("vault_unavailable", "vault autofill is not enabled on this server").Never()
	}
	if site == "" && pageURL != "" {
		if u, err := url.Parse(pageURL); err == nil {
			host := strings.ToLower(strings.TrimPrefix(u.Hostname(), "www."))
			if dot := strings.IndexByte(host, '.'); dot > 0 {
				site = host[:dot]
			} else {
				site = host
			}
		}
	}
	val, err := vr.ResolveSecret(profileID, site, field)
	if err != nil {
		return "", true, err
	}
	return val, true, nil
}
