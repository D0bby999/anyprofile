// SPDX-License-Identifier: AGPL-3.0-or-later

//go:build darwin || windows

package avo

import (
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"net/http"
	"net/url"
	"os"
	"path/filepath"
	goruntime "runtime"
	"strings"
	"time"

	"github.com/D0bby999/anyprofile/internal/apperr"
	"github.com/D0bby999/anyprofile/internal/engine"
	"github.com/D0bby999/anyprofile/internal/mobile"
)

const (
	RuntimeEngine = "anymobile-avo"
	ImageEngine   = "anymobile-avo-image"

	CuttlefishBuild         = "a12-20261222"
	CuttlefishTarget        = "aosp_cf_arm64_only_phone-userdebug"
	CuttlefishArtifact      = "aosp_cf_arm64_only_phone-img-a12-20261222.zip"
	CuttlefishURL           = "https://github.com/D0bby999/anyprofile/releases/download/engine-anyandroid-a12-20261222/" + CuttlefishArtifact
	CuttlefishSHA256        = "04c17b31ae8980d9f0e1e19cd2f3cad278c582091e7cde97d03d2b548e0edffa"
	CuttlefishAMD64Target   = "aosp_cf_x86_64_phone-userdebug"
	CuttlefishAMD64Artifact = "aosp_cf_x86_64_phone-img-a12-20261222.zip"
	CuttlefishAMD64URL      = "https://github.com/D0bby999/anyprofile/releases/download/engine-anyandroid-a12-20261222/" + CuttlefishAMD64Artifact
	CuttlefishAMD64SHA256   = "63153f8f2a0ab0b189f392f42a56fa6f8a69351c78736aa263069f226a53ecff"
	cuttlefishPublicAPIKey  = "AIzaSyBIelMvbjtNkpa5O96eqbm_IuSUA5WsO14"
)

var (
	cuttlefishAPIBase     = "https://androidbuild-pa.googleapis.com/v4"
	cuttlefishURL         = CuttlefishURL
	cuttlefishSHA256      = CuttlefishSHA256
	cuttlefishAMD64URL    = CuttlefishAMD64URL
	cuttlefishAMD64SHA256 = CuttlefishAMD64SHA256
)

var errNoRelease = apperr.New("anymobile_runtime_unavailable", "the Mobile Metal runtime is not published for this computer yet")

func (d *Driver) OfferRuntime(rs []engine.Release) error {
	return d.offered.SetListed(rs)
}

func (d *Driver) HasOffer() bool {
	return len(d.offered.For(RuntimeEngine)) > 0
}

func (d *Driver) installedVersion() string {
	b, err := os.ReadFile(filepath.Join(d.avoRoot, "engine", "VERSION"))
	if err != nil {
		return ""
	}
	return strings.TrimSpace(string(b))
}

func (d *Driver) runtimeMatchesOffer() bool {
	r, ok := d.offered.Find(RuntimeEngine, d.installedVersion())
	return !ok || engine.CheckInstalled(r, filepath.Join(d.avoRoot, "engine"), nil).Installed
}

func (d *Driver) checkedRuntime() (Runtime, error) {
	rt, err := Locate(d.avoRoot)
	if err == nil {
		err = checkImageSource(rt.ImageDir, rt.ImageVersion)
	}
	if err == nil && !d.runtimeMatchesOffer() {
		return rt, apperr.New("anymobile_runtime_mismatch", "runtime files differ from the offered version; reinstall the runtime")
	}
	return rt, err
}

type imageSource struct {
	BuildID   string
	Target    string
	DirectURL string
	Artifact  string
	SHA256    string
	Custom    bool
}

func defaultImageSourceForArch(goarch string) (imageSource, error) {
	switch goarch {
	case "arm64":
		return imageSource{
			BuildID:   CuttlefishBuild,
			Target:    CuttlefishTarget,
			DirectURL: cuttlefishURL,
			Artifact:  CuttlefishArtifact,
			SHA256:    cuttlefishSHA256,
		}, nil
	case "amd64":
		return imageSource{
			BuildID:   CuttlefishBuild,
			Target:    CuttlefishAMD64Target,
			DirectURL: cuttlefishAMD64URL,
			Artifact:  CuttlefishAMD64Artifact,
			SHA256:    cuttlefishAMD64SHA256,
		}, nil
	default:
		return imageSource{}, fmt.Errorf("unsupported AnyMobile architecture: %s", goarch)
	}
}

