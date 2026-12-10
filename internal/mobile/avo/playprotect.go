// SPDX-License-Identifier: AGPL-3.0-or-later

//go:build darwin || windows

package avo

import "github.com/D0bby999/anyprofile/internal/mobile/vm"

const (
	complianceStatusUncertified = vm.ComplianceStatusUncertified
	complianceStatusCertified   = vm.ComplianceStatusCertified
)

func parseComplianceStatus(raw []byte) (uint64, bool) {
	_, status, ok := vm.ParsePlayProtectCompliance(raw)
	return status, ok
}
