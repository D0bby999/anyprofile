// SPDX-License-Identifier: AGPL-3.0-or-later

package control

import (
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"net/http"
	"os"
	"path/filepath"
	"strconv"
	"strings"
	"time"

	"github.com/D0bby999/anyprofile/internal/apperr"
)

const (
	portalPkg     = "com.anyprofile.portal"
	portalService = "com.anyprofile.portal/.PortalAccessibilityService"
	portalDevPort = 18765
)

type portalNode struct {
	Class      string       `json:"class"`
	Text       string       `json:"text"`
	Desc       string       `json:"desc"`
	ID         string       `json:"id"`
	X1         int          `json:"x1"`
	Y1         int          `json:"y1"`
	X2         int          `json:"x2"`
	Y2         int          `json:"y2"`
	Enabled    bool         `json:"enabled"`
	Clickable  bool         `json:"clickable"`
	LongClick  bool         `json:"longClick"`
	Scrollable bool         `json:"scrollable"`
	Checkable  bool         `json:"checkable"`
	Checked    bool         `json:"checked"`
	Selected   bool         `json:"selected"`
	Focused    bool         `json:"focused"`
	Editable   bool         `json:"editable"`
	Password   bool         `json:"password"`
	Children   []portalNode `json:"children"`
}

// PortalOutline converts a JSON tree returned by PortalAccessibilityService
// into the same indented [ref=mN] outline & Rect map as Outline(xml).
func PortalOutline(raw []byte) (string, map[string]Rect, error) {
	var root portalNode
	if err := json.Unmarshal(raw, &root); err != nil {
		return "", nil, fmt.Errorf("parse portal tree: %w", err)
	}
	refs := map[string]Rect{}
	var b strings.Builder
	var walk func(n portalNode, depth int)
	walk = func(n portalNode, depth int) {
		r := Rect{X1: n.X1, Y1: n.Y1, X2: n.X2, Y2: n.Y2}
		isEdit := n.Editable || strings.HasSuffix(n.Class, "EditText") || strings.HasSuffix(n.Class, "AutoCompleteTextView")
		act := n.Enabled && (n.Clickable || n.LongClick || n.Scrollable || isEdit || n.Checkable)
		id := n.ID
		if i := strings.LastIndex(id, ":id/"); i >= 0 {
			id = id[i+4:]
		}
		says := n.Text != "" || n.Desc != ""
		shown := !r.Empty() && (says || act)
		if shown {
			b.WriteString(strings.Repeat("  ", depth))
			b.WriteString("- " + shortClass(n.Class))
			if n.Text != "" && !n.Password {
				fmt.Fprintf(&b, " %q", clip(n.Text, 200))
			}
			if n.Desc != "" && n.Desc != n.Text {
				fmt.Fprintf(&b, " (%s)", clip(n.Desc, 200))
			}
			if id != "" {
				b.WriteString(" #" + id)
			}
			if act {
				ref := "m" + strconv.Itoa(len(refs)+1)
				refs[ref] = r
				b.WriteString(" [ref=" + ref + "]")
			}
			for _, f := range []struct {
				on   bool
				word string
			}{{n.Checkable && n.Checked, "checked"}, {n.Selected, "selected"}, {n.Focused, "focused"},
				{n.Scrollable, "scrollable"}, {isEdit, "editable"}, {n.Password, "password"}} {
				if f.on {
					b.WriteString(" " + f.word)
				}
			}
			b.WriteByte('\n')
			depth++
		}
		for _, c := range n.Children {
			walk(c, depth)
		}
	}
	walk(root, 0)
	return b.String(), refs, nil
}

