// SPDX-License-Identifier: AGPL-3.0-or-later

//go:build darwin || windows

package avo

import (
	"context"
	"encoding/xml"
	"errors"
	"fmt"
	"math"
	"math/rand/v2"
	"os"
	"strings"
	"sync"
	"time"
)

const earthRadiusMeters = 6_371_008.8

type GPSRouteConfig struct {
	GPXPath      string  // Path to a .gpx file containing trkpt, rtept, or wpt elements.
	Mode         string  // "once" (default), "loop", or "pingpong".
	SpeedMps     float64 // Override travel speed in m/s (defaults to GPX timestamps or 1.4 m/s).
	JitterMeters float64 // 1-sigma Gaussian position noise in meters (default 1.5m).
}

type gpsRouteRunner struct {
	cancel context.CancelFunc
	done   chan struct{}
	mu     sync.Mutex
	paused bool
}

func (r *gpsRouteRunner) SetPaused(paused bool) {
	r.mu.Lock()
	r.paused = paused
	r.mu.Unlock()
}

func (r *gpsRouteRunner) isPaused() bool {
	r.mu.Lock()
	defer r.mu.Unlock()
	return r.paused
}

func (r *gpsRouteRunner) Stop() {
	r.cancel()
	<-r.done
}

type gpxPoint struct {
	Lat  float64
	Lon  float64
	Ele  float64
	Time time.Time
}

type gpxDoc struct {
	Tracks []struct {
		Segments []struct {
			Points []gpxXMLPoint `xml:"trkpt"`
		} `xml:"trkseg"`
	} `xml:"trk"`
	Routes []struct {
		Points []gpxXMLPoint `xml:"rtept"`
	} `xml:"rte"`
	Waypoints []gpxXMLPoint `xml:"wpt"`
}

type gpxXMLPoint struct {
	Lat  float64 `xml:"lat,attr"`
	Lon  float64 `xml:"lon,attr"`
	Ele  float64 `xml:"ele"`
	Time string  `xml:"time"`
}

func parseGPX(data []byte) ([]gpxPoint, error) {
	var doc gpxDoc
	if err := xml.Unmarshal(data, &doc); err != nil {
		return nil, fmt.Errorf("parse gpx xml: %w", err)
	}
	var raw []gpxXMLPoint
	for _, trk := range doc.Tracks {
		for _, seg := range trk.Segments {
			raw = append(raw, seg.Points...)
		}
	}
	if len(raw) == 0 {
		for _, rte := range doc.Routes {
			raw = append(raw, rte.Points...)
		}
	}
	if len(raw) == 0 {
		raw = append(raw, doc.Waypoints...)
	}
	if len(raw) == 0 {
		return nil, errors.New("gpx contains no trkpt, rtept, or wpt points")
	}
	pts := make([]gpxPoint, 0, len(raw))
	for _, p := range raw {
		if p.Lat < -90 || p.Lat > 90 || p.Lon < -180 || p.Lon > 180 {
			return nil, fmt.Errorf("invalid gpx coordinates: lat=%v lon=%v", p.Lat, p.Lon)
		}
		var ts time.Time
		if s := strings.TrimSpace(p.Time); s != "" {
			if parsed, err := time.Parse(time.RFC3339Nano, s); err == nil {
				ts = parsed
			}
		}
		pts = append(pts, gpxPoint{Lat: p.Lat, Lon: p.Lon, Ele: p.Ele, Time: ts})
	}
	return pts, nil
}

// StartGPSRoute starts a 1 Hz simulated GPS route feed on devID's control socket.
func (d *Driver) StartGPSRoute(devID string, cfg GPSRouteConfig) error {
	if strings.TrimSpace(cfg.GPXPath) == "" {
		return errors.New("GPXPath is required")
	}
	raw, err := os.ReadFile(cfg.GPXPath)
	if err != nil {
		return fmt.Errorf("read gpx: %w", err)
	}
	pts, err := parseGPX(raw)
	if err != nil {
		return err
	}
	mode := strings.ToLower(strings.TrimSpace(cfg.Mode))
	if mode == "" {
		mode = "once"
	}
	switch mode {
	case "once", "loop", "pingpong":
	default:
		return fmt.Errorf("unsupported gps route mode %q (want once|loop|pingpong)", cfg.Mode)
	}
	jitterM := cfg.JitterMeters
	if jitterM == 0 {
		jitterM = 1.5
	}

	d.mu.Lock()
	p, ok := d.procs[devID]
	if !ok {
		d.mu.Unlock()
		return fmt.Errorf("unknown device %q", devID)
	}
	prev := p.gpsRoute
	ctx, cancel := context.WithCancel(context.Background())
	runner := &gpsRouteRunner{cancel: cancel, done: make(chan struct{})}
	p.gpsRoute = runner
	ctrlSock := p.ctrlSock
	exited := p.exited
	d.mu.Unlock()

	if prev != nil {
		prev.Stop()
	}

	go func() {
		defer close(runner.done)
		runGPSRoute(ctx, exited, runner, ctrlSock, pts, mode, cfg.SpeedMps, jitterM)
	}()
	return nil
}

// StopGPSRoute cancels any active GPX route feed for devID.
func (d *Driver) StopGPSRoute(devID string) {
	d.mu.Lock()
	p, ok := d.procs[devID]
	var prev *gpsRouteRunner
	if ok {
		prev = p.gpsRoute
		p.gpsRoute = nil
	}
	d.mu.Unlock()
	if prev != nil {
		prev.Stop()
	}
}

