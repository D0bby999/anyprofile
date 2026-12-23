// SPDX-License-Identifier: AGPL-3.0-or-later

//go:build darwin || windows

package avo

import (
	"bytes"
	"context"
	"encoding/binary"
	"errors"
	"fmt"
	"image"
	"image/jpeg"
	_ "image/png"
	"io"
	"net"
	"os"
	"os/exec"
	"path/filepath"
	"runtime"
	"strconv"
	"strings"
	"time"
)

const maxCameraFrameBytes = 16 << 20

type VirtualCameraConfig struct {
	Mode       string // "image", "video", "rtmp"
	Source     string // local file path or rtmp(s):// URL
	Width      int    // default 1280
	Height     int    // default 720
	FPS        int    // default 20 (image) / 30 (video)
	RotateDeg  int    // 0, 90, 180, 270
	MicroNoise bool   // subtle 1-LSB luma perturbation on static images
	FFmpegBin  string // optional explicit ffmpeg path
}

type cameraFeeder struct {
	cancel context.CancelFunc
	done   chan struct{}
}

func (f *cameraFeeder) Stop() {
	f.cancel()
	<-f.done
}

// SetVirtualCamera starts (or hot-switches) an image, looping video, or RTMP feed
// on camera camIndex (0=back, 1=front) over avo-vmm control.sock.
func (d *Driver) SetVirtualCamera(devID string, camIndex uint32, cfg VirtualCameraConfig) error {
	if camIndex > 1 {
		return fmt.Errorf("invalid camera index %d (want 0 or 1)", camIndex)
	}
	p := d.proc(devID)
	if p == nil {
		return errors.New("the device is not running")
	}
	if cfg.Width <= 0 {
		cfg.Width = 1280
	}
	if cfg.Height <= 0 {
		cfg.Height = 720
	}
	switch cfg.RotateDeg {
	case 0, 90, 180, 270:
	default:
		return fmt.Errorf("unsupported rotation %d (want 0, 90, 180, 270)", cfg.RotateDeg)
	}

	var prebuilt [][]byte
	var ffmpegBin string
	var source string
	switch cfg.Mode {
	case "image":
		if cfg.FPS <= 0 {
			cfg.FPS = 20
		}
		var err error
		prebuilt, err = prepareStillJPEGs(cfg.Source, cfg.Width, cfg.Height, cfg.RotateDeg, cfg.MicroNoise)
		if err != nil {
			return err
		}
	case "video", "rtmp":
		if cfg.FPS <= 0 {
			cfg.FPS = 30
		}
		var err error
		ffmpegBin, err = resolveFFmpeg(cfg.FFmpegBin)
		if err != nil {
			return err
		}
		if cfg.Mode == "rtmp" {
			if !strings.HasPrefix(cfg.Source, "rtmp://") && !strings.HasPrefix(cfg.Source, "rtmps://") {
				return errors.New("rtmp source must start with rtmp:// or rtmps://")
			}
			source = cfg.Source
		} else {
			abs, err := filepath.Abs(cfg.Source)
			if err != nil {
				return err
			}
			if _, err := os.Stat(abs); err != nil {
				return err
			}
			source = abs
		}
	default:
		return fmt.Errorf("unknown virtual camera mode %q", cfg.Mode)
	}

	ctx, cancel := context.WithCancel(context.Background())
	f := &cameraFeeder{cancel: cancel, done: make(chan struct{})}

	d.mu.Lock()
	if prev := p.camFeeds[camIndex]; prev != nil {
		prev.Stop()
	}
	p.camFeeds[camIndex] = f
	d.mu.Unlock()

	go func() {
		defer close(f.done)
		if cfg.Mode == "image" {
			runStillFeed(ctx, p.exited, p.ctrlSock, camIndex, uint32(cfg.Width), uint32(cfg.Height), cfg.FPS, prebuilt)
		} else {
			runFFmpegFeed(ctx, p.exited, p.ctrlSock, ffmpegBin, cfg.Mode == "video", source, camIndex, cfg.Width, cfg.Height, cfg.FPS, cfg.RotateDeg)
		}
	}()
	return nil
}

// StopVirtualCamera halts the active virtual feed on camIndex and clears the VMM slot.
func (d *Driver) StopVirtualCamera(devID string, camIndex uint32) {
	p := d.proc(devID)
	if p == nil {
		return
	}
	d.mu.Lock()
	prev := p.camFeeds[camIndex]
	delete(p.camFeeds, camIndex)
	d.mu.Unlock()
	if prev != nil {
		prev.Stop()
	}
}

func dialCameraFeed(ctrlSock string) (net.Conn, error) {
	conn, err := net.DialTimeout("unix", ctrlSock, 3*time.Second)
	if err != nil {
		return nil, err
	}
	if _, err := io.WriteString(conn, "camera feed\n"); err != nil {
		_ = conn.Close()
		return nil, err
	}
	return conn, nil
}

