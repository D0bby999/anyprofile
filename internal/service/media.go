// SPDX-License-Identifier: AGPL-3.0-or-later

package service

import (
	"bytes"
	"context"
	"encoding/json"
	"fmt"
	"io"
	"net/http"
	"net/url"
	"os"
	"os/exec"
	"path/filepath"
	"runtime"
	"slices"
	"strings"
	"time"

	"github.com/D0bby999/anyprofile/internal/apperr"
	"github.com/D0bby999/anyprofile/internal/cookies"
	"github.com/D0bby999/anyprofile/internal/netproxy"
)

const (
	mediaFilePrefix = "ANYPROFILE_FILE:"
	mediaMetaPrefix = "ANYPROFILE_META:"
)

type MediaDownloadRequest struct {
	URL      string `json:"url"`
	Profile  string `json:"profile,omitempty"`
	OutDir   string `json:"outDir,omitempty"`
	Format   string `json:"format,omitempty"`
	Playlist bool   `json:"playlist,omitempty"`
}

type MediaDownloadResult struct {
	Files       []string `json:"files"`
	OutDir      string   `json:"outDir"`
	Title       string   `json:"title,omitempty"`
	Extractor   string   `json:"extractor,omitempty"`
	UsedProfile string   `json:"usedProfile,omitempty"`
	UsedCookies bool     `json:"usedCookies"`
	UsedProxy   bool     `json:"usedProxy"`
}

type MediaToolStatus struct {
	Installed  bool   `json:"installed"`
	Managed    bool   `json:"managed"`
	Path       string `json:"path,omitempty"`
	FFmpeg     bool   `json:"ffmpeg"`
	DefaultDir string `json:"defaultDir"`
}

func (s *Service) MediaToolStatus() MediaToolStatus {
	st := MediaToolStatus{}
	if dir, err := defaultMediaOutDir(); err == nil {
		st.DefaultDir = dir
	}
	if _, err := findMediaTool("ffmpeg"); err == nil {
		st.FFmpeg = true
	}
	if p, err := findMediaTool("yt-dlp"); err == nil {
		st.Installed = true
		st.Path = p
		return st
	}
	if p := s.managedYTDLPPath(); isExecutableFile(p) {
		st.Installed = true
		st.Managed = true
		st.Path = p
	}
	return st
}

func (s *Service) InstallMediaTool(ctx context.Context) (MediaToolStatus, error) {
	s.mediaToolMu.Lock()
	defer s.mediaToolMu.Unlock()

	dest := s.managedYTDLPPath()
	if dest == "" {
		return MediaToolStatus{}, apperr.New("media_tool_dir", "cannot resolve tools directory")
	}
	rawURL := strings.TrimSpace(s.MediaToolURL)
	if rawURL == "" {
		rawURL = ytdlpReleaseURL(runtime.GOOS)
	}
	if err := downloadBinary(ctx, dest, rawURL); err != nil {
		return MediaToolStatus{}, apperr.Newf("ytdlp_install_failed", "download yt-dlp: %v", err)
	}
	if s.Log != nil {
		s.Log.Info("yt-dlp installed", "path", dest)
	}
	return s.MediaToolStatus(), nil
}

func (s *Service) resolveYTDLP(ctx context.Context) (string, error) {
	if p, err := findMediaTool("yt-dlp"); err == nil {
		return p, nil
	}
	if p := s.managedYTDLPPath(); isExecutableFile(p) {
		return p, nil
	}
	if _, err := s.InstallMediaTool(ctx); err != nil {
		return "", err
	}
	p := s.managedYTDLPPath()
	if !isExecutableFile(p) {
		return "", apperr.New("ytdlp_not_found", "yt-dlp could not be installed; install it manually (e.g. brew install yt-dlp)")
	}
	return p, nil
}

func (s *Service) managedYTDLPPath() string {
	if s.Dirs.Root == "" {
		return ""
	}
	name := "yt-dlp"
	if runtime.GOOS == "windows" {
		name = "yt-dlp.exe"
	}
	return filepath.Join(s.Dirs.Tools(), name)
}

func ytdlpReleaseURL(goos string) string {
	switch goos {
	case "darwin":
		return "https://github.com/yt-dlp/yt-dlp/releases/latest/download/yt-dlp_macos"
	case "windows":
		return "https://github.com/yt-dlp/yt-dlp/releases/latest/download/yt-dlp.exe"
	default:
		return "https://github.com/yt-dlp/yt-dlp/releases/latest/download/yt-dlp"
	}
}

