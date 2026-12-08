// SPDX-License-Identifier: AGPL-3.0-or-later

package main

import "github.com/D0bby999/anyprofile/internal/secrets"

const furyRuns = true

const bundledConfigRel = "../Resources/fury-config"

func browserCookieKey() func() ([]byte, error) {
	return func() ([]byte, error) {
		return secrets.Keychain{}.Get("Chromium Safe Storage", "Chromium")
	}
}