func writeCameraFrame(w io.Writer, index, width, height uint32, jpegBytes []byte) error {
	var hdr [16]byte
	binary.LittleEndian.PutUint32(hdr[0:4], index)
	binary.LittleEndian.PutUint32(hdr[4:8], width)
	binary.LittleEndian.PutUint32(hdr[8:12], height)
	binary.LittleEndian.PutUint32(hdr[12:16], uint32(len(jpegBytes)))
	if _, err := w.Write(hdr[:]); err != nil {
		return err
	}
	if len(jpegBytes) == 0 {
		return nil
	}
	_, err := w.Write(jpegBytes)
	return err
}

func runStillFeed(ctx context.Context, exited <-chan struct{}, ctrlSock string, camIndex, w, h uint32, fps int, variants [][]byte) {
	conn, err := dialCameraFeed(ctrlSock)
	if err != nil {
		return
	}
	defer func() {
		_ = writeCameraFrame(conn, camIndex, 0, 0, nil)
		_ = conn.Close()
	}()
	t := time.NewTicker(time.Second / time.Duration(max(fps, 1)))
	defer t.Stop()
	for i := 0; ; i++ {
		if err := writeCameraFrame(conn, camIndex, w, h, variants[i%len(variants)]); err != nil {
			return
		}
		select {
		case <-ctx.Done():
			return
		case <-exited:
			return
		case <-t.C:
		}
	}
}

func resolveFFmpeg(explicit string) (string, error) {
	candidates := []string{strings.TrimSpace(explicit), strings.TrimSpace(os.Getenv("AVO_FFMPEG")), "ffmpeg"}
	if runtime.GOOS == "darwin" {
		candidates = append(candidates, "/opt/homebrew/bin/ffmpeg", "/usr/local/bin/ffmpeg")
	} else if runtime.GOOS == "windows" {
		candidates = append(candidates, `C:\ffmpeg\bin\ffmpeg.exe`)
	}
	for _, c := range candidates {
		if c == "" {
			continue
		}
		if p, err := exec.LookPath(c); err == nil {
			return p, nil
		}
	}
	return "", errors.New("ffmpeg binary not found (install ffmpeg or set AVO_FFMPEG)")
}

func runFFmpegFeed(ctx context.Context, exited <-chan struct{}, ctrlSock, ffmpegBin string, loopFile bool, source string, camIndex uint32, w, h, fps, rotateDeg int) {
	conn, err := dialCameraFeed(ctrlSock)
	if err != nil {
		return
	}
	defer func() {
		_ = writeCameraFrame(conn, camIndex, 0, 0, nil)
		_ = conn.Close()
	}()

	subCtx, subCancel := context.WithCancel(ctx)
	defer subCancel()
	go func() {
		select {
		case <-exited:
			subCancel()
		case <-subCtx.Done():
		}
	}()

	args := []string{"-hide_banner", "-loglevel", "error", "-re"}
	if loopFile {
		args = append(args, "-stream_loop", "-1")
	}
	args = append(args, "-i", source)

	var filters []string
	switch ((rotateDeg % 360) + 360) % 360 {
	case 90:
		filters = append(filters, "transpose=1")
	case 180:
		filters = append(filters, "hflip,vflip")
	case 270:
		filters = append(filters, "transpose=2")
	}
	filters = append(filters, fmt.Sprintf(
		"scale=%d:%d:force_original_aspect_ratio=decrease,pad=%d:%d:(ow-iw)/2:(oh-ih)/2:black",
		w, h, w, h,
	))
	args = append(args, "-an", "-vf", strings.Join(filters, ","), "-r", strconv.Itoa(max(fps, 1)), "-q:v", "5", "-f", "mjpeg", "pipe:1")

	cmd := exec.CommandContext(subCtx, ffmpegBin, args...)
	stdout, err := cmd.StdoutPipe()
	if err != nil || cmd.Start() != nil {
		return
	}
	_ = streamMJPEGFrames(subCtx, stdout, func(frame []byte) error {
		if len(frame) > maxCameraFrameBytes {
			return nil
		}
		return writeCameraFrame(conn, camIndex, uint32(w), uint32(h), frame)
	})
	_ = cmd.Wait()
}