func isExecutableFile(path string) bool {
	if path == "" {
		return false
	}
	st, err := os.Stat(path)
	return err == nil && !st.IsDir() && st.Size() > 0
}

func downloadBinary(ctx context.Context, dest, rawURL string) error {
	if err := os.MkdirAll(filepath.Dir(dest), 0o700); err != nil {
		return err
	}
	req, err := http.NewRequestWithContext(ctx, http.MethodGet, rawURL, nil)
	if err != nil {
		return err
	}
	req.Header.Set("User-Agent", "AnyProfile")
	cli := &http.Client{Timeout: 3 * time.Minute}
	resp, err := cli.Do(req)
	if err != nil {
		return err
	}
	defer resp.Body.Close()
	if resp.StatusCode != http.StatusOK {
		return fmt.Errorf("HTTP %d", resp.StatusCode)
	}
	tmp, err := os.CreateTemp(filepath.Dir(dest), ".yt-dlp-*")
	if err != nil {
		return err
	}
	tmpPath := tmp.Name()
	n, err := io.Copy(tmp, io.LimitReader(resp.Body, 120<<20))
	if err == nil && n == 0 {
		err = fmt.Errorf("empty download")
	}
	if err == nil {
		err = tmp.Chmod(0o755)
	}
	if cerr := tmp.Close(); err == nil {
		err = cerr
	}
	if err == nil {
		err = os.Rename(tmpPath, dest)
	}
	if err != nil {
		os.Remove(tmpPath)
		return err
	}
	return nil
}

func (s *Service) DownloadMedia(ctx context.Context, req MediaDownloadRequest) (MediaDownloadResult, error) {
	rawURL, err := validateMediaURL(req.URL)
	if err != nil {
		return MediaDownloadResult{}, err
	}
	format, err := validateMediaFormat(req.Format)
	if err != nil {
		return MediaDownloadResult{}, err
	}
	outDir, err := resolveMediaOutDir(req.OutDir)
	if err != nil {
		return MediaDownloadResult{}, err
	}

	bin := "yt-dlp"
	ffmpegDir := ""
	if s.RunMediaCmd == nil {
		bin, err = s.resolveYTDLP(ctx)
		if err != nil {
			return MediaDownloadResult{}, err
		}
		if ff, ferr := findMediaTool("ffmpeg"); ferr == nil {
			ffmpegDir = filepath.Dir(ff)
		}
	}

	res := MediaDownloadResult{OutDir: outDir}
	var cookiePath, proxyURL, userAgent string

	if pid := strings.TrimSpace(req.Profile); pid != "" {
		p, err := s.Store.GetProfile(pid)
		if err != nil {
			return MediaDownloadResult{}, err
		}
		if p.DeletedAt != "" {
			return MediaDownloadResult{}, apperr.New("profile_trashed", "move the profile out of the trash first")
		}
		res.UsedProfile = p.Name

		if p.ProxyID != "" {
			up, err := s.proxyUpstream(p.ProxyID)
			if err != nil {
				return MediaDownloadResult{}, err
			}
			// Route through a local relay so upstream credentials never appear in yt-dlp argv.
			relay, err := netproxy.StartRelay(up, 0)
			if err != nil {
				return MediaDownloadResult{}, fmt.Errorf("start proxy relay: %w", err)
			}
			defer relay.Close()
			proxyURL = fmt.Sprintf("http://127.0.0.1:%d", relay.Port())
			res.UsedProxy = true
		}

		cs, ua, err := s.profileSessionForMedia(ctx, p.ID)
		if err != nil {
			return MediaDownloadResult{}, err
		}
		userAgent = ua
		if len(cs) > 0 {
			cookiePath, err = writeTempCookiesFile(cs)
			if err != nil {
				return MediaDownloadResult{}, err
			}
			defer os.Remove(cookiePath)
			res.UsedCookies = true
		}
	}

	args := buildMediaArgs(rawURL, outDir, format, req.Playlist, cookiePath, proxyURL, userAgent, ffmpegDir)
	var stdout, stderr string
	if s.RunMediaCmd != nil {
		stdout, stderr, err = s.RunMediaCmd(ctx, bin, args)
	} else {
		stdout, stderr, err = runMediaCmd(ctx, bin, args)
	}
	if err != nil {
		return MediaDownloadResult{}, apperr.Newf("media_download_failed", "%s", summarizeMediaErr(stderr, err))
	}

	files, extractor, title := parseMediaOutput(stdout)
	if len(files) == 0 {
		return MediaDownloadResult{}, apperr.New("media_download_empty", "yt-dlp finished without writing an output file")
	}
	res.Files = files
	res.Extractor = extractor
	res.Title = title
	if s.Log != nil {
		s.Log.Info("media downloaded", "url", rawURL, "profile", req.Profile, "files", len(files), "cookies", res.UsedCookies, "proxy", res.UsedProxy)
	}
	return res, nil
}

