// SPDX-License-Identifier: AGPL-3.0-or-later

//go:build linux

package main

import (
	"encoding/binary"
	"os"
	"path/filepath"
	"syscall"
)

const propDir = "/dev/__properties__"

var sealTargets = map[string]string{
	"ro.boot.verifiedbootstate":   "green",
	"ro.boot.vbmeta.device_state": "locked",
	"ro.boot.flash.locked":        "1",
	"ro.boot.veritymode":          "enforcing",
	"ro.boot.selinux":             "enforcing",
	"ro.boot.warranty_bit":        "0",
	"ro.warranty_bit":             "0",
	"ro.oem_unlock_supported":     "0",
	"sys.oem_unlock_allowed":      "0",
	"ro.boot.serialconsole":       "0",
	"init.svc.console":            "stopped",
	"ro.build.tags":               "release-keys",
	"ro.boot.qemu":                "0",
	"ro.kernel.qemu":              "0",
	// Do not seal ro.debuggable/ro.adb.secure (breaks keyless adbd) or ro.hardware/ro.product.board (breaks A12 init/RanchuHwc).
}

func main() {
	entries, err := os.ReadDir(propDir)
	if err != nil {
		return
	}
	// Only seal real user-profile boots (leave builder/warm userdebug VMs untouched).
	if !isUserBuild(entries) {
		return
	}
	patched := false
	for _, e := range entries {
		if e.IsDir() || e.Name() == "properties_serial" || e.Name() == "property_info" {
			continue
		}
		if patchFile(filepath.Join(propDir, e.Name())) {
			patched = true
		}
	}
	if patched {
		bumpGlobalSerial(filepath.Join(propDir, "properties_serial"))
	}
}

func isUserBuild(entries []os.DirEntry) bool {
	for _, e := range entries {
		if e.IsDir() || e.Name() == "properties_serial" || e.Name() == "property_info" {
			continue
		}
		data, err := os.ReadFile(filepath.Join(propDir, e.Name()))
		if err != nil {
			continue
		}
		if v, ok := readPropInArea(data, "ro.build.type"); ok {
			return v == "user"
		}
	}
	return false
}

func patchFile(path string) bool {
	f, err := os.OpenFile(path, os.O_RDWR, 0)
	if err != nil {
		return false
	}
	defer f.Close()
	st, err := f.Stat()
	if err != nil || st.Size() < propAreaHdrSize {
		return false
	}
	mem, err := syscall.Mmap(int(f.Fd()), 0, int(st.Size()), syscall.PROT_READ|syscall.PROT_WRITE, syscall.MAP_SHARED)
	if err != nil {
		return false
	}
	defer syscall.Munmap(mem)
	if _, err := validPropArea(mem); err != nil {
		return false
	}
	changed := false
	for k, v := range sealTargets {
		if ok, _ := patchPropInArea(mem, k, v); ok {
			changed = true
		}
	}
	return changed
}

func bumpGlobalSerial(path string) {
	f, err := os.OpenFile(path, os.O_RDWR, 0)
	if err != nil {
		return
	}
	defer f.Close()
	st, err := f.Stat()
	if err != nil || st.Size() < propAreaHdrSize {
		return
	}
	mem, err := syscall.Mmap(int(f.Fd()), 0, int(st.Size()), syscall.PROT_READ|syscall.PROT_WRITE, syscall.MAP_SHARED)
	if err != nil {
		return
	}
	defer syscall.Munmap(mem)
	if _, err := validPropArea(mem); err != nil {
		return
	}
	s := binary.LittleEndian.Uint32(mem[4:8])
	binary.LittleEndian.PutUint32(mem[4:8], s+1)
}
