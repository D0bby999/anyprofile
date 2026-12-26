// SPDX-License-Identifier: AGPL-3.0-or-later

package api

import (
	"crypto/rand"
	"encoding/hex"
	"encoding/json"
	"net/http"
	"strings"
	"sync"
	"time"

	"github.com/D0bby999/anyprofile/internal/apperr"
)

type lease struct {
	id      string
	key     string
	owner   string
	surface string
	record  bool
	steps   []actRequest
	expires time.Time
}

type leaseStore struct {
	mu           sync.Mutex
	byID         map[string]*lease
	byKey        map[string]*lease
	profileHolds map[string]map[string]time.Time // profileID -> owner -> expires
	currentTabs  map[string]map[string]string    // owner -> profileID -> tabID
}

func tabLeaseKey(profileID, tabID string) string {
	return "tab:" + profileID + ":" + tabID
}

func (l *leaseStore) sweep(now time.Time) {
	for id, x := range l.byID {
		if now.After(x.expires) {
			delete(l.byID, id)
			if l.byKey[x.key] == x {
				delete(l.byKey, x.key)
			}
		}
	}
	for pid, holds := range l.profileHolds {
		for owner, exp := range holds {
			if now.After(exp) {
				delete(holds, owner)
				if m := l.currentTabs[owner]; m != nil {
					delete(m, pid)
					if len(m) == 0 {
						delete(l.currentTabs, owner)
					}
				}
			}
		}
		if len(holds) == 0 {
			delete(l.profileHolds, pid)
		}
	}
}

func (l *leaseStore) acquire(key string, ttl time.Duration) (*lease, error) {
	return l.acquireFor(key, "", ttl)
}

func (l *leaseStore) acquireFor(key, owner string, ttl time.Duration) (*lease, error) {
	l.mu.Lock()
	defer l.mu.Unlock()
	if l.byID == nil {
		l.byID = map[string]*lease{}
		l.byKey = map[string]*lease{}
	}
	now := time.Now()
	l.sweep(now)
	if pid, ok := strings.CutPrefix(key, "profile:"); ok && owner == "" && len(l.profileHolds[pid]) > 0 {
		return nil, apperr.New("profile_busy", "held by an active agent session").Safe()
	}
	if x := l.byKey[key]; x != nil {
		if owner != "" && x.owner == owner {
			x.expires = now.Add(ttl)
			return x, nil
		}
		code := "profile_busy"
		if len(key) > 7 && key[:7] == "device:" {
			code = "device_busy"
		} else if len(key) > 4 && key[:4] == "apk:" {
			code = "apk_busy"
		}
		return nil, apperr.Newf(code, "held by %s for %s", x.id, x.expires.Sub(now).Round(time.Second))
	}
	b := make([]byte, 6)
	if _, err := rand.Read(b); err != nil {
		return nil, err
	}
	x := &lease{id: "s_" + hex.EncodeToString(b), key: key, owner: owner, expires: now.Add(ttl)}
	l.byID[x.id] = x
	l.byKey[key] = x
	return x, nil
}

func (l *leaseStore) touch(id string) (*lease, error) {
	l.mu.Lock()
	defer l.mu.Unlock()
	now := time.Now()
	l.sweep(now)
	x := l.byID[id]
	if x == nil || now.After(x.expires) {
		return nil, apperr.Newf("session_not_found", "no live session %q", id)
	}
	if next := now.Add(60 * time.Second); next.After(x.expires) {
		x.expires = next
	}
	if pid, ok := strings.CutPrefix(x.key, "profile:"); ok && x.owner != "" {
		if l.profileHolds == nil {
			l.profileHolds = map[string]map[string]time.Time{}
		}
		if l.profileHolds[pid] == nil {
			l.profileHolds[pid] = map[string]time.Time{}
		}
		l.profileHolds[pid][x.owner] = x.expires
		prefix := "tab:" + pid + ":"
		for _, tl := range l.byID {
			if tl.owner == x.owner && strings.HasPrefix(tl.key, prefix) {
				tl.expires = x.expires
			}
		}
	}
	return x, nil
}

