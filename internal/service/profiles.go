// SPDX-License-Identifier: AGPL-3.0-or-later

package service

import (
	"context"
	"encoding/json"
	"net/url"
	"os"
	"path/filepath"
	"sort"
	"strings"
	"time"

	"github.com/D0bby999/anyprofile/internal/apperr"
	"github.com/D0bby999/anyprofile/internal/engine"
	"github.com/D0bby999/anyprofile/internal/fingerprint"
	"github.com/D0bby999/anyprofile/internal/launcher"
	"github.com/D0bby999/anyprofile/internal/secrets"
	"github.com/D0bby999/anyprofile/internal/store"
)

type ProfileRow struct {
	store.Profile
	State        launcher.State      `json:"state"`
	Mode         launcher.Mode       `json:"mode"`
	StateError   string              `json:"stateError"`
	CDPPort      int                 `json:"cdpPort"`
	ProxyLabel   string              `json:"proxyLabel"`
	ProxyCountry string              `json:"proxyCountry"`
	ProxyExitIP  string              `json:"proxyExitIp"`
	ProxyExpiry  string              `json:"proxyExpiry"`
	LastExit     *ExitSummary        `json:"lastExit"`
	Flags        []Flag              `json:"flags"`
	Checks       []fingerprint.Check `json:"checks"`
	Position     int                 `json:"position"`
}

const AutoProxy = "auto"

type NewProfile struct {
	Engine   string   `json:"engine"`
	Name     string   `json:"name"`
	ProxyID  string   `json:"proxyId"`
	Sites    []string `json:"sites"`
	StartURL string   `json:"startUrl"`
	Notes    string   `json:"notes"`
	Tags     []string `json:"tags"`
}

func (s *Service) ListProfiles(f store.ProfileFilter) ([]ProfileRow, error) {
	ps, err := s.Store.ListProfiles(f)
	if err != nil {
		return nil, err
	}
	proxies, err := s.Store.ListProxies()
	if err != nil {
		return nil, err
	}
	byID := map[string]store.Proxy{}
	for _, p := range proxies {
		byID[p.ID] = p
	}
	running := map[string]launcher.Info{}
	for _, in := range s.Launcher.List() {
		running[in.ProfileID] = in
	}
	ids := make([]string, len(ps))
	for i, p := range ps {
		ids[i] = p.ID
	}
	exits, err := s.Store.LatestExits(ids)
	if err != nil {
		return nil, err
	}
	checks, err := s.Store.LatestChecks(ids)
	if err != nil {
		return nil, err
	}
	place := map[string]int{}
	for i, id := range s.profileOrder() {
		place[id] = i + 1
	}
	out := make([]ProfileRow, 0, len(ps))
	for _, p := range ps {
		row := ProfileRow{Profile: p, State: launcher.Stopped, Position: place[p.ID]}
		pair := exits[p.ID]
		row.Flags = exitFlags(p, &pair[0], &pair[1])
		row.Checks = []fingerprint.Check{}
		if raw, ok := checks[p.ID]; ok {
			_ = json.Unmarshal(raw, &row.Checks)
		}
		if pair[0].ExitIP != "" {
			row.LastExit = &ExitSummary{IP: pair[0].ExitIP, Country: pair[0].ExitCountry, At: pair[0].StartedAt}
		}
		if in, ok := running[p.ID]; ok {
			row.State, row.Mode, row.StateError, row.CDPPort = in.State, in.Mode, in.Error, in.CDPPort
		}
		if px, ok := byID[p.ProxyID]; ok {
			row.ProxyLabel, row.ProxyCountry, row.ProxyExitIP = px.Label, px.Country, px.ExitIP
			row.ProxyExpiry = expiry(px.ExpiresOn, s.now())
		}
		out = append(out, row)
	}
	return out, nil
}

const maxOrder = 100000

func (s *Service) profileOrder() []string {
	v, _ := s.Store.GetSetting(store.SettingProfileOrder)
	var ids []string
	if v != "" {
		_ = json.Unmarshal([]byte(v), &ids)
	}
	return ids
}

func (s *Service) SetProfileOrder(ids []string) error {
	if len(ids) > maxOrder {
		return apperr.New("order_too_long", "too many profiles in the order")
	}
	ps, err := s.Store.ListProfiles(store.ProfileFilter{})
	if err != nil {
		return err
	}
	known := make(map[string]bool, len(ps))
	for _, p := range ps {
		known[p.ID] = true
	}
	keep := make([]string, 0, len(ids))
	for _, id := range ids {
		if known[id] {
			keep = append(keep, id)
			known[id] = false
		}
	}
	b, err := json.Marshal(keep)
	if err != nil {
		return err
	}
	if err := s.Store.SetSetting(store.SettingProfileOrder, string(b)); err != nil {
		return err
	}
	s.notify("profiles")
	return nil
}

