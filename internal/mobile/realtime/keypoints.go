// SPDX-License-Identifier: AGPL-3.0-or-later

package realtime

import (
	"math"
	"math/bits"
	"sort"
)

// Keypoint is a scale-tolerant local feature with a 64-bit radial BRIEF descriptor.
type Keypoint struct {
	X    int    `json:"x"`
	Y    int    `json:"y"`
	Desc uint64 `json:"desc"`
}

// AnchorKeypoints stores extracted keypoints relative to an anchor ROI for 0.6x-1.6x re-aiming.
type AnchorKeypoints struct {
	BaseW  int        `json:"base_w"`
	BaseH  int        `json:"base_h"`
	Points []Keypoint `json:"points"`
}

// ExternalKeypointMatcher allows plugging an optional ONNX XFeat/LightSEAD sidecar.
type ExternalKeypointMatcher interface {
	Reaim(yPlane []byte, w, h int, searchROI Rect, anchor AnchorKeypoints) (bestX, bestY int, scale, confidence float64, ok bool)
}

var externalMatcher ExternalKeypointMatcher

// SetExternalKeypointMatcher installs an optional ONNX XFeat/LightSEAD matcher.
func SetExternalKeypointMatcher(m ExternalKeypointMatcher) { externalMatcher = m }

var briefPairs = [64][4]int8{
	{-3, -3, 3, 3}, {-3, 3, 3, -3}, {-4, 0, 4, 0}, {0, -4, 0, 4},
	{-2, -4, 2, 4}, {-4, -2, 4, 2}, {2, -4, -2, 4}, {4, -2, -4, 2},
	{-5, -1, 5, 1}, {-1, -5, 1, 5}, {-5, 1, 5, -1}, {1, -5, -1, 5},
	{-2, -2, 2, 0}, {2, -2, 0, 2}, {2, 2, -2, 0}, {-2, 2, 0, -2},
	{-6, -2, 2, 6}, {-2, -6, 6, 2}, {6, -2, -2, 6}, {2, -6, -6, 2},
	{-3, 0, 0, 3}, {0, -3, 3, 0}, {3, 0, 0, -3}, {0, 3, -3, 0},
	{-4, -4, 0, 4}, {4, -4, -4, 0}, {4, 4, 0, -4}, {-4, 4, 4, 0},
	{-1, -3, 3, 1}, {3, -1, -1, 3}, {1, 3, -3, -1}, {-3, 1, 1, -3},
	{-5, -5, 5, 0}, {5, -5, 0, 5}, {5, 5, -5, 0}, {-5, 5, 0, -5},
	{-2, 0, 4, 2}, {0, -2, -2, 4}, {2, 0, -4, -2}, {0, 2, 2, -4},
	{-6, 0, 0, 6}, {0, -6, 6, 0}, {6, 0, 0, -6}, {0, 6, -6, 0},
	{-3, -5, 5, 3}, {5, -3, -3, 5}, {3, 5, -5, -3}, {-5, 3, 3, -5},
	{-1, -2, 2, 1}, {2, -1, -1, 2}, {1, 2, -2, -1}, {-2, 1, 1, -2},
	{-4, -1, 1, 4}, {1, -4, -4, 1}, {4, 1, -1, -4}, {-1, 4, 4, -1},
	{-3, -2, 3, 2}, {-2, -3, 2, 3}, {3, -2, -3, 2}, {2, -3, -2, 3},
	{-5, -3, 3, 5}, {3, -5, -5, 3}, {5, 3, -3, -5}, {-3, 5, 5, -3},
}

func sampleY(yPlane []byte, w, h, x, y int) uint8 {
	if x < 0 {
		x = 0
	} else if x >= w {
		x = w - 1
	}
	if y < 0 {
		y = 0
	} else if y >= h {
		y = h - 1
	}
	return yPlane[y*w+x]
}

func briefAt(yPlane []byte, w, h, cx, cy int, scale float64) uint64 {
	var desc uint64
	for i, p := range briefPairs {
		ax := cx + int(math.Round(float64(p[0])*scale))
		ay := cy + int(math.Round(float64(p[1])*scale))
		bx := cx + int(math.Round(float64(p[2])*scale))
		by := cy + int(math.Round(float64(p[3])*scale))
		if sampleY(yPlane, w, h, ax, ay) > sampleY(yPlane, w, h, bx, by) {
			desc |= 1 << uint(i)
		}
	}
	return desc
}

func cornerScore(yPlane []byte, w, h, x, y int) int {
	c := int(yPlane[y*w+x])
	dx := int(yPlane[y*w+x+1]) - int(yPlane[y*w+x-1])
	dy := int(yPlane[(y+1)*w+x]) - int(yPlane[(y-1)*w+x])
	d1 := int(yPlane[(y-2)*w+x-2]) - c
	d2 := int(yPlane[(y+2)*w+x+2]) - c
	if dx < 0 {
		dx = -dx
	}
	if dy < 0 {
		dy = -dy
	}
	if d1 < 0 {
		d1 = -d1
	}
	if d2 < 0 {
		d2 = -d2
	}
	return dx + dy + (d1+d2)/2
}