func (l *leaseStore) acquireProfileSession(profileID string, ttl time.Duration) (*lease, error) {
	l.mu.Lock()
	defer l.mu.Unlock()
	if l.byID == nil {
		l.byID = map[string]*lease{}
		l.byKey = map[string]*lease{}
	}
	now := time.Now()
	l.sweep(now)
	key := "profile:" + profileID
	if x := l.byKey[key]; x != nil {
		return nil, apperr.Newf("profile_busy", "held by %s for %s", x.id, x.expires.Sub(now).Round(time.Second)).Safe()
	}
	b := make([]byte, 6)
	if _, err := rand.Read(b); err != nil {
		return nil, err
	}
	id := "s_" + hex.EncodeToString(b)
	owner := "http:" + id
	exp := now.Add(ttl)
	x := &lease{id: id, key: key, owner: owner, expires: exp}
	l.byID[id] = x
	if l.profileHolds == nil {
		l.profileHolds = map[string]map[string]time.Time{}
	}
	if l.profileHolds[profileID] == nil {
		l.profileHolds[profileID] = map[string]time.Time{}
	}
	l.profileHolds[profileID][owner] = exp
	return x, nil
}

func (l *leaseStore) ownerOf(key string) string {
	l.mu.Lock()
	defer l.mu.Unlock()
	l.sweep(time.Now())
	if x := l.byKey[key]; x != nil {
		return x.owner
	}
	if pid, ok := strings.CutPrefix(key, "profile:"); ok {
		for owner := range l.profileHolds[pid] {
			return owner
		}
	}
	return ""
}

func (l *leaseStore) hasExclusiveProfileLease(profileID string) bool {
	l.mu.Lock()
	defer l.mu.Unlock()
	l.sweep(time.Now())
	return l.byKey["profile:"+profileID] != nil
}

func (l *leaseStore) holdProfile(profileID, owner string, ttl time.Duration) (bool, error) {
	l.mu.Lock()
	defer l.mu.Unlock()
	now := time.Now()
	l.sweep(now)
	if l.byKey["profile:"+profileID] != nil {
		return false, apperr.New("profile_busy", "held by another session").Safe()
	}
	if l.profileHolds == nil {
		l.profileHolds = map[string]map[string]time.Time{}
	}
	holds := l.profileHolds[profileID]
	if holds == nil {
		holds = map[string]time.Time{}
		l.profileHolds[profileID] = holds
	}
	_, had := holds[owner]
	holds[owner] = now.Add(ttl)
	return had, nil
}

func (l *leaseStore) profileHoldStatus(profileID, owner string) (isHolder bool, others int) {
	l.mu.Lock()
	defer l.mu.Unlock()
	l.sweep(time.Now())
	for o := range l.profileHolds[profileID] {
		if o == owner {
			isHolder = true
		} else {
			others++
		}
	}
	return isHolder, others
}

func (l *leaseStore) releaseProfileForLocked(profileID, owner string) {
	if holds := l.profileHolds[profileID]; holds != nil {
		delete(holds, owner)
		if len(holds) == 0 {
			delete(l.profileHolds, profileID)
		}
	}
	if m := l.currentTabs[owner]; m != nil {
		delete(m, profileID)
		if len(m) == 0 {
			delete(l.currentTabs, owner)
		}
	}
	prefix := "tab:" + profileID + ":"
	recPrefix := "record:profile:" + profileID + ":"
	for id, x := range l.byID {
		if x.owner == owner && (strings.HasPrefix(x.key, prefix) || strings.HasPrefix(x.key, recPrefix)) {
			delete(l.byID, id)
			if l.byKey[x.key] == x {
				delete(l.byKey, x.key)
			}
		}
	}
}

func (l *leaseStore) releaseProfileFor(profileID, owner string) {
	l.mu.Lock()
	defer l.mu.Unlock()
	l.releaseProfileForLocked(profileID, owner)
}

func (l *leaseStore) releaseProfileMCP(profileID string) {
	l.mu.Lock()
	defer l.mu.Unlock()
	if holds := l.profileHolds[profileID]; holds != nil {
		for owner := range holds {
			if strings.HasPrefix(owner, "mcp:") {
				delete(holds, owner)
				if m := l.currentTabs[owner]; m != nil {
					delete(m, profileID)
					if len(m) == 0 {
						delete(l.currentTabs, owner)
					}
				}
			}
		}
		if len(holds) == 0 {
			delete(l.profileHolds, profileID)
		}
	}
	prefix := "tab:" + profileID + ":"
	for id, x := range l.byID {
		if strings.HasPrefix(x.owner, "mcp:") && strings.HasPrefix(x.key, prefix) {
			delete(l.byID, id)
			if l.byKey[x.key] == x {
				delete(l.byKey, x.key)
			}
		}
	}
}

