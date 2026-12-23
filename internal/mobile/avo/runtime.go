// SPDX-License-Identifier: AGPL-3.0-or-later

//go:build darwin || windows

package avo

import (
	"encoding/binary"
	"fmt"
	"io"
	"os"
	"path/filepath"
	"runtime"
	"strings"

	"github.com/D0bby999/anyprofile/internal/apperr"
)

type Runtime struct {
	Root         string
	VMM          string
	View         string
	ADB          string
	GfxstreamDir string
	ProfilesDir  string
	LayersDir    string
	ImageVersion string
	ImageDir     string
}

var (
	errRuntimeMissing = apperr.New("anymobile_runtime_missing", "the Metal Mobile runtime (avo) is not staged")
	errImageMissing   = apperr.New("anymobile_image_missing", "the Cuttlefish Android image is missing")
)

func RootFor(qemuRuntimeDir string) string {
	if env := strings.TrimSpace(os.Getenv("ANYPROFILE_AVO_DIR")); env != "" {
		return env
	}
	return filepath.Join(filepath.Dir(qemuRuntimeDir), "avo")
}

func Staged(avoRoot string) bool {
	_, err := Locate(avoRoot)
	return err == nil
}

func exeName(base string) string {
	if runtime.GOOS == "windows" {
		return base + ".exe"
	}
	return base
}

func gfxstreamLibName() string {
	if runtime.GOOS == "windows" {
		return "gfxstream_backend.dll"
	}
	return "libgfxstream_backend.dylib"
}

func Locate(avoRoot string) (Runtime, error) {
	vmmBin := exeName("anyprofile-vmm")
	engRoot := avoRoot
	if exists(filepath.Join(avoRoot, "engine", "bin", vmmBin)) {
		engRoot = filepath.Join(avoRoot, "engine")
	}
	r := Runtime{
		Root:         avoRoot,
		VMM:          filepath.Join(engRoot, "bin", vmmBin),
		View:         bundledOrEngineView(engRoot),
		ADB:          filepath.Join(engRoot, "bin", exeName("adb")),
		GfxstreamDir: filepath.Join(engRoot, "gfxstream"),
		ProfilesDir:  filepath.Join(engRoot, "profiles"),
		LayersDir:    filepath.Join(engRoot, "layers"),
	}
	for _, p := range []string{
		r.VMM,
		r.View,
		r.ADB,
		filepath.Join(r.GfxstreamDir, "lib64", gfxstreamLibName()),
	} {
		if !exists(p) {
			return r, errRuntimeMissing
		}
	}
	b, err := os.ReadFile(filepath.Join(avoRoot, "image", "current"))
	ver := strings.TrimSpace(string(b))
	if err != nil || ver == "" || strings.ContainsAny(ver, `/\`) || ver == "." || ver == ".." {
		return r, errImageMissing
	}
	r.ImageVersion = ver
	r.ImageDir = filepath.Join(avoRoot, "image", ver)
	if err := validateImage(r.ImageDir); err != nil {
		return r, errImageMissing
	}
	return r, nil
}

func validateImage(dir string) error {
	for _, name := range []string{"boot.img", "vendor_boot.img", "super.img", "userdata.img", "vbmeta.img", "init_boot.img"} {
		info, err := os.Lstat(filepath.Join(dir, name))
		if name == "init_boot.img" && os.IsNotExist(err) {
			// Android 12 can carry the generic ramdisk in boot.img instead.
			boot, err := os.Open(filepath.Join(dir, "boot.img"))
			if err != nil {
				return err
			}
			defer boot.Close()
			var header [16]byte
			if _, err := io.ReadFull(boot, header[:]); err == nil && string(header[:8]) == "ANDROID!" && binary.LittleEndian.Uint32(header[12:]) != 0 {
				continue
			}
		}
		if err != nil || !info.Mode().IsRegular() || info.Size() == 0 {
			return fmt.Errorf("Android image missing or invalid: %s", name)
		}
	}
	return nil
}

func bundledOrEngineView(engRoot string) string {
	viewBin := exeName("anyprofile-view")
	if exe, err := os.Executable(); err == nil {
		if runtime.GOOS == "windows" {
			bundled := filepath.Join(filepath.Dir(exe), viewBin)
			if exists(bundled) {
				return bundled
			}
		} else {
			bundled := filepath.Join(filepath.Dir(exe), "..", "Resources", viewBin)
			if exists(bundled) {
				return bundled
			}
		}
	}
	return filepath.Join(engRoot, "bin", viewBin)
}

func exists(p string) bool {
	_, err := os.Stat(p)
	return err == nil
}
