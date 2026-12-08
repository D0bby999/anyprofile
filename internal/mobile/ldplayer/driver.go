// SPDX-License-Identifier: AGPL-3.0-or-later

package ldplayer

import (
	"context"
	"errors"
	"fmt"
	"log/slog"
	"os"
	"path/filepath"
	"strconv"
	"strings"
	"sync"
	"time"

	"github.com/D0bby999/anyprofile/internal/apperr"
	"github.com/D0bby999/anyprofile/internal/mobile"
	"github.com/D0bby999/anyprofile/internal/mobile/adb"
	"github.com/D0bby999/anyprofile/internal/netproxy"
)

const (
	bootTimeout = 4 * time.Minute
	quitTimeout = time.Minute
	pollEvery   = 3 * time.Second
	tmpPrefs    = "/data/local/tmp/anyprofile-socksprefs.xml"
	backupFile  = "device.ldbk"
)

var tunnelTimeout = 30 * time.Second

type Install struct {
	Dir, Console, ADB string
}

var (
	errMissing = apperr.New("ldplayer_missing", "LDPlayer 9 is not installed on this computer")
	errGone    = apperr.New("mobile_missing", "this device is no longer in LDPlayer; it was deleted there")
)

type Driver struct {
	find    func() (Install, error)
	runtime string
	log     *slog.Logger
	run     runFunc
	poll    time.Duration

	mu    sync.Mutex
	procs map[string]*proc
}

type proc struct {
	name  string
	relay *netproxy.SOCKSRelay
	adb   adb.Client
	stop  chan struct{}
}

func New(runtimeDir string, log *slog.Logger) *Driver {
	return &Driver{find: Find, runtime: runtimeDir, log: log, run: execRun, poll: pollEvery, procs: map[string]*proc{}}
}

func (d *Driver) Name() string { return "ldplayer" }

func (d *Driver) Available() error {
	_, err := d.find()
	return err
}

func instanceName(dev mobile.Device) string {
	if dev.Ref != "" {
		return dev.Ref
	}
	return "ap-" + dev.ID
}

func (d *Driver) console() (console, Install, error) {
	in, err := d.find()
	if err != nil {
		return console{}, in, err
	}
	return console{bin: in.Console, run: d.run}, in, nil
}

func (d *Driver) Create(ctx context.Context, dev mobile.Device) (string, string, error) {
	c, _, err := d.console()
	if err != nil {
		return "", "", err
	}
	name := "ap-" + dev.ID
	if _, ok, err := c.find(ctx, name); err != nil {
		return "", "", err
	} else if !ok {
		if _, err := c.do(ctx, "add", "--name", name); err != nil {
			return "", "", err
		}
	}
	if err := d.modify(ctx, c, name, dev); err != nil {
		c.do(ctx, "remove", "--name", name)
		return "", "", err
	}
	return name, "ldplayer", nil
}

func (d *Driver) modify(ctx context.Context, c console, name string, dev mobile.Device) error {
	_, err := c.do(ctx, "modify", "--name", name, "--cpu", strconv.Itoa(dev.CPUs),
		"--memory", strconv.Itoa(dev.RAMMB), "--resolution", "1080,2400,420", "--root", "1")
	return err
}

func (d *Driver) Start(ctx context.Context, dev mobile.Device, o mobile.StartOptions) (mobile.Run, error) {
	c, inst, err := d.console()
	if err != nil {
		return mobile.Run{}, err
	}
	name := instanceName(dev)
	in, ok, err := c.find(ctx, name)
	if err != nil {
		return mobile.Run{}, err
	}
	if !ok {
		return mobile.Run{}, errGone
	}
	if !in.Started {
		if err := d.modify(ctx, c, name, dev); err != nil {
			return mobile.Run{}, err
		}
	}
	p := &proc{name: name, adb: adb.Client{Bin: inst.ADB, Port: adbPort(in.Index)}, stop: make(chan struct{})}
	if o.Upstream != nil {
		if p.relay, err = netproxy.StartSOCKS(*o.Upstream, 0); err != nil {
			return mobile.Run{}, err
		}
	}
	fail := func(err error) (mobile.Run, error) {
		c.do(context.Background(), "quit", "--name", name)
		if p.relay != nil {
			p.relay.Close()
		}
		p.adb.Disconnect()
		return mobile.Run{}, err
	}
	if _, err := c.do(ctx, "launch", "--name", name); err != nil {
		return fail(err)
	}
	bctx, cancel := context.WithTimeout(ctx, bootTimeout)
	err = p.adb.WaitBoot(bctx, nil)
	cancel()
	if err != nil {
		return fail(err)
	}
	if err := d.network(ctx, p); err != nil {
		return fail(fmt.Errorf("proxy tunnel: %w", err))
	}
	if err := d.locale(ctx, p.adb, o.Timezone, o.Locale); err != nil {
		d.log.Warn("ldplayer locale", "device", dev.ID, "err", err)
	}
	if in, _, err = c.find(ctx, name); err != nil {
		return fail(err)
	}
	return d.track(dev.ID, c, p, in.PID), nil
}

