// SPDX-License-Identifier: AGPL-3.0-or-later

package control

import (
	"bytes"
	"context"
	"fmt"
	"image"
	"image/jpeg"
	"image/png"
	"math/bits"
	"math/rand/v2"
	"sort"
	"strconv"
	"strings"
	"time"

	"github.com/D0bby999/anyprofile/internal/apperr"
	"github.com/D0bby999/anyprofile/internal/imgmark"
	"github.com/D0bby999/anyprofile/internal/mobile"
)

type ImageRegion struct {
	X int `json:"x" jsonschema:"left x in screen pixels"`
	Y int `json:"y" jsonschema:"top y in screen pixels"`
	W int `json:"w" jsonschema:"width in screen pixels"`
	H int `json:"h" jsonschema:"height in screen pixels"`
}

type ScreenshotOpts struct {
	Annotate  bool
	Region    *ImageRegion
	IfChanged bool
	SinceHash string
	Quality   int
}

type ScreenshotMeta struct {
	JPEG    []byte
	Width   int
	Height  int
	Crop    *ImageRegion
	Hash    string
	Changed bool
}

func (d *Device) captureFrame(ctx context.Context) (image.Image, []byte, int, int, error) {
	if d.FastScreenshot != nil {
		if fastJPG, fw, fh, ferr := d.FastScreenshot(ctx); ferr == nil && len(fastJPG) > 0 && fw > 0 && fh > 0 {
			img, derr := jpeg.Decode(bytes.NewReader(fastJPG))
			if derr == nil {
				return img, fastJPG, fw, fh, nil
			}
		}
	}
	sctx, cancel := context.WithTimeout(ctx, cmdTimout)
	defer cancel()
	raw, err := d.ADB.Output(sctx, "exec-out", "screencap", "-p")
	if err != nil {
		return nil, nil, 0, 0, err
	}
	img, err := png.Decode(bytes.NewReader(raw))
	if err != nil {
		return nil, nil, 0, 0, fmt.Errorf("screenshot: %w", err)
	}
	b := img.Bounds()
	return img, nil, b.Dx(), b.Dy(), nil
}

func cropImage(img image.Image, r *ImageRegion) (image.Image, *ImageRegion, error) {
	b := img.Bounds()
	w, h := b.Dx(), b.Dy()
	if r == nil {
		return img, nil, nil
	}
	x0 := max(0, r.X)
	y0 := max(0, r.Y)
	x1 := min(w, r.X+r.W)
	y1 := min(h, r.Y+r.H)
	if x1 <= x0 || y1 <= y0 {
		return nil, nil, apperr.New("mobile_region", "region is empty or outside screen bounds")
	}
	clamped := &ImageRegion{X: x0, Y: y0, W: x1 - x0, H: y1 - y0}
	rect := image.Rect(b.Min.X+x0, b.Min.Y+y0, b.Min.X+x1, b.Min.Y+y1)
	if sub, ok := img.(interface {
		SubImage(image.Rectangle) image.Image
	}); ok {
		return sub.SubImage(rect), clamped, nil
	}
	dst := image.NewRGBA(image.Rect(0, 0, clamped.W, clamped.H))
	for y := 0; y < clamped.H; y++ {
		for x := 0; x < clamped.W; x++ {
			dst.Set(x, y, img.At(rect.Min.X+x, rect.Min.Y+y))
		}
	}
	return dst, clamped, nil
}

func lumaAt(img image.Image, x, y int) uint8 {
	r, g, b, _ := img.At(x, y).RGBA()
	return uint8((19595*r + 38470*g + 7471*b + 1<<15) >> 24)
}

