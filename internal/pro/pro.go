// SPDX-License-Identifier: AGPL-3.0-or-later

package pro

import (
	"bytes"
	"context"
	"crypto/ed25519"
	"crypto/rand"
	"encoding/base64"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"net/http"
	"net/url"
	"os"
	"strings"
	"time"

	"github.com/D0bby999/anyprofile/internal/apperr"
)

const (
	DefaultURL = "https://pro.anytools.world"
	EnvURL     = "ANYPROFILE_PRO_URL"
)

var publicKey = mustKey("lmdkGy4IWL7pDEG7AoHf9tEYDRdgGnPILkC6MJGxWvI=")

func mustKey(b64 string) ed25519.PublicKey {
	k, err := base64.StdEncoding.DecodeString(b64)
	if err != nil || len(k) != ed25519.PublicKeySize {
		return nil
	}
	return ed25519.PublicKey(k)
}

func SignedMessage(version, sha256hex string) []byte {
	return []byte("anyprofile-pro\n" + version + "\n" + sha256hex)
}

type Release struct {
	Version string `json:"version"`
	SHA256  string `json:"sha256"`
	Sig     string `json:"sig"`
	Size    int64  `json:"size"`
	Notes   string `json:"notes"`
	URL     string `json:"url"`
}

func RuntimeMessage(engine, platform, version, sha256hex string) []byte {
	return []byte("anyprofile-runtime\n" + engine + "\n" + platform + "\n" + version + "\n" + sha256hex)
}

type Runtime struct {
	Engine    string            `json:"engine"`
	Version   string            `json:"version"`
	Platform  string            `json:"platform"`
	QEMU      string            `json:"qemu"`
	MinOS     string            `json:"min_os"`
	SHA256    string            `json:"sha256"`
	Size      int64             `json:"size"`
	Sig       string            `json:"sig"`
	Files     map[string]string `json:"files"`
	Bin       string            `json:"bin"`
	URL       string            `json:"url"`
	SourceURL string            `json:"source_url"`
}

type Answer struct {
	State       string    `json:"state"`
	PaidThrough int64     `json:"paid_through"`
	Release     *Release  `json:"release"`
	Runtimes    []Runtime `json:"runtimes"`
}

type Ask struct {
	Key       string `json:"key"`
	InstallID string `json:"install_id"`
	Have      string `json:"have"`
	App       string `json:"app"`
	Platform  string `json:"platform"`
}

var ErrNotYet = errors.New("not paid yet")

const maxPack = 50 << 20

type Client struct {
	Base             string
	HTTP             *http.Client
	Key              ed25519.PublicKey
	LicenseVerifyKey ed25519.PublicKey
}

func NewClient() Client {
	base := DefaultURL
	if v := strings.TrimRight(os.Getenv(EnvURL), "/"); v != "" {
		base = v
	}
	return Client{Base: base, HTTP: &http.Client{Timeout: 30 * time.Second}}
}

func NewRef() string {
	b := make([]byte, 32)
	_, _ = rand.Read(b)
	return base64.RawURLEncoding.EncodeToString(b)
}

func NewInstallID() string {
	b := make([]byte, 18)
	_, _ = rand.Read(b)
	return base64.RawURLEncoding.EncodeToString(b)
}

func (c Client) BuyURLWithEmail(plan, lang, ref, email string) string {
	q := url.Values{"plan": {plan}, "lang": {lang}, "ref": {ref}}
	if email != "" {
		q.Set("email", email)
	}
	return c.Base + "/buy?" + q.Encode()
}

func (c Client) do(ctx context.Context, method, path string, in, out any) (int, error) {
	var body io.Reader
	if in != nil {
		b, _ := json.Marshal(in)
		body = bytes.NewReader(b)
	}
	req, err := http.NewRequestWithContext(ctx, method, c.Base+path, body)
	if err != nil {
		return 0, err
	}
	if in != nil {
		req.Header.Set("Content-Type", "application/json")
	}
	res, err := c.HTTP.Do(req)
	if err != nil {
		return 0, apperr.New("pro_offline", "cannot reach the AnyProfile Pro server: "+err.Error())
	}
	defer res.Body.Close()
	raw, _ := io.ReadAll(io.LimitReader(res.Body, 1<<20))
	if res.StatusCode >= 200 && res.StatusCode < 300 && out != nil && len(raw) > 0 {
		if err := json.Unmarshal(raw, out); err != nil {
			return res.StatusCode, fmt.Errorf("pro server answer: %w", err)
		}
	}
	if res.StatusCode >= 400 {
		var e struct {
			Error string `json:"error"`
		}
		_ = json.Unmarshal(raw, &e)
		return res.StatusCode, serverError(res.StatusCode, e.Error)
	}
	return res.StatusCode, nil
}

