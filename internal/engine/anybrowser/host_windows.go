// SPDX-License-Identifier: AGPL-3.0-or-later

package anybrowser

import (
	"bytes"
	"os"
	"path/filepath"
	"unsafe"

	"golang.org/x/sys/windows"
)

var procGlobalMemoryStatusEx = windows.NewLazySystemDLL("kernel32.dll").NewProc("GlobalMemoryStatusEx")

type memoryStatusEx struct {
	Length               uint32
	MemoryLoad           uint32
	TotalPhys            uint64
	AvailPhys            uint64
	TotalPageFile        uint64
	AvailPageFile        uint64
	TotalVirtual         uint64
	AvailVirtual         uint64
	AvailExtendedVirtual uint64
}

func hostMemBytes() uint64 {
	m := memoryStatusEx{Length: uint32(unsafe.Sizeof(memoryStatusEx{}))}
	if r, _, _ := procGlobalMemoryStatusEx.Call(uintptr(unsafe.Pointer(&m))); r == 0 {
		return 0
	}
	return m.TotalPhys
}

func versionManifest(chromium string) []byte {
	return []byte(`<?xml version='1.0' encoding='UTF-8' standalone='yes'?>
<assembly xmlns='urn:schemas-microsoft-com:asm.v1' manifestVersion='1.0'>
  <assemblyIdentity
      name='` + chromium + `'
      version='` + chromium + `'
      type='win32'/>
  <file name='chrome_elf.dll'/>
</assembly>
`)
}

func completeApp(app, chromium string) error {
	want := versionManifest(chromium)
	p := filepath.Join(app, chromium+".manifest")
	if b, err := os.ReadFile(p); err == nil && bytes.Equal(b, want) {
		return nil
	}
	return os.WriteFile(p, want, 0o644)
}