func dHash64(img image.Image) uint64 {
	b := img.Bounds()
	w, h := b.Dx(), b.Dy()
	if w <= 0 || h <= 0 {
		return 0
	}
	var grid [8][9]uint8
	for row := 0; row < 8; row++ {
		sy := b.Min.Y + (row*2+1)*h/16
		if sy >= b.Max.Y {
			sy = b.Max.Y - 1
		}
		for col := 0; col < 9; col++ {
			sx := b.Min.X + (col*2+1)*w/18
			if sx >= b.Max.X {
				sx = b.Max.X - 1
			}
			grid[row][col] = lumaAt(img, sx, sy)
		}
	}
	var hash uint64
	var bit uint
	for row := 0; row < 8; row++ {
		for col := 0; col < 8; col++ {
			if grid[row][col] > grid[row][col+1] {
				hash |= 1 << bit
			}
			bit++
		}
	}
	return hash
}

func downsample64(img image.Image) [64 * 64]uint8 {
	var out [64 * 64]uint8
	b := img.Bounds()
	w, h := b.Dx(), b.Dy()
	if w <= 0 || h <= 0 {
		return out
	}
	for y := 0; y < 64; y++ {
		sy := b.Min.Y + y*h/64
		for x := 0; x < 64; x++ {
			sx := b.Min.X + x*w/64
			out[y*64+x] = lumaAt(img, sx, sy)
		}
	}
	return out
}

func frameMAE(a, b [64 * 64]uint8) float64 {
	var sum int
	for i := range a {
		d := int(a[i]) - int(b[i])
		if d < 0 {
			d = -d
		}
		sum += d
	}
	return float64(sum) / float64(len(a)*255)
}

func regionKey(r *ImageRegion) string {
	if r == nil {
		return "full"
	}
	return fmt.Sprintf("%d,%d,%d,%d", r.X, r.Y, r.W, r.H)
}

func (d *Device) ScreenshotEx(ctx context.Context, opts ScreenshotOpts) (ScreenshotMeta, error) {
	d.wake(ctx)
	img, rawJPG, w, h, err := d.captureFrame(ctx)
	if err != nil {
		return ScreenshotMeta{}, err
	}
	target, clamped, err := cropImage(img, opts.Region)
	if err != nil {
		return ScreenshotMeta{}, err
	}
	hVal := dHash64(target)
	hHex := fmt.Sprintf("%016x", hVal)
	key := regionKey(clamped)

	var prevHash uint64
	var hasPrev bool
	if opts.SinceHash != "" {
		if parsed, perr := strconv.ParseUint(strings.TrimSpace(opts.SinceHash), 16, 64); perr == nil {
			prevHash, hasPrev = parsed, true
		}
	} else {
		d.hashMu.Lock()
		prevHash, hasPrev = d.lastHashes[key]
		d.hashMu.Unlock()
	}

	changed := !hasPrev || bits.OnesCount64(hVal^prevHash) > 2
	d.hashMu.Lock()
	if d.lastHashes == nil {
		d.lastHashes = map[string]uint64{}
	}
	d.lastHashes[key] = hVal
	d.hashMu.Unlock()

	if (opts.IfChanged || opts.SinceHash != "") && !changed {
		return ScreenshotMeta{Width: w, Height: h, Crop: clamped, Hash: hHex, Changed: false}, nil
	}

	quality := opts.Quality
	if quality <= 0 || quality > 100 {
		quality = 75
	}
	var jpg []byte
	if clamped == nil && len(rawJPG) > 0 && quality == 75 {
		jpg = rawJPG
	} else {
		var buf bytes.Buffer
		if err := jpeg.Encode(&buf, target, &jpeg.Options{Quality: quality}); err != nil {
			return ScreenshotMeta{}, err
		}
		jpg = buf.Bytes()
	}

	if opts.Annotate {
		d.mu.Lock()
		nRefs := len(d.refs)
		d.mu.Unlock()
		if nRefs == 0 {
			_, _ = d.Snapshot(ctx)
		}
		ox, oy, cw, ch := 0, 0, w, h
		if clamped != nil {
			ox, oy, cw, ch = clamped.X, clamped.Y, clamped.W, clamped.H
		}
		d.mu.Lock()
		keys := make([]string, 0, len(d.refs))
		for k := range d.refs {
			keys = append(keys, k)
		}
		sort.Strings(keys)
		boxes := make([]imgmark.Box, 0, min(len(keys), 60))
		for _, k := range keys {
			if len(boxes) >= 60 {
				break
			}
			r := d.refs[k]
			x1, y1, x2, y2 := r.X1-ox, r.Y1-oy, r.X2-ox, r.Y2-oy
			if x2 <= 0 || y2 <= 0 || x1 >= cw || y1 >= ch {
				continue
			}
			boxes = append(boxes, imgmark.Box{Label: k, X1: max(0, x1), Y1: max(0, y1), X2: min(cw, x2), Y2: min(ch, y2)})
		}
		d.mu.Unlock()
		if len(boxes) > 0 {
			if marked, aerr := imgmark.AnnotateJPEG(jpg, boxes, quality); aerr == nil {
				jpg = marked
			}
		}
	}
	return ScreenshotMeta{JPEG: jpg, Width: w, Height: h, Crop: clamped, Hash: hHex, Changed: true}, nil
}

