// SPDX-License-Identifier: AGPL-3.0-or-later

package anybrowser

import (
	"os"
	"strings"
)

const (
	Version  = "0.5.1.159"
	Chromium = "159.0.8154.34"

	releaseDate         = "2026-12-10"
	legacyGoogleKeyEnv  = false
	platform            = "windows"
	hostPlat            = "windows-amd64"
	teamID              = ""
	personaID           = "anybrowser-windows"
	setsTZ              = false
	// Windows PrefHashStore resets external edits to default_content_setting_values.geolocation.
	supportsGeolocation = false

	previousVersion      = ""
	previousChromium     = ""
	previousDate         = ""
	previousZipName      = ""
	previousZipSHA256    = ""
	previousBinarySHA256 = ""
	previousFrameworkSHA = ""
	previousAppRel       = ""
	previousBinRel       = ""
	previousFrameworkRel = ""

	zipName       = "anybrowser-159.0.8154.34-windows-x64.zip"
	engineTag     = "engine-anybrowser-0.5.1.159"
	defaultZipURL = "https://github.com/D0bby999/anyprofile/releases/download/" + engineTag + "/" + zipName
	zipSHA256     = "2187829e8c09f2d7a6f534ef258cd1c3644fb258b6c436b08b6aed8ae5dd7f4e"
	binarySHA256  = "c6a80ac245948590aaaecc29bb841e497c4528669273dd819d066e6f0b832143"
	frameworkSHA  = "5e3192ce146dd89c78ce89d7d4b4e02da33b53d98c930f016d89d96e551da5fa"

	rootDir      = "anybrowser-159.0.8154.34-windows-x64"
	appRel       = rootDir
	binRel       = rootDir + "/chrome.exe"
	frameworkRel = rootDir + "/chrome.dll"
)

var zipURL = defaultZipURL

func init() {
	if v := strings.TrimSpace(os.Getenv("ANYPROFILE_ANYBROWSER_URL")); v != "" {
		zipURL = v
	}
}
