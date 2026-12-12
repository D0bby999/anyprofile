// SPDX-License-Identifier: AGPL-3.0-or-later

package mobile

import (
	"context"
	"sync"

	"github.com/D0bby999/anyprofile/internal/apperr"
	"github.com/D0bby999/anyprofile/internal/engine"
	"github.com/D0bby999/anyprofile/internal/mobile/adb"
	"github.com/D0bby999/anyprofile/internal/netproxy"
)

type MultiDriver interface {
	Driver
	Drivers() []Driver
	DefaultDriver() string
	SetDefaultDriver(name string) error
	DriverFor(name string) Driver
	SupportsDriver(name string) bool
}

type MuxDriver struct {
	mu      sync.RWMutex
	order   []string
	byName  map[string]Driver
	def     string
	running map[string]string
}

func NewMux(defaultDriver string, drivers ...Driver) *MuxDriver {
	m := &MuxDriver{
		byName:  make(map[string]Driver, len(drivers)),
		running: make(map[string]string),
	}
	for _, d := range drivers {
		if d == nil {
			continue
		}
		name := d.Name()
		if _, dup := m.byName[name]; dup {
			continue
		}
		m.order = append(m.order, name)
		m.byName[name] = d
	}
	if _, ok := m.byName[defaultDriver]; ok {
		m.def = defaultDriver
	} else if len(m.order) > 0 {
		m.def = m.order[0]
	}
	return m
}

func (m *MuxDriver) Name() string {
	m.mu.RLock()
	defer m.mu.RUnlock()
	return m.def
}

func (m *MuxDriver) DefaultDriver() string { return m.Name() }

func (m *MuxDriver) Drivers() []Driver {
	m.mu.RLock()
	defer m.mu.RUnlock()
	out := make([]Driver, 0, len(m.order))
	for _, name := range m.order {
		out = append(out, m.byName[name])
	}
	return out
}

func (m *MuxDriver) DriverFor(name string) Driver {
	m.mu.RLock()
	defer m.mu.RUnlock()
	if d, ok := m.byName[name]; ok {
		return d
	}
	return nil
}

func (m *MuxDriver) SupportsDriver(name string) bool {
	return m.DriverFor(name) != nil
}

func (m *MuxDriver) SetDefaultDriver(name string) error {
	m.mu.Lock()
	defer m.mu.Unlock()
	if _, ok := m.byName[name]; !ok {
		return apperr.Newf("mobile_engine_unknown", "unknown mobile engine %q", name)
	}
	m.def = name
	return nil
}

func (m *MuxDriver) current() Driver {
	m.mu.RLock()
	defer m.mu.RUnlock()
	return m.byName[m.def]
}

func (m *MuxDriver) forDevice(d Device) (Driver, error) {
	m.mu.RLock()
	name := d.Driver
	if name == "" {
		name = m.def
	}
	drv := m.byName[name]
	m.mu.RUnlock()
	if drv == nil {
		return nil, apperr.Newf("mobile_engine_unknown", "mobile engine %q is not available on this computer", name)
	}
	return drv, nil
}

func (m *MuxDriver) forRunning(id string) Driver {
	m.mu.RLock()
	name := m.running[id]
	drv := m.byName[name]
	if drv == nil {
		drv = m.byName[m.def]
	}
	m.mu.RUnlock()
	return drv
}

func (m *MuxDriver) track(id, driverName string, run Run) Run {
	m.mu.Lock()
	m.running[id] = driverName
	m.mu.Unlock()
	done := make(chan struct{})
	go func() {
		if run.Done != nil {
			<-run.Done
		}
		m.mu.Lock()
		if m.running[id] == driverName {
			delete(m.running, id)
		}
		m.mu.Unlock()
		close(done)
	}()
	return Run{Launch: run.Launch, Done: done}
}

func (m *MuxDriver) Available() error {
	drv := m.current()
	if drv == nil {
		return apperr.New("mobile_unsupported", "no mobile engine registered")
	}
	return drv.Available()
}

func (m *MuxDriver) Create(ctx context.Context, d Device) (string, string, error) {
	drv, err := m.forDevice(d)
	if err != nil {
		return "", "", err
	}
	return drv.Create(ctx, d)
}

func (m *MuxDriver) Start(ctx context.Context, d Device, o StartOptions) (Run, error) {
	drv, err := m.forDevice(d)
	if err != nil {
		return Run{}, err
	}
	run, err := drv.Start(ctx, d, o)
	if err != nil {
		return Run{}, err
	}
	return m.track(d.ID, drv.Name(), run), nil
}

func (m *MuxDriver) Stop(ctx context.Context, d Device) error {
	drv, err := m.forDevice(d)
	if err != nil {
		return err
	}
	return drv.Stop(ctx, d)
}

func (m *MuxDriver) Delete(ctx context.Context, d Device) error {
	drv, err := m.forDevice(d)
	if err != nil {
		return err
	}
	return drv.Delete(ctx, d)
}

func (m *MuxDriver) Backup(ctx context.Context, d Device, dir string) error {
	drv, err := m.forDevice(d)
	if err != nil {
		return err
	}
	return drv.Backup(ctx, d, dir)
}

func (m *MuxDriver) Restore(ctx context.Context, d Device, dir string) error {
	drv, err := m.forDevice(d)
	if err != nil {
		return err
	}
	return drv.Restore(ctx, d, dir)
}

