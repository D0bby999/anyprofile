// SPDX-License-Identifier: AGPL-3.0-or-later

package mobile

import (
	"context"
	"errors"
	"log/slog"
	"sort"
	"sync"

	"github.com/D0bby999/anyprofile/internal/apperr"
	"github.com/D0bby999/anyprofile/internal/engine"
	"github.com/D0bby999/anyprofile/internal/mobile/adb"
	"github.com/D0bby999/anyprofile/internal/netproxy"
	"github.com/D0bby999/anyprofile/internal/store"
)

type State string

const (
	Stopped      State = "stopped"
	Provisioning State = "provisioning"
	Starting     State = "starting"
	Running      State = "running"
	Stopping     State = "stopping"
	Working      State = "working"
)

type Info struct {
	DeviceID string `json:"deviceId"`
	State    State  `json:"state"`
	Error    string `json:"error,omitempty"`
	ADBPort  int    `json:"adbPort,omitempty"`
	Phase    string `json:"phase,omitempty"`
}

type Device struct {
	ID           string
	Name         string
	Driver       string
	Ref          string
	RAMMB        int
	CPUs         int
	Preset       string
	ScreenW      int
	ScreenH      int
	Density      int
	WithGMS      bool
	IdentityJSON string
	AppMode      bool
	APKPackage   string
	KeepRunning  bool
	NoFocus      bool
}

type StartOptions struct {
	Upstream *netproxy.Upstream
	Timezone string
	Locale   string
	Country  string
	Lat      *float64
	Lon      *float64
	Headless bool
	NoFocus  bool
	Progress func(string)
}

type Launch struct {
	PID          int
	PIDStartTime string
	ADBPort      int
	RelayPort    int
}

type Run struct {
	Launch Launch
	Done   <-chan struct{}
}

type Metrics struct {
	BootMS       int64 `json:"bootMs"`
	StartMS      int64 `json:"startMs"`
	ResetMS      int64 `json:"resetMs"`
	ADBPort      int   `json:"adbPort"`
	Headless     bool  `json:"headless"`
	Actions      int   `json:"actions"`
	LastActionMS int64 `json:"lastActionMs"`
	SnapshotMS   int64 `json:"snapshotMs"`
}

type HostStats struct {
	TotalRAMMB       int64   `json:"totalRamMb"`
	UsedRAMMB        int64   `json:"usedRamMb"`
	AvailableRAMMB   int64   `json:"availableRamMb"`
	CPUPercent       float64 `json:"cpuPercent"`
	CPUCores         int     `json:"cpuCores"`
	RunningDevices   int     `json:"runningDevices"`
	AFKDevices       int     `json:"afkDevices"`
	RecommendedExtra int     `json:"recommendedExtra"`
	EcoMode          bool    `json:"ecoMode"`
	PerfMode         string  `json:"perfMode"`
	FocusAudio       bool    `json:"focusAudio"`
	HotkeysEnabled   bool    `json:"hotkeysEnabled"`
}

type ViewBadge struct {
	Country string `json:"country"`
	Status  string `json:"status"`
	Label   string `json:"label,omitempty"`
}

type ViewInputEvent struct {
	Kind  string  `json:"ev"`
	Phase string  `json:"phase,omitempty"`
	RX    float64 `json:"rx,omitempty"`
	RY    float64 `json:"ry,omitempty"`
	DY    float64 `json:"dy,omitempty"`
	Code  int     `json:"code,omitempty"`
	Down  bool    `json:"down,omitempty"`
	Text  string  `json:"text,omitempty"`
}

type Driver interface {
	Name() string
	Available() error
	Create(ctx context.Context, d Device) (ref, imageVersion string, err error)
	Start(ctx context.Context, d Device, o StartOptions) (Run, error)
	Stop(ctx context.Context, d Device) error
	Delete(ctx context.Context, d Device) error
	Backup(ctx context.Context, d Device, dir string) error
	Restore(ctx context.Context, d Device, dir string) error
	Adopt(ctx context.Context, d Device, l Launch, up *netproxy.Upstream) (Run, error)
}

type ADBer interface {
	ADB(d Device) (adb.Client, bool)
}

type Pauser interface {
	Pause(id string) error
	Resume(id string) error
	Paused(id string) bool
	Windowed(id string) bool
}

type Shower interface {
	Show(ctx context.Context, d Device) error
}

type Resetter interface {
	Reset(ctx context.Context, d Device, mode string) error
}

