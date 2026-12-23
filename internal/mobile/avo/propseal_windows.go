// SPDX-License-Identifier: AGPL-3.0-or-later

//go:build windows

package avo

import (
	"bytes"
	"compress/gzip"
	_ "embed"
	"io"
	"os"
)

//go:embed embed/ap-prop-seal-amd64.gz
var propSealGZ []byte

//go:embed embed/vulkan-ranchu-amd64.gz
var vulkanRanchuGZ []byte

const propSealInitRC = `service ap_prop_seal /product/bin/ap-prop-seal
    class core
    user root
    group root
    seclabel u:r:su:s0
    oneshot
    disabled

on post-fs-data
    exec_start ap_prop_seal
`

func extractGZ(gz []byte, dst string, mode os.FileMode) error {
	zr, err := gzip.NewReader(bytes.NewReader(gz))
	if err != nil {
		return err
	}
	defer zr.Close()
	data, err := io.ReadAll(zr)
	if err != nil {
		return err
	}
	return os.WriteFile(dst, data, mode)
}

func extractPropSeal(dst string) error     { return extractGZ(propSealGZ, dst, 0o755) }
func extractVulkanRanchu(dst string) error { return extractGZ(vulkanRanchuGZ, dst, 0o644) }
