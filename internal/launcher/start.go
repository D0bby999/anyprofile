// SPDX-License-Identifier: AGPL-3.0-or-later

package launcher

import (
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"os"
	"path/filepath"
	"runtime"
	"slices"
	"strconv"
	"strings"
	"time"

	"github.com/D0bby999/anyprofile/internal/apperr"
	"github.com/D0bby999/anyprofile/internal/engine"
	"github.com/D0bby999/anyprofile/internal/netproxy"
	"github.com/D0bby999/anyprofile/internal/secrets"
	"github.com/D0bby999/anyprofile/internal/store"
)

func (l *Launcher) start(ctx context.Context, p *proc) error {
	if err := ctx.Err(); err != nil {
		return err
	}
	if l.BeforeStart != nil {
		if err := l.BeforeStart(p.info.ProfileID); err != nil {
			return err
		}
	}
	if err := ctx.Err(); err != nil {
		return err
	}
	prof, err := l.st.GetProfile(p.info.ProfileID)
	if err != nil {
		return err
	}
	if prof.DeletedAt != "" {
		return errors.New("profile is in the trash")
	}
	eng, ok := l.engines[prof.Engine]
	if !ok {
		return fmt.Errorf("engine %q is not available", prof.Engine)
	}
	if err := l.pickVersion(ctx, eng, &prof); err != nil {
		return err
	}
	udd := l.dirs.Profile(prof.ID)
	if err := os.MkdirAll(udd, 0o700); err != nil {
		return err
	}
	if pid := singletonPID(udd); pid != 0 && alive(pid) {
		return apperr.Newf("folder_in_use", "another process (pid %d) already uses this profile's folder; close it first", pid)
	}
	l.cookieGuard(prof, udd)

	var up netproxy.Upstream
	if prof.ProxyID != "" {
		if up, err = l.upstream(prof.ProxyID); err != nil {
			return err
		}
		if p.relay, err = netproxy.StartRelay(up, 0); err != nil {
			return fmt.Errorf("start proxy relay: %w", err)
		}
	}

	var key []byte
	if eng.UsesCookieKey() {
		if key, err = cookieKey(l.sec, prof.ID, udd); err != nil {
			return err
		}
		defer secrets.Wipe(key)
	}
	rt := engine.Runtime{UserDataDir: udd, CDP: prof.CDPNextLaunch, CDPPipe: l.Capture, CookieKey: key}
	if p.relay != nil {
		rt.RelayPort = p.relay.Port()
	}
	onOpen, _ := l.st.GetSetting(store.SettingOnOpen)
	rt.FreshStart = !p.forceRestore && onOpen != "restore"
	hadSession := hasSession(udd)
	for _, id := range prof.Extensions {
		if dir := l.dirs.Extension(id); isDir(dir) {
			rt.Extensions = append(rt.Extensions, dir)
		}
	}
	isHeadless := p.headless || slices.ContainsFunc(l.TestArgs, func(a string) bool { return strings.HasPrefix(a, "--headless") })
	if urls := prof.StartURLs(); len(urls) > 0 && (rt.FreshStart || !hadSession) {
		if isHeadless {
			urls = urls[:1]
		}
		rt.StartURLs = urls
	}
	if err := eng.PrepareProfile(prof, rt); err != nil {
		l.log.Warn("prepare profile", "profile", prof.ID, "err", err)
	}
	spec, err := eng.BuildLaunch(ctx, prof, rt)
	if err != nil {
		return err
	}
	if spec.Warning != "" && l.log != nil {
		l.log.Warn("profile identity clamped for this machine", "profile", prof.ID, "detail", spec.Warning)
	}
	spec.Args = append(spec.Args, l.TestArgs...)
	var headlessW, headlessH int
	if p.headless {
		base, _ := l.st.FingerprintBaseline(prof.ID)
		muteAudio, _ := l.st.GetSetting(store.SettingAgentMuteAudio)
		headlessW, headlessH = headlessWindowSize(l.Screen, baselineScreen(base))
		spec.Args = applyHeadlessArgs(spec.Args, l.Screen, baselineScreen(base), muteAudio != "0")
	}
	if !p.headless && prof.LastOpenAt == "" && l.Screen != nil {
		if area, ok := l.Screen(); ok {
			r := firstWindow(area, l.opening())
			spec.Args = append(spec.Args,
				fmt.Sprintf("--window-size=%d,%d", r.W, r.H),
				fmt.Sprintf("--window-position=%d,%d", r.X, r.Y))
		}
	}
	if err := ctx.Err(); err != nil {
		return err
	}
	front := frontPID()
	pid, wait, conn, err := spawn(spec, udd, filepath.Join(l.dirs.Logs(), "browser-"+prof.ID+".log"))
	if err != nil {
		return err
	}
	started := false
	defer func() {
		if started {
			return
		}
		if conn != nil {
			conn.Close()
		}
		killTree(pid)
		_ = l.st.DeleteLaunch(prof.ID)
		if p.sessionID > 0 {
			_ = l.st.EndSession(p.sessionID)
		}
	}()
	if p.behind && !isHeadless {
		epoch := l.focusEpoch.Load()
		go l.keepBehind(pid, front, 12*time.Second, epoch, p.done)
	}
	p.cdp = conn
	if err := l.waitReady(ctx, udd, pid, wait); err != nil {
		return err
	}
	if p.headless && p.cdp != nil {
		ensureHeadlessMinWindow(ctx, p.cdp, headlessW, headlessH)
	}
	startTime, err := pidStartTime(pid)
	if err != nil {
		return err
	}
	cdp := 0
	if rt.CDP {
		cdp = readDevToolsPort(udd, 5*time.Second)
	}
	if err := l.st.PutLaunch(store.Launch{ProfileID: prof.ID, PID: pid, PIDStartTime: startTime,
		RelayPort: rt.RelayPort, CDPPort: cdp}); err != nil {
		return err
	}
	_ = l.st.MarkOpened(prof.ID)
	sess := store.Session{ProfileID: prof.ID, Engine: prof.Engine, EngineVersion: prof.EngineVersion, ProxyID: prof.ProxyID}
	if err := l.st.StartSession(&sess); err != nil {
		l.log.Warn("start session", "profile", prof.ID, "err", err)
	}
	p.sessionID = sess.ID
	if prof.ProxyID != "" && l.CheckExit != nil && sess.ID > 0 {
		go l.measureExit(prof.ID, sess.ID, up)
	}
	if prof.CDPNextLaunch {
		prof.CDPNextLaunch = false
		_ = l.st.UpdateProfile(prof)
	}
	l.mu.Lock()
	if err := ctx.Err(); err != nil {
		l.mu.Unlock()
		return err
	}
	p.info.PID, p.info.CDPPort, p.started = pid, cdp, time.Now()
	p.lastActive.Store(p.started.UnixNano())
	p.info.State = Running
	info := p.info
	started = true
	headlessAgent := p.headless && p.info.Mode == ModeAgent
	l.mu.Unlock()
	if headlessAgent {
		l.ensureIdleReaper()
	}
	l.onChange(info)
	if !p.behind {
		go l.bringFront(pid)
	}
	if p.cdp != nil {
		go l.capture(prof, eng, p.cdp, p.sessionID)
		go l.quitWithLastWindow(prof.ID, p.cdp)
		if !rt.FreshStart {
			go l.keepTabs(prof.ID, udd, prof.StartURLs(), hadSession, p.cdp)
		}
	}
	go l.watch(p, pid, wait)
	return nil
}

