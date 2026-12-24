// SPDX-License-Identifier: AGPL-3.0-or-later

//go:build cgo && (arm64 || amd64)

package realtime

/*
#include <stdint.h>
#include <stddef.h>
#include <string.h>

#if defined(__aarch64__)
#include <arm_neon.h>
#elif defined(__x86_64__)
#include <emmintrin.h>
#endif

static void ap_minmax_update_simd(const uint8_t *src, uint8_t *minBuf, uint8_t *maxBuf, size_t n) {
	size_t i = 0;
#if defined(__aarch64__)
	for (; i + 16 <= n; i += 16) {
		uint8x16_t v = vld1q_u8(src + i);
		uint8x16_t mn = vld1q_u8(minBuf + i);
		uint8x16_t mx = vld1q_u8(maxBuf + i);
		vst1q_u8(minBuf + i, vminq_u8(mn, v));
		vst1q_u8(maxBuf + i, vmaxq_u8(mx, v));
	}
#elif defined(__x86_64__)
	for (; i + 16 <= n; i += 16) {
		__m128i v = _mm_loadu_si128((const __m128i *)(src + i));
		__m128i mn = _mm_loadu_si128((const __m128i *)(minBuf + i));
		__m128i mx = _mm_loadu_si128((const __m128i *)(maxBuf + i));
		_mm_storeu_si128((__m128i *)(minBuf + i), _mm_min_epu8(mn, v));
		_mm_storeu_si128((__m128i *)(maxBuf + i), _mm_max_epu8(mx, v));
	}
#endif
	for (; i < n; i++) {
		uint8_t v = src[i];
		if (v < minBuf[i]) minBuf[i] = v;
		if (v > maxBuf[i]) maxBuf[i] = v;
	}
}

static size_t ap_mask_from_minmax_simd(const uint8_t *minBuf, const uint8_t *maxBuf, uint8_t thresh, uint8_t *outMask, size_t n) {
	size_t i = 0;
	size_t staticCount = 0;
#if defined(__aarch64__)
	uint8x16_t vthresh = vdupq_n_u8(thresh);
	uint8x16_t vone = vdupq_n_u8(1);
	for (; i + 16 <= n; i += 16) {
		uint8x16_t mn = vld1q_u8(minBuf + i);
		uint8x16_t mx = vld1q_u8(maxBuf + i);
		uint8x16_t diff = vsubq_u8(mx, mn);
		uint8x16_t lt = vcltq_u8(diff, vthresh);
		uint8x16_t m = vandq_u8(lt, vone);
		vst1q_u8(outMask + i, m);
		staticCount += vaddvq_u8(m);
	}
#elif defined(__x86_64__)
	for (; i < n; i++) {
		uint8_t m = (uint8_t)((maxBuf[i] - minBuf[i]) < thresh ? 1 : 0);
		outMask[i] = m;
		staticCount += m;
	}
#endif
	for (; i < n; i++) {
		uint8_t m = (uint8_t)((maxBuf[i] - minBuf[i]) < thresh ? 1 : 0);
		outMask[i] = m;
		staticCount += m;
	}
	return staticCount;
}
*/
import "C"
import "unsafe"

func computeStaticMaskSIMD(frames []*FrameSample, n int, thresh uint8, minBuf, maxBuf []byte, outMask []bool) int {
	copy(minBuf[:n], frames[0].YPlane[:n])
	copy(maxBuf[:n], frames[0].YPlane[:n])
	pMin := (*C.uint8_t)(unsafe.Pointer(&minBuf[0]))
	pMax := (*C.uint8_t)(unsafe.Pointer(&maxBuf[0]))
	for f := 1; f < len(frames); f++ {
		yp := frames[f].YPlane
		if len(yp) < n {
			continue
		}
		C.ap_minmax_update_simd((*C.uint8_t)(unsafe.Pointer(&yp[0])), pMin, pMax, C.size_t(n))
	}
	// Go bool is 1 byte (0 or 1), matching ap_mask_from_minmax_simd output directly.
	pMask := (*C.uint8_t)(unsafe.Pointer(&outMask[0]))
	return int(C.ap_mask_from_minmax_simd(pMin, pMax, C.uint8_t(thresh), pMask, C.size_t(n)))
}
