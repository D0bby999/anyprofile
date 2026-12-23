// SPDX-License-Identifier: AGPL-3.0-or-later

package api

import (
	"context"
	"net/http"
	"strings"
	"testing"

	"github.com/modelcontextprotocol/go-sdk/mcp"
)

type fakeMedia struct {
	got MediaDownloadIn
	out MediaDownloadOut
	err error
}

func (f *fakeMedia) DownloadMedia(_ context.Context, in MediaDownloadIn) (MediaDownloadOut, error) {
	f.got = in
	return f.out, f.err
}

func TestMCPDownloadMedia(t *testing.T) {
	_, s, srv := mcpSetup(t)
	fm := &fakeMedia{
		out: MediaDownloadOut{
			Files:       []string{"/tmp/demo [abc].mp4"},
			OutDir:      "/tmp",
			Title:       "Demo Short",
			Extractor:   "Youtube",
			UsedProfile: "Kênh",
			UsedCookies: true,
			UsedProxy:   true,
		},
	}
	s.Media = fm

	cs, err := connect(t, srv, rewrite{token: token})
	if err != nil {
		t.Fatal(err)
	}
	defer cs.Close()

	out, isErr := call(t, cs, "download_media", map[string]any{
		"url":     "https://www.youtube.com/shorts/abc",
		"profile": "Kênh",
		"out_dir": "/tmp",
		"format":  "mp4",
	})
	if isErr {
		t.Fatalf("download_media error: %s", out)
	}
	if fm.got.Profile != "p1" || fm.got.Format != "mp4" || fm.got.OutDir != "/tmp" {
		t.Fatalf("got = %+v", fm.got)
	}
	if !strings.Contains(out, "Saved: /tmp/demo [abc].mp4") || !strings.Contains(out, "cookies=true, proxy=true") {
		t.Fatalf("out = %q", out)
	}
}

func TestMCPDownloadMediaOriginBlocked(t *testing.T) {
	_, s, srv := mcpSetup(t)
	s.Media = &fakeMedia{}

	c := mcp.NewClient(&mcp.Implementation{Name: "test", Version: "1"}, nil)
	cs, err := c.Connect(context.Background(), &mcp.StreamableClientTransport{
		Endpoint: srv.URL + "/mcp?origins=youtube.com", HTTPClient: &http.Client{Transport: rewrite{token: token}}, DisableStandaloneSSE: true,
	}, nil)
	if err != nil {
		t.Fatal(err)
	}
	defer cs.Close()

	out, isErr := call(t, cs, "download_media", map[string]any{
		"url": "https://evil.example/video.mp4",
	})
	if !isErr || !strings.Contains(out, "origin_blocked") {
		t.Fatalf("expected origin_blocked, got isErr=%v out=%q", isErr, out)
	}
}
