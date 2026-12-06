// SPDX-License-Identifier: AGPL-3.0-or-later

//go:build windows

package avo

import (
	"os"
	"syscall"
	"unsafe"

	"github.com/D0bby999/anyprofile/internal/apperr"
	"golang.org/x/sys/windows"
)

var (
	modKernel32             = windows.NewLazySystemDLL("kernel32.dll")
	procGetCompressedSizeW  = modKernel32.NewProc("GetCompressedFileSizeW")
	modWinHvPlatform        = windows.NewLazySystemDLL("WinHvPlatform.dll")
	procWHvGetCapability    = modWinHvPlatform.NewProc("WHvGetCapability")
	errWHPXDisabled         = apperr.New("whpx_disabled", "Windows Hypervisor Platform is not enabled. Enable it in Windows Features and restart Windows, or switch to LDPlayer 9.")
)

func filePhysicalBytes(path string) int64 {
	ptr, err := syscall.UTF16PtrFromString(path)
	if err != nil {
		return 0
	}
	var high uint32
	low, _, _ := procGetCompressedSizeW.Call(uintptr(unsafe.Pointer(ptr)), uintptr(unsafe.Pointer(&high)))
	if low == 0xFFFFFFFF && high == 0xFFFFFFFF {
		if st, err := os.Stat(path); err == nil {
			return st.Size()
		}
		return 0
	}
	return int64(uint64(high)<<32 | uint64(low))
}

func punchFileHole(f *os.File, offset, length int64) {
	const (
		fsctlSetSparse   = 0x000900C4
		fsctlSetZeroData = 0x000980C8
	)
	h := windows.Handle(f.Fd())
	var ret uint32
	_ = windows.DeviceIoControl(h, fsctlSetSparse, nil, 0, nil, 0, &ret, nil)
	var info struct {
		FileOffset      int64
		BeyondFinalZero int64
	}
	info.FileOffset = offset
	info.BeyondFinalZero = offset + length
	_ = windows.DeviceIoControl(
		h,
		fsctlSetZeroData,
		(*byte)(unsafe.Pointer(&info)),
		uint32(unsafe.Sizeof(info)),
		nil,
		0,
		&ret,
		nil,
	)
}

func terminateProcess(p *os.Process, _ bool) {
	if p != nil {
		_ = p.Kill()
	}
}

func checkHypervisorReady() error {
	if err := modWinHvPlatform.Load(); err != nil {
		return errWHPXDisabled
	}
	var present int32
	var written uint32
	// WHvCapabilityCodeHypervisorPresent = 0
	hr, _, _ := procWHvGetCapability.Call(
		0,
		uintptr(unsafe.Pointer(&present)),
		4,
		uintptr(unsafe.Pointer(&written)),
	)
	if int32(hr) < 0 || present == 0 {
		return errWHPXDisabled
	}
	return nil
}
