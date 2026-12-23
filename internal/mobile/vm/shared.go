// SPDX-License-Identifier: AGPL-3.0-or-later

//go:build darwin || windows

package vm

import (
	"context"
	"crypto/sha256"
	"errors"
	"fmt"
	"io"
	"net"
	"net/url"
	"os"
	"path"
	"runtime"
	"strings"

	"github.com/D0bby999/anyprofile/internal/mobile/adb"
	"github.com/D0bby999/anyprofile/internal/mobile/vm/vnet"
	"github.com/D0bby999/anyprofile/internal/netproxy"
)

const (
	mindTheGappsName = "MindTheGapps-16.0.0-arm64-20261023_034858.zip"
	mindTheGappsURL  = "https://github.com/MindTheGapps/16.0.0-arm64/releases/download/MindTheGapps-16.0.0-arm64-20261023_034858/" + mindTheGappsName
	mindTheGappsSHA  = "6929593937cd85541228e4e5db9cbb5455338bf33c75eabf610de632ac155810"
)

type WindowState = windowState
type WindowRect = windowRect

func MACFor(id string) string {
	h := sha256.Sum256([]byte("anyprofile-mobile-mac:" + id))
	return fmt.Sprintf("52:54:00:%02x:%02x:%02x", h[0], h[1], h[2])
}

func directDial(ctx context.Context, addr string) (net.Conn, error) {
	return (&net.Dialer{}).DialContext(ctx, "tcp", addr)
}

func offline(context.Context, string) (net.Conn, error) {
	return nil, errors.New("no network while the device is set up")
}

func DialerFor(up *netproxy.Upstream) vnet.Dialer {
	if up == nil {
		return directDial
	}
	u := *up
	return func(ctx context.Context, addr string) (net.Conn, error) { return u.DialTunnel(ctx, addr) }
}

func OfflineDialer() vnet.Dialer { return offline }

func CopyFile(src, dst string) error {
	in, err := os.Open(src)
	if err != nil {
		return err
	}
	defer in.Close()
	out, err := os.OpenFile(dst, os.O_CREATE|os.O_EXCL|os.O_WRONLY, 0o600)
	if err != nil {
		return err
	}
	if _, err := io.Copy(out, in); err != nil {
		out.Close()
		return err
	}
	return out.Close()
}

func CloneOrCopy(src, dst string) error {
	return cloneOrCopy(src, dst)
}

func ScreenWorkArea() (WindowRect, bool)      { return screenWorkArea() }
func DefaultWindow(n, sw, sh int) WindowState { return defaultWindow(n, sw, sh) }
func ArrangeLayout(a WindowRect, layout string, count, sw, sh int) []WindowState {
	return arrangeLayout(a, layout, count, sw, sh)
}
func ApplyLocale(ctx context.Context, a adb.Client, tz, locale string) error {
	return applyLocale(ctx, a, tz, locale)
}

func ValidPropValue(v string) bool { return validPropValue(v) }

func defaultMindTheGappsForArch(goarch string) (name, rawURL, sha string, err error) {
	switch goarch {
	case "arm64":
		return mindTheGappsName, mindTheGappsURL, mindTheGappsSHA, nil
	default:
		return "", "", "", fmt.Errorf("no default Android 17 MindTheGapps package is available for %s; set ANYPROFILE_MOBILE_GAPPS_URL and ANYPROFILE_MOBILE_GAPPS_SHA256 or use Aurora Store", goarch)
	}
}

func FetchMindTheGapps(ctx context.Context, cacheDir string) (string, error) {
	if rawURL := strings.TrimSpace(os.Getenv("ANYPROFILE_MOBILE_GAPPS_URL")); rawURL != "" {
		u, err := url.Parse(rawURL)
		if err != nil || (u.Scheme != "https" && u.Scheme != "http") || u.Host == "" {
			return "", errors.New("ANYPROFILE_MOBILE_GAPPS_URL must be an http(s) URL")
		}
		sha := strings.ToLower(strings.TrimSpace(os.Getenv("ANYPROFILE_MOBILE_GAPPS_SHA256")))
		if len(sha) != 64 {
			return "", errors.New("ANYPROFILE_MOBILE_GAPPS_SHA256 must be a 64-char hex SHA-256")
		}
		name := path.Base(u.Path)
		if name == "" || name == "." || name == "/" {
			name = "mindthegapps-custom.zip"
		}
		return adb.FetchAPK(ctx, cacheDir, name, rawURL, sha)
	}
	name, rawURL, sha, err := defaultMindTheGappsForArch(runtime.GOARCH)
	if err != nil {
		return "", err
	}
	return adb.FetchAPK(ctx, cacheDir, name, rawURL, sha)
}
