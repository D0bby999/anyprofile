// SPDX-License-Identifier: AGPL-3.0-or-later

package control

import (
	"context"
	"net/http"
	"net/http/httptest"
	"strings"
	"testing"
)

func TestPortalHidesPasswordDescription(t *testing.T) {
	out, _, err := PortalOutline([]byte(`{"class":"android.widget.EditText","text":"private","desc":"private description","password":true,"enabled":true,"x2":80,"y2":50}`))
	if err != nil || !strings.Contains(out, "password") || strings.Contains(out, "private") {
		t.Fatalf("password outline: %q, %v", out, err)
	}
}

func TestPortalOutlineAndFastSnapshot(t *testing.T) {
	srv := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		switch r.URL.Path {
		case "/health":
			w.Write([]byte(`{"ok":true,"service":true}`))
		case "/tree":
			w.Write([]byte(`{
				"class":"android.widget.FrameLayout","x1":0,"y1":0,"x2":1080,"y2":1920,"enabled":true,
				"children":[
					{"class":"android.widget.Button","text":"Claim Reward","id":"com.game:id/btn_claim","x1":100,"y1":500,"x2":400,"y2":600,"enabled":true,"clickable":true},
					{"class":"android.widget.EditText","text":"","desc":"Search","id":"com.game:id/search","x1":50,"y1":100,"x2":900,"y2":180,"enabled":true,"editable":true,"focused":true}
				]
			}`))
		default:
			w.WriteHeader(http.StatusNotFound)
		}
	}))
	defer srv.Close()

	d := &Device{portalURL: srv.URL}
	outline, refs, err := d.portalSnapshot(context.Background())
	if err != nil {
		t.Fatalf("portalSnapshot: %v", err)
	}
	if len(refs) != 2 {
		t.Fatalf("expected 2 refs, got %d (%+v)", len(refs), refs)
	}
	if !strings.Contains(outline, `"Claim Reward" #btn_claim [ref=m1]`) {
		t.Fatalf("unexpected outline:\n%s", outline)
	}
	if !strings.Contains(outline, `(Search) #search [ref=m2] focused editable`) {
		t.Fatalf("missing edit field in outline:\n%s", outline)
	}
	if refs["m1"] != (Rect{100, 500, 400, 600}) {
		t.Fatalf("wrong bounds for m1: %+v", refs["m1"])
	}
}
