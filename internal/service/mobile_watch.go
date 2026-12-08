// SPDX-License-Identifier: AGPL-3.0-or-later
package service

import (
	"context"
	"time"

	"github.com/D0bby999/anyprofile/internal/mobile"
	"github.com/D0bby999/anyprofile/internal/netproxy"
)

const (
	proxyWatchEvery  = 2 * time.Minute
	proxyWatchMisses = 2
	proxyPingTarget  = "1.1.1.1:443"
)

func pingProxy(ctx context.Context, up netproxy.Upstream) error {
	c, err := up.DialTunnel(ctx, proxyPingTarget)
	if err != nil {
		return err
	}
	return c.Close()
}

func (s *Service) WatchMobileProxies(ctx context.Context) {
	misses := map[string]int{}
	t := time.NewTicker(proxyWatchEvery)
	defer t.Stop()
	for {
		select {
		case <-ctx.Done():
			return
		case <-t.C:
			s.watchMobileProxies(ctx, misses)
		}
	}
}

func (s *Service) watchMobileProxies(ctx context.Context, misses map[string]int) {
	if s.Mobile == nil {
		return
	}
	ping := s.PingProxy
	if ping == nil {
		ping = pingProxy
	}
	seen := map[string]bool{}
	for _, in := range s.Mobile.List() {
		if in.State != mobile.Running {
			continue
		}
		d, err := s.Store.GetMobileDevice(in.DeviceID)
		if err != nil || d.ProxyID == "" || seen[d.ProxyID] {
			continue
		}
		id := d.ProxyID
		seen[id] = true
		px, err := s.Store.GetProxy(id)
		if err != nil {
			continue
		}
		up, err := s.proxyUpstream(id)
		if err != nil {
			continue
		}
		if err := ping(ctx, up); err != nil {
			misses[id]++
			if misses[id] == proxyWatchMisses && px.FailedAt == "" {
				s.Log.Warn("mobile proxy not answering", "proxy", id, "err", err)
				if s.Store.SaveProxyFailure(id) == nil {
					s.notify("proxies")
				}
			}
			if misses[id] >= proxyWatchMisses {
				lbl := px.Label
				if lbl == "" {
					lbl = px.Host
				}
				s.updateProxyBadges(id, px.Country, "err", lbl+" — Proxy offline")
			}
			continue
		}
		misses[id] = 0
		if px.FailedAt != "" {
			_, _ = s.CheckProxyByID(ctx, id)
			lbl := px.Label
			if lbl == "" {
				lbl = px.Host
			}
			s.updateProxyBadges(id, px.Country, "ok", lbl)
		}
	}
	for id := range misses {
		if !seen[id] {
			delete(misses, id)
		}
	}
}

func (s *Service) updateProxyBadges(proxyID, country, status, label string) {
	if s.Mobile == nil {
		return
	}
	for _, in := range s.Mobile.List() {
		if in.State != mobile.Running {
			continue
		}
		if d, err := s.Store.GetMobileDevice(in.DeviceID); err == nil && d.ProxyID == proxyID {
			s.pushMobileBadge(d.ID, country, status, label)
		}
	}
}