func serverError(status int, code string) error {
	switch code {
	case "bad_key":
		return apperr.New("pro_bad_key", "this key is not right")
	case "revoked":
		return apperr.New("pro_revoked", "this key was revoked (refund or dispute)")
	case "too_many_devices":
		return apperr.New("pro_too_many_devices", "this key is in use on 3 computers already")
	case "gift_invalid", "gift_used", "gift_expired", "gift_revoked":
		return apperr.New("pro_"+code, "this gift code cannot be used")
	case "bad_device":
		return apperr.New("pro_bad_device", "this computer's Pro device key is not recognised")
	case "bad_install_id":
		return apperr.New("pro_bad_install_id", "this computer's Pro install id is not valid")
	case "not_yet":
		return ErrNotYet
	case "slow_down":
		return apperr.New("pro_offline", "the Pro server asks to wait a moment")
	}
	return apperr.Newf("pro_offline", "the Pro server answered %d %s", status, code)
}

func (c Client) Claim(ctx context.Context, ref string) (string, error) {
	var out struct {
		Key string `json:"key"`
	}
	if _, err := c.do(ctx, http.MethodGet, "/v1/claim?ref="+url.QueryEscape(ref), nil, &out); err != nil {
		return "", err
	}
	return out.Key, nil
}

func (c Client) Check(ctx context.Context, a Ask) (Answer, error) {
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

func (c Client) verifyRuntime(r Runtime) bool {
	pub := c.Key
	if pub == nil {
		pub = publicKey
	}
	sig, err := base64.StdEncoding.DecodeString(r.Sig)
	return err == nil && len(pub) == ed25519.PublicKeySize && len(r.SHA256) == 64 && versionOK(r.Version) &&
		ed25519.Verify(pub, RuntimeMessage(r.Engine, r.Platform, r.Version, r.SHA256), sig)
}

func (c Client) RemoveDevice(ctx context.Context, key, installID string) error {
	_, err := c.do(ctx, http.MethodPost, "/v1/device/remove", map[string]string{"key": key, "install_id": installID}, nil)
	return err
}

func (c Client) Portal(ctx context.Context, key string) (string, error) {
	var out struct {
		URL string `json:"url"`
	}
	if _, err := c.do(ctx, http.MethodPost, "/portal", map[string]string{"key": key}, &out); err != nil {
		return "", err
	}
	return out.URL, nil
}

func (c Client) Download(ctx context.Context, rel Release, dir string) (string, error) {
	pub := c.Key
	if pub == nil {
		pub = publicKey
	}
	if err := verifySig(pub, rel); err != nil {
		return "", err
	}
	if rel.Size <= 0 || rel.Size > maxPack {
		return "", apperr.Newf("pro_bad_signature", "pack size %d is out of bounds", rel.Size)
	}
	u, err := url.Parse(rel.URL)
	if err != nil || (u.Scheme != "https" && !strings.HasPrefix(rel.URL, c.Base+"/")) {
		return "", apperr.New("pro_bad_signature", "pack link is not https")
	}
	req, err := http.NewRequestWithContext(ctx, http.MethodGet, rel.URL, nil)
	if err != nil {
		return "", err
	}
	res, err := c.HTTP.Do(req)
	if err != nil {
		return "", apperr.New("pro_offline", "download the Pro pack: "+err.Error())
	}
	defer res.Body.Close()
	if res.StatusCode != http.StatusOK {
		return "", apperr.Newf("pro_offline", "download the Pro pack: %d", res.StatusCode)
	}
	if err := os.MkdirAll(dir, 0o700); err != nil {
		return "", err
	}
	f, err := os.CreateTemp(dir, "pack-*.zip")
	if err != nil {
		return "", err
	}
	path := f.Name()
	sum, n, err := copyHashed(f, io.LimitReader(res.Body, rel.Size+1))
	if cerr := f.Close(); err == nil {
		err = cerr
	}
	if err == nil && (n != rel.Size || sum != rel.SHA256) {
		err = apperr.New("pro_bad_signature", "the downloaded pack does not match its signature")
	}
	if err != nil {
		os.Remove(path)
		return "", err
	}
	return path, nil
}

func verifySig(pub ed25519.PublicKey, rel Release) error {
	sig, err := base64.StdEncoding.DecodeString(rel.Sig)
	if err != nil || len(pub) != ed25519.PublicKeySize || len(rel.SHA256) != 64 || !versionOK(rel.Version) ||
		!ed25519.Verify(pub, SignedMessage(rel.Version, rel.SHA256), sig) {
		return apperr.New("pro_bad_signature", "the Pro pack's signature is not valid")
	}
	return nil
}

func versionOK(v string) bool {
	parts := strings.Split(v, ".")
	if len(parts) != 3 {
		return false
	}
	for _, p := range parts {
		if p == "" || len(p) > 4 || strings.Trim(p, "0123456789") != "" {
			return false
		}
	}
	return true
}