// ExtractKeypoints extracts up to maxPts corner keypoints with 64-bit BRIEF descriptors inside roi.
func ExtractKeypoints(yPlane []byte, w, h int, roi Rect, maxPts int) AnchorKeypoints {
	if maxPts <= 0 {
		maxPts = 24
	}
	x0 := max(7, roi.X)
	y0 := max(7, roi.Y)
	x1 := min(w-8, roi.X+roi.W)
	y1 := min(h-8, roi.Y+roi.H)
	if x1 <= x0 || y1 <= y0 || len(yPlane) < w*h {
		return AnchorKeypoints{BaseW: roi.W, BaseH: roi.H}
	}
	type cand struct {
		x, y, score int
	}
	var cands []cand
	for y := y0; y < y1; y += 2 {
		for x := x0; x < x1; x += 2 {
			sc := cornerScore(yPlane, w, h, x, y)
			if sc >= 32 {
				cands = append(cands, cand{x: x, y: y, score: sc})
			}
		}
	}
	sort.Slice(cands, func(i, j int) bool { return cands[i].score > cands[j].score })

	pts := make([]Keypoint, 0, maxPts)
	for _, c := range cands {
		tooClose := false
		for _, p := range pts {
			dx := (c.x - roi.X) - p.X
			dy := (c.y - roi.Y) - p.Y
			if dx*dx+dy*dy < 16 {
				tooClose = true
				break
			}
		}
		if tooClose {
			continue
		}
		pts = append(pts, Keypoint{
			X:    c.x - roi.X,
			Y:    c.y - roi.Y,
			Desc: briefAt(yPlane, w, h, c.x, c.y, 1.0),
		})
		if len(pts) >= maxPts {
			break
		}
	}
	return AnchorKeypoints{BaseW: roi.W, BaseH: roi.H, Points: pts}
}

// ReaimKeypoints locates anchor inside searchROI across 0.6x..1.6x scales using
// multi-scale BRIEF Hamming matching and median offset consensus.
func ReaimKeypoints(yPlane []byte, w, h int, searchROI Rect, anchor AnchorKeypoints) (bestX, bestY int, scale, confidence float64) {
	if externalMatcher != nil {
		if x, y, sc, conf, ok := externalMatcher.Reaim(yPlane, w, h, searchROI, anchor); ok {
			return x, y, sc, conf
		}
	}
	if len(anchor.Points) == 0 || len(yPlane) < w*h {
		return searchROI.X + searchROI.W/2, searchROI.Y + searchROI.H/2, 1.0, 0
	}
	x0 := max(8, searchROI.X)
	y0 := max(8, searchROI.Y)
	x1 := min(w-9, searchROI.X+searchROI.W)
	y1 := min(h-9, searchROI.Y+searchROI.H)
	if x1 <= x0 || y1 <= y0 {
		return searchROI.X + searchROI.W/2, searchROI.Y + searchROI.H/2, 1.0, 0
	}

	scales := []float64{0.6, 0.8, 1.0, 1.25, 1.6}
	bestConf := -1.0
	bestSc := 1.0
	bx, by := searchROI.X+searchROI.W/2, searchROI.Y+searchROI.H/2

	for _, sc := range scales {
		// Extract candidate corners in searchROI at this scale.
		var scenePts []Keypoint
		for y := y0; y < y1; y += 2 {
			for x := x0; x < x1; x += 2 {
				if cornerScore(yPlane, w, h, x, y) >= 28 {
					scenePts = append(scenePts, Keypoint{X: x, Y: y, Desc: briefAt(yPlane, w, h, x, y, sc)})
				}
			}
		}
		if len(scenePts) == 0 {
			continue
		}
		var ox, oy []int
		matched := 0
		for _, ap := range anchor.Points {
			bestDist := 65
			var bestSP Keypoint
			for _, sp := range scenePts {
				d := bits.OnesCount64(ap.Desc ^ sp.Desc)
				if d < bestDist {
					bestDist = d
					bestSP = sp
				}
			}
			if bestDist <= 14 {
				matched++
				ox = append(ox, bestSP.X-int(math.Round(float64(ap.X)*sc)))
				oy = append(oy, bestSP.Y-int(math.Round(float64(ap.Y)*sc)))
			}
		}
		if matched == 0 {
			continue
		}
		sort.Ints(ox)
		sort.Ints(oy)
		medX := ox[len(ox)/2]
		medY := oy[len(oy)/2]
		// Count inliers within 6 px of median origin.
		inliers := 0
		for i := range ox {
			dx := ox[i] - medX
			dy := oy[i] - medY
			if dx*dx+dy*dy <= 36 {
				inliers++
			}
		}
		conf := float64(inliers) / float64(len(anchor.Points))
		if conf > bestConf {
			bestConf = conf
			bestSc = sc
			bx = medX + int(math.Round(float64(anchor.BaseW)*sc/2.0))
			by = medY + int(math.Round(float64(anchor.BaseH)*sc/2.0))
		}
	}
	if bestConf < 0 {
		bestConf = 0
	}
	return bx, by, bestSc, bestConf
}
