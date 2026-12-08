// SPDX-License-Identifier: AGPL-3.0-or-later

package service

import (
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"os"
	"path/filepath"
	"runtime"
	"strings"
	"time"

	"github.com/D0bby999/anyprofile/internal/apperr"
	"github.com/D0bby999/anyprofile/internal/pro"
	"github.com/D0bby999/anyprofile/internal/secrets"
	"github.com/D0bby999/anyprofile/internal/update"
)

const (
	proVault        = "anyprofile-pro"
	proAccount      = "license"
	proCertAccount  = "certificate"
	proDeviceAcct   = "device-key"
	proEvery        = 24 * time.Hour
	proLegacyWindow = 30 * 24 * time.Hour
)

type ProStatus struct {
	Active           bool     `json:"active"`
	Key              string   `json:"key"`
	State            string   `json:"state"`
	Kind             string   `json:"kind"`
	Source           string   `json:"source"`
	Features         []string `json:"features"`
	PaidThrough      string   `json:"paidThrough"`
	LicenseExpiresAt string   `json:"licenseExpiresAt"`
	GraceUntil       string   `json:"graceUntil"`
	UpdatesThrough   string   `json:"updatesThrough"`
	Version          string   `json:"version"`
	Notes            string   `json:"notes"`
	CheckedAt        string   `json:"checkedAt"`
	Error            string   `json:"error"`
	Offline          bool     `json:"offline"`
	Test             bool     `json:"test"`
	Waiting          bool     `json:"waiting"`
}

type proSaved struct {
	State       string        `json:"state"`
	PaidThrough int64         `json:"paidThrough"`
	CheckedAt   string        `json:"checkedAt"`
	Notes       string        `json:"notes"`
	Error       string        `json:"error"`
	Runtimes    []pro.Runtime `json:"runtimes,omitempty"`
}

func (s *Service) proClient() pro.Client {
	if s.Pro.Base != "" {
		return s.Pro
	}
	return pro.NewClient()
}

func (s *Service) proKey() string {
	b, err := s.Secrets.Get(proVault, proAccount)
	if err != nil {
		return ""
	}
	return string(b)
}

func (s *Service) proCertToken() string {
	b, err := s.Secrets.Get(proVault, proCertAccount)
	if err != nil {
		return ""
	}
	return string(b)
}

func (s *Service) saveProCert(token string) error {
	return s.Secrets.Set(proVault, proCertAccount, []byte(token))
}

func (s *Service) deviceSeed() ([]byte, error) {
	b, err := s.Secrets.Get(proVault, proDeviceAcct)
	if err == nil {
		if len(b) != 32 {
			return nil, fmt.Errorf("device seed is %d bytes, want 32", len(b))
		}
		return b, nil
	}
	if !errors.Is(err, secrets.ErrNotFound) {
		return nil, err
	}
	seed, err := pro.NewDeviceSeed()
	if err != nil {
		return nil, err
	}
	if err := s.Secrets.Set(proVault, proDeviceAcct, seed); err != nil {
		return nil, err
	}
	return seed, nil
}

func (s *Service) devicePub() (string, error) {
	seed, err := s.deviceSeed()
	if err != nil {
		return "", err
	}
	return pro.DevicePublicKey(seed)
}

func (s *Service) verifiedCert() (*pro.Certificate, error) {
	token := s.proCertToken()
	if token == "" {
		return nil, apperr.New("pro_no_certificate", "this computer has no Pro certificate")
	}
	pub, err := s.devicePub()
	if err != nil {
		return nil, err
	}
	return s.proClient().VerifyCertificate(token, pro.LicenseIssuer, pro.LicenseAudience, pub, s.now())
}

func (s *Service) acceptCert(token, pub string) (*pro.Certificate, error) {
	cert, err := s.proClient().VerifyCertificate(token, pro.LicenseIssuer, pro.LicenseAudience, pub, s.now())
	if err != nil {
		return nil, err
	}
	if err := s.saveProCert(token); err != nil {
		return nil, err
	}
	return cert, nil
}

func (s *Service) clearCert() {
	_ = s.Secrets.Delete(proVault, proCertAccount)
}

func (s *Service) proSaved() proSaved {
	var p proSaved
	v, _ := s.Store.GetSetting("pro_state")
	_ = json.Unmarshal([]byte(v), &p)
	return p
}

func (s *Service) saveProState(p proSaved) error {
	b, _ := json.Marshal(p)
	return s.Store.SetSetting("pro_state", string(b))
}

func (s *Service) proInstallID() (string, error) {
	if v, _ := s.Store.GetSetting("pro_install_id"); v != "" {
		return v, nil
	}
	id := pro.NewInstallID()
	return id, s.Store.SetSetting("pro_install_id", id)
}