func (l *Launcher) upstream(proxyID string) (netproxy.Upstream, error) {
	px, err := l.st.GetProxy(proxyID)
	if err != nil {
		return netproxy.Upstream{}, fmt.Errorf("proxy: %w", err)
	}
	up := netproxy.Upstream{Scheme: px.Scheme, Host: px.Host, Port: px.Port, Username: px.Username}
	pw, err := l.sec.Get(secrets.ServiceProxy, proxyID)
	switch {
	case err == nil:
		up.Password = string(pw)
	case !errors.Is(err, secrets.ErrNotFound):
		return up, fmt.Errorf("read proxy password: %w", err)
	}
	return up, nil
}

func (l *Launcher) waitReady(ctx context.Context, udd string, pid int, wait <-chan error) error {
	deadline := time.Now().Add(l.readyTimeout)
	for time.Now().Before(deadline) {
		select {
		case <-ctx.Done():
			return ctx.Err()
		case err := <-wait:
			return fmt.Errorf("browser exited during startup (%v); see logs/browser-*.log", err)
		case <-time.After(100 * time.Millisecond):
		}
		if singletonPID(udd) == pid {
			return nil
		}
	}
	return errors.New("browser did not become ready in time")
}

func (l *Launcher) measureExit(profileID string, sessionID int64, up netproxy.Upstream) {
	ctx, cancel := context.WithTimeout(context.Background(), 20*time.Second)
	defer cancel()
	e, err := l.CheckExit(ctx, up)
	msg := ""
	if err != nil {
		msg = err.Error()
		l.log.Warn("exit check", "profile", profileID, "err", msg)
	}
	if err := l.st.SetSessionExit(sessionID, store.Session{ExitIP: e.IP, ExitCountry: e.Country, ExitTZ: e.Timezone,
		ExitError: msg, ExitIP6: e.IPv6, ExitTZ6: e.IPv6Timezone}); err != nil {
		l.log.Warn("save exit", "profile", profileID, "err", err)
	}
	if l.OnData != nil {
		l.OnData("profiles")
	}
}

const bringWait = 6 * time.Second