func (l *leaseStore) setTabLeaseLocked(profileID, tabID, owner string, now time.Time, ttl time.Duration) error {
	if l.byID == nil {
		l.byID = map[string]*lease{}
		l.byKey = map[string]*lease{}
	}
	k := tabLeaseKey(profileID, tabID)
	if x := l.byKey[k]; x != nil {
		if x.owner != owner {
			return apperr.Newf("tab_busy", "tab %q is held by another agent session", tabID).Safe()
		}
		x.expires = now.Add(ttl)
	} else {
		b := make([]byte, 6)
		if _, err := rand.Read(b); err != nil {
			return err
		}
		x := &lease{id: "t_" + hex.EncodeToString(b), key: k, owner: owner, expires: now.Add(ttl)}
		l.byID[x.id] = x
		l.byKey[k] = x
	}
	if l.profileHolds == nil {
		l.profileHolds = map[string]map[string]time.Time{}
	}
	if l.profileHolds[profileID] == nil {
		l.profileHolds[profileID] = map[string]time.Time{}
	}
	l.profileHolds[profileID][owner] = now.Add(ttl)
	if l.currentTabs == nil {
		l.currentTabs = map[string]map[string]string{}
	}
	if l.currentTabs[owner] == nil {
		l.currentTabs[owner] = map[string]string{}
	}
	l.currentTabs[owner][profileID] = tabID
	return nil
}

func (l *leaseStore) pruneProfileTabsLocked(profileID string, live map[string]bool) {
	prefix := "tab:" + profileID + ":"
	for id, x := range l.byID {
		if tid, ok := strings.CutPrefix(x.key, prefix); ok && !live[tid] {
			delete(l.byID, id)
			if l.byKey[x.key] == x {
				delete(l.byKey, x.key)
			}
		}
	}
	for owner, m := range l.currentTabs {
		if tid := m[profileID]; tid != "" && !live[tid] {
			delete(m, profileID)
			if len(m) == 0 {
				delete(l.currentTabs, owner)
			}
		}
	}
}

func (l *leaseStore) claimTab(profileID, tabID, owner string, ttl time.Duration) error {
	l.mu.Lock()
	defer l.mu.Unlock()
	now := time.Now()
	l.sweep(now)
	if l.byKey["profile:"+profileID] != nil {
		return apperr.New("profile_busy", "held by another session").Safe()
	}
	return l.setTabLeaseLocked(profileID, tabID, owner, now, ttl)
}

func (l *leaseStore) assignTab(profileID, owner string, liveOrder []string, preferred string, ttl time.Duration) (string, error) {
	l.mu.Lock()
	defer l.mu.Unlock()
	now := time.Now()
	l.sweep(now)
	if l.byKey["profile:"+profileID] != nil {
		return "", apperr.New("profile_busy", "held by another session").Safe()
	}
	live := make(map[string]bool, len(liveOrder))
	for _, tid := range liveOrder {
		live[tid] = true
	}
	l.pruneProfileTabsLocked(profileID, live)
	if cur := l.currentTabs[owner][profileID]; cur != "" && live[cur] {
		if x := l.byKey[tabLeaseKey(profileID, cur)]; x == nil || x.owner == owner {
			return cur, l.setTabLeaseLocked(profileID, cur, owner, now, ttl)
		}
	}
	for _, tid := range liveOrder {
		if x := l.byKey[tabLeaseKey(profileID, tid)]; x != nil && x.owner == owner {
			return tid, l.setTabLeaseLocked(profileID, tid, owner, now, ttl)
		}
	}
	if preferred != "" && live[preferred] && l.byKey[tabLeaseKey(profileID, preferred)] == nil {
		return preferred, l.setTabLeaseLocked(profileID, preferred, owner, now, ttl)
	}
	for _, tid := range liveOrder {
		if l.byKey[tabLeaseKey(profileID, tid)] == nil {
			return tid, l.setTabLeaseLocked(profileID, tid, owner, now, ttl)
		}
	}
	return "", nil
}

