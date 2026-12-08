// SPDX-License-Identifier: AGPL-3.0-or-later

//go:build darwin

package vm

/*
#cgo CFLAGS: -x objective-c
#cgo LDFLAGS: -framework AppKit -framework CoreGraphics
#import <AppKit/AppKit.h>

// workArea is the visible frame (no menu bar, no Dock) of the main screen.
static int workArea(int *x, int *y, int *w, int *h) {
	__block int ok = 0;
	void (^read)(void) = ^{
		@autoreleasepool {
			NSScreen *s = [NSScreen mainScreen];
			if (s == nil) return;
			NSRect v = s.visibleFrame;
			CGFloat top = s.frame.size.height;
			*x = (int)v.origin.x;
			*y = (int)(top - (v.origin.y + v.size.height));
			*w = (int)v.size.width;
			*h = (int)v.size.height;
			ok = *w > 0 && *h > 0;
		}
	};
	if ([NSThread isMainThread] || NSApp == nil) read(); else dispatch_sync(dispatch_get_main_queue(), read);
	return ok;
}
*/
import "C"

type windowRect struct{ X, Y, W, H int }

func screenWorkArea() (windowRect, bool) {
	var x, y, w, h C.int
	if C.workArea(&x, &y, &w, &h) == 0 {
		return windowRect{}, false
	}
	return windowRect{X: int(x), Y: int(y), W: int(w), H: int(h)}, true
}
