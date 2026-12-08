// SPDX-License-Identifier: AGPL-3.0-or-later

package main

import "github.com/D0bby999/anyprofile/internal/secrets"

const keyService, keyAccount = "dev.anyprofile.release-key", "release"

func loadSeed() ([]byte, error)  { return secrets.Keychain{}.Get(keyService, keyAccount) }
func saveSeed(seed []byte) error { return secrets.Keychain{}.Set(keyService, keyAccount, seed) }