func (l *leaseStore) unheldTab(profileID string, liveOrder []string, preferred string) string {
	l.mu.Lock()
	defer l.mu.Unlock()
	l.sweep(time.Now())
	live := make(map[string]bool, len(liveOrder))
	for _, tid := range liveOrder {
		live[tid] = true
	}
	l.pruneProfileTabsLocked(profileID, live)
	if preferred != "" && live[preferred] && l.byKey[tabLeaseKey(profileID, preferred)] == nil {
		return preferred
	}
	for _, tid := range liveOrder {
		if l.byKey[tabLeaseKey(profileID, tid)] == nil {
			return tid
		}
	}
	return ""
}

func (l *leaseStore) releaseTab(profileID, tabID, owner string) {
	l.mu.Lock()
	defer l.mu.Unlock()
	k := tabLeaseKey(profileID, tabID)
	if x := l.byKey[k]; x != nil && x.owner == owner {
		delete(l.byID, x.id)
		delete(l.byKey, k)
	}
	if m := l.currentTabs[owner]; m != nil && m[profileID] == tabID {
		delete(m, profileID)
		prefix := "tab:" + profileID + ":"
		for _, x := range l.byKey {
			if x.owner == owner {
				if tid, ok := strings.CutPrefix(x.key, prefix); ok {
					m[profileID] = tid
					break
				}
			}
		}
		if len(m) == 0 {
			delete(l.currentTabs, owner)
		}
	}
}

func (l *leaseStore) currentTab(owner, profileID string) string {
	l.mu.Lock()
	defer l.mu.Unlock()
	l.sweep(time.Now())
	return l.currentTabs[owner][profileID]
}

func (l *leaseStore) tabOwner(profileID, tabID string) string {
	l.mu.Lock()
	defer l.mu.Unlock()
	l.sweep(time.Now())
	if x := l.byKey[tabLeaseKey(profileID, tabID)]; x != nil {
		return x.owner
	}
	return ""
}

func (l *leaseStore) releaseFor(key, owner string) bool {
	l.mu.Lock()
	defer l.mu.Unlock()
	x := l.byKey[key]
	if x == nil || x.owner != owner {
		return false
	}
	delete(l.byID, x.id)
	delete(l.byKey, key)
	return true
}

func (l *leaseStore) releaseKey(key string) bool {
	l.mu.Lock()
	defer l.mu.Unlock()
	removed := false
	if x := l.byKey[key]; x != nil {
		delete(l.byID, x.id)
		delete(l.byKey, key)
		removed = true
	}
	if pid, ok := strings.CutPrefix(key, "profile:"); ok {
		if _, had := l.profileHolds[pid]; had {
			delete(l.profileHolds, pid)
			removed = true
		}
		for owner, m := range l.currentTabs {
			if _, had := m[pid]; had {
				delete(m, pid)
				if len(m) == 0 {
					delete(l.currentTabs, owner)
				}
				removed = true
			}
		}
		prefix := "tab:" + pid + ":"
		for id, x := range l.byID {
			if strings.HasPrefix(x.key, prefix) {
				delete(l.byID, id)
				if l.byKey[x.key] == x {
					delete(l.byKey, x.key)
				}
				removed = true
			}
		}
	}
	return removed
}

func (l *leaseStore) releaseOwner(owner string) {
	if owner == "" {
		return
	}
	l.mu.Lock()
	defer l.mu.Unlock()
	for id, x := range l.byID {
		if x.owner == owner {
			delete(l.byID, id)
			if l.byKey[x.key] == x {
				delete(l.byKey, x.key)
			}
		}
	}
	for pid, holds := range l.profileHolds {
		delete(holds, owner)
		if len(holds) == 0 {
			delete(l.profileHolds, pid)
		}
	}
	delete(l.currentTabs, owner)
}

func (s *Server) ReleaseLease(key string) {
	(&s.leases).releaseKey(key)
}

func (l *leaseStore) release(id string) bool {
	l.mu.Lock()
	defer l.mu.Unlock()
	x := l.byID[id]
	if x == nil {
		return false
	}
	delete(l.byID, id)
	if l.byKey[x.key] == x {
		delete(l.byKey, x.key)
	}
	if pid, ok := strings.CutPrefix(x.key, "profile:"); ok && x.owner != "" {
		l.releaseProfileForLocked(pid, x.owner)
	}
	return true
}

