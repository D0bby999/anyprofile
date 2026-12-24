// SPDX-License-Identifier: AGPL-3.0-or-later

// SPDX-License-Identifier: AGPL-3.0-or-later

package realtime

import (
	"context"
	"errors"
)

// ErrOCRUnavailable is returned on platforms where native OCR is not supported.
var ErrOCRUnavailable = errors.New("ocr unavailable on this platform")

// ZoneID identifies a logical UI region on the Android viewport.
type ZoneID = string

const (
	ZoneTopBar      ZoneID = "top_bar"
	ZoneLeftStrip   ZoneID = "left_strip"
	ZoneRightStrip  ZoneID = "right_strip"
	ZoneBottomDock  ZoneID = "bottom_dock"
	ZoneCenterModal ZoneID = "center_modal"
	ZoneFullHUD     ZoneID = "full_hud"
)

// AllZones lists the standard HUD perception zones in deterministic order.
var AllZones = []ZoneID{
	ZoneTopBar,
	ZoneLeftStrip,
	ZoneRightStrip,
	ZoneBottomDock,
	ZoneCenterModal,
	ZoneFullHUD,
}

// FrameSample holds a downscaled grayscale frame and optional RGBA buffer from the SHM ring.
type FrameSample struct {
	Seq    uint64
	PtsNS  int64
	Width  int
	Height int
	SrcW   int
	SrcH   int
	YPlane []byte
	RGBA   []byte
}

// FrameEvent summarizes perception deltas for a single processed frame.
type FrameEvent struct {
	DeviceID     string
	Seq          uint64
	PtsNS        int64
	StateEpoch   uint64
	ChangedZones []string
	ZoneHashes   map[string]uint64
	RedBadges    map[string]float32
	PopupAlert   bool
	CaptureMS    float64
	PerceptMS    float64
}

// Rect defines a pixel rectangle in frame coordinates.
type Rect struct {
	X int `json:"x" jsonschema:"left x"`
	Y int `json:"y" jsonschema:"top y"`
	W int `json:"w" jsonschema:"width"`
	H int `json:"h" jsonschema:"height"`
}

// ChunkStep describes a single atomic gesture or wait inside an action chunk.
type ChunkStep struct {
	Action       string  `json:"action" jsonschema:"tap, swipe, or wait"`
	X            int     `json:"x,omitempty" jsonschema:"tap or swipe start x"`
	Y            int     `json:"y,omitempty" jsonschema:"tap or swipe start y"`
	X2           int     `json:"x2,omitempty" jsonschema:"swipe end x"`
	Y2           int     `json:"y2,omitempty" jsonschema:"swipe end y"`
	BoxW         int     `json:"box_w,omitempty" jsonschema:"target bounding box width for human jitter"`
	BoxH         int     `json:"box_h,omitempty" jsonschema:"target bounding box height for human jitter"`
	DurationMS   int     `json:"duration_ms,omitempty" jsonschema:"swipe duration in milliseconds"`
	DelayMS      int     `json:"delay_ms,omitempty" jsonschema:"wait delay in milliseconds"`
	PrecondZone  string  `json:"precond_zone,omitempty" jsonschema:"optional HUD zone name for precondition check"`
	PrecondHash  uint64  `json:"precond_hash,omitempty" jsonschema:"optional expected 64-bit dHash for precond_zone"`
	MaxHamming   int     `json:"max_hamming,omitempty" jsonschema:"max Hamming distance allowed for precondition"`
	TemplateName string  `json:"template_name,omitempty" jsonschema:"optional template anchor name"`
	MinScore     float64 `json:"min_score,omitempty" jsonschema:"minimum template match score"`
}

// ChunkResult reports the outcome of executing an action chunk.
type ChunkResult struct {
	Completed   int
	Aborted     bool
	AbortReason string
	StateEpoch  uint64
	ElapsedMS   float64
}

// TouchDriver abstracts low-level touch injection on the guest VM.
type TouchDriver interface {
	RawTouch(ctx context.Context, pointers string) error
	CancelTouch(ctx context.Context) error
	ScreenSize() (int, int)
}