type Component struct {
	Engine    string `json:"engine"`
	Installed string `json:"installed"`
	Latest    string `json:"latest"`
}

func (c Component) NeedsRuntime(replaceDev bool) bool {
	if c.Installed == "dev" {
		return replaceDev && c.Latest != ""
	}
	return c.Latest != "" && (c.Installed == "" || engine.NewerVersion(c.Latest, c.Installed))
}

type InstallStatus struct {
	Runtime   Component `json:"runtime"`
	Image     Component `json:"image"`
	CanUpdate bool      `json:"canUpdate"`
}

type Installer interface {
	InstallStatus() InstallStatus
	Install(ctx context.Context, progress func(engine string, done, total int64)) error
}

type RuntimeOfferer interface {
	OfferRuntime(rs []engine.Release) error
}

type Launches interface {
	PutMobileLaunch(store.MobileLaunch) error
	DeleteMobileLaunch(deviceID string) error
	ListMobileLaunches() ([]store.MobileLaunch, error)
}

var (
	ErrBusy              = apperr.New("mobile_busy", "the device is starting, stopping or being created; wait for it")
	ErrNotRunning        = apperr.New("mobile_not_running", "open the device first")
	ErrNoClean           = apperr.New("mobile_no_clean_state", "this device has no clean state to restore; back it up or create it again")
	ErrBadReset          = apperr.New("mobile_bad_reset", "reset mode is soft or hard")
	ErrRuntimeInstalling = apperr.New("mobile_runtime_installing", "the Mobile engine is updating; try again when it finishes")
)

type Manager struct {
	drv      Driver
	st       Launches
	log      *slog.Logger
	onChange func(Info)

	mu         sync.Mutex
	devs       map[string]*entry
	installing bool
}

type entry struct {
	info Info
	done <-chan struct{}
}

func NewManager(drv Driver, st Launches, log *slog.Logger, onChange func(Info)) *Manager {
	return &Manager{drv: drv, st: st, log: log, onChange: onChange, devs: map[string]*entry{}}
}

func (m *Manager) Driver() Driver { return m.drv }

func (m *Manager) Info(id string) Info {
	m.mu.Lock()
	defer m.mu.Unlock()
	if e, ok := m.devs[id]; ok {
		return e.info
	}
	return Info{DeviceID: id, State: Stopped}
}

func (m *Manager) List() []Info {
	m.mu.Lock()
	out := make([]Info, 0, len(m.devs))
	for _, e := range m.devs {
		out = append(out, e.info)
	}
	m.mu.Unlock()
	sort.Slice(out, func(i, j int) bool { return out[i].DeviceID < out[j].DeviceID })
	return out
}

func (m *Manager) Running() int {
	m.mu.Lock()
	defer m.mu.Unlock()
	n := 0
	for _, e := range m.devs {
		if e.info.State != Stopped {
			n++
		}
	}
	return n
}

func (m *Manager) set(id string, st State, errText string, done <-chan struct{}) {
	m.mu.Lock()
	e, ok := m.devs[id]
	if !ok {
		e = &entry{}
		m.devs[id] = e
	}
	e.info = Info{DeviceID: id, State: st, Error: errText}
	e.done = done
	info := e.info
	m.mu.Unlock()
	if m.onChange != nil {
		m.onChange(info)
	}
}

func (m *Manager) InstallWhenIdle(fn func() error) error {
	m.mu.Lock()
	for _, e := range m.devs {
		if e.info.State != Stopped {
			m.mu.Unlock()
			return ErrBusy
		}
	}
	if m.installing {
		m.mu.Unlock()
		return ErrBusy
	}
	m.installing = true
	m.mu.Unlock()
	defer func() {
		m.mu.Lock()
		m.installing = false
		m.mu.Unlock()
	}()
	return fn()
}

func (m *Manager) claim(id string, st State) error {
	m.mu.Lock()
	e := m.devs[id]
	if m.installing {
		m.mu.Unlock()
		return ErrRuntimeInstalling
	}
	if e != nil && e.info.State != Stopped {
		m.mu.Unlock()
		return ErrBusy
	}
	info := Info{DeviceID: id, State: st}
	m.devs[id] = &entry{info: info}
	m.mu.Unlock()
	if m.onChange != nil {
		m.onChange(info)
	}
	return nil
}

func (m *Manager) Create(ctx context.Context, d Device) (ref, imageVersion string, err error) {
	if err := m.claim(d.ID, Provisioning); err != nil {
		return "", "", err
	}
	ref, imageVersion, err = m.drv.Create(ctx, d)
	m.set(d.ID, Stopped, errText(err), nil)
	return ref, imageVersion, err
}

