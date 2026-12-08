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

func mobileBuiltin() []engine.Release { return nil }

func mobileDriver(dirs paths.Dirs, log *slog.Logger, _ *engine.Catalog) mobile.Driver {
	return mobile.NewMux(
		"avo",
		avo.New(dirs.MobileRuntime(), dirs.MobileDevices(), log),
		ldplayer.New(dirs.MobileRuntime(), log),
	)
}
