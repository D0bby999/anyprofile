// SPDX-License-Identifier: AGPL-3.0-or-later

// SPDX-License-Identifier: AGPL-3.0-or-later

//go:build !darwin || !cgo

package realtime

// ROIOcr returns ErrOCRUnavailable on non-Darwin or non-cgo builds.
func ROIOcr(rgba []byte, w, h int) ([]string, error) {
	return nil, ErrOCRUnavailable
}
