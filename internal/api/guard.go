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
	low := strings.ToLower(rawURL)
	if rawURL == "" || low == "about:blank" || low == "chrome://newtab" || low == "chrome://newtab/" {
		return nil
	}
	u, err := url.Parse(rawURL)
	if err != nil {
		return apperr.Newf("origin_blocked", "URL %q blocked by session origins policy", rawURL).Never()
	}
	scheme := strings.ToLower(u.Scheme)
	if scheme != "http" && scheme != "https" {
		return apperr.Newf("origin_blocked", "scheme %q blocked by session origins policy", u.Scheme).Never()
	}
	host := strings.ToLower(strings.TrimSuffix(u.Hostname(), "."))
	if host == "" {
		return apperr.Newf("origin_blocked", "URL %q has no host and is blocked by session origins policy", rawURL).Never()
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

var secondLevelTLDs = map[string]bool{
	"co.uk": true, "org.uk": true, "ac.uk": true, "gov.uk": true,
	"com.au": true, "net.au": true, "org.au": true,
	"com.vn": true, "net.vn": true, "org.vn": true, "edu.vn": true, "gov.vn": true,
	"co.jp": true, "ne.jp": true, "or.jp": true,
	"com.br": true, "com.mx": true, "com.sg": true, "com.hk": true, "com.tw": true, "co.kr": true, "co.in": true, "com.cn": true,
}

// registrableSiteLabel returns the eTLD+1 brand label (e.g. login.github.com -> "github",
// github.evil.com -> "evil") so attacker subdomains cannot match another site's vault entry.
func registrableSiteLabel(pageURL string) string {
	u, err := url.Parse(pageURL)
	if err != nil {
		return ""
	}
	host := strings.ToLower(strings.TrimSuffix(u.Hostname(), "."))
	if host == "" {
		return ""
	}
	parts := strings.Split(host, ".")
	if len(parts) == 1 {
		return parts[0]
	}
	if len(parts) >= 3 && secondLevelTLDs[parts[len(parts)-2]+"."+parts[len(parts)-1]] {
		return parts[len(parts)-3]
	}
	return parts[len(parts)-2]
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
		site = registrableSiteLabel(pageURL)
	}
	val, err := vr.ResolveSecret(profileID, site, field)
	if err != nil {
		return "", true, err
	}
	return val, true, nil
}
