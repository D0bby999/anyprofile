// SPDX-License-Identifier: AGPL-3.0-or-later

package main

import (
	"github.com/D0bby999/anyprofile/internal/service"
	"github.com/D0bby999/anyprofile/internal/store"
	"github.com/wailsapp/wails/v2/pkg/runtime"
)

func (a *App) PickAPKFile() (string, error) {
	if err := a.ready(); err != nil {
		return "", err
	}
	return runtime.OpenFileDialog(a.ctx, runtime.OpenDialogOptions{
		Title: apkDialogTitle[a.svc.Language()],
		Filters: []runtime.FileFilter{
			{DisplayName: "Android apps (*.apk, *.apks, *.xapk, *.apkm)", Pattern: "*.apk;*.apks;*.xapk;*.apkm"},
		},
	})
}

func (a *App) ListAPKs() ([]store.MobileAPK, error) {
	if err := a.ready(); err != nil {
		return nil, err
	}
	return a.svc.ListAPKs()
}

func (a *App) InspectAPK(path string) (service.APKInspect, error) {
	if err := a.ready(); err != nil {
		return service.APKInspect{}, err
	}
	return a.svc.InspectAPK(a.ctx, path)
}

func (a *App) AddAPK(in service.APKInput) (store.MobileAPK, error) {
	if err := a.ready(); err != nil {
		return store.MobileAPK{}, err
	}
	return a.svc.AddAPK(a.ctx, in)
}

func (a *App) LaunchAPK(pkg, deviceID string) error {
	return a.must(func() error { return a.svc.LaunchAPK(a.ctx, pkg, deviceID) })
}

func (a *App) SetAPKOrientation(pkg, orientation string) error {
	return a.must(func() error { return a.svc.SetAPKOrientation(pkg, orientation) })
}

func (a *App) UpdateAPK(in service.APKUpdate) (store.MobileAPK, error) {
	if err := a.ready(); err != nil {
		return store.MobileAPK{}, err
	}
	return a.svc.UpdateAPK(a.ctx, in)
}

func (a *App) SetAPKDevice(pkg, deviceID string) error {
	return a.must(func() error { return a.svc.SetAPKDevice(pkg, deviceID) })
}

func (a *App) CreateAPKShortcut(pkg string) (string, error) {
	if err := a.ready(); err != nil {
		return "", err
	}
	return a.svc.CreateAPKShortcut(pkg)
}

func (a *App) ListTrashedAPKs() ([]store.MobileAPK, error) {
	if err := a.ready(); err != nil {
		return nil, err
	}
	return a.svc.ListTrashedAPKs()
}

func (a *App) TrashAPK(pkg string) error {
	return a.must(func() error { return a.svc.TrashAPK(a.ctx, pkg) })
}

func (a *App) RestoreAPK(pkg string) error {
	return a.must(func() error { return a.svc.RestoreAPK(pkg) })
}

func (a *App) PurgeAPK(pkg string) error {
	return a.must(func() error { return a.svc.PurgeAPK(a.ctx, pkg) })
}

func (a *App) DeleteAPK(pkg string, uninstall bool) error {
	return a.must(func() error { return a.svc.DeleteAPK(a.ctx, pkg, uninstall) })
}

func (a *App) OpenAPKStore(req service.APKStoreRequest) error {
	return a.must(func() error { return a.svc.OpenAPKStore(a.ctx, req) })
}

func (a *App) InstallStoreAPK(in service.APKStoreInstallInput) (store.MobileAPK, error) {
	if err := a.ready(); err != nil {
		return store.MobileAPK{}, err
	}
	return a.svc.InstallStoreAPK(a.ctx, in)
}

func (a *App) SearchAPKStore(query, proxyID string) ([]service.APKStoreApp, error) {
	if err := a.ready(); err != nil {
		return nil, err
	}
	return a.svc.SearchAPKStore(a.ctx, query, proxyID)
}

func (a *App) ListUncatalogedAPKs(deviceID string) ([]service.UncatalogedAPK, error) {
	if err := a.ready(); err != nil {
		return nil, err
	}
	return a.svc.ListUncatalogedAPKs(a.ctx, deviceID)
}

