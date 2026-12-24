// SPDX-License-Identifier: AGPL-3.0-or-later

//go:build !cgo || (!arm64 && !amd64)

package realtime

func computeStaticMaskSIMD(frames []*FrameSample, n int, thresh uint8, minBuf, maxBuf []byte, outMask []bool) int {
	copy(minBuf[:n], frames[0].YPlane[:n])
	copy(maxBuf[:n], frames[0].YPlane[:n])
	for f := 1; f < len(frames); f++ {
		yp := frames[f].YPlane
		if len(yp) < n {
			continue
		}
		for i := 0; i < n; i++ {
			v := yp[i]
			if v < minBuf[i] {
				minBuf[i] = v
			}
			if v > maxBuf[i] {
				maxBuf[i] = v
			}
		}
	}
	staticCount := 0
	for i := 0; i < n; i++ {
		s := (maxBuf[i] - minBuf[i]) < thresh
		outMask[i] = s
		if s {
			staticCount++
		}
	}
	return staticCount
}
