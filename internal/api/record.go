// SPDX-License-Identifier: AGPL-3.0-or-later

package api

import (
	"context"
	"encoding/json"
)

var mcpAction = map[string]string{
	"navigate": "navigate", "click": "click", "click_text": "click_text", "type": "type", "press_key": "press",
	"scroll": "scroll", "select_option": "select", "upload_file": "upload",
	"hover": "hover", "double_click": "double_click", "right_click": "right_click", "drag": "drag",
	"device_tap": "tap", "device_tap_text": "tap_text", "device_type": "type",
	"device_press_key": "key", "device_swipe": "swipe", "device_long_press": "long_press",
	"device_drag": "drag", "device_launch_app": "launch", "device_open_url": "open_url",
	"device_pull_file": "pull",
	"apk_tap": "tap", "apk_tap_text": "tap_text", "apk_type": "type",
	"apk_press_key": "key", "apk_swipe": "swipe", "apk_long_press": "long_press",
	"apk_drag": "drag", "apk_open_url": "open_url", "apk_pull_file": "pull",
}

func (in mcpRecordIn) who() string {
	return in.Profile
}

func (s *Server) recordMCP(ctx context.Context, tool string, in any) {
	action, ok := mcpAction[tool]
	if !ok {
		return
	}
	sid := mcpSession(ctx)
	if sid == "" {
		return
	}
	b, err := json.Marshal(in)
	if err != nil {
		return
	}
	var step actRequest
	if json.Unmarshal(b, &step) != nil {
		return
	}
	step.Action = action
	step.Session = ""
	(&s.leases).appendForOwner("mcp:"+sid, step)
}

type mcpRecordIn struct {
	Profile string `json:"profile,omitempty" jsonschema:"profile to record"`
	Device  string `json:"device,omitempty" jsonschema:"device to record instead of a profile"`
	APK     string `json:"apk,omitempty" jsonschema:"standalone APK to record"`
	Account string `json:"account,omitempty" jsonschema:"isolated APK multi-account to record"`
}

type recordStopIn struct {
	SaveAs string `json:"save_as,omitempty" jsonschema:"optional flow name to cache for 0-token replay"`
}

func (recordStopIn) who() string { return "" }
