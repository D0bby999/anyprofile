// SPDX-License-Identifier: AGPL-3.0-or-later

//go:build darwin

package main

/*
#cgo CFLAGS: -x objective-c -fobjc-arc
#cgo LDFLAGS: -framework Cocoa -framework WebKit

#import <Cocoa/Cocoa.h>
#import <WebKit/WebKit.h>
#import <stdlib.h>

static WKWebView* findWKWebView(NSView *view) {
	if (!view) return nil;
	if ([view isKindOfClass:[WKWebView class]]) {
		return (WKWebView *)view;
	}
	for (NSView *sub in view.subviews) {
		WKWebView *found = findWKWebView(sub);
		if (found) return found;
	}
	return nil;
}

static int captureWKWebViewPNG(const char *cPath, char **cErr) {
	NSString *path = [NSString stringWithUTF8String:cPath];
	__block int status = 0;
	__block NSString *errMsg = nil;
	dispatch_semaphore_t sem = dispatch_semaphore_create(0);

	dispatch_async(dispatch_get_main_queue(), ^{
		NSWindow *win = [NSApp mainWindow];
		if (!win) win = [NSApp keyWindow];
		if (!win && [NSApp windows].count > 0) win = [NSApp windows][0];
		if (!win) {
			errMsg = @"no NSWindow available";
			status = 1;
			dispatch_semaphore_signal(sem);
			return;
		}
		WKWebView *wv = findWKWebView(win.contentView);
		if (!wv) {
			errMsg = @"no WKWebView found in window hierarchy";
			status = 2;
			dispatch_semaphore_signal(sem);
			return;
		}
		WKSnapshotConfiguration *cfg = [[WKSnapshotConfiguration alloc] init];
		[wv takeSnapshotWithConfiguration:cfg completionHandler:^(NSImage *image, NSError *error) {
			if (error || !image) {
				errMsg = error ? error.localizedDescription : @"takeSnapshot returned nil image";
				status = 3;
				dispatch_semaphore_signal(sem);
				return;
			}
			NSData *tiff = [image TIFFRepresentation];
			NSBitmapImageRep *rep = tiff ? [NSBitmapImageRep imageRepWithData:tiff] : nil;
			NSData *png = rep ? [rep representationUsingType:NSBitmapImageFileTypePNG properties:@{}] : nil;
			if (!png) {
				errMsg = @"failed to encode PNG";
				status = 4;
				dispatch_semaphore_signal(sem);
				return;
			}
			NSError *writeErr = nil;
			if (![png writeToFile:path options:NSDataWritingAtomic error:&writeErr]) {
				errMsg = writeErr ? writeErr.localizedDescription : @"failed to write PNG";
				status = 5;
			}
			dispatch_semaphore_signal(sem);
		}];
	});

	if (dispatch_semaphore_wait(sem, dispatch_time(DISPATCH_TIME_NOW, 10 * NSEC_PER_SEC)) != 0) {
		*cErr = strdup("timed out waiting for WKWebView snapshot");
		return 6;
	}
	if (status != 0 && errMsg != nil) {
		*cErr = strdup([errMsg UTF8String]);
	}
	return status;
}
*/
import "C"

import (
	"fmt"
	"os"
	"path/filepath"
	"unsafe"
)

func captureSmokeScreenshot(path string) error {
	if path == "" {
		return nil
	}
	if err := os.MkdirAll(filepath.Dir(path), 0o755); err != nil {
		return err
	}
	cPath := C.CString(path)
	defer C.free(unsafe.Pointer(cPath))

	var cErr *C.char
	rc := C.captureWKWebViewPNG(cPath, &cErr)
	if cErr != nil {
		defer C.free(unsafe.Pointer(cErr))
	}
	if rc != 0 {
		msg := "unknown error"
		if cErr != nil {
			msg = C.GoString(cErr)
		}
		return fmt.Errorf("wkwebview snapshot failed (%d): %s", int(rc), msg)
	}
	return nil
}