func ephemeralOwner(prefix string) string {
	b := make([]byte, 6)
	_, _ = rand.Read(b)
	return "http:" + prefix + "_" + hex.EncodeToString(b)
}

type sessionIn struct {
	Profile    string `json:"profile,omitempty"`
	Device     string `json:"device,omitempty"`
	Tab        string `json:"tab,omitempty"`
	TTLSeconds int    `json:"ttlSeconds,omitempty"`
	Record     bool   `json:"record,omitempty"`
}

func (s *Server) sessionKey(in sessionIn) (string, error) {
	if (in.Profile == "") == (in.Device == "") {
		return "", apperr.New("api_surface", "give profile or device, not both")
	}
	if in.Profile != "" {
		p, err := s.profile(in.Profile)
		if err != nil {
			return "", err
		}
		return "profile:" + p.ID, nil
	}
	if s.Mobile == nil {
		return "", apperr.New("mobile_unsupported", "this app has no mobile driver")
	}
	d, err := s.device(in.Device)
	if err != nil {
		return "", err
	}
	return "device:" + d.ID, nil
}

func (s *Server) createSession(w http.ResponseWriter, r *http.Request) {
	var in sessionIn
	if err := json.NewDecoder(http.MaxBytesReader(w, r.Body, 1<<16)).Decode(&in); err != nil {
		writeErr(w, http.StatusBadRequest, apperr.New("api_body", "the body is not JSON: "+err.Error()))
		return
	}
	ttl := time.Duration(in.TTLSeconds) * time.Second
	if ttl <= 0 || ttl > time.Hour {
		ttl = 60 * time.Second
	}
	key, err := s.sessionKey(in)
	if err != nil {
		writeErr(w, actStatus(err), err)
		return
	}
	var x *lease
	var tabID string
	if pid, ok := strings.CutPrefix(key, "profile:"); ok {
		x, err = (&s.leases).acquireProfileSession(pid, ttl)
		if err != nil {
			writeErr(w, http.StatusConflict, err)
			return
		}
		if s.Agent != nil {
			if p, b, berr := s.browser(pid); berr == nil {
				if in.Tab != "" {
					tabID, err = s.resolveHTTPTab(r.Context(), p, b, x.owner, in.Tab, false, ttl)
				} else {
					tabID, err = s.assignSessionTab(r.Context(), p, b, x.owner, true, ttl)
				}
				if err != nil {
					(&s.leases).release(x.id)
					writeErr(w, actStatus(err), err)
					return
				}
			}
		}
	} else {
		x, err = (&s.leases).acquire(key, ttl)
		if err != nil {
			writeErr(w, http.StatusConflict, err)
			return
		}
	}
	if in.Record {
		surface := in.Profile
		if surface == "" {
			surface = in.Device
		}
		(&s.leases).setRecord(x.id, surface)
	}
	reply := map[string]any{"id": x.id, "key": key, "expiresAt": x.expires.UTC().Format(time.RFC3339)}
	if tabID != "" {
		reply["tab"] = tabID
	}
	writeJSON(w, http.StatusCreated, reply)
}

func (l *leaseStore) setRecord(id, surface string) {
	l.mu.Lock()
	defer l.mu.Unlock()
	if x := l.byID[id]; x != nil {
		x.record = true
		x.surface = surface
	}
}

var recordable = map[string]bool{
	"navigate": true, "goto": true, "click": true, "click_text": true, "type": true, "press": true, "press_key": true,
	"scroll": true, "select": true, "select_option": true, "upload": true, "upload_file": true,
	"hover": true, "double_click": true, "right_click": true, "drag": true,
	"tap": true, "tap_text": true, "swipe": true, "long_press": true, "launch": true, "open_url": true, "pull": true,
}

func (l *leaseStore) recordStep(id string, in actRequest) {
	if id == "" {
		return
	}
	l.mu.Lock()
	defer l.mu.Unlock()
	x := l.byID[id]
	if x == nil || !x.record || !recordable[strings.ToLower(in.Action)] {
		return
	}
	x.steps = append(x.steps, recordedStep(in))
}

func recordedStep(in actRequest) actRequest {
	in.Session = ""
	if in.Secret {
		in.Text = "{{SECRET}}"
		in.Secret = false
	}
	return in
}