func (d *Device) WaitVisual(ctx context.Context, region *ImageRegion, threshold float64, seconds int) (bool, string, error) {
	if seconds <= 0 {
		seconds = 10
	}
	if threshold <= 0 || threshold > 1 {
		threshold = 0.02
	}
	baseImg, _, _, _, err := d.captureFrame(ctx)
	if err != nil {
		return false, "", err
	}
	baseTarget, _, err := cropImage(baseImg, region)
	if err != nil {
		return false, "", err
	}
	baseGrid := downsample64(baseTarget)
	deadline := time.Now().Add(time.Duration(min(seconds, 60)) * time.Second)
	for {
		if time.Now().After(deadline) {
			return false, fmt.Sprintf("%016x", dHash64(baseTarget)), nil
		}
		select {
		case <-ctx.Done():
			return false, "", ctx.Err()
		case <-time.After(350 * time.Millisecond):
		}
		curImg, _, _, _, cerr := d.captureFrame(ctx)
		if cerr != nil {
			continue
		}
		curTarget, _, cerr := cropImage(curImg, region)
		if cerr != nil {
			continue
		}
		if frameMAE(baseGrid, downsample64(curTarget)) >= threshold {
			return true, fmt.Sprintf("%016x", dHash64(curTarget)), nil
		}
	}
}

// PrepareSession wakes the VM display, keeps it awake, suppresses the immersive
// fullscreen prompt, and dismisses blocking Google Play Games / ANR dialogs.
func (d *Device) PrepareSession(ctx context.Context) error {
	pctx, cancel := context.WithTimeout(ctx, 10*time.Second)
	defer cancel()
	_, err := d.shell(pctx, "svc power stayon true; settings put system screen_off_timeout 2147483647; settings put secure immersive_mode_confirmations confirmed; input keyevent 224; wm dismiss-keyguard >/dev/null 2>&1 || true")
	if err != nil {
		return err
	}
	focus, _ := d.shell(pctx, "dumpsys window 2>/dev/null | grep -E 'mCurrentFocus|mFocusedApp' | head -n 3")
	if strings.Contains(focus, "GamesResolutionActivity") ||
		strings.Contains(focus, "InstallPlayGamesActivity") ||
		strings.Contains(focus, "Application Not Responding") {
		_, _ = d.shell(pctx, "input keyevent 4")
	}
	return nil
}

func (d *Device) Logs(ctx context.Context, buffer, pkg string, limit int) (string, error) {
	switch strings.ToLower(strings.TrimSpace(buffer)) {
	case "", "crash":
		buffer = "crash"
	case "main", "system":
	default:
		return "", apperr.New("mobile_logs", "buffer must be crash, main or system")
	}
	if limit <= 0 {
		limit = 80
	}
	limit = min(limit, 300)
	cmd := fmt.Sprintf("logcat -b %s -d -t %d", buffer, limit)
	if pkg = strings.TrimSpace(pkg); pkg != "" {
		if !mobile.ValidPackage(pkg) {
			return "", apperr.New("mobile_package", "invalid package name")
		}
		if pid, err := d.shell(ctx, "pidof "+pkg); err == nil {
			if p := strings.Fields(pid); len(p) > 0 {
				cmd = fmt.Sprintf("logcat -b %s --pid=%s -d -t %d", buffer, p[0], limit)
			}
		}
	}
	out, err := d.shell(ctx, cmd)
	if err != nil && out == "" {
		return "", err
	}
	const maxBytes = 16 * 1024
	if len(out) > maxBytes {
		out = out[len(out)-maxBytes:]
	}
	if strings.TrimSpace(out) == "" {
		return fmt.Sprintf("No %s log entries.", buffer), nil
	}
	return out, nil
}

