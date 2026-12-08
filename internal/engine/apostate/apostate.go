// SPDX-License-Identifier: AGPL-3.0-or-later

package apostate

import (
	"github.com/D0bby999/anyprofile/internal/engine"
	"github.com/D0bby999/anyprofile/internal/engine/anybrowser"
	"github.com/D0bby999/anyprofile/internal/paths"
)

const (
	Version      = "0.5.1"
	Chromium     = "155.0.8059.31"
	Catalogue    = "f7520eaac2212793d0ed147a82bf52303e77a8b18b91eb9e900c8e56acf0d117"
	HostPlatform = anybrowser.HostPlatform
	HostPersona  = "apostate-" + HostPlatform
)

func New(dirs paths.Dirs) *anybrowser.AnyBrowser {
	return anybrowser.NewWithRelease(dirs, Builtin()[0], HostPersona, true)
}

func Builtin() []engine.Release {
	return []engine.Release{{Engine: "apostate", Version: Version, Chromium: Chromium, Platform: hostPlat,
		Date: "2026-09-30", URL: zipURL, SHA256: zipSHA256,
		Files: map[string]string{binRel: binarySHA256, frameworkRel: frameworkSHA},
		Bin:   binRel, App: appRel, TeamID: teamID, Catalogue: Catalogue}}
}
