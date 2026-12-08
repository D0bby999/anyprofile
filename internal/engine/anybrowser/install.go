// SPDX-License-Identifier: AGPL-3.0-or-later

package anybrowser

import (
	"context"
	"fmt"
	"os"
	"path/filepath"

	"github.com/D0bby999/anyprofile/internal/engine"
)

func (a *AnyBrowser) dir(version string) string { return a.dirs.Engine(a.ID(), version) }

func (a *AnyBrowser) SetCatalog(c *engine.Catalog) { a.cat = c }

func (a *AnyBrowser) Releases() []engine.Release { return a.cat.For(a.ID()) }

func (a *AnyBrowser) release(version string) (engine.Release, error) {
	r, ok := a.cat.Find(a.ID(), version)
	if !ok {
		return r, fmt.Errorf("%w: %s %s", engine.ErrUnknownRelease, a.ID(), version)
	}
	return r, nil
}

func (a *AnyBrowser) AppPath() string {
	return filepath.Join(a.dir(a.pinned.Version), filepath.FromSlash(a.pinned.App))
}

func (a *AnyBrowser) Complete() error { return completeApp(a.AppPath(), a.pinned.Chromium) }

func (a *AnyBrowser) Status(ctx context.Context, version string) engine.Status {
	r, err := a.release(version)
	if err != nil {
		return engine.Status{Version: engine.Version{Engine: a.ID(), Version: version}, Problem: err.Error()}
	}
	a.mu.Lock()
	defer a.mu.Unlock()
	return engine.CheckInstalled(r, a.dir(version), func(dir string) error {
		return completeApp(filepath.Join(dir, r.App), r.Chromium)
	})
}

func (a *AnyBrowser) Install(ctx context.Context, version string, progress engine.Progress) error {
	r, err := a.release(version)
	if err != nil {
		return err
	}
	a.installMu.Lock()
	defer a.installMu.Unlock()
	a.mu.Lock()
	defer a.mu.Unlock()
	return a.install(ctx, r, progress)
}

func (a *AnyBrowser) InstallIfMissing(ctx context.Context, version string) (bool, error) {
	r, err := a.release(version)
	if err != nil {
		return false, err
	}
	a.installMu.Lock()
	defer a.installMu.Unlock()
	if _, err := os.Lstat(a.dir(version)); !os.IsNotExist(err) {
		return false, err
	}
	if err := a.install(ctx, r, nil); err != nil {
		return false, err
	}
	return true, nil
}

func (a *AnyBrowser) install(ctx context.Context, r engine.Release, progress engine.Progress) error {
	return engine.InstallRelease(ctx, r, a.dir(r.Version), progress, func(tree string) error {
		app := filepath.Join(tree, r.App)
		if r.TeamID != "" {
			if err := engine.VerifyCodesign(app, r.TeamID); err != nil {
				return err
			}
		}
		return completeApp(app, r.Chromium)
	})
}

func (a *AnyBrowser) Remove(version string) error {
	if _, err := a.release(version); err != nil {
		return err
	}
	a.installMu.Lock()
	defer a.installMu.Unlock()
	a.mu.Lock()
	defer a.mu.Unlock()
	return os.RemoveAll(a.dir(version))
}

func (a *AnyBrowser) CleanStale() error {
	a.installMu.Lock()
	defer a.installMu.Unlock()
	return engine.CleanStaging(filepath.Dir(a.dir(a.pinned.Version)))
}
