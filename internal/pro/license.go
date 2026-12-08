// SPDX-License-Identifier: AGPL-3.0-or-later

package pro

import (
	"context"
	"crypto/ed25519"
	"crypto/rand"
	"encoding/base64"
	"encoding/json"
	"errors"
	"fmt"
	"net/http"
	"strings"
	"time"

	"github.com/D0bby999/anyprofile/internal/apperr"
)

var licensePublicKey = mustKey("uyAErxBEjJ2r0FvaLLs60Zo4qXYSsKeGCdPGlT8pUVA=")

var ErrUnsupported = errors.New("licence endpoint not supported")

type Certificate struct {
	Token      string   `json:"-"`
	Issuer     string   `json:"iss"`
	Audience   string   `json:"aud"`
	Subject    string   `json:"sub"`
	JTI        string   `json:"jti"`
	IssuedAt   int64    `json:"iat"`
	NotBefore  int64    `json:"nbf"`
	ExpiresAt  int64    `json:"exp"`
	LicenseID  string   `json:"license_id"`
	Source     string   `json:"source"`
	Kind       string   `json:"kind"`
	Status     string   `json:"status"`
	Features   []string `json:"features"`
	MaxDevices int      `json:"max_devices"`
	Device     struct {
		Alg    string `json:"alg"`
		Pubkey string `json:"pubkey"`
	} `json:"device"`
	PaidThrough      int64 `json:"paid_through"`
	LicenseExpiresAt int64 `json:"license_expires_at"`
	GraceUntil       int64 `json:"grace_until"`
	UpdatesThrough   int64 `json:"updates_through"`
	RefreshAfter     int64 `json:"refresh_after"`
}

func (c *Certificate) Has(feature string) bool {
	for _, f := range c.Features {
		if f == feature {
			return true
		}
	}
	return false
}

func (c *Certificate) Allowed(now time.Time) bool {
	if c.Status == "revoked" || c.Status == "pending" {
		return false
	}
	if c.Kind == "lifetime" && c.GraceUntil == 0 {
		return true
	}
	return c.GraceUntil > 0 && now.Unix() <= c.GraceUntil
}

func (c *Certificate) UpdatesAllowed(now time.Time) bool {
	if !c.Allowed(now) {
		return false
	}
	return c.UpdatesThrough == 0 || now.Unix() <= c.UpdatesThrough
}

func (c *Certificate) Offline(now time.Time) bool {
	return c.ExpiresAt > 0 && now.Unix() > c.ExpiresAt && c.Allowed(now)
}

func VerifyCertificate(keys map[string]ed25519.PublicKey, token, issuer, audience, devicePub string, now time.Time) (*Certificate, error) {
	parts := strings.Split(token, ".")
	if len(parts) != 3 {
		return nil, apperr.New("pro_bad_certificate", "the Pro certificate is not a signed token")
	}
	head, err := decodeURL(parts[0])
	if err != nil {
		return nil, apperr.New("pro_bad_certificate", "the Pro certificate header is not base64url")
	}
	body, err := decodeURL(parts[1])
	if err != nil {
		return nil, apperr.New("pro_bad_certificate", "the Pro certificate payload is not base64url")
	}
	sig, err := decodeURL(parts[2])
	if err != nil {
		return nil, apperr.New("pro_bad_certificate", "the Pro certificate signature is not base64url")
	}
	var h struct {
		Alg string `json:"alg"`
		Typ string `json:"typ"`
		Kid string `json:"kid"`
	}
	if err := json.Unmarshal(head, &h); err != nil || h.Alg != "EdDSA" || h.Typ != "anyprofile-license+jwt" {
		return nil, apperr.New("pro_bad_certificate", "the Pro certificate algorithm is not accepted")
	}
	pub := keys[h.Kid]
	if pub == nil {
		return nil, apperr.New("pro_bad_certificate", "the Pro certificate key is not known")
	}
	if !ed25519.Verify(pub, []byte(parts[0]+"."+parts[1]), sig) {
		return nil, apperr.New("pro_bad_certificate", "the Pro certificate signature is not valid")
	}
	var c Certificate
	if err := json.Unmarshal(body, &c); err != nil {
		return nil, apperr.New("pro_bad_certificate", "the Pro certificate payload is not JSON")
	}
	c.Token = token
	if issuer != "" && c.Issuer != issuer {
		return nil, apperr.New("pro_bad_certificate", "the Pro certificate issuer is not right")
	}
	if audience != "" && c.Audience != audience {
		return nil, apperr.New("pro_bad_certificate", "the Pro certificate audience is not right")
	}
	if c.Device.Pubkey == "" || c.Device.Pubkey != devicePub {
		return nil, apperr.New("pro_device_mismatch", "the Pro certificate belongs to another device")
	}
	skew := int64(5 * time.Minute / time.Second)
	if c.NotBefore > now.Unix()+skew || c.IssuedAt > now.Unix()+skew {
		return nil, apperr.New("pro_bad_certificate", "the Pro certificate is from the future")
	}
	if !c.Allowed(now) && c.Status != "revoked" {
		c.Status = "expired"
	}
	return &c, nil
}