func (m *Manager) Start(ctx context.Context, d Device, o StartOptions) error {
	if m.Info(d.ID).State == Running {
		return nil
	}
	if err := m.claim(d.ID, Starting); err != nil {
		return err
	}
	o.Progress = func(phase string) {
		m.mu.Lock()
		e := m.devs[d.ID]
		if e == nil || e.info.State != Starting {
			m.mu.Unlock()
			return
		}
		e.info.Phase = phase
		info := e.info
		m.mu.Unlock()
		if m.onChange != nil {
			m.onChange(info)
		}
	}
	run, err := m.drv.Start(ctx, d, o)
	if err != nil {
		m.set(d.ID, Stopped, errText(err), nil)
		return err
	}
	m.running(d.ID, run)
	return nil
}

func (m *Manager) running(id string, run Run) {
	l := run.Launch
	if err := m.st.PutMobileLaunch(store.MobileLaunch{DeviceID: id, PID: l.PID, PIDStartTime: l.PIDStartTime,
		ADBPort: l.ADBPort, RelayPort: l.RelayPort}); err != nil {
		m.log.Warn("record mobile launch", "device", id, "err", err)
	}
	m.set(id, Running, "", run.Done)
	m.setADBPort(id, l.ADBPort)
	go func() {
		<-run.Done
		m.finish(id, run.Done)
	}()
}

func (m *Manager) setADBPort(id string, port int) {
	m.mu.Lock()
	e, ok := m.devs[id]
	if ok && e.info.State == Running && e.info.ADBPort != port {
		e.info.ADBPort = port
		info := e.info
		m.mu.Unlock()
		if m.onChange != nil {
			m.onChange(info)
		}
		return
	}
	m.mu.Unlock()
}

func (m *Manager) finish(id string, done <-chan struct{}) {
	m.mu.Lock()
	e, ok := m.devs[id]
	if !ok || e.done != done {
		m.mu.Unlock()
		return
	}
	if err := m.st.DeleteMobileLaunch(id); err != nil {
		m.log.Warn("forget mobile launch", "device", id, "err", err)
	}
	e.done = nil
	e.info = Info{DeviceID: id, State: Stopped}
	info := e.info
	m.mu.Unlock()
	if m.onChange != nil {
		m.onChange(info)
	}
}

func (m *Manager) Stop(ctx context.Context, d Device) error {
	m.mu.Lock()
	e, ok := m.devs[d.ID]
	if !ok || e.info.State == Stopped {
		m.mu.Unlock()
		return nil
	}
	if e.info.State != Running {
		m.mu.Unlock()
		return ErrBusy
	}
	done := e.done
	m.mu.Unlock()
	m.set(d.ID, Stopping, "", done)
	if err := m.drv.Stop(ctx, d); err != nil {
		m.set(d.ID, Running, errText(err), done)
		return err
	}
	select {
	case <-done:
		m.finish(d.ID, done)
		return nil
	case <-ctx.Done():
		return ctx.Err()
	}
}

func (m *Manager) Busy(id string, st State, fn func() error) error {
	if err := m.claim(id, st); err != nil {
		return err
	}
	err := fn()
	m.set(id, Stopped, "", nil)
	return err
}

type AdoptDevice struct {
	Device   Device
	Upstream *netproxy.Upstream
}

func (m *Manager) Adopt(ctx context.Context, devs map[string]AdoptDevice) {
	launches, err := m.st.ListMobileLaunches()
	if err != nil {
		m.log.Error("list mobile launches", "err", err)
		return
	}
	for _, l := range launches {
		d, ok := devs[l.DeviceID]
		if ok {
			run, err := m.drv.Adopt(ctx, d.Device, Launch{PID: l.PID, PIDStartTime: l.PIDStartTime,
				ADBPort: l.ADBPort, RelayPort: l.RelayPort}, d.Upstream)
			if err == nil {
				m.running(l.DeviceID, run)
				continue
			}
			m.log.Info("mobile device not adopted", "device", l.DeviceID, "err", err)
		}
		if err := m.st.DeleteMobileLaunch(l.DeviceID); err != nil {
			m.log.Warn("forget mobile launch", "device", l.DeviceID, "err", err)
		}
	}
}

func errText(err error) string {
	if err == nil {
		return ""
	}
	var ae *apperr.Error
	if errors.As(err, &ae) {
		return ae.Msg
	}
	return err.Error()
}