func (d *Driver) network(ctx context.Context, p *proc) error {
	root, err := asRoot(ctx, p.adb)
	if err != nil {
		return err
	}
	if p.relay == nil {
		_, err := p.adb.Shell(ctx, root(tunnelOff()))
		return err
	}
	if err := d.ensureTunnel(ctx, p.adb); err != nil {
		return err
	}
	port := strconv.Itoa(p.relay.Port())
	if _, err := p.adb.Run(ctx, "reverse", "tcp:"+port, "tcp:"+port); err != nil {
		return err
	}
	prefs := filepath.Join(os.TempDir(), "anyprofile-socksprefs-"+port+".xml")
	if err := os.WriteFile(prefs, []byte(tunnelPrefsXML(p.relay.Port())), 0o600); err != nil {
		return err
	}
	defer os.Remove(prefs)
	if _, err := p.adb.Run(ctx, "push", prefs, tmpPrefs); err != nil {
		return err
	}
	if _, err := p.adb.Shell(ctx, root(tunnelSetup(tmpPrefs))); err != nil {
		return err
	}
	select {
	case <-p.relay.Used():
		return nil
	case <-time.After(tunnelTimeout):
		return errors.New("the tunnel app did not connect to AnyProfile's proxy relay")
	case <-ctx.Done():
		return ctx.Err()
	}
}

func asRoot(ctx context.Context, a adb.Client) (func(string) string, error) {
	out, err := a.Shell(ctx, "id -u")
	if err != nil {
		return nil, err
	}
	if strings.TrimSpace(out) == "0" {
		return func(l string) string { return l }, nil
	}
	return func(l string) string { return "su -c '" + l + "'" }, nil
}

func (d *Driver) ensureTunnel(ctx context.Context, a adb.Client) error {
	if out, _ := a.Shell(ctx, "pm path "+tunnelPkg); strings.HasPrefix(out, "package:") {
		return nil
	}
	apk, err := adb.FetchAPK(ctx, d.runtime, "sockstun-"+tunnelVersion+".apk", tunnelURL, tunnelSHA256)
	if err != nil {
		return err
	}
	_, err = a.Run(ctx, "install", "-r", apk)
	return err
}

func (d *Driver) locale(ctx context.Context, a adb.Client, tz, locale string) error {
	var cmds []string
	if tz != "" && mobile.ValidTimezone(tz) {
		cmds = append(cmds, "settings put global auto_time_zone 0", "setprop persist.sys.timezone "+tz,
			"am broadcast -a android.intent.action.TIMEZONE_CHANGED --es time-zone "+tz)
	}
	if locale != "" && mobile.ValidLocale(locale) {
		cmds = append(cmds, "setprop persist.sys.locale "+locale)
	}
	if len(cmds) == 0 {
		return nil
	}
	root, err := asRoot(ctx, a)
	if err != nil {
		return err
	}
	_, err = a.Shell(ctx, root(strings.Join(cmds, "; ")))
	return err
}