func (l *Launcher) bringFront(pid int) {
	if frontPID() == 0 {
		activate(pid)
		return
	}
	epoch := l.focusEpoch.Load()
	deadline := time.Now().Add(bringWait)
	for !onCurrentDesktop(pid) {
		if time.Now().After(deadline) || l.focusEpoch.Load() != epoch {
			l.log.Warn("browser window is not on this desktop", "pid", pid)
			activate(pid)
			return
		}
		time.Sleep(50 * time.Millisecond)
	}
	for attempt := 0; attempt < 5; attempt++ {
		if l.focusEpoch.Load() != epoch {
			return
		}
		activate(pid)
		for settled := time.Now().Add(300 * time.Millisecond); time.Now().Before(settled); time.Sleep(20 * time.Millisecond) {
			switch f := frontPID(); {
			case f == pid:
				l.log.Info("browser window raised", "pid", pid, "attempt", attempt+1)
				return
			case attempt > 0 && f != 0 && f != os.Getpid():
				return
			}
		}
	}
	l.log.Warn("browser window stayed behind", "pid", pid)
}

func (l *Launcher) keepBehind(pid, front int, d time.Duration, epoch int64, done <-chan struct{}) {
	if front == 0 || front == pid {
		return
	}
	end := time.Now().Add(d)
	for range 8 {
		select {
		case <-done:
			return
		default:
		}
		if l.focusEpoch.Load() != epoch {
			return
		}
		if !waitFront(pid, true, time.Until(end)) {
			return
		}
		l.log.Info("browser took the focus", "pid", pid, "back", stepBack(pid, front))
	}
}

func headlessWindowSize(screen func() (Rect, bool), profileScreen Rect) (int, int) {
	w, h := 1280, 720
	if profileScreen.W >= 800 && profileScreen.H >= 600 {
		w, h = min(1280, profileScreen.W), min(800, profileScreen.H)
	}
	if screen != nil {
		if area, ok := screen(); ok && area.W > 0 && area.H > 0 {
			w, h = min(w, area.W), min(h, area.H)
		}
	}
	return w, h
}

func applyHeadlessArgs(args []string, screen func() (Rect, bool), profileScreen Rect, muteAudio bool) []string {
	hasPrefix := func(prefix string) bool {
		return slices.ContainsFunc(args, func(a string) bool { return strings.HasPrefix(a, prefix) })
	}
	if !hasPrefix("--headless") {
		args = append(args, "--headless=new")
	}
	if muteAudio && !hasPrefix("--mute-audio") {
		args = append(args, "--mute-audio")
	}
	if !hasPrefix("--window-size") {
		w, h := headlessWindowSize(screen, profileScreen)
		args = append(args, fmt.Sprintf("--window-size=%d,%d", w, h))
	}
	if runtime.GOOS == "darwin" && !hasPrefix("--force-device-scale-factor") {
		args = append(args, "--force-device-scale-factor=2")
	}
	return args
}

func baselineScreen(baseJSON string) Rect {
	if baseJSON == "" {
		return Rect{}
	}
	var b struct {
		Screen string `json:"screen"`
	}
	if json.Unmarshal([]byte(baseJSON), &b) != nil {
		return Rect{}
	}
	ws, hs, ok := strings.Cut(b.Screen, "x")
	if !ok {
		return Rect{}
	}
	w, errW := strconv.Atoi(ws)
	h, errH := strconv.Atoi(hs)
	if errW != nil || errH != nil || w <= 0 || h <= 0 {
		return Rect{}
	}
	return Rect{W: w, H: h}
}

func (l *Launcher) Behind(profileID string) func() {
	l.mu.Lock()
	p, ok := l.procs[profileID]
	var pid int
	var headless bool
	if ok {
		pid, headless = p.info.PID, p.headless
	}
	l.mu.Unlock()
	if !ok || headless || pid == 0 {
		return func() {}
	}
	front := frontPID()
	if front == 0 || front == pid {
		return func() {}
	}
	return func() {
		if waitFront(pid, true, 400*time.Millisecond) {
			l.log.Info("browser took the focus", "pid", pid, "back", stepBack(pid, front))
		}
	}
}

func stepBack(pid, front int) bool {
	if front == os.Getpid() {
		activateSelf()
		return waitFront(pid, false, 500*time.Millisecond)
	}
	setHidden(pid, true)
	ok := waitFront(pid, false, 500*time.Millisecond)
	if ok && front != 0 && frontPID() != front {
		activate(front)
	}
	setHidden(pid, false)
	return ok && waitFront(pid, false, 150*time.Millisecond)
}

func waitFront(pid int, is bool, d time.Duration) bool {
	for end := time.Now().Add(d); ; time.Sleep(15 * time.Millisecond) {
		if (frontPID() == pid) == is {
			return true
		}
		if time.Now().After(end) {
			return false
		}
	}
}
