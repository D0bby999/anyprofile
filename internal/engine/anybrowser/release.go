// SPDX-License-Identifier: AGPL-3.0-or-later

package anybrowser

import "github.com/D0bby999/anyprofile/internal/engine"

const (
	Catalogue = "f7520eaac2212793d0ed147a82bf52303e77a8b18b91eb9e900c8e56acf0d117"
)

const (
	HostPlatform = platform
	HostPersona  = personaID
)

func Builtin() []engine.Release {
	current := engine.Release{Engine: "anybrowser", Version: Version, Chromium: Chromium, Platform: hostPlat,
		Date: releaseDate, URL: zipURL, SHA256: zipSHA256,
		Files: map[string]string{binRel: binarySHA256, frameworkRel: frameworkSHA},
		Bin:   binRel, App: appRel, TeamID: teamID, Catalogue: Catalogue}
	if previousVersion == "" {
		return []engine.Release{current}
	}
	previous := current
	previous.Version = previousVersion
	previous.Chromium = previousChromium
	previous.Date = previousDate
	previous.URL = "https://github.com/D0bby999/anyprofile/releases/download/engine-anybrowser-" +
		previousVersion + "/" + previousZipName
	previous.SHA256 = previousZipSHA256
	previous.Bin = previousBinRel
	previous.App = previousAppRel
	previous.Files = map[string]string{previousBinRel: previousBinarySHA256}
	previous.Files[previousFrameworkRel] = previousFrameworkSHA
	return []engine.Release{current, previous}
}
