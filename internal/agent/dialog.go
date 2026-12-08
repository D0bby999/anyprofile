// SPDX-License-Identifier: AGPL-3.0-or-later

package agent

import (
	"context"
	"encoding/json"
	"fmt"
	"time"
)

const leaveAgain = 2 * time.Minute

func (b *Browser) answerDialog(t *tab, session string, raw json.RawMessage) {
	var d struct {
		Type    string `json:"type"`
		Message string `json:"message"`
	}
	json.Unmarshal(raw, &d)
	accept, note := true, ""
	b.mu.Lock()
	switch d.Type {
	case "alert":
		note = fmt.Sprintf("the page showed an alert %q; closed with OK", d.Message)
	case "confirm":
		note = fmt.Sprintf("the page asked to confirm %q; answered OK", d.Message)
	case "prompt":
		accept = false
		note = fmt.Sprintf("the page asked for text %q; cancelled, type into the page instead", d.Message)
	case "beforeunload":
		if time.Since(t.leaveWarned) < leaveAgain {
			note = "the page warned about unsaved changes; left, as asked again"
			t.leaveWarned = time.Time{}
		} else {
			accept = false
			t.leaveWarned, t.stayed = time.Now(), true
			note = "the page warned that unsaved changes would be lost; stayed. Save first, or ask again within 2 minutes to leave anyway"
		}
	default:
		note = fmt.Sprintf("the page showed a %s dialog %q; answered OK", d.Type, d.Message)
	}
	if t.dialog != "" {
		t.dialog += "; "
	}
	t.dialog += note
	b.mu.Unlock()
	ctx, cancel := context.WithTimeout(context.Background(), 5*time.Second)
	defer cancel()
	b.conn.Call(ctx, session, "Page.handleJavaScriptDialog", map[string]any{"accept": accept})
}
