// SPDX-License-Identifier: AGPL-3.0-or-later

package service

import (
	"context"
	"errors"
	"net/http"
	"net/http/httptest"
	"os"
	"path/filepath"
	"runtime"
	"slices"
	"strings"
	"testing"

	"github.com/D0bby999/anyprofile/internal/cookies"
	"github.com/D0bby999/anyprofile/internal/netproxy"
)

func TestBuildMediaArgs(t *testing.T) {
	args := buildMediaArgs("https://www.youtube.com/watch?v=abc", "/tmp/out", "mp4", false, "/tmp/c.txt", "http://127.0.0.1:9999", "Mozilla/5.0 Chrome/130", "/opt/homebrew/bin")
	wantPairs := [][2]string{
		{"--merge-output-format", "mp4"},
		{"--cookies", "/tmp/c.txt"},
		{"--proxy", "http://127.0.0.1:9999"},
		{"--add-headers", "User-Agent:Mozilla/5.0 Chrome/130"},
		{"--ffmpeg-location", "/opt/homebrew/bin"},
		{"--", "https://www.youtube.com/watch?v=abc"},
	}
	if !slices.Contains(args, "--no-playlist") {
		t.Fatalf("missing --no-playlist: %v", args)
	}
	for _, pair := range wantPairs {
		idx := slices.Index(args, pair[0])
		if idx < 0 || idx+1 >= len(args) || args[idx+1] != pair[1] {
			t.Fatalf("missing pair %v in %v", pair, args)
		}
	}

	audioArgs := buildMediaArgs("https://youtu.be/abc", "/tmp/out", "audio", true, "", "", "", "")
	if slices.Contains(audioArgs, "--no-playlist") {
		t.Fatalf("playlist=true should omit --no-playlist: %v", audioArgs)
	}
	if !slices.Contains(audioArgs, "-x") || !slices.Contains(audioArgs, "mp3") {
		t.Fatalf("audio args missing -x mp3: %v", audioArgs)
	}
}

func TestDownloadMediaValidation(t *testing.T) {
	s, _ := newService(t)
	s.Launcher = nil
	s.RunMediaCmd = func(_ context.Context, _ string, _ []string) (string, string, error) {
		return "", "", nil
	}
	for _, bad := range []MediaDownloadRequest{
		{URL: ""},
		{URL: "file:///etc/passwd"},
		{URL: "--exec=id"},
		{URL: "https://example.com/v", Format: "--exec=id"},
	} {
		if _, err := s.DownloadMedia(context.Background(), bad); err == nil {
			t.Errorf("DownloadMedia(%+v) accepted", bad)
		}
	}
}

func TestDownloadMediaWithProxyAndParsing(t *testing.T) {
	s, _ := newService(t)
	s.Launcher = nil
	s.CheckProxy = func(_ context.Context, _ netproxy.Upstream) (netproxy.Exit, error) {
		return netproxy.Exit{IP: "1.2.3.4", Country: "US", Timezone: "America/New_York"}, nil
	}
	px, err := s.AddProxy(context.Background(), ProxyInput{
		Label: "us-1", Scheme: "http", Host: "proxy.example", Port: 8080, Username: "alice", Password: "secret-password",
	})
	if err != nil {
		t.Fatal(err)
	}
	p, err := s.CreateProfile(context.Background(), NewProfile{Name: "YT", ProxyID: px.Proxy.ID})
	if err != nil {
		t.Fatal(err)
	}

	outDir := t.TempDir()
	wantFile := filepath.Join(outDir, "Sample [abc].mp4")
	var gotArgs []string
	s.RunMediaCmd = func(_ context.Context, _ string, args []string) (string, string, error) {
		gotArgs = append([]string{}, args...)
		return mediaMetaPrefix + "Youtube\tSample Video\n" + mediaFilePrefix + wantFile + "\n", "", nil
	}

	res, err := s.DownloadMedia(context.Background(), MediaDownloadRequest{
		URL:     "https://www.youtube.com/shorts/abc",
		Profile: p.ID,
		OutDir:  outDir,
		Format:  "mp4",
	})
	if err != nil {
		t.Fatalf("DownloadMedia: %v", err)
	}
	if !res.UsedProxy || res.UsedProfile != "YT" || res.Title != "Sample Video" || res.Extractor != "Youtube" {
		t.Fatalf("res = %+v", res)
	}
	if !slices.Equal(res.Files, []string{wantFile}) {
		t.Fatalf("files = %v, want [%s]", res.Files, wantFile)
	}
	joined := strings.Join(gotArgs, " ")
	if strings.Contains(joined, "secret-password") || strings.Contains(joined, "alice") {
		t.Fatalf("proxy credentials leaked into yt-dlp args: %s", joined)
	}
	if !strings.Contains(joined, "--proxy http://127.0.0.1:") {
		t.Fatalf("expected local relay proxy arg, got: %s", joined)
	}
}

func TestDownloadMediaErrorSummary(t *testing.T) {
	s, _ := newService(t)
	s.Launcher = nil
	s.RunMediaCmd = func(_ context.Context, _ string, _ []string) (string, string, error) {
		return "", "WARNING: something\nERROR: [youtube] Sign in to confirm you're not a bot\n", errors.New("exit status 1")
	}
	_, err := s.DownloadMedia(context.Background(), MediaDownloadRequest{
		URL:    "https://www.youtube.com/watch?v=abc",
		OutDir: t.TempDir(),
	})
	if err == nil || !strings.Contains(err.Error(), "Sign in to confirm") {
		t.Fatalf("err = %v", err)
	}
}

func TestWriteTempCookiesFile(t *testing.T) {
	path, err := writeTempCookiesFile([]cookies.Cookie{
		{Name: "SID", Value: "v1", Domain: ".youtube.com", Path: "/", Secure: true, HTTPOnly: true},
	})
	if err != nil {
		t.Fatal(err)
	}
	defer os.Remove(path)
	st, err := os.Stat(path)
	if err != nil {
		t.Fatal(err)
	}
	if runtime.GOOS != "windows" && st.Mode().Perm() != 0o600 {
		t.Fatalf("perm = %o, want 600", st.Mode().Perm())
	}
	b, err := os.ReadFile(path)
	if err != nil || !strings.Contains(string(b), "#HttpOnly_.youtube.com\tTRUE\t/\tTRUE\t0\tSID\tv1\n") {
		t.Fatalf("content = %q err=%v", string(b), err)
	}
}

func TestInstallMediaTool(t *testing.T) {
	srv := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		w.Write([]byte("#!/bin/sh\necho ok\n"))
	}))
	defer srv.Close()

	s, _ := newService(t)
	s.MediaToolURL = srv.URL + "/yt-dlp"
	st, err := s.InstallMediaTool(context.Background())
	if err != nil {
		t.Fatalf("InstallMediaTool: %v", err)
	}
	if !st.Installed {
		t.Fatalf("expected installed=true, got %+v", st)
	}
	dest := s.managedYTDLPPath()
	fi, err := os.Stat(dest)
	if err != nil || fi.Size() == 0 {
		t.Fatalf("managed binary missing: %v", err)
	}
	if runtime.GOOS != "windows" && fi.Mode().Perm()&0o111 == 0 {
		t.Fatalf("managed binary not executable: %o", fi.Mode().Perm())
	}
}
