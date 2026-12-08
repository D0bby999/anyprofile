// SPDX-License-Identifier: AGPL-3.0-or-later

package service

import (
	"context"
	"errors"

	"github.com/D0bby999/anyprofile/internal/netproxy"
	"github.com/D0bby999/anyprofile/internal/store"
)

type Flag struct {
	ID     string            `json:"id"`
	Level  string            `json:"level"`
	Params map[string]string `json:"params"`
}

type ExitSummary struct {
	IP      string `json:"ip"`
	Country string `json:"country"`
	At      string `json:"at"`
}

const maxErrorParam = 80

func exitFlags(p store.Profile, latest, previous *store.Session) []Flag {
	flags := []Flag{}
	if p.ProxyID == "" {
		return append(flags, Flag{ID: "direct", Level: "info", Params: map[string]string{}})
	}
	if latest == nil || latest.ID == 0 {
		return flags
	}
	if latest.ExitError != "" {
		if netproxy.IsAuthError(errors.New(latest.ExitError)) {
			return append(flags, Flag{ID: "proxy_rejected", Level: "danger", Params: map[string]string{}})
		}
		msg := latest.ExitError
		if len(msg) > maxErrorParam {
			msg = msg[:maxErrorParam] + "…"
		}
		return append(flags, Flag{ID: "exit_failed", Level: "warn", Params: map[string]string{"error": msg}})
	}
	if previous != nil && previous.ID != 0 && previous.ExitIP != "" && previous.ProxyID == latest.ProxyID {
		switch {
		case previous.ExitCountry != latest.ExitCountry:
			flags = append(flags, Flag{ID: "country_changed", Level: "danger",
				Params: map[string]string{"from": previous.ExitCountry, "to": latest.ExitCountry}})
		case previous.ExitIP != latest.ExitIP:
			flags = append(flags, Flag{ID: "ip_changed", Level: "info", Params: map[string]string{}})
		}
	}
	if latest.ExitTZ != "" && netproxy.CanonicalZone(latest.ExitTZ) != netproxy.CanonicalZone(p.Timezone) {
		flags = append(flags, Flag{ID: "tz_mismatch", Level: "warn",
			Params: map[string]string{"profile": p.Timezone, "ip": latest.ExitTZ}})
	}
	if latest.ExitTZ6 != "" && netproxy.CanonicalZone(latest.ExitTZ6) != netproxy.CanonicalZone(p.Timezone) {
		flags = append(flags, Flag{ID: "ipv6_elsewhere", Level: "warn",
			Params: map[string]string{"profile": p.Timezone, "ip": latest.ExitTZ6}})
	}
	return flags
}

func (s *Service) Sessions(profileID string) ([]store.Session, error) {
	return s.Store.Sessions(profileID, 20)
}

func (s *Service) MatchExit(ctx context.Context, profileID string) error {
	p, err := s.Store.GetProfile(profileID)
	if err != nil {
		return err
	}
	if p.ProxyID != "" {
		if _, err := s.CheckProxyByID(ctx, p.ProxyID); err != nil {
			return err
		}
	}
	if err := s.applyNetwork(ctx, &p); err != nil {
		return err
	}
	if err := s.Store.UpdateProfile(p); err != nil {
		return err
	}
	s.notify("profiles")
	return nil
}