func maskKey(k string) string {
	i := strings.LastIndex(k, "-")
	if i < 0 || len(k)-i < 3 {
		return "APRO-…"
	}
	return "APRO-•••••-•••••-•••••" + k[i:]
}

func (s *Service) ProStatus() ProStatus {
	key := s.proKey()
	token := s.proCertToken()
	p := s.proSaved()
	st := ProStatus{Active: key != "" || token != "", State: p.State, CheckedAt: p.CheckedAt, Error: p.Error,
		Version: pro.Installed(s.Dirs.Pro())}
	if key != "" {
		st.Key = maskKey(key)
	}
	if st.Version != "" {
		st.Notes = p.Notes
	}
	if p.PaidThrough > 0 {
		st.PaidThrough = time.Unix(p.PaidThrough, 0).UTC().Format(time.RFC3339)
	}
	if cert, err := s.verifiedCert(); err == nil {
		st.State = cert.Status
		if !cert.Allowed(s.now()) && st.State != "revoked" {
			st.State = "expired"
		}
		st.Kind, st.Source, st.Features = cert.Kind, cert.Source, cert.Features
		st.Test = cert.Kind == "test"
		st.Offline = cert.Offline(s.now())
		st.PaidThrough = ts(cert.PaidThrough)
		st.LicenseExpiresAt = ts(cert.LicenseExpiresAt)
		st.GraceUntil = ts(cert.GraceUntil)
		st.UpdatesThrough = ts(cert.UpdatesThrough)
		st.Error = ""
	} else if s.proCertToken() != "" {
		st.State = "expired"
		if st.Error == "" {
			st.Error = err.Error()
		}
	}
	return st
}

func ts(v int64) string {
	if v <= 0 {
		return ""
	}
	return time.Unix(v, 0).UTC().Format(time.RFC3339)
}

func (s *Service) proAsk(key string) (pro.Ask, error) {
	id, err := s.proInstallID()
	return pro.Ask{Key: key, InstallID: id, Have: pro.Installed(s.Dirs.Pro()), App: update.Current,
		Platform: runtime.GOOS + "-" + runtime.GOARCH}, err
}

func (s *Service) activateCertLocked(ctx context.Context, key string) (*pro.Certificate, error) {
	id, err := s.proInstallID()
	if err != nil {
		return nil, err
	}
	seed, err := s.deviceSeed()
	if err != nil {
		return nil, err
	}
	pub, err := pro.DevicePublicKey(seed)
	if err != nil {
		return nil, err
	}
	ans, err := s.proClient().Activate(ctx, pro.ActivateRequest{
		Key: key, InstallID: id, DevicePubkey: pub,
		App: update.Current, Platform: runtime.GOOS + "-" + runtime.GOARCH,
	})
	if err != nil {
		return nil, err
	}
	cert, err := s.acceptCert(ans.Cert, pub)
	if err != nil {
		return nil, err
	}
	if err := s.Secrets.Set(proVault, proAccount, []byte(key)); err != nil {
		s.clearCert()
		return nil, err
	}
	return cert, nil
}

func (s *Service) ProActivate(ctx context.Context, key string) (ProStatus, error) {
	key = strings.ToUpper(strings.TrimSpace(key))
	if key == "" {
		return s.ProStatus(), apperr.New("pro_bad_key", "enter a key")
	}
	s.proMu.Lock()
	_, err := s.activateCertLocked(ctx, key)
	if errors.Is(err, pro.ErrUnsupported) {
		ask, aerr := s.proAsk(key)
		if aerr != nil {
			s.proMu.Unlock()
			return s.ProStatus(), aerr
		}
		ans, cerr := s.proClient().Check(ctx, ask)
		if cerr != nil {
			s.proMu.Unlock()
			return s.ProStatus(), cerr
		}
		if serr := s.Secrets.Set(proVault, proAccount, []byte(key)); serr != nil {
			s.proMu.Unlock()
			return s.ProStatus(), serr
		}
		err = s.applyPro(ctx, ans)
		s.proMu.Unlock()
		return s.ProStatus(), err
	}
	s.proMu.Unlock()
	if err != nil {
		return s.ProStatus(), err
	}
	_, err = s.ProCheck(ctx, true)
	return s.ProStatus(), err
}