func (m *MuxDriver) Adopt(ctx context.Context, d Device, l Launch, up *netproxy.Upstream) (Run, error) {
	drv, err := m.forDevice(d)
	if err != nil {
		return Run{}, err
	}
	run, err := drv.Adopt(ctx, d, l, up)
	if err != nil {
		return Run{}, err
	}
	return m.track(d.ID, drv.Name(), run), nil
}

func (m *MuxDriver) ADB(d Device) (adb.Client, bool) {
	drv, err := m.forDevice(d)
	if err != nil {
		return adb.Client{}, false
	}
	ab, ok := drv.(ADBer)
	if !ok {
		return adb.Client{}, false
	}
	return ab.ADB(d)
}

func (m *MuxDriver) Show(ctx context.Context, d Device) error {
	drv, err := m.forDevice(d)
	if err != nil {
		return err
	}
	sh, ok := drv.(Shower)
	if !ok {
		return apperr.New("mobile_show_unsupported", "this mobile engine cannot reopen its window")
	}
	return sh.Show(ctx, d)
}

func (m *MuxDriver) Reset(ctx context.Context, d Device, mode string) error {
	drv, err := m.forDevice(d)
	if err != nil {
		return err
	}
	r, ok := drv.(Resetter)
	if !ok {
		return apperr.New("mobile_reset_unsupported", "this mobile engine does not support reset")
	}
	return r.Reset(ctx, d, mode)
}

func (m *MuxDriver) Pause(id string) error {
	if p, ok := m.forRunning(id).(Pauser); ok {
		return p.Pause(id)
	}
	return nil
}

func (m *MuxDriver) Resume(id string) error {
	if p, ok := m.forRunning(id).(Pauser); ok {
		return p.Resume(id)
	}
	return nil
}

func (m *MuxDriver) Paused(id string) bool {
	if p, ok := m.forRunning(id).(Pauser); ok {
		return p.Paused(id)
	}
	return false
}

func (m *MuxDriver) Windowed(id string) bool {
	if p, ok := m.forRunning(id).(Pauser); ok {
		return p.Windowed(id)
	}
	return true
}

func (m *MuxDriver) Hide(id string) {
	if h, ok := m.forRunning(id).(interface{ Hide(string) }); ok {
		h.Hide(id)
	}
}

func (m *MuxDriver) installer() Installer {
	if in, ok := m.current().(Installer); ok {
		return in
	}
	for _, d := range m.Drivers() {
		if in, ok := d.(Installer); ok {
			return in
		}
	}
	return nil
}

func (m *MuxDriver) InstallStatus() InstallStatus {
	if in := m.installer(); in != nil {
		return in.InstallStatus()
	}
	return InstallStatus{}
}

func (m *MuxDriver) Install(ctx context.Context, progress func(engine string, done, total int64)) error {
	in := m.installer()
	if in == nil {
		return apperr.New("mobile_nothing_to_install", "this computer has nothing to download for mobile devices")
	}
	return in.Install(ctx, progress)
}

func (m *MuxDriver) OfferRuntime(rs []engine.Release) error {
	var firstErr error
	for _, d := range m.Drivers() {
		if o, ok := d.(RuntimeOfferer); ok {
			if err := o.OfferRuntime(rs); err != nil && firstErr == nil {
				firstErr = err
			}
		}
	}
	return firstErr
}

func (m *MuxDriver) PhysicalDiskBytes(d Device) int64 {
	drv, err := m.forDevice(d)
	if err != nil {
		return 0
	}
	if sz, ok := drv.(interface{ PhysicalDiskBytes(Device) int64 }); ok {
		return sz.PhysicalDiskBytes(d)
	}
	return 0
}

func (m *MuxDriver) DropRAM(d Device) {
	if drv, err := m.forDevice(d); err == nil {
		if r, ok := drv.(interface{ DropRAM(Device) }); ok {
			r.DropRAM(d)
		}
	}
}

func (m *MuxDriver) Metrics(id string) Metrics {
	if mt, ok := m.forRunning(id).(interface{ Metrics(string) Metrics }); ok {
		return mt.Metrics(id)
	}
	return Metrics{}
}

func (m *MuxDriver) CloneDevice(ctx context.Context, src, dst Device, resetGoogleIDs bool) (string, string, error) {
	drv, err := m.forDevice(src)
	if err != nil {
		return "", "", err
	}
	cl, ok := drv.(interface {
		CloneDevice(context.Context, Device, Device, bool) (string, string, error)
	})
	if !ok {
		return "", "", apperr.New("mobile_clone_unsupported", "cloning is not supported by this mobile engine")
	}
	return cl.CloneDevice(ctx, src, dst, resetGoogleIDs)
}

func (m *MuxDriver) SetFastStart(on bool) {
	for _, d := range m.Drivers() {
		if f, ok := d.(interface{ SetFastStart(bool) }); ok {
			f.SetFastStart(on)
		}
	}
}

func (m *MuxDriver) SetPerfMode(mode string) {
	for _, d := range m.Drivers() {
		if f, ok := d.(interface{ SetPerfMode(string) }); ok {
			f.SetPerfMode(mode)
		}
	}
}

func (m *MuxDriver) SetFocusAudio(on bool) {
	for _, d := range m.Drivers() {
		if f, ok := d.(interface{ SetFocusAudio(bool) }); ok {
			f.SetFocusAudio(on)
		}
	}
}

func (m *MuxDriver) SetKeepRunning(id string, on bool) {
	if f, ok := m.forRunning(id).(interface{ SetKeepRunning(string, bool) }); ok {
		f.SetKeepRunning(id, on)
	}
}
