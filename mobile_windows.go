// SPDX-License-Identifier: AGPL-3.0-or-later

package main

import (
	"log/slog"

	"github.com/D0bby999/anyprofile/internal/engine"
	"github.com/D0bby999/anyprofile/internal/mobile"
	"github.com/D0bby999/anyprofile/internal/mobile/avo"
	"github.com/D0bby999/anyprofile/internal/mobile/ldplayer"
	"github.com/D0bby999/anyprofile/internal/paths"
)

// mobileBuiltin is empty: AnyMobile WHPX pulls its runtime from Pro and its
// Android 16 x86_64 Cuttlefish image directly from Google's public Build API;
// LDPlayer 9 is the user's own install.
func mobileBuiltin() []engine.Release { return nil }

// mobileDriver registers both AnyMobile WHPX ("avo") and LDPlayer 9 ("ldplayer")
// on Windows so users can pick their preferred engine in Settings -> Mobile engines.
func mobileDriver(dirs paths.Dirs, log *slog.Logger, _ *engine.Catalog) mobile.Driver {
	return mobile.NewMux(
		"avo",
		avo.New(dirs.MobileRuntime(), dirs.MobileDevices(), log),
		ldplayer.New(dirs.MobileRuntime(), log),
	)
}