// EnablePortal installs (if needed) and enables the opt-in AnyProfile Portal
// AccessibilityService on this device, forwarding loopback TCP 18765 over ADB
// for ~30-80 ms in-memory snapshots.
func (d *Device) EnablePortal(ctx context.Context, apkPath string) error {
	if out, _ := d.shell(ctx, "pm path "+portalPkg); !strings.HasPrefix(out, "package:") {
		if apkPath == "" {
			// Check standard build/runtime locations.
			for _, cand := range []string{
				filepath.Join(d.Runtime, "anyprofile-portal.apk"),
				filepath.Join("build", "anyprofile-portal.apk"),
			} {
				if st, err := os.Stat(cand); err == nil && !st.IsDir() {
					apkPath = cand
					break
				}
			}
		}
		if apkPath == "" {
			return apperr.New("portal_apk_missing", "anyprofile-portal.apk not built yet; run tools/anyprofile-portal/build.sh with Android SDK")
		}
		if err := d.Install(ctx, apkPath); err != nil {
			return err
		}
	}
	// Enable the AccessibilityService cleanly alongside any existing services.
	cur, _ := d.shell(ctx, "settings get secure enabled_accessibility_services")
	cur = strings.TrimSpace(cur)
	if cur == "null" {
		cur = ""
	}
	if !strings.Contains(cur, portalService) {
		next := portalService
		if cur != "" {
			next = cur + ":" + portalService
		}
		_, _ = d.shell(ctx, "settings put secure enabled_accessibility_services '"+next+"'; settings put secure accessibility_enabled 1")
	}
	out, err := d.ADB.Run(ctx, "forward", "tcp:0", fmt.Sprintf("tcp:%d", portalDevPort))
	if err != nil {
		return fmt.Errorf("adb forward portal: %w", err)
	}
	port, err := strconv.Atoi(strings.TrimSpace(out))
	if err != nil || port <= 0 {
		return fmt.Errorf("unexpected adb forward port: %q", out)
	}
	d.mu.Lock()
	d.portalURL = fmt.Sprintf("http://127.0.0.1:%d", port)
	d.mu.Unlock()
	return nil
}

// DisablePortal turns off the AccessibilityService on this device and stops
// routing snapshots through the Portal.
func (d *Device) DisablePortal(ctx context.Context) error {
	d.mu.Lock()
	d.portalURL = ""
	d.mu.Unlock()
	cur, _ := d.shell(ctx, "settings get secure enabled_accessibility_services")
	var kept []string
	for _, s := range strings.Split(strings.TrimSpace(cur), ":") {
		s = strings.TrimSpace(s)
		if s != "" && s != "null" && s != portalService {
			kept = append(kept, s)
		}
	}
	if len(kept) == 0 {
		_, _ = d.shell(ctx, "settings delete secure enabled_accessibility_services; settings put secure accessibility_enabled 0")
	} else {
		_, _ = d.shell(ctx, "settings put secure enabled_accessibility_services '"+strings.Join(kept, ":")+"'")
	}
	return nil
}

// PortalURL reports the active Portal base URL (empty when Portal is disabled).
func (d *Device) PortalURL() string {
	d.mu.Lock()
	defer d.mu.Unlock()
	return d.portalURL
}

func (d *Device) portalSnapshot(ctx context.Context) (string, map[string]Rect, error) {
	base := d.PortalURL()
	if base == "" {
		return "", nil, errors.New("portal disabled")
	}
	pctx, cancel := context.WithTimeout(ctx, 1500*time.Millisecond)
	defer cancel()
	req, err := http.NewRequestWithContext(pctx, "GET", base+"/tree", nil)
	if err != nil {
		return "", nil, err
	}
	resp, err := http.DefaultClient.Do(req)
	if err != nil {
		return "", nil, err
	}
	defer resp.Body.Close()
	if resp.StatusCode != http.StatusOK {
		return "", nil, fmt.Errorf("portal HTTP %d", resp.StatusCode)
	}
	var buf strings.Builder
	var raw []byte
	dec := make([]byte, 0, 16384)
	tmp := make([]byte, 4096)
	for {
		n, rerr := resp.Body.Read(tmp)
		if n > 0 {
			dec = append(dec, tmp[:n]...)
			if len(dec) > 4<<20 {
				return "", nil, errors.New("portal tree too large")
			}
		}
		if rerr != nil {
			break
		}
	}
	_ = buf
	raw = dec
	return PortalOutline(raw)
}
