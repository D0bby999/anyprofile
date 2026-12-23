// SPDX-License-Identifier: AGPL-3.0-or-later

package api

import (
	"context"
	"fmt"
	"strings"

	"github.com/modelcontextprotocol/go-sdk/mcp"
)

const mediaInstructions = "\nMedia: download_media downloads video or audio from YouTube and other yt-dlp-supported sites, optionally using a profile's cookies, proxy, and user-agent."

type MediaDownloadIn struct {
	URL      string `json:"url" jsonschema:"http/https media URL (YouTube, TikTok, Instagram, X, Vimeo, or any yt-dlp site)"`
	Profile  string `json:"profile,omitempty" jsonschema:"optional profile id, name, or #serial to supply logged-in cookies, proxy, and user-agent"`
	OutDir   string `json:"out_dir,omitempty" jsonschema:"output directory (default ~/Downloads)"`
	Format   string `json:"format,omitempty" jsonschema:"best (default), mp4, audio, or a raw yt-dlp -f selector"`
	Playlist bool   `json:"playlist,omitempty" jsonschema:"allow downloading playlists (default false: single video only)"`
}

func (m MediaDownloadIn) who() string { return m.Profile }

type MediaDownloadOut struct {
	Files       []string
	OutDir      string
	Title       string
	Extractor   string
	UsedProfile string
	UsedCookies bool
	UsedProxy   bool
}

type MediaBackend interface {
	DownloadMedia(ctx context.Context, in MediaDownloadIn) (MediaDownloadOut, error)
}

func (s *Server) addMediaTools(srv *mcp.Server, allowedOrigins []string) {
	add(s, srv, "download_media", "Download video or audio from YouTube and other yt-dlp-supported sites to disk, optionally using a profile's cookies, proxy, and user-agent.", false,
		func(ctx context.Context, in MediaDownloadIn) (*mcp.CallToolResult, error) {
			if err := checkOriginAllowed(allowedOrigins, in.URL); err != nil {
				return nil, err
			}
			if ref := strings.TrimSpace(in.Profile); ref != "" {
				p, err := s.profile(ref)
				if err != nil {
					return nil, err
				}
				in.Profile = p.ID
			}
			out, err := s.Media.DownloadMedia(ctx, in)
			if err != nil {
				return nil, err
			}
			var sb strings.Builder
			if out.Title != "" {
				if out.Extractor != "" {
					fmt.Fprintf(&sb, "Downloaded (%s): %s\n", out.Extractor, out.Title)
				} else {
					fmt.Fprintf(&sb, "Downloaded: %s\n", out.Title)
				}
			}
			if out.UsedProfile != "" {
				fmt.Fprintf(&sb, "Profile: %s (cookies=%t, proxy=%t)\n", out.UsedProfile, out.UsedCookies, out.UsedProxy)
			}
			for _, f := range out.Files {
				fmt.Fprintf(&sb, "Saved: %s\n", f)
			}
			return text(strings.TrimRight(sb.String(), "\n")), nil
		})
}
