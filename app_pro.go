// SPDX-License-Identifier: AGPL-3.0-or-later

package main

import (
	"context"
	"os"
	"time"

	"github.com/D0bby999/anyprofile/internal/apperr"
	"github.com/D0bby999/anyprofile/internal/pro"
	"github.com/D0bby999/anyprofile/internal/service"
	"github.com/wailsapp/wails/v2/pkg/runtime"
)

const (
	proWaitFor   = 30 * time.Minute
	proWaitEvery = 5 * time.Second
)

func (a *App) proStatus() service.ProStatus {
	st := a.svc.ProStatus()
	a.proMu.Lock()
	st.Waiting = a.proWait != nil
	a.proMu.Unlock()
	return st
}

func (a *App) checkPro() {
	before := a.svc.ProStatus().Version
	st, err := a.svc.ProCheck(context.Background(), false)
	if err != nil {
		a.svc.Log.Warn("pro check", "err", err)
		return
	}
	if st.Version != before && st.Version != "" {
		runtime.EventsEmit(a.ctx, "pro:updated", st.Version)
	}
}

func (a *App) ProStatus() (service.ProStatus, error) {
	if err := a.ready(); err != nil {
		return service.ProStatus{}, err
	}
	return a.proStatus(), nil
}

func (a *App) ProActivate(key string) (service.ProStatus, error) {
	if err := a.ready(); err != nil {
		return service.ProStatus{}, err
	}
	_, err := a.svc.ProActivate(a.ctx, key)
	return a.proStatus(), err
}

func (a *App) ProRedeemGift(code string) (service.ProStatus, error) {
	if err := a.ready(); err != nil {
		return service.ProStatus{}, err
	}
	_, err := a.svc.ProRedeemGift(a.ctx, code)
	return a.proStatus(), err
}

func (a *App) ProCheck() (service.ProStatus, error) {
	if err := a.ready(); err != nil {
		return service.ProStatus{}, err
	}
	_, err := a.svc.ProCheck(a.ctx, true)
	return a.proStatus(), err
}

type purchaseWait struct{ cancel context.CancelFunc }

func (a *App) ProBuy(plan string) error {
	if err := a.ready(); err != nil {
		return err
	}
	u, ref, err := a.svc.ProBuyURL(plan)
	if err != nil {
		return err
	}
	ctx, cancel := context.WithTimeout(context.Background(), proWaitFor)
	w := &purchaseWait{cancel}
	a.proMu.Lock()
	if a.proWait != nil {
		a.proWait.cancel()
	}
	a.proWait = w
	a.proMu.Unlock()
	runtime.BrowserOpenURL(a.ctx, u)
	runtime.EventsEmit(a.ctx, "data:changed", "pro")
	go a.waitForPurchase(ctx, w, ref)
	return nil
}

func (a *App) ProBuyGift() error {
	if err := a.ready(); err != nil {
		return err
	}
	runtime.BrowserOpenURL(a.ctx, a.svc.ProBuyGiftURL())
	return nil
}

func (a *App) waitForPurchase(ctx context.Context, w *purchaseWait, ref string) {
	defer func() {
		w.cancel()
		a.proMu.Lock()
		if a.proWait == w {
			a.proWait = nil
		}
		a.proMu.Unlock()
		runtime.EventsEmit(a.ctx, "data:changed", "pro")
	}()
	tick := time.NewTicker(proWaitEvery)
	defer tick.Stop()
	for {
		select {
		case <-ctx.Done():
			return
		case <-tick.C:
		}
		done, err := a.svc.ProClaim(ctx, ref)
		if err != nil {
			a.svc.Log.Warn("pro claim", "err", err)
		}
		if done {
			runtime.EventsEmit(a.ctx, "pro:activated", a.svc.ProStatus().Version)
			return
		}
	}
}

func (a *App) ProCancelBuy() error {
	a.proMu.Lock()
	if a.proWait != nil {
		a.proWait.cancel()
		a.proWait = nil
	}
	a.proMu.Unlock()
	runtime.EventsEmit(a.ctx, "data:changed", "pro")
	return nil
}

func (a *App) ProDevices() ([]pro.DeviceInfo, error) {
	if err := a.ready(); err != nil {
		return nil, err
	}
	return a.svc.ProDevices()
}

func (a *App) ProRemoveDevice(installID string) error {
	if err := a.ready(); err != nil {
		return err
	}
	return a.svc.ProRemoveDevice(installID)
}

func (a *App) ProDeactivate() error {
	return a.must(func() error {
		ctx, cancel := context.WithTimeout(a.ctx, 15*time.Second)
		defer cancel()
		return a.svc.ProDeactivate(ctx)
	})
}

func (a *App) ProOpenPortal() error {
	return a.must(func() error {
		ctx, cancel := context.WithTimeout(a.ctx, 15*time.Second)
		defer cancel()
		u, err := a.svc.ProPortalURL(ctx)
		if err != nil {
			return err
		}
		runtime.BrowserOpenURL(a.ctx, u)
		return nil
	})
}

func (a *App) ProOpenScripts() error {
	return a.must(func() error {
		dir := a.svc.ProScripts()
		if dir == "" {
			return apperr.New("pro_no_pack", "the Pro pack is not installed yet")
		}
		if _, err := os.Stat(dir); err != nil {
			return err
		}
		return revealFolder(dir)
	})
}

func (a *App) ProAccountStatus() (service.ProAccountStatus, error) {
	if err := a.ready(); err != nil {
		return service.ProAccountStatus{}, err
	}
	return a.svc.ProAccountStatus(a.ctx)
}

func (a *App) ProAccountLogin() (service.ProAccountStatus, error) {
	if err := a.ready(); err != nil {
		return service.ProAccountStatus{}, err
	}
	u, err := a.svc.ProAccountLoginStart()
	if err != nil {
		return service.ProAccountStatus{}, err
	}
	runtime.BrowserOpenURL(a.ctx, u)
	st, err := a.svc.ProAccountLoginWait(a.ctx)
	if err == nil {
		runtime.EventsEmit(a.ctx, "pro:activated", a.svc.ProStatus().Version)
	}
	return st, err
}

func (a *App) ProAccountSignOut() error {
	if err := a.ready(); err != nil {
		return err
	}
	return a.svc.ProAccountSignOut(a.ctx)
}

func (a *App) ProAccountLink(key string) (service.ProAccountStatus, error) {
	if err := a.ready(); err != nil {
		return service.ProAccountStatus{}, err
	}
	return a.svc.ProAccountLink(a.ctx, key)
}

func (a *App) ProAccountDevices() ([]pro.AccountDevice, error) {
	if err := a.ready(); err != nil {
		return nil, err
	}
	return a.svc.ProAccountDevices(a.ctx)
}

func (a *App) ProAccountRemoveDevice(installID string) error {
	if err := a.ready(); err != nil {
		return err
	}
	return a.svc.ProAccountRemoveDevice(a.ctx, installID)
}

func (a *App) ProAccountActivate() (service.ProStatus, error) {
	if err := a.ready(); err != nil {
		return service.ProStatus{}, err
	}
	return a.svc.ProAccountActivate(a.ctx)
}
