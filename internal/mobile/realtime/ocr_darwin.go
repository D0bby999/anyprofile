// SPDX-License-Identifier: AGPL-3.0-or-later

// SPDX-License-Identifier: AGPL-3.0-or-later

//go:build darwin && cgo

package realtime

/*
#cgo CFLAGS: -x objective-c -fobjc-arc
#cgo LDFLAGS: -framework Vision -framework CoreGraphics -framework Foundation

#include <stdlib.h>
#include <string.h>
#import <Foundation/Foundation.h>
#import <CoreGraphics/CoreGraphics.h>
#import <Vision/Vision.h>

static char *rt_vision_ocr_rgba(const unsigned char *rgba, int w, int h, char **errOut) {
	@autoreleasepool {
		CGColorSpaceRef cs = CGColorSpaceCreateDeviceRGB();
		if (!cs) {
			if (errOut) *errOut = strdup("failed to create colorspace");
			return NULL;
		}
		size_t bytesLen = (size_t)w * (size_t)h * 4;
		CGDataProviderRef provider = CGDataProviderCreateWithData(NULL, rgba, bytesLen, NULL);
		if (!provider) {
			CGColorSpaceRelease(cs);
			if (errOut) *errOut = strdup("failed to create data provider");
			return NULL;
		}
		CGImageRef img = CGImageCreate(
			(size_t)w, (size_t)h, 8, 32, (size_t)w * 4, cs,
			kCGBitmapByteOrderDefault | kCGImageAlphaPremultipliedLast,
			provider, NULL, false, kCGRenderingIntentDefault
		);
		CGDataProviderRelease(provider);
		CGColorSpaceRelease(cs);
		if (!img) {
			if (errOut) *errOut = strdup("failed to create CGImage");
			return NULL;
		}

		VNRecognizeTextRequest *req = [[VNRecognizeTextRequest alloc] init];
		req.recognitionLevel = VNRequestTextRecognitionLevelFast;
		req.usesLanguageCorrection = NO;

		VNImageRequestHandler *handler = [[VNImageRequestHandler alloc] initWithCGImage:img options:@{}];
		NSError *nsErr = nil;
		BOOL ok = [handler performRequests:@[req] error:&nsErr];
		CGImageRelease(img);
		if (!ok) {
			const char *msg = nsErr ? nsErr.localizedDescription.UTF8String : "vision ocr failed";
			if (errOut) *errOut = strdup(msg ? msg : "vision ocr failed");
			return NULL;
		}

		NSMutableArray<NSString *> *lines = [NSMutableArray array];
		for (VNRecognizedTextObservation *obs in req.results) {
			NSArray<VNRecognizedText *> *cands = [obs topCandidates:1];
			if (cands.count > 0 && cands[0].string.length > 0) {
				[lines addObject:cands[0].string];
			}
		}
		NSString *joined = [lines componentsJoinedByString:@"\n"];
		const char *utf8 = joined.UTF8String;
		return strdup(utf8 ? utf8 : "");
	}
}
*/
import "C"

import (
	"errors"
	"strings"
	"unsafe"
)

// ROIOcr runs Apple Vision fast text recognition on a cropped RGBA buffer.
func ROIOcr(rgba []byte, w, h int) ([]string, error) {
	if w <= 0 || h <= 0 || len(rgba) < w*h*4 {
		return nil, errors.New("invalid rgba buffer dimensions")
	}
	var cErr *C.char
	res := C.rt_vision_ocr_rgba(
		(*C.uchar)(unsafe.Pointer(&rgba[0])),
		C.int(w),
		C.int(h),
		&cErr,
	)
	if cErr != nil {
		msg := C.GoString(cErr)
		C.free(unsafe.Pointer(cErr))
		return nil, errors.New(msg)
	}
	if res == nil {
		return nil, nil
	}
	defer C.free(unsafe.Pointer(res))
	raw := strings.TrimSpace(C.GoString(res))
	if raw == "" {
		return nil, nil
	}
	return strings.Split(raw, "\n"), nil
}