func validateMediaURL(raw string) (string, error) {
	raw = strings.TrimSpace(raw)
	u, err := url.Parse(raw)
	if err != nil || (u.Scheme != "http" && u.Scheme != "https") || u.Host == "" {
		return "", apperr.New("media_bad_url", "give a valid http or https URL")
	}
	return raw, nil
}

func validateMediaFormat(raw string) (string, error) {
	f := strings.TrimSpace(raw)
	if f == "" {
		return "", nil
	}
	if strings.HasPrefix(f, "-") || strings.ContainsAny(f, "\r\n\x00") {
		return "", apperr.New("media_bad_format", "invalid format selector")
	}
	return f, nil
}

func defaultMediaOutDir() (string, error) {
	home, err := os.UserHomeDir()
	if err != nil || home == "" {
		return "", apperr.New("media_bad_outdir", "cannot resolve home directory; pass out_dir explicitly")
	}
	return filepath.Join(home, "Downloads"), nil
}

func resolveMediaOutDir(raw string) (string, error) {
	dir := strings.TrimSpace(raw)
	if dir == "" {
		var err error
		dir, err = defaultMediaOutDir()
		if err != nil {
			return "", err
		}
	} else if dir == "~" || strings.HasPrefix(dir, "~/") || strings.HasPrefix(dir, `~\`) {
		home, err := os.UserHomeDir()
		if err != nil || home == "" {
			return "", apperr.New("media_bad_outdir", "cannot expand ~; pass an absolute out_dir")
		}
		dir = filepath.Join(home, dir[1:])
	}
	abs, err := filepath.Abs(dir)
	if err != nil {
		return "", apperr.Newf("media_bad_outdir", "invalid output directory: %v", err)
	}
	if err := os.MkdirAll(abs, 0o755); err != nil {
		return "", apperr.Newf("media_bad_outdir", "create output directory: %v", err)
	}
	return abs, nil
}

func findMediaTool(name string) (string, error) {
	if p, err := exec.LookPath(name); err == nil {
		return p, nil
	}
	if runtime.GOOS == "darwin" {
		for _, dir := range []string{"/opt/homebrew/bin", "/usr/local/bin"} {
			p := filepath.Join(dir, name)
			if st, err := os.Stat(p); err == nil && !st.IsDir() {
				return p, nil
			}
		}
	}
	return "", exec.ErrNotFound
}

func (s *Service) profileSessionForMedia(ctx context.Context, profileID string) ([]cookies.Cookie, string, error) {
	if s.Launcher == nil {
		return nil, "", nil
	}
	conn, ok := s.Launcher.Conn(profileID)
	startedHere := false
	if !ok {
		if s.running()[profileID] {
			return nil, "", apperr.New("cookies_need_restart", "profile is open without DevTools; close and reopen it first")
		}
		if err := s.StartProfileHeadless(ctx, profileID, false); err != nil {
			return nil, "", err
		}
		startedHere = true
		wctx, cancel := context.WithTimeout(ctx, 20*time.Second)
		var err error
		conn, err = s.Launcher.WaitConn(wctx, profileID)
		cancel()
		if err != nil {
			_ = s.Launcher.Stop(profileID)
			return nil, "", err
		}
	}
	if startedHere {
		defer s.Launcher.Stop(profileID)
	}

	var got struct {
		Cookies []cookies.Cookie `json:"cookies"`
	}
	raw, err := conn.Call(ctx, "", "Storage.getCookies", map[string]any{})
	if err != nil {
		return nil, "", err
	}
	if err := json.Unmarshal(raw, &got); err != nil {
		return nil, "", err
	}
	for i := range got.Cookies {
		if got.Cookies[i].Expires < 0 {
			got.Cookies[i].Expires = 0
		}
	}

	ua := ""
	if vraw, verr := conn.Call(ctx, "", "Browser.getVersion", map[string]any{}); verr == nil {
		var ver struct {
			UserAgent string `json:"userAgent"`
		}
		if json.Unmarshal(vraw, &ver) == nil {
			ua = strings.ReplaceAll(strings.TrimSpace(ver.UserAgent), "HeadlessChrome/", "Chrome/")
		}
	}
	return got.Cookies, ua, nil
}

func writeTempCookiesFile(cs []cookies.Cookie) (string, error) {
	f, err := os.CreateTemp("", "anyprofile-cookies-*.txt")
	if err != nil {
		return "", err
	}
	path := f.Name()
	if err := f.Chmod(0o600); err != nil {
		f.Close()
		os.Remove(path)
		return "", err
	}
	if _, err := f.Write(cookies.ExportNetscape(cs)); err != nil {
		f.Close()
		os.Remove(path)
		return "", err
	}
	if err := f.Close(); err != nil {
		os.Remove(path)
		return "", err
	}
	return path, nil
}

func buildMediaArgs(rawURL, outDir, format string, playlist bool, cookiePath, proxyURL, userAgent, ffmpegDir string) []string {
	args := []string{
		"--no-progress",
		"--no-color",
		"--no-simulate",
		"--print", "before_dl:" + mediaMetaPrefix + "%(extractor_key)s\t%(title)s",
		"--print", "after_move:" + mediaFilePrefix + "%(filepath)s",
		"-o", filepath.Join(outDir, "%(title).120B [%(id)s].%(ext)s"),
	}
	if !playlist {
		args = append(args, "--no-playlist")
	}
	switch strings.ToLower(format) {
	case "", "best":
	case "mp4":
		args = append(args, "-f", "bv*[ext=mp4]+ba[ext=m4a]/b[ext=mp4]/bv*+ba/b", "--merge-output-format", "mp4")
	case "audio":
		args = append(args, "-f", "ba/b", "-x", "--audio-format", "mp3")
	default:
		args = append(args, "-f", format)
	}
	if cookiePath != "" {
		args = append(args, "--cookies", cookiePath)
	}
	if proxyURL != "" {
		args = append(args, "--proxy", proxyURL)
	}
	if userAgent != "" && !strings.ContainsAny(userAgent, "\r\n") {
		args = append(args, "--add-headers", "User-Agent:"+userAgent)
	}
	if ffmpegDir != "" {
		args = append(args, "--ffmpeg-location", ffmpegDir)
	}
	return append(args, "--", rawURL)
}

func runMediaCmd(ctx context.Context, bin string, args []string) (string, string, error) {
	cmd := exec.CommandContext(ctx, bin, args...)
	var outBuf, errBuf bytes.Buffer
	cmd.Stdout = &outBuf
	cmd.Stderr = &errBuf
	err := cmd.Run()
	return outBuf.String(), errBuf.String(), err
}

func parseMediaOutput(stdout string) (files []string, extractor, title string) {
	for _, line := range strings.Split(stdout, "\n") {
		line = strings.TrimSpace(line)
		if p, ok := strings.CutPrefix(line, mediaFilePrefix); ok {
			p = strings.TrimSpace(p)
			if p != "" && !slices.Contains(files, p) {
				files = append(files, p)
			}
			continue
		}
		if m, ok := strings.CutPrefix(line, mediaMetaPrefix); ok && title == "" && extractor == "" {
			ext, ttl, _ := strings.Cut(m, "\t")
			extractor = strings.TrimSpace(ext)
			title = strings.TrimSpace(ttl)
		}
	}
	return files, extractor, title
}

func summarizeMediaErr(stderr string, err error) string {
	var errLines []string
	for _, line := range strings.Split(stderr, "\n") {
		line = strings.TrimSpace(line)
		if line == "" {
			continue
		}
		if strings.HasPrefix(line, "ERROR:") {
			errLines = append(errLines, line)
		}
	}
	msg := strings.Join(errLines, "; ")
	if msg == "" {
		msg = strings.TrimSpace(stderr)
	}
	if msg == "" {
		msg = err.Error()
	}
	if len(msg) > 400 {
		msg = msg[:400] + "..."
	}
	return msg
}