func (s *Service) checkCertLocked(ctx context.Context) (pro.Answer, error) {
	var out pro.Answer
	cert, err := s.verifiedCert()
	if err != nil {
		return out, err
	}
	if cert.ExpiresAt <= s.now().Unix() || (cert.RefreshAfter > 0 && cert.RefreshAfter <= s.now().Unix()) {
		if fresh, rerr := s.refreshCertLocked(ctx, cert); rerr == nil {
			cert = fresh
		} else if errors.Is(rerr, pro.ErrUnsupported) {
			return out, rerr
		} else if s.Log != nil {
			s.Log.Warn("pro: refresh certificate", "err", rerr)
		}
	}
	seed, err := s.deviceSeed()
	if err != nil {
		return out, err
	}
	pub, err := pro.DevicePublicKey(seed)
	if err != nil {
		return out, err
	}
	at := s.now().Unix()
	sig, err := pro.DeviceProof(seed, cert.LicenseID, pub, at)
	if err != nil {
		return out, err
	}
	return s.proClient().CheckCert(ctx, pro.CertAsk{
		LicenseID: cert.LicenseID, DevicePubkey: pub, TS: at, Sig: sig,
		Have: pro.Installed(s.Dirs.Pro()), App: update.Current,
		Platform: runtime.GOOS + "-" + runtime.GOARCH,
	})
}

func (s *Service) refreshCertLocked(ctx context.Context, cert *pro.Certificate) (*pro.Certificate, error) {
	seed, err := s.deviceSeed()
	if err != nil {
		return nil, err
	}
	pub, err := pro.DevicePublicKey(seed)
	if err != nil {
		return nil, err
	}
	at := s.now().Unix()
	sig, err := pro.DeviceProof(seed, cert.LicenseID, pub, at)
	if err != nil {
		return nil, err
	}
	ans, err := s.proClient().Refresh(ctx, pro.RefreshRequest{
		LicenseID: cert.LicenseID, DevicePubkey: pub, TS: at, Sig: sig,
	})
	if err != nil {
		return nil, err
	}
	return s.acceptCert(ans.Cert, pub)
}

func (s *Service) ProRedeemGift(ctx context.Context, code string) (ProStatus, error) {
	code = strings.TrimSpace(code)
	if code == "" {
		return s.ProStatus(), apperr.New("pro_bad_key", "enter a gift code")
	}
	s.proMu.Lock()
	id, err := s.proInstallID()
	if err != nil {
		s.proMu.Unlock()
		return s.ProStatus(), err
	}
	seed, err := s.deviceSeed()
	if err != nil {
		s.proMu.Unlock()
		return s.ProStatus(), err
	}
	pub, err := pro.DevicePublicKey(seed)
	if err != nil {
		s.proMu.Unlock()
		return s.ProStatus(), err
	}
	current := ""
	if cert, cerr := s.verifiedCert(); cerr == nil {
		current = cert.LicenseID
	}
	ans, err := s.proClient().RedeemGift(ctx, pro.GiftRequest{
		Code: code, InstallID: id, DevicePubkey: pub, App: update.Current,
		Platform: runtime.GOOS + "-" + runtime.GOARCH, CurrentLicenseID: current,
	})
	if err != nil {
		s.proMu.Unlock()
		return s.ProStatus(), err
	}
	if ans.Key != "" {
		if err := s.Secrets.Set(proVault, proAccount, []byte(ans.Key)); err != nil {
			s.proMu.Unlock()
			return s.ProStatus(), err
		}
	}
	if _, err := s.acceptCert(ans.Cert, pub); err != nil {
		s.proMu.Unlock()
		return s.ProStatus(), err
	}
	s.proMu.Unlock()
	if _, err := s.ProCheck(ctx, true); err != nil {
		return s.ProStatus(), err
	}
	return s.ProStatus(), nil
}

func (s *Service) ProCheck(ctx context.Context, force bool) (ProStatus, error) {
	key := s.proKey()
	if key == "" && s.proCertToken() == "" {
		return s.ProStatus(), nil
	}
	if !force {
		if t, err := time.Parse(time.RFC3339, s.proSaved().CheckedAt); err == nil && s.now().Sub(t) < proEvery {
			if s.proCertToken() == "" {
				return s.ProStatus(), nil
			}
			if cert, cerr := s.verifiedCert(); cerr == nil && cert.RefreshAfter > s.now().Unix() {
				return s.ProStatus(), nil
			}
		}
	}
	s.proMu.Lock()
	defer s.proMu.Unlock()

	if s.proCertToken() == "" {
		if _, err := s.activateCertLocked(ctx, key); err != nil && !errors.Is(err, pro.ErrUnsupported) {
			return s.proCheckError(err)
		}
	}

	var ans pro.Answer
	var err error
	if s.proCertToken() != "" {
		ans, err = s.checkCertLocked(ctx)
	} else {
		var ask pro.Ask
		ask, err = s.proAsk(key)
		if err == nil {
			ans, err = s.proClient().Check(ctx, ask)
		}
	}
	if err != nil {
		return s.proCheckError(err)
	}
	err = s.applyPro(ctx, ans)
	return s.ProStatus(), err
}