func (d *Driver) track(id string, c console, p *proc, pid int) mobile.Run {
	d.mu.Lock()
	d.procs[id] = p
	d.mu.Unlock()
	done := make(chan struct{})
	go func() {
		defer close(done)
		for {
			select {
			case <-p.stop:
			case <-time.After(d.poll):
				ctx, cancel := context.WithTimeout(context.Background(), 30*time.Second)
				up := c.running(ctx, p.name)
				cancel()
				if up {
					continue
				}
			}
			break
		}
		d.mu.Lock()
		if d.procs[id] == p {
			delete(d.procs, id)
		}
		d.mu.Unlock()
		if p.relay != nil {
			p.relay.Close()
		}
		p.adb.Disconnect()
	}()
	l := mobile.Launch{PID: pid, ADBPort: p.adb.Port}
	if p.relay != nil {
		l.RelayPort = p.relay.Port()
	}
	return mobile.Run{Launch: l, Done: done}
}

func (d *Driver) proc(id string) *proc {
	d.mu.Lock()
	defer d.mu.Unlock()
	return d.procs[id]
}

func (d *Driver) ADB(dev mobile.Device) (adb.Client, bool) {
	p := d.proc(dev.ID)
	if p == nil {
		return adb.Client{}, false
	}
	return p.adb, true
}

func (d *Driver) Stop(ctx context.Context, dev mobile.Device) error {
	c, _, err := d.console()
	if err != nil {
		return err
	}
	name := instanceName(dev)
	if _, err := c.do(ctx, "quit", "--name", name); err != nil {
		return err
	}
	deadline := time.Now().Add(quitTimeout)
	for c.running(ctx, name) {
		if time.Now().After(deadline) {
			return errors.New("LDPlayer did not close the device")
		}
		time.Sleep(time.Second)
	}
	return nil
}

func (d *Driver) Delete(ctx context.Context, dev mobile.Device) error {
	c, _, err := d.console()
	if err != nil {
		return err
	}
	name := instanceName(dev)
	if p := d.proc(dev.ID); p != nil {
		close(p.stop)
	}
	if _, ok, err := c.find(ctx, name); err != nil || !ok {
		return err
	}
	if c.running(ctx, name) {
		c.do(ctx, "quit", "--name", name)
	}
	_, err = c.do(ctx, "remove", "--name", name)
	return err
}

func (d *Driver) Backup(ctx context.Context, dev mobile.Device, dir string) error {
	c, _, err := d.console()
	if err != nil {
		return err
	}
	_, err = c.do(ctx, "backup", "--name", instanceName(dev), "--file", filepath.Join(dir, backupFile))
	return err
}

func (d *Driver) Restore(ctx context.Context, dev mobile.Device, dir string) error {
	c, _, err := d.console()
	if err != nil {
		return err
	}
	f := filepath.Join(dir, backupFile)
	if _, err := os.Stat(f); err != nil {
		return fmt.Errorf("the backup is missing %s", backupFile)
	}
	_, err = c.do(ctx, "restore", "--name", instanceName(dev), "--file", f)
	return err
}

func (d *Driver) Adopt(ctx context.Context, dev mobile.Device, l mobile.Launch, up *netproxy.Upstream) (mobile.Run, error) {
	c, inst, err := d.console()
	if err != nil {
		return mobile.Run{}, err
	}
	name := instanceName(dev)
	in, ok, err := c.find(ctx, name)
	if err != nil || !ok || !c.running(ctx, name) {
		return mobile.Run{}, errors.New("the device is not running")
	}
	p := &proc{name: name, adb: adb.Client{Bin: inst.ADB, Port: adbPort(in.Index)}, stop: make(chan struct{})}
	p.adb.Connect(ctx)
	if up != nil {
		reused := false
		if l.RelayPort > 0 {
			if p.relay, err = netproxy.StartSOCKS(*up, l.RelayPort); err == nil {
				port := strconv.Itoa(p.relay.Port())
				if _, err := p.adb.Run(ctx, "reverse", "tcp:"+port, "tcp:"+port); err != nil {
					p.relay.Close()
					return mobile.Run{}, err
				}
				reused = true
			}
		}
		if !reused {
			if p.relay, err = netproxy.StartSOCKS(*up, 0); err != nil {
				return mobile.Run{}, err
			}
			if err := d.network(ctx, p); err != nil {
				p.relay.Close()
				return mobile.Run{}, err
			}
		}
	}
	return d.track(dev.ID, c, p, in.PID), nil
}