func (s *Service) QuickCreate(ctx context.Context, name string) (store.Profile, error) {
	return s.CreateProfile(ctx, NewProfile{Name: name, ProxyID: AutoProxy})
}

func normalizeStartURLs(s string) (string, error) {
	var keep []string
	for _, l := range (store.Profile{StartURL: s}).StartURLs() {
		u, err := url.Parse(l)
		if err != nil || (u.Scheme != "http" && u.Scheme != "https") || u.Host == "" {
			return "", apperr.Newf("bad_start_url", "%q is not an http(s) URL", l)
		}
		keep = append(keep, l)
	}
	if len(keep) > 10 {
		return "", apperr.New("too_many_start_urls", "at most 10 start pages")
	}
	return strings.Join(keep, "\n"), nil
}

func composeIdentity(ctx context.Context, eng engine.Engine, version string) (engine.Identity, error) {
	if c, ok := eng.(engine.SeedComposer); ok {
		return c.ComposeIdentity(ctx, version, randomU64())
	}
	return eng.NewIdentity(ctx, randomU64())
}

func (s *Service) CreateProfile(ctx context.Context, in NewProfile) (store.Profile, error) {
	return s.createProfile(ctx, in, nil)
}

func (s *Service) createProfile(ctx context.Context, in NewProfile, configure func(*store.Profile) error) (store.Profile, error) {
	in.Name = strings.TrimSpace(in.Name)
	if in.Name == "" {
		return store.Profile{}, apperr.New("name_required", "profile name is required")
	}
	if err := s.checkSites(in.Sites); err != nil {
		return store.Profile{}, err
	}
	eng, err := s.engineFor(in.Engine)
	if err != nil {
		return store.Profile{}, err
	}
	if in.ProxyID == AutoProxy {
		id, err := s.nextFreeProxy()
		if err != nil {
			return store.Profile{}, err
		}
		in.ProxyID = id
	}
	version := s.newProfileVersion(ctx, eng)
	id, err := composeIdentity(ctx, eng, version)
	if err != nil {
		return store.Profile{}, err
	}
	startURL, err := normalizeStartURLs(in.StartURL)
	if err != nil {
		return store.Profile{}, err
	}
	seed := id.SeedHex
	if seed == "" {
		seed = randomHex(8)
	}
	p := store.Profile{
		ID: randomHex(8), Name: in.Name, Engine: eng.ID(), EngineVersion: version,
		EngineMeta: id.Meta, PersonaID: id.PersonaID, SeedHex: seed, Platform: id.Platform, ProxyID: in.ProxyID,
		Sites: in.Sites, StartURL: startURL, Notes: in.Notes, Tags: in.Tags,
	}
	if err := s.applyNetwork(ctx, &p); err != nil {
		return store.Profile{}, err
	}
	s.regionStartURLs(&p)
	if configure != nil {
		if err := configure(&p); err != nil {
			return store.Profile{}, err
		}
	}
	if err := s.Store.CreateProfile(&p); err != nil {
		return store.Profile{}, err
	}
	s.notify("profiles")
	return p, nil
}

func (s *Service) UpdateProfile(ctx context.Context, p store.Profile) error {
	if err := s.checkSites(p.Sites); err != nil {
		return err
	}
	cur, err := s.Store.GetProfile(p.ID)
	if err != nil {
		return err
	}
	if p.ProxyID != cur.ProxyID {
		if err := s.applyNetwork(ctx, &p); err != nil {
			return err
		}
		s.regionStartURLs(&p)
	}
	startURL, err := normalizeStartURLs(p.StartURL)
	if err != nil {
		return err
	}
	p.StartURL = startURL
	if err := s.Store.UpdateProfile(p); err != nil {
		return err
	}
	s.notify("profiles")
	return nil
}

type ProfilePatch struct {
	Name     *string   `json:"name,omitempty"`
	Sites    *[]string `json:"sites,omitempty"`
	Tags     *[]string `json:"tags,omitempty"`
	FolderID *string   `json:"folderId,omitempty"`
	Notes    *string   `json:"notes,omitempty"`
	StartURL *string   `json:"startUrl,omitempty"`
	ProxyID  *string   `json:"proxyId,omitempty"`
}