func (s *Service) proCheckError(err error) (ProStatus, error) {
	p := s.proSaved()
	p.CheckedAt, p.Error = s.now().UTC().Format(time.RFC3339), err.Error()
	var ae *apperr.Error
	if errors.As(err, &ae) && (ae.Code == "pro_revoked" || ae.Code == "pro_bad_key") {
		p.State, p.Runtimes = "revoked", nil
		s.clearCert()
		_ = pro.Remove(s.Dirs.Pro())
	}
	_ = s.saveProState(p)
	s.OfferMobileRuntime()
	s.notify("pro")
	return s.ProStatus(), err
}

func (s *Service) applyPro(ctx context.Context, ans pro.Answer) error {
	p := s.proSaved()
	p.State, p.PaidThrough, p.CheckedAt, p.Error = ans.State, ans.PaidThrough, s.now().UTC().Format(time.RFC3339), ""
	p.Runtimes = ans.Runtimes
	defer s.notify("pro")
	defer s.OfferMobileRuntime()
	if ans.Release == nil {
		return s.saveProState(p)
	}
	dir := filepath.Join(s.Dirs.Pro(), "downloads")
	zp, err := s.proClient().Download(ctx, *ans.Release, dir)
	if err == nil {
		err = pro.Install(zp, ans.Release.Version, s.Dirs.Pro())
		os.RemoveAll(dir)
	}
	if err != nil {
		p.Error = err.Error()
		_ = s.saveProState(p)
		return err
	}
	p.Notes = ans.Release.Notes
	if s.Log != nil {
		s.Log.Info("pro pack installed", "version", ans.Release.Version)
	}
	return s.saveProState(p)
}

func (s *Service) ProDeactivate(ctx context.Context) error {
	s.proMu.Lock()
	defer s.proMu.Unlock()
	if key := s.proKey(); key != "" {
		if id, _ := s.Store.GetSetting("pro_install_id"); id != "" {
			if err := s.proClient().RemoveDevice(ctx, key, id); err != nil && s.Log != nil {
				s.Log.Warn("pro: free this computer's place", "err", err)
			}
		}
	}
	if err := s.Secrets.Delete(proVault, proAccount); err != nil {
		return err
	}
	s.clearCert()
	_ = s.Store.SetSetting("pro_state", "")
	s.OfferMobileRuntime()
	defer s.notify("pro")
	return pro.Remove(s.Dirs.Pro())
}

func (s *Service) ProPortalURL(ctx context.Context) (string, error) {
	if key := s.proKey(); key != "" {
		return s.proClient().Portal(ctx, key)
	}
	return s.proAccountPortal(ctx)
}

func (s *Service) ProBuyURL(plan string) (url, ref string, err error) {
	if plan != "month" && plan != "year" {
		return "", "", apperr.New("pro_bad_plan", "plan is month or year")
	}
	ref = pro.NewRef()
	return s.proClient().BuyURLWithEmail(plan, s.Language(), ref, s.accountEmail()), ref, nil
}

func (s *Service) ProBuyGiftURL() string {
	return s.proClient().BuyURLWithEmail("gift", s.Language(), "", s.accountEmail())
}

func (s *Service) ProClaim(ctx context.Context, ref string) (bool, error) {
	key, err := s.proClient().Claim(ctx, ref)
	if errors.Is(err, pro.ErrNotYet) {
		return false, nil
	}
	if err != nil {
		return false, err
	}
	_, err = s.ProActivate(ctx, key)
	return true, err
}

func (s *Service) ProScripts() string {
	if pro.Installed(s.Dirs.Pro()) == "" {
		return ""
	}
	return pro.Scripts(s.Dirs.Pro())
}

func (s *Service) ProDevices() ([]pro.DeviceInfo, error) {
	cert, err := s.verifiedCert()
	if err != nil {
		return nil, err
	}
	seed, err := s.deviceSeed()
	if err != nil {
		return nil, err
	}
	pub, err := pro.DevicePublicKey(seed)
	if err != nil {
		return nil, err
	}
	at := s.now().Unix()
	sig, err := pro.DeviceProof(seed, cert.LicenseID, pub, at)
	if err != nil {
		return nil, err
	}
	return s.proClient().Devices(context.Background(), pro.DeviceProofRequest{
		LicenseID: cert.LicenseID, DevicePubkey: pub, TS: at, Sig: sig,
	})
}

func (s *Service) ProRemoveDevice(installID string) error {
	cert, err := s.verifiedCert()
	if err != nil {
		return err
	}
	seed, err := s.deviceSeed()
	if err != nil {
		return err
	}
	pub, err := pro.DevicePublicKey(seed)
	if err != nil {
		return err
	}
	at := s.now().Unix()
	sig, err := pro.DeviceProof(seed, cert.LicenseID, pub, at)
	if err != nil {
		return err
	}
	return s.proClient().RemoveDeviceV2(context.Background(), pro.DeviceProofRequest{
		LicenseID: cert.LicenseID, DevicePubkey: pub, TS: at, Sig: sig,
	}, installID)
}