func resolveImageSource() (imageSource, error) {
	rawURL := strings.TrimSpace(os.Getenv("ANYPROFILE_MOBILE_IMAGE_URL"))
	if rawURL == "" {
		return defaultImageSourceForArch(goruntime.GOARCH)
	}
	u, err := url.Parse(rawURL)
	if err != nil || (u.Scheme != "https" && u.Scheme != "http") || u.Host == "" {
		return imageSource{}, errors.New("ANYPROFILE_MOBILE_IMAGE_URL must be an http(s) URL")
	}
	sha := strings.ToLower(strings.TrimSpace(os.Getenv("ANYPROFILE_MOBILE_IMAGE_SHA256")))
	if !isHexSHA256(sha) {
		return imageSource{}, errors.New("ANYPROFILE_MOBILE_IMAGE_SHA256 must be a 64-char hex SHA-256")
	}
	ver := strings.TrimSpace(os.Getenv("ANYPROFILE_MOBILE_IMAGE_VERSION"))
	if ver == "" {
		ver = "custom-a12"
	}
	if strings.ContainsAny(ver, `/\:`) || strings.HasPrefix(ver, ".") || strings.EqualFold(ver, "current") || ver == CuttlefishBuild {
		return imageSource{}, errors.New("ANYPROFILE_MOBILE_IMAGE_VERSION contains invalid path characters")
	}
	return imageSource{BuildID: ver, DirectURL: rawURL, Artifact: "android-image.zip", SHA256: sha, Custom: true}, nil
}

func checkImageSource(dir, version string) error {
	src, err := resolveImageSource()
	if err != nil || !src.Custom || version == "" {
		return err
	}
	pin, err := os.ReadFile(filepath.Join(dir, ".archive-sha256"))
	if version != src.BuildID || err != nil || strings.TrimSpace(string(pin)) != src.SHA256 {
		return apperr.New("anymobile_image_conflict", "custom Android image differs from the active image; use a separate QA data directory")
	}
	return nil
}

func isHexSHA256(s string) bool {
	if len(s) != 64 {
		return false
	}
	for i := 0; i < len(s); i++ {
		c := s[i]
		if !((c >= '0' && c <= '9') || (c >= 'a' && c <= 'f')) {
			return false
		}
	}
	return true
}

func (d *Driver) InstallStatus() mobile.InstallStatus {
	latestImg := CuttlefishBuild
	if src, err := resolveImageSource(); err == nil {
		latestImg = src.BuildID
	}
	st := mobile.InstallStatus{
		Runtime: mobile.Component{Engine: RuntimeEngine},
		Image:   mobile.Component{Engine: ImageEngine, Latest: latestImg},
	}
	rt, err := Locate(d.avoRoot)
	var ae *apperr.Error
	runtimeOK := err == nil || (errors.As(err, &ae) && ae.Code == errImageMissing.Code)
	if runtimeOK {
		st.Runtime.Installed = d.installedVersion()
		if st.Runtime.Installed == "" {
			st.Runtime.Installed = "dev"
		}
	}
	if err == nil {
		st.Image.Installed = rt.ImageVersion
	}
	if rs := d.offered.For(RuntimeEngine); len(rs) > 0 {
		st.Runtime.Latest = rs[0].Version
	}
	st.CanUpdate = st.Runtime.NeedsRuntime(true) || (st.Runtime.Latest != "" && st.Image.Installed == "")
	return st
}

func (d *Driver) hasLegacyQEMU() bool {
	return exists(filepath.Join(d.qemuRuntime, "qemu")) || exists(filepath.Join(d.qemuRuntime, "image"))
}

func (d *Driver) UpdateInstallers() []mobile.Installer {
	if d.InstallStatus().Runtime.Installed != "" || d.hasLegacyQEMU() {
		return []mobile.Installer{d}
	}
	return nil
}