func (l *leaseStore) setRecordKey(key, surface string) bool {
	l.mu.Lock()
	defer l.mu.Unlock()
	x := l.byKey[key]
	if x == nil {
		return false
	}
	x.record = true
	x.surface = surface
	return true
}

func (l *leaseStore) appendForOwner(owner string, step actRequest) {
	l.mu.Lock()
	defer l.mu.Unlock()
	for _, x := range l.byKey {
		if x.owner == owner && x.record {
			x.steps = append(x.steps, recordedStep(step))
			return
		}
	}
}

func (l *leaseStore) flowForOwner(owner string) (map[string]any, bool) {
	l.mu.Lock()
	defer l.mu.Unlock()
	for _, x := range l.byKey {
		if x.owner != owner || !x.record {
			continue
		}
		flow := map[string]any{"version": 1, "steps": append([]actRequest(nil), x.steps...)}
		switch {
		case strings.HasPrefix(x.key, "device:"):
			flow["device"] = x.surface
		case strings.HasPrefix(x.key, "apk_account:"):
			flow["account"] = x.surface
		case strings.HasPrefix(x.key, "apk:"):
			flow["apk"] = x.surface
		default:
			flow["profile"] = x.surface
		}
		return flow, true
	}
	return nil, false
}

func (l *leaseStore) stopRecordOwner(owner string) {
	l.mu.Lock()
	defer l.mu.Unlock()
	for _, x := range l.byKey {
		if x.owner == owner {
			x.record = false
			x.steps = nil
		}
	}
}

func (l *leaseStore) flow(id string) (map[string]any, bool) {
	l.mu.Lock()
	defer l.mu.Unlock()
	x := l.byID[id]
	if x == nil || !x.record {
		return nil, false
	}
	flow := map[string]any{"version": 1, "steps": append([]actRequest(nil), x.steps...)}
	if strings.HasPrefix(x.key, "device:") {
		flow["device"] = x.surface
	} else {
		flow["profile"] = x.surface
	}
	return flow, true
}

func (s *Server) sessionRecord(w http.ResponseWriter, r *http.Request) {
	flow, ok := (&s.leases).flow(r.PathValue("id"))
	if !ok {
		writeErr(w, http.StatusNotFound, apperr.New("session_not_found", "no recording session with that id"))
		return
	}
	writeJSON(w, http.StatusOK, flow)
}

func (s *Server) sessionHeartbeat(w http.ResponseWriter, r *http.Request) {
	x, err := (&s.leases).touch(r.PathValue("id"))
	if err != nil {
		writeErr(w, http.StatusNotFound, err)
		return
	}
	writeJSON(w, http.StatusOK, map[string]any{"id": x.id, "expiresAt": x.expires.UTC().Format(time.RFC3339)})
}

func (s *Server) releaseSession(w http.ResponseWriter, r *http.Request) {
	id := r.PathValue("id")
	if !(&s.leases).release(id) {
		writeErr(w, http.StatusNotFound, apperr.Newf("session_not_found", "no session %q", id))
		return
	}
	writeJSON(w, http.StatusOK, map[string]any{"released": id})
}

func (s *Server) checkSession(id string, in actRequest) (string, time.Duration, error) {
	key, err := s.sessionKey(sessionIn{Profile: in.Profile, Device: in.Device})
	if err != nil {
		return "", 0, err
	}
	if id == "" {
		if pid, ok := strings.CutPrefix(key, "profile:"); ok {
			if (&s.leases).hasExclusiveProfileLease(pid) {
				return "", 0, apperr.Newf("profile_busy", "held by another session; pass its session id or close it").Safe()
			}
			return "", 0, nil
		}
		if o := (&s.leases).ownerOf(key); o != "" {
			return "", 0, apperr.Newf("device_busy", "held by another session; pass its session id or close it").Safe()
		}
		return "", 0, nil
	}
	x, err := (&s.leases).touch(id)
	if err != nil {
		return "", 0, err
	}
	if x.key != key {
		return "", 0, apperr.Newf("session_surface", "session %s is for %s, not %s", id, x.key, key)
	}
	ttl := time.Until(x.expires)
	if ttl < time.Second {
		ttl = 60 * time.Second
	}
	return x.owner, ttl, nil
}