func (a *App) ImportInstalledAPK(in service.APKImportInput) (store.MobileAPK, error) {
	if err := a.ready(); err != nil {
		return store.MobileAPK{}, err
	}
	return a.svc.ImportInstalledAPK(a.ctx, in)
}

func (a *App) DownloadAPKFromURL(rawURL, proxyID string) (service.APKInspect, error) {
	if err := a.ready(); err != nil {
		return service.APKInspect{}, err
	}
	return a.svc.DownloadAPKFromURL(a.ctx, rawURL, proxyID)
}

func (a *App) CloseAPK(pkg string, stopHost bool) error {
	return a.must(func() error { return a.svc.CloseAPK(a.ctx, pkg, stopHost) })
}

func (a *App) APKHostStatus() (service.APKHostInfo, error) {
	if err := a.ready(); err != nil {
		return service.APKHostInfo{}, err
	}
	return a.svc.APKHostStatus(), nil
}

func (a *App) APKHostConfig() (service.APKHostConfig, error) {
	if err := a.ready(); err != nil {
		return service.APKHostConfig{}, err
	}
	return a.svc.APKHostConfig(), nil
}

func (a *App) UpdateAPKHostConfig(cfg service.APKHostConfig) (service.APKHostConfig, error) {
	if err := a.ready(); err != nil {
		return service.APKHostConfig{}, err
	}
	return a.svc.UpdateAPKHostConfig(a.ctx, cfg)
}

func (a *App) CloneAPKToMobile(pkg, baseName string, count int, withGMS bool, mode string, autoProxy bool) ([]store.MobileDevice, error) {
	if err := a.ready(); err != nil {
		return nil, err
	}
	return a.svc.CloneAPKToMobile(a.ctx, pkg, baseName, count, withGMS, mode, autoProxy)
}

func (a *App) ListAPKAccounts(pkg string) ([]service.APKAccountRow, error) {
	if err := a.ready(); err != nil {
		return nil, err
	}
	return a.svc.ListAPKAccounts(pkg)
}

func (a *App) ListTrashedAPKAccounts() ([]service.APKAccountRow, error) {
	if err := a.ready(); err != nil {
		return nil, err
	}
	return a.svc.ListTrashedAPKAccounts()
}

func (a *App) TrashAPKAccount(id string) error {
	return a.must(func() error { return a.svc.TrashAPKAccount(a.ctx, id) })
}

func (a *App) RestoreAPKAccount(id string) error {
	return a.must(func() error { return a.svc.RestoreAPKAccount(id) })
}

func (a *App) PurgeAPKAccount(id string) error {
	return a.must(func() error { return a.svc.PurgeAPKAccount(a.ctx, id) })
}

func (a *App) DeleteAPKAccount(id string) error {
	return a.must(func() error { return a.svc.DeleteAPKAccount(a.ctx, id) })
}

func (a *App) StopAPKHost() error {
	return a.must(func() error { return a.svc.StopAPKHost(a.ctx) })
}

func (a *App) CompactAPKHostDisk() (service.CompactDiskResult, error) {
	if err := a.ready(); err != nil {
		return service.CompactDiskResult{}, err
	}
	return a.svc.CompactAPKHostDisk(a.ctx)
}

func (a *App) FixAPKHostPlayProtect() error {
	return a.must(func() error { return a.svc.FixAPKHostPlayProtect(a.ctx) })
}

func (a *App) ClearAPKCache(pkg string) error {
	return a.must(func() error { return a.svc.ClearAPKCache(a.ctx, pkg) })
}

func (a *App) ClearAPKData(pkg string) error {
	return a.must(func() error { return a.svc.ClearAPKData(a.ctx, pkg) })
}

func (a *App) CheckAPKUpdate(pkg string) (service.APKUpdateCheck, error) {
	if err := a.ready(); err != nil {
		return service.APKUpdateCheck{}, err
	}
	return a.svc.CheckAPKUpdate(a.ctx, pkg)
}

func (a *App) UpgradeAPK(pkg, filePath string) (store.MobileAPK, error) {
	if err := a.ready(); err != nil {
		return store.MobileAPK{}, err
	}
	return a.svc.UpgradeAPK(a.ctx, pkg, filePath)
}