func (s *Service) PatchProfile(ctx context.Context, id string, p ProfilePatch) (store.Profile, error) {
	cur, err := s.Store.GetProfile(id)
	if err != nil {
		return store.Profile{}, err
	}
	if p.Name != nil {
		name := strings.TrimSpace(*p.Name)
		if name == "" {
			return store.Profile{}, apperr.New("name_required", "profile name is required")
		}
		cur.Name = name
	}
	if p.Sites != nil {
		cur.Sites = *p.Sites
	}
	if p.Tags != nil {
		cur.Tags = cleanTags(*p.Tags)
	}
	if p.FolderID != nil {
		cur.FolderID = *p.FolderID
	}
	if p.Notes != nil {
		cur.Notes = *p.Notes
	}
	if p.StartURL != nil {
		cur.StartURL = *p.StartURL
	}
	if p.ProxyID != nil && *p.ProxyID != cur.ProxyID {
		if s.profileRunning(cur.ID) {
			return store.Profile{}, apperr.Newf("profile_running", "%q is open; close it before changing its proxy", cur.Name).Never()
		}
		if *p.ProxyID != "" {
			if _, err := s.Store.GetProxy(*p.ProxyID); err != nil {
				return store.Profile{}, apperr.Newf("proxy_not_found", "no proxy %q; see list_proxies", *p.ProxyID).Never()
			}
		}
		cur.ProxyID = *p.ProxyID
	}
	if err := s.UpdateProfile(ctx, cur); err != nil {
		return store.Profile{}, err
	}
	return s.Store.GetProfile(id)
}

func (s *Service) AssignProxy(ctx context.Context, profileID, proxyID string) (store.Profile, error) {
	return s.PatchProfile(ctx, profileID, ProfilePatch{ProxyID: &proxyID})
}

func (s *Service) profileRunning(id string) bool {
	if s.Running != nil {
		return s.Running(id)
	}
	return s.running()[id]
}

func cleanTags(tags []string) []string {
	out := make([]string, 0, len(tags))
	seen := map[string]bool{}
	for _, tag := range tags {
		tag = strings.TrimSpace(tag)
		if tag == "" || seen[tag] {
			continue
		}
		seen[tag] = true
		out = append(out, tag)
	}
	return out
}

func (s *Service) proxyCountry(proxyID string) string {
	if proxyID == "" {
		return ""
	}
	px, err := s.Store.GetProxy(proxyID)
	if err != nil {
		return ""
	}
	return px.Country
}

func (s *Service) regionStartURLs(p *store.Profile) {
	if all, err := s.Sites(); err == nil {
		p.StartURL = regionStartURLs(p.StartURL, p.Sites, all, s.proxyCountry(p.ProxyID))
	}
}

func (s *Service) applyNetwork(ctx context.Context, p *store.Profile) error {
	n, err := s.proxyNetwork(ctx, p.ProxyID)
	if err != nil {
		return err
	}
	p.Timezone, p.Lat, p.Lon = n.Timezone, n.Lat, n.Lon
	p.UILocale, p.Languages = n.UILocale, strings.Join(n.Languages, ",")
	return nil
}

func (s *Service) Trash(id string) error {
	if err := s.Launcher.Stop(id); err != nil {
		return err
	}
	if err := s.Store.SoftDelete(id); err != nil {
		return err
	}
	s.notify("profiles")
	return nil
}

func (s *Service) Restore(id string) error {
	if err := s.Store.Restore(id); err != nil {
		return err
	}
	s.notify("profiles")
	return nil
}

func (s *Service) Purge(id string) error {
	p, err := s.Store.GetProfile(id)
	if err != nil {
		return err
	}
	if p.DeletedAt == "" {
		return apperr.New("profile_not_trashed", "move the profile to the trash first")
	}
	if err := s.Launcher.Stop(id); err != nil {
		return err
	}
	if err := s.removeDirAsync(s.Dirs.Profile(id)); err != nil {
		return err
	}
	os.Remove(filepath.Join(s.Dirs.Logs(), "browser-"+id+".log"))
	cookieBackups := filepath.Join(s.Dirs.Logs(), "cookie-backups")
	os.Remove(filepath.Join(cookieBackups, id+".json"))
	if matches, _ := filepath.Glob(filepath.Join(cookieBackups, id+"-*.db")); len(matches) > 0 {
		for _, m := range matches {
			os.Remove(m)
		}
	}
	if err := s.removeDirAsync(s.Dirs.ProfileSnapshots(id)); err != nil {
		return err
	}
	if err := s.Secrets.Delete(secrets.ServiceCookieKey, id); err != nil {
		return err
	}
	_ = s.Secrets.Delete(serviceChromiumSafeStorage, id)
	for _, a := range p.Accounts {
		if err := s.deleteAccountSecrets(a.SecretKey); err != nil {
			return err
		}
	}
	if err := s.Store.Purge(id); err != nil {
		return err
	}
	s.notify("profiles")
	return nil
}

