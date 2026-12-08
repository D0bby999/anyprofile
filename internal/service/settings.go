// SPDX-License-Identifier: AGPL-3.0-or-later

package service

import (
	"sort"
	"strconv"

	"github.com/D0bby999/anyprofile/internal/apperr"
	"github.com/D0bby999/anyprofile/internal/engine"
	"github.com/D0bby999/anyprofile/internal/store"
)

var languages = map[string]bool{"en": true, "vi": true}

func (s *Service) Language() string {
	if v, err := s.Store.GetSetting("language"); err == nil && languages[v] {
		return v
	}
	return "en"
}

func (s *Service) SetLanguage(lang string) error {
	if !languages[lang] {
		return apperr.Newf("bad_language", "unsupported language %q", lang)
	}
	if err := s.Store.SetSetting("language", lang); err != nil {
		return err
	}
	s.notify("settings")
	return nil
}

func (s *Service) DefaultEngine() string {
	if v, err := s.Store.GetSetting("default_engine"); err == nil && s.Engines[v] != nil {
		return v
	}
	if s.Engines[s.Preferred] != nil {
		return s.Preferred
	}
	ids := make([]string, 0, len(s.Engines))
	for id := range s.Engines {
		ids = append(ids, id)
	}
	sort.Strings(ids)
	if len(ids) == 0 {
		return ""
	}
	return ids[0]
}

func (s *Service) engineFor(id string) (engine.Engine, error) {
	if id == "" {
		id = s.DefaultEngine()
	}
	if eng := s.Engines[id]; eng != nil {
		return eng, nil
	}
	return nil, apperr.New("bad_engine", "unknown engine")
}

type Defaults struct {
	Engine string `json:"engine"`
	Site   string `json:"site"`
	Proxy  string `json:"proxy"`
	OnOpen string `json:"onOpen"`
}

func (s *Service) Defaults() Defaults {
	d := Defaults{Engine: s.DefaultEngine(), Site: "other", Proxy: "auto", OnOpen: "start"}
	if v, err := s.Store.GetSetting("default_site"); err == nil && v != "" && s.checkSite(v) == nil {
		d.Site = v
	}
	if v, err := s.Store.GetSetting("default_proxy"); err == nil && v == "none" {
		d.Proxy = "none"
	}
	if v, err := s.Store.GetSetting(store.SettingOnOpen); err == nil && v == "restore" {
		d.OnOpen = "restore"
	}
	return d
}

func (s *Service) SetDefaults(d Defaults) error {
	if err := s.checkSite(d.Site); err != nil {
		return err
	}
	if d.Proxy != "auto" && d.Proxy != "none" {
		return apperr.New("bad_proxy_mode", "proxy must be auto or none")
	}
	if d.OnOpen != "restore" && d.OnOpen != "start" {
		return apperr.New("bad_on_open", "on open must be restore or start")
	}
	if s.Engines[d.Engine] == nil {
		return apperr.New("bad_engine", "unknown engine")
	}
	if err := s.Store.SetSetting("default_engine", d.Engine); err != nil {
		return err
	}
	if err := s.Store.SetSetting("default_site", d.Site); err != nil {
		return err
	}
	if err := s.Store.SetSetting("default_proxy", d.Proxy); err != nil {
		return err
	}
	if err := s.Store.SetSetting(store.SettingOnOpen, d.OnOpen); err != nil {
		return err
	}
	s.notify("settings")
	return nil
}

func (s *Service) Onboarded() bool {
	if v, err := s.Store.GetSetting("onboarded"); err == nil && v == "1" {
		return true
	}
	if n, err := s.Store.ProfileCount(); err == nil && n > 0 {
		if err := s.Store.SetSetting("onboarded", "1"); err != nil {
			s.Log.Warn("save onboarded", "err", err)
		}
		return true
	}
	return false
}

func (s *Service) FinishOnboarding() error {
	if err := s.Store.SetSetting("onboarded", "1"); err != nil {
		return err
	}
	s.notify("settings")
	return nil
}

func (s *Service) MaxConcurrentLaunches() int {
	if v, err := s.Store.GetSetting(store.SettingMaxConcurrentLaunches); err == nil {
		if n, err := strconv.Atoi(v); err == nil && n >= 0 {
			return n
		}
	}
	return 0
}

func (s *Service) SetMaxConcurrentLaunches(n int) error {
	if n < 0 {
		return apperr.Newf("bad_max_concurrent_launches", "max concurrent launches must not be negative, got %d", n)
	}
	if err := s.Store.SetSetting(store.SettingMaxConcurrentLaunches, strconv.Itoa(n)); err != nil {
		return err
	}
	if s.Launcher != nil {
		s.Launcher.SetMaxRunning(n)
	}
	s.notify("settings")
	return nil
}

func (s *Service) ApplyLaunchCeiling() {
	if s.Launcher != nil {
		s.Launcher.SetMaxRunning(s.MaxConcurrentLaunches())
	}
}