func (d *Driver) Install(ctx context.Context, progress func(engine string, done, total int64)) error {
	report := func(eng string, done, total int64) {
		if progress != nil {
			progress(eng, done, total)
		}
	}
	st := d.InstallStatus()
	if err := checkImageSource(filepath.Join(d.avoRoot, "image", st.Image.Installed), st.Image.Installed); err != nil {
		return err
	}
	if st.Runtime.Installed == "" || st.Runtime.NeedsRuntime(true) || !d.runtimeMatchesOffer() {
		rs := d.offered.For(RuntimeEngine)
		if len(rs) == 0 {
			return errNoRelease
		}
		r := rs[0]
		dir := filepath.Join(d.avoRoot, "engine")
		if err := engine.InstallRelease(ctx, r, dir, func(done, total int64) { report(RuntimeEngine, done, total) }, func(tree string) error {
			return os.WriteFile(filepath.Join(tree, "VERSION"), []byte(r.Version+"\n"), 0o600)
		}); err != nil {
			return err
		}
		st = d.InstallStatus()
	}

	if st.Image.Installed == "" {
		if err := d.installCuttlefishImage(ctx, func(done, total int64) { report(ImageEngine, done, total) }); err != nil {
			return err
		}
	}
	rt, err := d.checkedRuntime()
	if err != nil {
		return err
	}
	if exists(filepath.Join(rt.ImageDir, ".archive-sha256")) && strings.TrimSpace(os.Getenv("ANYPROFILE_MOBILE_GAPPS_URL")) == "" {
		return nil
	}
	if _, ready := gmsBaseReady(rt); !ready {
		report("anymobile-avo-google-play", 0, 0)
		if _, err = d.PrepareGMSBase(ctx, rt); err != nil {
			return err
		}
	}
	return nil
}

func (d *Driver) installCuttlefishImage(ctx context.Context, progress engine.Progress) error {
	src, err := resolveImageSource()
	if err != nil {
		return err
	}
	imageRoot := filepath.Join(d.avoRoot, "image")
	dst := filepath.Join(imageRoot, src.BuildID)
	current := filepath.Join(imageRoot, "current")
	for _, p := range []string{current, dst} {
		if _, err := os.Lstat(p); err == nil {
			return apperr.New("anymobile_image_conflict", "existing Android image is incomplete; restore it from backup before reinstalling")
		} else if !os.IsNotExist(err) {
			return err
		}
	}
	downloadURL := src.DirectURL
	if downloadURL == "" {
		downloadURL, err = resolveCuttlefishURL(ctx, cuttlefishAPIBase, src.BuildID, src.Target, src.Artifact)
		if err != nil {
			return fmt.Errorf("resolve Android image URL: %w", err)
		}
	}
	if err := os.MkdirAll(imageRoot, 0o700); err != nil {
		return err
	}
	staging, err := os.MkdirTemp(imageRoot, ".staging-")
	if err != nil {
		return err
	}
	defer os.RemoveAll(staging)

	archive := filepath.Join(staging, src.Artifact)
	if err := engine.Download(ctx, downloadURL, archive, progress); err != nil {
		return fmt.Errorf("download Android image: %w", err)
	}
	if err := engine.VerifySHA256(archive, src.SHA256); err != nil {
		return fmt.Errorf("verify Android image: %w", err)
	}
	tree := filepath.Join(staging, "tree")
	if err := engine.ExtractZip(archive, tree); err != nil {
		return fmt.Errorf("extract Android image: %w", err)
	}
	_ = os.Remove(archive)

	if err := validateImage(tree); err != nil {
		return err
	}
	if src.Custom {
		if err := os.WriteFile(filepath.Join(tree, ".archive-sha256"), []byte(src.SHA256), 0o600); err != nil {
			return err
		}
	}
	pointer := filepath.Join(staging, "current")
	if err := os.WriteFile(pointer, []byte(src.BuildID+"\n"), 0o600); err != nil {
		return err
	}
	if err := os.Rename(tree, dst); err != nil {
		return err
	}
	if err := os.Rename(pointer, current); err != nil {
		return errors.Join(err, os.Rename(dst, tree))
	}
	return nil
}

func resolveCuttlefishURL(ctx context.Context, apiBase, buildID, target, artifact string) (string, error) {
	u := fmt.Sprintf("%s/builds/%s/%s/attempts/latest/artifacts/%s/url",
		strings.TrimRight(apiBase, "/"), buildID, target, artifact)
	cctx, cancel := context.WithTimeout(ctx, 30*time.Second)
	defer cancel()
	req, err := http.NewRequestWithContext(cctx, http.MethodGet, u, nil)
	if err != nil {
		return "", err
	}
	req.Header.Set("X-goog-api-key", cuttlefishPublicAPIKey)
	resp, err := http.DefaultClient.Do(req)
	if err != nil {
		return "", err
	}
	defer resp.Body.Close()
	if resp.StatusCode != http.StatusOK {
		return "", fmt.Errorf("android build API returned %d", resp.StatusCode)
	}
	var payload struct {
		SignedURL string `json:"signedUrl"`
	}
	if err := json.NewDecoder(resp.Body).Decode(&payload); err != nil {
		return "", err
	}
	if payload.SignedURL == "" {
		return "", errors.New("android build API returned empty signedUrl")
	}
	return payload.SignedURL, nil
}