func (s *Service) ArrangeWindows(ctx context.Context, raise bool) (int, error) {
	order, err := s.listOrder()
	if err != nil {
		return 0, err
	}
	return s.Launcher.Arrange(ctx, order, raise)
}

func (s *Service) listOrder() ([]string, error) {
	ps, err := s.Store.ListProfiles(store.ProfileFilter{})
	if err != nil {
		return nil, err
	}
	place := map[string]int{}
	for i, id := range s.profileOrder() {
		place[id] = i + 1
	}
	rank := func(p store.Profile) int {
		if n, ok := place[p.ID]; ok {
			return n
		}
		return maxOrder + 1 + p.Serial
	}
	sort.SliceStable(ps, func(i, j int) bool {
		if ps[i].Pinned != ps[j].Pinned {
			return ps[i].Pinned
		}
		return rank(ps[i]) < rank(ps[j])
	})
	ids := make([]string, len(ps))
	for i, p := range ps {
		ids[i] = p.ID
	}
	return ids, nil
}

func (s *Service) RefreshLaunchIdentity(ctx context.Context, id string) {
	if s.Launcher != nil {
		if in, ok := s.Launcher.Info(id); ok && in.State == launcher.Running {
			return
		}
	}
	p, err := s.Store.GetProfile(id)
	if err != nil || p.ProxyID == "" {
		return
	}
	ctx, cancel := context.WithTimeout(ctx, 8*time.Second)
	defer cancel()
	px, err := s.CheckProxyByID(ctx, p.ProxyID)
	if err != nil || px.Rotating || px.Timezone == "" || px.Lat == nil || px.Lon == nil {
		if p.Lat != nil || p.Lon != nil {
			p.Lat, p.Lon = nil, nil
			_ = s.Store.UpdateProfile(p)
		}
		return
	}
	p.Timezone, p.Lat, p.Lon = px.Timezone, px.Lat, px.Lon
	_ = s.Store.UpdateProfile(p)
}

func (s *Service) StartMany(ctx context.Context, ids []string) map[string]string {
	refresh := func(id string) {
		if s.Launcher.BeforeStart == nil {
			s.RefreshLaunchIdentity(ctx, id)
		}
	}
	if len(ids) == 1 {
		errs := parallel(ids, func(id string) error {
			refresh(id)
			return s.Launcher.Start(ctx, id)
		})
		return errs
	}
	errs := parallel(ids, func(id string) error {
		refresh(id)
		if in, ok := s.Launcher.Info(id); ok && in.Mode == launcher.ModeAgent {
			return s.Launcher.Start(ctx, id)
		}
		return s.Launcher.StartBehind(ctx, id)
	})
	opened := make([]string, 0, len(ids))
	for _, id := range ids {
		if _, failed := errs[id]; !failed {
			opened = append(opened, id)
		}
	}
	if len(opened) > 1 {
		if _, err := s.Launcher.Tile(ctx, opened); err != nil {
			s.Log.Warn("tile the profiles just opened", "err", err)
		}
	}
	return errs
}

func (s *Service) StopMany(ids []string) map[string]string {
	return parallel(ids, s.Launcher.Stop)
}

func parallel(ids []string, fn func(string) error) map[string]string {
	type res struct{ id, err string }
	ch := make(chan res, len(ids))
	for _, id := range ids {
		go func(id string) {
			r := res{id: id}
			if err := fn(id); err != nil {
				r.err = err.Error()
			}
			ch <- r
		}(id)
	}
	errs := map[string]string{}
	for range ids {
		if r := <-ch; r.err != "" {
			errs[r.id] = r.err
		}
	}
	return errs
}

func (s *Service) ResetFingerprint(id string) error {
	if err := s.Store.ResetFingerprint(id); err != nil {
		return err
	}
	s.notify("profiles")
	return nil
}