func applyJitter(x, y, jitterPX int) (int, int) {
	if jitterPX <= 0 {
		return x, y
	}
	span := jitterPX*2 + 1
	return max(0, x+rand.IntN(span)-jitterPX), max(0, y+rand.IntN(span)-jitterPX)
}

func (d *Device) TapEx(ctx context.Context, ref string, x, y int, human bool, jitterPX int) error {
	if !human && jitterPX <= 0 {
		return d.Tap(ctx, ref, x, y)
	}
	d.wake(ctx)
	start := time.Now()
	defer d.note(start)
	if ref != "" {
		r, err := d.rect(ref)
		if err != nil {
			return err
		}
		x, y = pointIn(r)
	}
	if x < 0 || y < 0 {
		return apperr.New("mobile_point", "x and y must be on the screen")
	}
	if jitterPX == 0 && human {
		jitterPX = 4
	}
	x, y = applyJitter(x, y, jitterPX)
	if human && d.HumanTap != nil {
		if err := d.HumanTap(ctx, x, y); err == nil {
			return nil
		}
	}
	_, err := d.shell(ctx, fmt.Sprintf("input tap %d %d", x, y))
	return err
}

func (d *Device) SwipeEx(ctx context.Context, direction string, x1, y1, x2, y2, durationMS int, human bool, jitterPX int) error {
	if !human && durationMS <= 0 && jitterPX <= 0 {
		return d.Swipe(ctx, direction, x1, y1, x2, y2)
	}
	d.wake(ctx)
	start := time.Now()
	defer d.note(start)
	if direction != "" {
		w, h, err := d.screen(ctx)
		if err != nil {
			return err
		}
		cx, cy := w/2, h/2
		switch strings.ToLower(direction) {
		case "up":
			x1, y1, x2, y2 = cx, h*3/4, cx, h/4
		case "down":
			x1, y1, x2, y2 = cx, h/4, cx, h*3/4
		case "left":
			x1, y1, x2, y2 = w*4/5, cy, w/5, cy
		case "right":
			x1, y1, x2, y2 = w/5, cy, w*4/5, cy
		default:
			return apperr.New("mobile_swipe", "direction is up, down, left or right")
		}
	}
	if x1 < 0 || y1 < 0 || x2 < 0 || y2 < 0 {
		return apperr.New("mobile_point", "swipe coordinates must be on the screen")
	}
	if jitterPX == 0 && human {
		jitterPX = 4
	}
	x1, y1 = applyJitter(x1, y1, jitterPX)
	x2, y2 = applyJitter(x2, y2, jitterPX)
	if durationMS <= 0 || durationMS > 3000 {
		durationMS = 260 + rand.IntN(321)
	}
	if human && d.HumanSwipe != nil {
		if err := d.HumanSwipe(ctx, x1, y1, x2, y2, durationMS); err == nil {
			return nil
		}
	}
	_, err := d.shell(ctx, fmt.Sprintf("input swipe %d %d %d %d %d", x1, y1, x2, y2, durationMS))
	return err
}

func (d *Device) DragEx(ctx context.Context, x1, y1, x2, y2, ms int, human bool, jitterPX int) error {
	if !human && jitterPX <= 0 {
		return d.Drag(ctx, x1, y1, x2, y2, ms)
	}
	if ms <= 0 || ms > 3000 {
		ms = 600
	}
	return d.SwipeEx(ctx, "", x1, y1, x2, y2, ms, human, jitterPX)
}