func decodeURL(s string) ([]byte, error) {
	return base64.RawURLEncoding.DecodeString(s)
}

func NewDeviceSeed() ([]byte, error) {
	b := make([]byte, ed25519.SeedSize)
	if _, err := rand.Read(b); err != nil {
		return nil, err
	}
	return b, nil
}

func DevicePublicKey(seed []byte) (string, error) {
	if len(seed) != ed25519.SeedSize {
		return "", fmt.Errorf("device seed is %d bytes, want %d", len(seed), ed25519.SeedSize)
	}
	return base64.StdEncoding.EncodeToString(ed25519.NewKeyFromSeed(seed).Public().(ed25519.PublicKey)), nil
}

func DeviceProof(seed []byte, licenseID, devicePub string, at int64) (string, error) {
	if len(seed) != ed25519.SeedSize {
		return "", fmt.Errorf("device seed is %d bytes, want %d", len(seed), ed25519.SeedSize)
	}
	msg := fmt.Sprintf("%s\n%s\n%d", licenseID, devicePub, at)
	return base64.StdEncoding.EncodeToString(ed25519.Sign(ed25519.NewKeyFromSeed(seed), []byte(msg))), nil
}

type LicenseView struct {
	ID               string   `json:"id"`
	Kind             string   `json:"kind"`
	Source           string   `json:"source"`
	Status           string   `json:"status"`
	Features         []string `json:"features"`
	MaxDevices       int      `json:"max_devices"`
	PaidThrough      int64    `json:"paid_through"`
	LicenseExpiresAt int64    `json:"license_expires_at"`
	GraceUntil       int64    `json:"grace_until"`
	UpdatesThrough   int64    `json:"updates_through"`
	Devices          int      `json:"devices"`
	Email            string   `json:"email"`
}

type ActivateRequest struct {
	Key          string `json:"key"`
	InstallID    string `json:"install_id"`
	DevicePubkey string `json:"device_pubkey"`
	App          string `json:"app"`
	Platform     string `json:"platform"`
	Name         string `json:"name,omitempty"`
}

type ActivateAnswer struct {
	Cert    string      `json:"cert"`
	License LicenseView `json:"license"`
}

func (c Client) Activate(ctx context.Context, in ActivateRequest) (ActivateAnswer, error) {
	var out ActivateAnswer
	status, err := c.do(ctx, http.MethodPost, "/v1/activate", in, &out)
	if status == http.StatusNotFound || status == http.StatusMethodNotAllowed {
		return out, ErrUnsupported
	}
	return out, err
}

type RefreshRequest struct {
	LicenseID    string `json:"license_id"`
	DevicePubkey string `json:"device_pubkey"`
	TS           int64  `json:"ts"`
	Sig          string `json:"sig"`
}

type RefreshAnswer struct {
	Cert    string      `json:"cert"`
	License LicenseView `json:"license"`
}