func runGPSRoute(ctx context.Context, exited <-chan struct{}, runner *gpsRouteRunner, ctrlSock string, basePts []gpxPoint, mode string, overrideSpeed, jitterM float64) {
	pts := append([]gpxPoint(nil), basePts...)
	idx := 0
	segOffset := 0.0
	lastBearing := 0.0

	emit := func(lat, lon, alt, speed, bearing float64) {
		if jitterM > 0 {
			northErr := rand.NormFloat64() * jitterM
			eastErr := rand.NormFloat64() * jitterM
			lat += (northErr / earthRadiusMeters) * (180 / math.Pi)
			cosLat := math.Max(0.1, math.Cos(lat*math.Pi/180))
			lon += (eastErr / (earthRadiusMeters * cosLat)) * (180 / math.Pi)
		}
		jitteredSpeed := speed
		if jitteredSpeed > 0 {
			jitteredSpeed *= 1.0 + (rand.Float64()*2.0-1.0)*0.08
			if jitteredSpeed < 0 {
				jitteredSpeed = 0
			}
		}
		cmd := fmt.Sprintf("gps %.6f %.6f %.1f %.2f %.1f", lat, lon, alt, jitteredSpeed, bearing)
		_, _ = sendControl(ctx, ctrlSock, cmd)
	}

	emit(pts[0].Lat, pts[0].Lon, pts[0].Ele, initialSpeed(pts, overrideSpeed), lastBearing)

	ticker := time.NewTicker(1 * time.Second)
	defer ticker.Stop()

	for {
		select {
		case <-ctx.Done():
			return
		case <-exited:
			return
		case <-ticker.C:
			if runner.isPaused() {
				continue
			}
			if len(pts) == 1 {
				emit(pts[0].Lat, pts[0].Lon, pts[0].Ele, 0, lastBearing)
				if mode == "once" {
					return
				}
				continue
			}
			segLen := haversineMeters(pts[idx].Lat, pts[idx].Lon, pts[idx+1].Lat, pts[idx+1].Lon)
			speed := segmentSpeedMps(pts[idx], pts[idx+1], segLen, overrideSpeed)
			remStep := speed

			for remStep > 0 && idx < len(pts)-1 {
				segLen = haversineMeters(pts[idx].Lat, pts[idx].Lon, pts[idx+1].Lat, pts[idx+1].Lon)
				speed = segmentSpeedMps(pts[idx], pts[idx+1], segLen, overrideSpeed)
				leftOnSeg := segLen - segOffset
				if leftOnSeg <= 1e-6 || remStep >= leftOnSeg {
					remStep -= math.Max(0, leftOnSeg)
					idx++
					segOffset = 0
					if idx >= len(pts)-1 {
						switch mode {
						case "once":
							last := pts[len(pts)-1]
							emit(last.Lat, last.Lon, last.Ele, 0, lastBearing)
							return
						case "loop":
							idx = 0
						case "pingpong":
							reversePoints(pts)
							idx = 0
						}
					}
				} else {
					segOffset += remStep
					remStep = 0
				}
			}

			a, b := pts[idx], pts[idx+1]
			segLen = haversineMeters(a.Lat, a.Lon, b.Lat, b.Lon)
			frac := 0.0
			if segLen > 1e-6 {
				frac = math.Min(1.0, segOffset/segLen)
			}
			lat := a.Lat + (b.Lat-a.Lat)*frac
			lon := a.Lon + (b.Lon-a.Lon)*frac
			alt := a.Ele + (b.Ele-a.Ele)*frac
			lastBearing = initialBearing(a.Lat, a.Lon, b.Lat, b.Lon)
			emit(lat, lon, alt, speed, lastBearing)
		}
	}
}

func initialSpeed(pts []gpxPoint, override float64) float64 {
	if override > 0 {
		return override
	}
	if len(pts) < 2 {
		return 0
	}
	return segmentSpeedMps(pts[0], pts[1], haversineMeters(pts[0].Lat, pts[0].Lon, pts[1].Lat, pts[1].Lon), override)
}

func segmentSpeedMps(a, b gpxPoint, distMeters, override float64) float64 {
	if override > 0 {
		return override
	}
	if !a.Time.IsZero() && !b.Time.IsZero() {
		if dt := b.Time.Sub(a.Time).Seconds(); dt > 0 {
			return distMeters / dt
		}
	}
	return 1.4
}

func reversePoints(pts []gpxPoint) {
	for i, j := 0, len(pts)-1; i < j; i, j = i+1, j-1 {
		pts[i], pts[j] = pts[j], pts[i]
	}
}

func haversineMeters(lat1, lon1, lat2, lon2 float64) float64 {
	p1, p2 := lat1*math.Pi/180, lat2*math.Pi/180
	dp := (lat2 - lat1) * math.Pi / 180
	dl := (lon2 - lon1) * math.Pi / 180
	a := math.Sin(dp/2)*math.Sin(dp/2) + math.Cos(p1)*math.Cos(p2)*math.Sin(dl/2)*math.Sin(dl/2)
	return 2 * earthRadiusMeters * math.Atan2(math.Sqrt(a), math.Sqrt(1-a))
}

func initialBearing(lat1, lon1, lat2, lon2 float64) float64 {
	p1, p2 := lat1*math.Pi/180, lat2*math.Pi/180
	dl := (lon2 - lon1) * math.Pi / 180
	y := math.Sin(dl) * math.Cos(p2)
	x := math.Cos(p1)*math.Sin(p2) - math.Sin(p1)*math.Cos(p2)*math.Cos(dl)
	return math.Mod(math.Atan2(y, x)*180/math.Pi+360, 360)
}
