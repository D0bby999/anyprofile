// SPDX-License-Identifier: AGPL-3.0-or-later

package service

import (
	"context"
	"crypto/rand"
	"encoding/hex"
	"errors"
	"strconv"

	"github.com/D0bby999/anyprofile/internal/apperr"
	"github.com/D0bby999/anyprofile/internal/launcher"
	"github.com/D0bby999/anyprofile/internal/secrets"
	"github.com/D0bby999/anyprofile/internal/store"
)

const DefaultAPIPort = 51525

type APISettings struct {
	Enabled        bool `json:"enabled"`
	Port           int  `json:"port"`
	AgentManage    bool `json:"agentManage"`
	AgentMuteAudio bool `json:"agentMuteAudio"`
}

func (s *Service) APISettings() APISettings {
	a := APISettings{Port: DefaultAPIPort, AgentMuteAudio: true}
	if v, _ := s.Store.GetSetting("api_enabled"); v == "1" {
		a.Enabled = true
	}
	if v, _ := s.Store.GetSetting("api_port"); v != "" {
		if n, err := strconv.Atoi(v); err == nil {
			a.Port = n
		}
	}
	if v, _ := s.Store.GetSetting("agent_manage"); v == "1" {
		a.AgentManage = true
	}
	if v, _ := s.Store.GetSetting(store.SettingAgentMuteAudio); v == "0" {
		a.AgentMuteAudio = false
	}
	return a
}

func (s *Service) SetAPISettings(a APISettings) error {
	if a.Port < 1024 || a.Port > 65535 {
		return apperr.New("api_bad_port", "the port must be between 1024 and 65535")
	}
	if a.Enabled {
		if _, err := s.APIToken(); err != nil {
			return err
		}
	}
	enabled := "0"
	if a.Enabled {
		enabled = "1"
	}
	if err := s.Store.SetSetting("api_enabled", enabled); err != nil {
		return err
	}
	if err := s.Store.SetSetting("api_port", strconv.Itoa(a.Port)); err != nil {
		return err
	}
	manage := "0"
	if a.AgentManage {
		manage = "1"
	}
	if err := s.Store.SetSetting("agent_manage", manage); err != nil {
		return err
	}
	muteAudio := "0"
	if a.AgentMuteAudio {
		muteAudio = "1"
	}
	if err := s.Store.SetSetting(store.SettingAgentMuteAudio, muteAudio); err != nil {
		return err
	}
	s.notify("settings")
	return nil
}

func (s *Service) APIToken() (string, error) {
	b, err := s.Secrets.Get(secrets.ServiceAPIToken, "app")
	if errors.Is(err, secrets.ErrNotFound) {
		return s.NewAPIToken()
	}
	if err != nil {
		return "", err
	}
	return string(b), nil
}

func (s *Service) NewAPIToken() (string, error) {
	b := make([]byte, 32)
	if _, err := rand.Read(b); err != nil {
		return "", err
	}
	tok := hex.EncodeToString(b)
	if err := s.Secrets.Set(secrets.ServiceAPIToken, "app", []byte(tok)); err != nil {
		return "", err
	}
	return tok, nil
}

func (s *Service) StartProfile(ctx context.Context, id string, devtools bool) error {
	return s.startProfile(ctx, id, devtools, false)
}

func (s *Service) StartProfileHeadless(ctx context.Context, id string, devtools bool) error {
	return s.startProfile(ctx, id, devtools, true)
}

func (s *Service) startProfile(ctx context.Context, id string, devtools, headless bool) error {
	p, err := s.Store.GetProfile(id)
	if err != nil {
		return err
	}
	if p.DeletedAt != "" {
		return apperr.New("profile_trashed", "move the profile out of the trash first")
	}
	if in, running := s.Launcher.Info(id); running {
		if devtools && in.CDPPort == 0 {
			return apperr.New("api_running_without_devtools", "the profile is open without DevTools; stop it first")
		}
		return nil
	}
	if devtools && !p.CDPNextLaunch {
		p.CDPNextLaunch = true
		if err := s.Store.UpdateProfile(p); err != nil {
			return err
		}
	}
	if s.Launcher.BeforeStart == nil {
		s.RefreshLaunchIdentity(ctx, id)
	}
	if headless {
		return s.Launcher.StartHeadless(ctx, id)
	}
	return s.Launcher.StartBehind(ctx, id)
}

func (s *Service) ProfileState(id string) launcher.Info {
	if in, ok := s.Launcher.Info(id); ok {
		return in
	}
	return launcher.Info{ProfileID: id, State: launcher.Stopped}
}

func (s *Service) LiveProfiles() ([]ProfileRow, error) {
	return s.ListProfiles(store.ProfileFilter{})
}