func (c Client) Refresh(ctx context.Context, in RefreshRequest) (RefreshAnswer, error) {
	var out RefreshAnswer
	status, err := c.do(ctx, http.MethodPost, "/v1/license/refresh", in, &out)
	if status == http.StatusNotFound || status == http.StatusMethodNotAllowed {
		return out, ErrUnsupported
	}
	return out, err
}

type GiftRequest struct {
	Code             string `json:"code"`
	InstallID        string `json:"install_id"`
	DevicePubkey     string `json:"device_pubkey"`
	App              string `json:"app"`
	Platform         string `json:"platform"`
	Name             string `json:"name,omitempty"`
	CurrentLicenseID string `json:"current_license_id,omitempty"`
}

type GiftAnswer struct {
	Cert    string      `json:"cert"`
	License LicenseView `json:"license"`
	Key     string      `json:"key,omitempty"`
}

func (c Client) RedeemGift(ctx context.Context, in GiftRequest) (GiftAnswer, error) {
	var out GiftAnswer
	status, err := c.do(ctx, http.MethodPost, "/v1/gift/redeem", in, &out)
	if status == http.StatusNotFound || status == http.StatusMethodNotAllowed {
		return out, ErrUnsupported
	}
	return out, err
}

type CertAsk struct {
	LicenseID    string `json:"license_id"`
	DevicePubkey string `json:"device_pubkey"`
	TS           int64  `json:"ts"`
	Sig          string `json:"sig"`
	Have         string `json:"have"`
	App          string `json:"app"`
	Platform     string `json:"platform"`
}

func (c Client) CheckCert(ctx context.Context, a CertAsk) (Answer, error) {
	var out Answer
	if _, err := c.do(ctx, http.MethodPost, "/v1/pack", a, &out); err != nil {
		return out, err
	}
	ok := out.Runtimes[:0]
	for _, r := range out.Runtimes {
		if c.verifyRuntime(r) {
			ok = append(ok, r)
		}
	}
	out.Runtimes = ok
	return out, nil
}

func (c Client) LicenseKey() ed25519.PublicKey {
	if c.LicenseVerifyKey != nil {
		return c.LicenseVerifyKey
	}
	return licensePublicKey
}

func (c Client) VerifyCertificate(token, issuer, audience, devicePub string, now time.Time) (*Certificate, error) {
	keys := map[string]ed25519.PublicKey{}
	for _, kid := range []string{"lic-test", "lic-2026-10", "lic-2027-01"} {
		keys[kid] = c.LicenseKey()
	}
	return VerifyCertificate(keys, token, issuer, audience, devicePub, now)
}

const (
	LicenseIssuer   = "https://pro.anytools.world"
	LicenseAudience = "anyprofile-desktop"
)

type DeviceInfo struct {
	InstallID string `json:"install_id"`
	Name      string `json:"name"`
	Platform  string `json:"platform"`
	LastSeen  int64  `json:"last_seen"`
	Current   bool   `json:"current"`
}

type DeviceProofRequest struct {
	LicenseID    string `json:"license_id"`
	DevicePubkey string `json:"device_pubkey"`
	TS           int64  `json:"ts"`
	Sig          string `json:"sig"`
}

func (c Client) Devices(ctx context.Context, in DeviceProofRequest) ([]DeviceInfo, error) {
	var out struct {
		Devices []DeviceInfo `json:"devices"`
	}
	status, err := c.do(ctx, http.MethodPost, "/v1/license/devices", in, &out)
	if status == http.StatusNotFound || status == http.StatusMethodNotAllowed {
		return nil, ErrUnsupported
	}
	return out.Devices, err
}

func (c Client) RemoveDeviceV2(ctx context.Context, in DeviceProofRequest, installID string) error {
	status, err := c.do(ctx, http.MethodPost, "/v1/license/device/remove", struct {
		DeviceProofRequest
		InstallID string `json:"install_id"`
	}{in, installID}, nil)
	if status == http.StatusNotFound || status == http.StatusMethodNotAllowed {
		return ErrUnsupported
	}
	return err
}
