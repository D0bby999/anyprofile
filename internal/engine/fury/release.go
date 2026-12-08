// SPDX-License-Identifier: AGPL-3.0-or-later

package fury

import "github.com/D0bby999/anyprofile/internal/engine"

const Version = "0.4.5"

const (
	teamID    = "JKN8WHX7FS"
	appName   = "Fury.app"
	binRel    = "Fury.app/Contents/MacOS/Fury"
	catalogue = "fury-config"
)

func Builtin() []engine.Release {
	rel := func(version, date, tarSHA, binSHA string) engine.Release {
		return engine.Release{Engine: "fury", Version: version, Chromium: "155.0.8059.39", Platform: "darwin-arm64",
			Date: date, URL: "https://github.com/furyteamtop/fury-antidetect-browser/releases/download/v" + version +
				"/fury-core-" + version + "-macos-arm64.tar.xz",
			SHA256: tarSHA, Files: map[string]string{binRel: binSHA}, Bin: binRel, App: appName, TeamID: teamID,
			Catalogue: catalogue}
	}
	return []engine.Release{
		rel("0.4.5", "2026-10-15", "870332b01650523022969f29662ea08a09e0f0ff80d3385f92ea89c7907cb713",
			"4f36220da85fc0b351ec21addeec09766e4fd3f2402752635340cebe35844767"),
		rel("0.3.5", "2026-10-12", "ac779d2eba94065f0ba649ef33be0a434bc1d0d237b8a772ca9290cc47c9c3c9",
			"bea5757de2048ef95cad9b656905ed3aae05faf6a831563d0228677a9437774b"),
	}
}
