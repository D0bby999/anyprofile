// SPDX-License-Identifier: AGPL-3.0-or-later

package netproxy

import (
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"net/http"
	"net/url"
	"strconv"
	"strings"
	"sync"
	"sync/atomic"
	"time"
)

type Exit struct {
	IP           string   `json:"ip"`
	Country      string   `json:"country"`
	City         string   `json:"city"`
	Timezone     string   `json:"timezone"`
	Lat          *float64 `json:"lat"`
	Lon          *float64 `json:"lon"`
	LatencyMs    int64    `json:"latencyMs"`
	Rotating     bool     `json:"rotating"`
	IPv6         string   `json:"ipv6"`
	IPv6Timezone string   `json:"ipv6Timezone"`
	Source       string   `json:"source"`
}

var (
	ipinfoURL = "https://ipinfo.io/json"
	ipwhoURL  = "https://ipwho.is/"
	ipifyURL  = "https://api.ipify.org"
	ip64URL   = "https://api64.ipify.org"
	ipinfoAt  = "https://ipinfo.io/%s/json"
)

func clientVia(up Upstream, keepAlive bool) *http.Client {
	return &http.Client{
		Timeout: 25 * time.Second,
		Transport: &http.Transport{
			Proxy:             http.ProxyURL(up.URL()),
			DisableKeepAlives: !keepAlive,
			ForceAttemptHTTP2: true,
		},
	}
}

func Check(ctx context.Context, up Upstream) (Exit, error) {
	t0 := time.Now()
	e, err := geoIPInfo(ctx, clientVia(up, true))
	if err != nil {
		if IsAuthError(err) {
			return Exit{}, ErrUpstreamAuth
		}
		var err2 error
		if e, err2 = geoIPWho(ctx, clientVia(up, true)); err2 != nil {
			if IsAuthError(err2) {
				return Exit{}, ErrUpstreamAuth
			}
			return Exit{}, fmt.Errorf("geoip through proxy: %v; fallback: %v", err, err2)
		}
	}
	e.LatencyMs = time.Since(t0).Milliseconds()
	e.Timezone = NormalizeTimezone(e.Country, e.Timezone)

	fresh := clientVia(up, false)
	var (
		wg       sync.WaitGroup
		rotating atomic.Bool
	)
	wg.Add(3)
	go func() {
		defer wg.Done()
		e.IPv6, e.IPv6Timezone = otherIPv6(ctx, clientVia(up, true), e.IP)
	}()
	for range 2 {
		go func() {
			defer wg.Done()
			ip, err := getText(ctx, fresh, ipifyURL)
			if err == nil && ip != "" && ip != e.IP {
				rotating.Store(true)
			}
		}()
	}
	wg.Wait()
	e.Rotating = rotating.Load()
	return e, nil
}

func otherIPv6(ctx context.Context, c *http.Client, ip4 string) (string, string) {
	ip, err := getText(ctx, c, ip64URL)
	if err != nil || !strings.Contains(ip, ":") || ip == ip4 {
		return "", ""
	}
	e, err := geoIPInfoFrom(ctx, c, fmt.Sprintf(ipinfoAt, url.PathEscape(ip)))
	if err != nil {
		return ip, ""
	}
	return ip, NormalizeTimezone(e.Country, e.Timezone)
}

func getText(ctx context.Context, c *http.Client, u string) (string, error) {
	req, err := http.NewRequestWithContext(ctx, http.MethodGet, u, nil)
	if err != nil {
		return "", err
	}
	resp, err := c.Do(req)
	if err != nil {
		return "", err
	}
	defer resp.Body.Close()
	b, err := io.ReadAll(io.LimitReader(resp.Body, 64<<10))
	if err != nil {
		return "", err
	}
	if resp.StatusCode != http.StatusOK {
		return "", fmt.Errorf("%s: %s", u, resp.Status)
	}
	return strings.TrimSpace(string(b)), nil
}

func geoIPInfo(ctx context.Context, c *http.Client) (Exit, error) {
	return geoIPInfoFrom(ctx, c, ipinfoURL)
}

func geoIPInfoFrom(ctx context.Context, c *http.Client, u string) (Exit, error) {
	body, err := getText(ctx, c, u)
	if err != nil {
		return Exit{}, err
	}
	var r struct{ IP, Country, City, Loc, Timezone string }
	if err := json.Unmarshal([]byte(body), &r); err != nil {
		return Exit{}, err
	}
	if r.IP == "" {
		return Exit{}, errors.New("ipinfo: empty answer")
	}
	e := Exit{IP: r.IP, Country: r.Country, City: r.City, Timezone: r.Timezone, Source: "ipinfo"}
	if lat, lon, ok := strings.Cut(r.Loc, ","); ok {
		if a, err := strconv.ParseFloat(lat, 64); err == nil {
			if b, err := strconv.ParseFloat(lon, 64); err == nil {
				e.Lat, e.Lon = &a, &b
			}
		}
	}
	return e, nil
}

func geoIPWho(ctx context.Context, c *http.Client) (Exit, error) {
	body, err := getText(ctx, c, ipwhoURL)
	if err != nil {
		return Exit{}, err
	}
	var r struct {
		IP          string  `json:"ip"`
		Success     bool    `json:"success"`
		CountryCode string  `json:"country_code"`
		City        string  `json:"city"`
		Latitude    float64 `json:"latitude"`
		Longitude   float64 `json:"longitude"`
		Timezone    struct {
			ID string `json:"id"`
		} `json:"timezone"`
	}
	if err := json.Unmarshal([]byte(body), &r); err != nil {
		return Exit{}, err
	}
	if !r.Success || r.IP == "" {
		return Exit{}, errors.New("ipwho.is: lookup failed")
	}
	return Exit{IP: r.IP, Country: r.CountryCode, City: r.City, Timezone: r.Timezone.ID,
		Lat: &r.Latitude, Lon: &r.Longitude, Source: "ipwho.is"}, nil
}