func streamMJPEGFrames(ctx context.Context, r io.Reader, onFrame func([]byte) error) error {
	soi := []byte{0xFF, 0xD8}
	eoi := []byte{0xFF, 0xD9}

	var buf bytes.Buffer
	tmp := make([]byte, 32*1024)
	for {
		if ctx.Err() != nil {
			return ctx.Err()
		}
		n, err := r.Read(tmp)
		if n > 0 {
			buf.Write(tmp[:n])
			for {
				data := buf.Bytes()
				start := bytes.Index(data, soi)
				if start < 0 {
					if len(data) > 0 && data[len(data)-1] == 0xFF {
						buf.Next(len(data) - 1)
					} else {
						buf.Reset()
					}
					break
				}
				if start > 0 {
					buf.Next(start)
					data = buf.Bytes()
				}
				end := bytes.Index(data[2:], eoi)
				if end < 0 {
					break
				}
				frameLen := 2 + end + 2
				frame := append([]byte(nil), data[:frameLen]...)
				buf.Next(frameLen)
				if err := onFrame(frame); err != nil {
					return err
				}
			}
		}
		if err != nil {
			if errors.Is(err, io.EOF) {
				return nil
			}
			return err
		}
	}
}

func prepareStillJPEGs(srcPath string, w, h, rotateDeg int, microNoise bool) ([][]byte, error) {
	f, err := os.Open(srcPath)
	if err != nil {
		return nil, fmt.Errorf("open still image: %w", err)
	}
	defer f.Close()

	src, _, err := image.Decode(f)
	if err != nil {
		return nil, fmt.Errorf("decode still image: %w", err)
	}

	base := fitLetterbox(rotateImage(src, rotateDeg), w, h)
	variants := make([][]byte, 4)
	for i := range variants {
		img := base
		if microNoise {
			img = applySubtleLumaJitter(base, i)
		}
		var out bytes.Buffer
		if err := jpeg.Encode(&out, img, &jpeg.Options{Quality: 90}); err != nil {
			return nil, fmt.Errorf("encode variant %d: %w", i, err)
		}
		variants[i] = out.Bytes()
	}
	return variants, nil
}

func rotateImage(src image.Image, deg int) image.Image {
	b := src.Bounds()
	sw, sh := b.Dx(), b.Dy()
	switch ((deg % 360) + 360) % 360 {
	case 90:
		dst := image.NewRGBA(image.Rect(0, 0, sh, sw))
		for y := 0; y < sh; y++ {
			for x := 0; x < sw; x++ {
				dst.Set(sh-1-y, x, src.At(b.Min.X+x, b.Min.Y+y))
			}
		}
		return dst
	case 180:
		dst := image.NewRGBA(image.Rect(0, 0, sw, sh))
		for y := 0; y < sh; y++ {
			for x := 0; x < sw; x++ {
				dst.Set(sw-1-x, sh-1-y, src.At(b.Min.X+x, b.Min.Y+y))
			}
		}
		return dst
	case 270:
		dst := image.NewRGBA(image.Rect(0, 0, sh, sw))
		for y := 0; y < sh; y++ {
			for x := 0; x < sw; x++ {
				dst.Set(y, sw-1-x, src.At(b.Min.X+x, b.Min.Y+y))
			}
		}
		return dst
	default:
		return src
	}
}

func fitLetterbox(src image.Image, dstW, dstH int) *image.RGBA {
	dst := image.NewRGBA(image.Rect(0, 0, dstW, dstH))
	sb := src.Bounds()
	sw, sh := sb.Dx(), sb.Dy()
	if sw == 0 || sh == 0 || dstW == 0 || dstH == 0 {
		return dst
	}
	scale := float64(dstW) / float64(sw)
	if sy := float64(dstH) / float64(sh); sy < scale {
		scale = sy
	}
	nw := max(1, int(float64(sw)*scale+0.5))
	nh := max(1, int(float64(sh)*scale+0.5))
	offX := (dstW - nw) / 2
	offY := (dstH - nh) / 2
	for y := 0; y < nh; y++ {
		sy := sb.Min.Y + y*sh/nh
		for x := 0; x < nw; x++ {
			sx := sb.Min.X + x*sw/nw
			dst.Set(offX+x, offY+y, src.At(sx, sy))
		}
	}
	return dst
}

func applySubtleLumaJitter(src *image.RGBA, variant int) *image.RGBA {
	b := src.Bounds()
	dst := image.NewRGBA(b)
	copy(dst.Pix, src.Pix)
	for y := b.Min.Y; y < b.Max.Y; y++ {
		for x := b.Min.X; x < b.Max.X; x++ {
			h := (x*73856093 ^ y*19349663 ^ (variant+1)*83492791) & 7
			var delta int
			switch h {
			case 0:
				delta = 2
			case 1:
				delta = -2
			default:
				continue
			}
			off := dst.PixOffset(x, y)
			for c := 0; c < 3; c++ {
				v := int(dst.Pix[off+c]) + delta
				dst.Pix[off+c] = uint8(min(255, max(0, v)))
			}
		}
	}
	return dst
}
