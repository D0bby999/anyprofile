// SPDX-License-Identifier: AGPL-3.0-or-later

use std::collections::{HashMap, HashSet};
use std::fs::{self, File};
#[cfg(unix)]
use std::io::Write;
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicI64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use futures_util::future::join_all;
use native_bridge::{process, window};
use serde::{Deserialize, Serialize};
use storage_core::error::StorageError;
use storage_core::secrets::{SERVICE_COOKIE_KEY, SERVICE_PROXY, SecretStore};
use storage_core::store::{Launch, Profile, SETTING_MAX_CONCURRENT_LAUNCHES, SETTING_ON_OPEN, Session};
use storage_core::{Dirs, Store};
use tokio::sync::Notify;

use crate::cdppipe;
use crate::engine::{BrowserEngine, LaunchSpec, Runtime};
use crate::netproxy::{Relay, Upstream};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum State {
    Queued,
    Starting,
    Running,
    Stopping,
    Stopped,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Mode {
    Normal,
    Agent,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Info {
    pub profile_id: String,
    pub state: State,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mode: Option<Mode>,
    pub pid: i32,
    pub cdp_port: u16,
    pub error: String,
}

struct RunningProc {
    info: Info,
    relay: Option<Relay>,
    cdp: Option<Arc<cdppipe::Conn>>,
    session_id: i64,
    started: Instant,
    last_active: AtomicI64,
}

pub type ChangeCallback = Arc<dyn Fn(Info) + Send + Sync>;

pub struct Launcher {
    store: Arc<Store>,
    secrets: Arc<dyn SecretStore>,
    dirs: Dirs,
    engines: HashMap<String, Arc<dyn BrowserEngine>>,
    on_change: ChangeCallback,
    procs: Arc<Mutex<HashMap<String, Arc<Mutex<RunningProc>>>>>,
    starting: Arc<Mutex<HashSet<String>>>,
    inflight_launches: Arc<AtomicUsize>,
    launch_gate: Arc<Notify>,
    pub capture: bool,
}

impl Launcher {
    pub fn new(
        store: Arc<Store>,
        secrets: Arc<dyn SecretStore>,
        dirs: Dirs,
        engines: Vec<Arc<dyn BrowserEngine>>,
        on_change: Option<ChangeCallback>,
    ) -> Self {
        let mut map = HashMap::new();
        for e in engines {
            map.insert(e.id().to_string(), e);
        }
        Self {
            store,
            secrets,
            dirs,
            engines: map,
            on_change: on_change.unwrap_or_else(|| Arc::new(|_| {})),
            procs: Arc::new(Mutex::new(HashMap::new())),
            starting: Arc::new(Mutex::new(HashSet::new())),
            inflight_launches: Arc::new(AtomicUsize::new(0)),
            launch_gate: Arc::new(Notify::new()),
            capture: true,
        }
    }

    pub fn running_infos(&self) -> Vec<Info> {
        let guard = self.procs.lock().unwrap();
        guard
            .values()
            .map(|p| p.lock().unwrap().info.clone())
            .collect()
    }

    pub fn info(&self, profile_id: &str) -> Option<Info> {
        let guard = self.procs.lock().unwrap();
        guard.get(profile_id).map(|p| p.lock().unwrap().info.clone())
    }

    pub fn is_running_or_starting(&self, profile_id: &str) -> bool {
        if self.starting.lock().unwrap().contains(profile_id) {
            return true;
        }
        self.info(profile_id)
            .is_some_and(|i| matches!(i.state, State::Queued | State::Starting | State::Running))
    }

    pub fn pipe(&self, profile_id: &str) -> Option<Arc<cdppipe::Conn>> {
        let guard = self.procs.lock().unwrap();
        guard
            .get(profile_id)
            .and_then(|p| p.lock().unwrap().cdp.clone())
    }

    pub fn touch(&self, profile_id: &str) {
        let guard = self.procs.lock().unwrap();
        if let Some(p) = guard.get(profile_id) {
            let now = chrono::Utc::now().timestamp();
            p.lock().unwrap().last_active.store(now, Ordering::Relaxed);
        }
    }

    pub async fn focus(&self, profile_id: &str) -> bool {
        let state = {
            let guard = self.procs.lock().unwrap();
            guard.get(profile_id).map(|p| {
                let info = &p.lock().unwrap().info;
                (info.state, info.mode, info.pid)
            })
        };
        let Some((State::Running, mode, pid)) = state else {
            return false;
        };
        if mode == Some(Mode::Agent) {
            return self.start(profile_id, false).await.is_ok();
        }
        pid > 0 && window::activate(pid)
    }

    pub fn focus_visible(&self, profile_id: &str) -> bool {
        let pid = {
            let guard = self.procs.lock().unwrap();
            guard
                .get(profile_id)
                .and_then(|p| {
                    let info = &p.lock().unwrap().info;
                    if info.state == State::Running && info.mode != Some(Mode::Agent) {
                        Some(info.pid)
                    } else {
                        None
                    }
                })
                .unwrap_or(0)
        };
        pid > 0 && window::activate(pid)
    }

    fn max_concurrent(&self) -> usize {
        self.store
            .get_setting(SETTING_MAX_CONCURRENT_LAUNCHES)
            .ok()
            .and_then(|s| s.parse::<usize>().ok())
            .filter(|&n| n > 0)
            .unwrap_or(0)
    }

    async fn acquire_launch_slot(&self, profile_id: &str, mode: Mode) {
        let limit = self.max_concurrent();
        if limit == 0 {
            self.inflight_launches.fetch_add(1, Ordering::SeqCst);
            return;
        }
        let mut emitted_queued = false;
        loop {
            let cur = self.inflight_launches.load(Ordering::SeqCst);
            if cur < limit {
                if self
                    .inflight_launches
                    .compare_exchange(cur, cur + 1, Ordering::SeqCst, Ordering::SeqCst)
                    .is_ok()
                {
                    return;
                }
                continue;
            }
            if !emitted_queued {
                emitted_queued = true;
                (self.on_change)(Info {
                    profile_id: profile_id.to_string(),
                    state: State::Queued,
                    mode: Some(mode),
                    pid: 0,
                    cdp_port: 0,
                    error: String::new(),
                });
            }
            self.launch_gate.notified().await;
        }
    }

    fn release_launch_slot(&self) {
        self.inflight_launches.fetch_sub(1, Ordering::SeqCst);
        self.launch_gate.notify_waiters();
    }

    pub async fn start(&self, profile_id: &str, headless: bool) -> Result<Info, String> {
        let mode = if headless { Mode::Agent } else { Mode::Normal };

        // Atomic TOCTOU guard: check procs and claim `starting` in one critical section
        // so concurrent clicks or Agent<->Normal promotions cannot race or kill each other.
        let needs_mode_switch = {
            let procs = self.procs.lock().unwrap();
            let mut starting = self.starting.lock().unwrap();
            if !starting.insert(profile_id.to_string()) {
                return Ok(Info {
                    profile_id: profile_id.to_string(),
                    state: State::Starting,
                    mode: Some(mode),
                    pid: 0,
                    cdp_port: 0,
                    error: String::new(),
                });
            }
            if let Some(rp) = procs.get(profile_id) {
                let info = rp.lock().unwrap().info.clone();
                if info.state == State::Running && info.mode != Some(mode) {
                    true
                } else if matches!(info.state, State::Running | State::Starting | State::Queued) {
                    starting.remove(profile_id);
                    return Ok(info);
                } else {
                    false
                }
            } else {
                false
            }
        };

        struct StartingGuard<'a> {
            set: &'a Mutex<HashSet<String>>,
            id: String,
        }
        impl Drop for StartingGuard<'_> {
            fn drop(&mut self) {
                self.set.lock().unwrap().remove(&self.id);
            }
        }
        let _guard = StartingGuard {
            set: &self.starting,
            id: profile_id.to_string(),
        };

        let force_restore = if needs_mode_switch {
            self.stop(profile_id).await?;
            true
        } else {
            false
        };

        let res = self
            .start_inner(profile_id, headless, mode, force_restore)
            .await;
        match res {
            Ok(info) => {
                if force_restore && !headless && info.pid > 0 {
                    let _ = window::activate(info.pid);
                }
                Ok(info)
            }
            Err(err) => {
                (self.on_change)(Info {
                    profile_id: profile_id.to_string(),
                    state: State::Stopped,
                    mode: None,
                    pid: 0,
                    cdp_port: 0,
                    error: err.clone(),
                });
                Err(err)
            }
        }
    }

    async fn start_inner(
        &self,
        profile_id: &str,
        headless: bool,
        mode: Mode,
        force_restore: bool,
    ) -> Result<Info, String> {
        let prof = self
            .store
            .get_profile(profile_id)
            .map_err(|e| e.to_string())?;
        if !prof.deleted_at.is_empty() {
            return Err("profile is in the trash".into());
        }
        let eng = self
            .engines
            .get(&prof.engine)
            .cloned()
            .ok_or_else(|| format!("engine {:?} is not available", prof.engine))?;

        let udd = self.dirs.profile(&prof.id);
        fs::create_dir_all(&udd).map_err(|e| e.to_string())?;
        let existing_pid = process::singleton_pid(&udd);
        if existing_pid != 0 && process::alive(existing_pid) {
            return Err(format!(
                "another process (pid {existing_pid}) is already using this profile folder; close it first"
            ));
        }

        self.acquire_launch_slot(&prof.id, mode).await;
        let result = self
            .spawn_and_track(&prof, eng, udd, headless, mode, force_restore)
            .await;
        self.release_launch_slot();
        result
    }

    async fn spawn_and_track(
        &self,
        prof: &Profile,
        eng: Arc<dyn BrowserEngine>,
        udd: std::path::PathBuf,
        headless: bool,
        mode: Mode,
        force_restore: bool,
    ) -> Result<Info, String> {
        let starting = Info {
            profile_id: prof.id.clone(),
            state: State::Starting,
            mode: Some(mode),
            pid: 0,
            cdp_port: 0,
            error: String::new(),
        };
        (self.on_change)(starting);

        let relay = if !prof.proxy_id.is_empty() {
            let up = self.load_upstream(&prof.proxy_id)?;
            Some(Relay::start(up, 0).await?)
        } else {
            None
        };

        let cookie_key = if eng.uses_cookie_key() {
            self.load_or_create_cookie_key(&prof.id)?
        } else {
            Vec::new()
        };

        let on_open = self.store.get_setting(SETTING_ON_OPEN).unwrap_or_default();
        let fresh_start = !force_restore && on_open != "restore";
        let extensions = prof
            .extensions
            .iter()
            .map(|id| self.dirs.extension(id))
            .filter(|p| p.is_dir())
            .collect();
        let mut start_urls = if force_restore {
            Vec::new()
        } else {
            prof.start_urls()
        };
        if headless && start_urls.len() > 1 {
            start_urls.truncate(1);
        }

        let rt = Runtime {
            user_data_dir: udd,
            relay_port: relay.as_ref().map(|r| r.port()).unwrap_or(0),
            cdp: prof.cdp_next_launch,
            cdp_pipe: self.capture,
            cookie_key,
            start_urls,
            fresh_start,
            extensions,
        };
        let _ = eng.prepare_profile(prof, &rt);
        let mut spec = eng.build_launch(prof, &rt)?;
        if headless {
            spec.args.push("--headless=new".into());
            spec.args.push("--mute-audio".into());
        }

        let log_path = self.dirs.logs().join(format!("browser-{}.log", prof.id));
        let (mut child, cdp_conn) = spawn_browser(&spec, &log_path)?;
        let pid = child.id() as i32;
        let start_time = process::pid_start_time(pid).unwrap_or_default();

        let mut sess = Session {
            profile_id: prof.id.clone(),
            engine: prof.engine.clone(),
            engine_version: prof.engine_version.clone(),
            proxy_id: prof.proxy_id.clone(),
            ..Default::default()
        };
        let _ = self.store.start_session(&mut sess);
        let _ = self.store.mark_profile_opened(&prof.id);
        let _ = self.store.put_launch(&Launch {
            profile_id: prof.id.clone(),
            pid,
            pid_start_time: start_time,
            relay_port: rt.relay_port as i32,
            cdp_port: 0,
            started_at: String::new(),
        });

        let running_info = Info {
            profile_id: prof.id.clone(),
            state: State::Running,
            mode: Some(mode),
            pid,
            cdp_port: 0,
            error: String::new(),
        };
        let rp = Arc::new(Mutex::new(RunningProc {
            info: running_info.clone(),
            relay,
            cdp: cdp_conn,
            session_id: sess.id,
            started: Instant::now(),
            last_active: AtomicI64::new(chrono::Utc::now().timestamp()),
        }));
        self.procs
            .lock()
            .unwrap()
            .insert(prof.id.clone(), Arc::clone(&rp));
        (self.on_change)(running_info.clone());

        // Background reaper: cleans up relay/CDP/session/DB when user closes browser manually or it crashes.
        let procs_reap = Arc::clone(&self.procs);
        let store_reap = Arc::clone(&self.store);
        let on_change_reap = Arc::clone(&self.on_change);
        let prof_id = prof.id.clone();
        let sess_id = sess.id;
        tokio::spawn(async move {
            let _ = tokio::task::spawn_blocking(move || child.wait()).await;
            let removed = {
                let mut map = procs_reap.lock().unwrap();
                match map.get(&prof_id) {
                    Some(cur) if Arc::ptr_eq(cur, &rp) => map.remove(&prof_id),
                    _ => None,
                }
            };
            if let Some(entry) = removed {
                {
                    let mut g = entry.lock().unwrap();
                    if let Some(ref cdp) = g.cdp {
                        cdp.close();
                    }
                    if let Some(ref relay) = g.relay {
                        relay.close();
                    }
                    g.cdp = None;
                    g.relay = None;
                }
                let _ = store_reap.delete_launch(&prof_id);
                if sess_id > 0 {
                    let _ = store_reap.end_session(sess_id);
                }
                (on_change_reap)(Info {
                    profile_id: prof_id,
                    state: State::Stopped,
                    mode: None,
                    pid: 0,
                    cdp_port: 0,
                    error: String::new(),
                });
            }
        });

        Ok(running_info)
    }

    pub async fn stop(&self, profile_id: &str) -> Result<(), String> {
        let rp = { self.procs.lock().unwrap().remove(profile_id) };
        let Some(rp) = rp else {
            return Ok(());
        };
        let (pid, session_id) = {
            let mut g = rp.lock().unwrap();
            g.info.state = State::Stopping;
            (self.on_change)(g.info.clone());
            if let Some(ref cdp) = g.cdp {
                cdp.close();
            }
            if let Some(ref relay) = g.relay {
                relay.close();
            }
            g.cdp = None;
            g.relay = None;
            (g.info.pid, g.session_id)
        };

        if pid > 0 {
            process::ask_quit_pid(pid);
            for _ in 0..40 {
                if !process::alive(pid) {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(100)).await;
            }
            if process::alive(pid) {
                process::kill_tree(pid);
            }
        }
        let _ = self.store.delete_launch(profile_id);
        if session_id > 0 {
            let _ = self.store.end_session(session_id);
        }
        (self.on_change)(Info {
            profile_id: profile_id.to_string(),
            state: State::Stopped,
            mode: None,
            pid: 0,
            cdp_port: 0,
            error: String::new(),
        });
        Ok(())
    }

    pub async fn stop_all(&self) {
        let ids: Vec<String> = self.procs.lock().unwrap().keys().cloned().collect();
        let futs: Vec<_> = ids.iter().map(|id| self.stop(id)).collect();
        let _ = join_all(futs).await;
    }

    pub fn adopt_existing(&self) {
        let Ok(launches) = self.store.list_launches() else {
            return;
        };
        for l in launches {
            if !process::same_process(l.pid, &l.pid_start_time) {
                let _ = self.store.delete_launch(&l.profile_id);
                continue;
            }
            let info = Info {
                profile_id: l.profile_id.clone(),
                state: State::Running,
                mode: Some(if process::is_headless_pid(l.pid) {
                    Mode::Agent
                } else {
                    Mode::Normal
                }),
                pid: l.pid,
                cdp_port: l.cdp_port as u16,
                error: String::new(),
            };
            let rp = Arc::new(Mutex::new(RunningProc {
                info: info.clone(),
                relay: None,
                cdp: None,
                session_id: 0,
                started: Instant::now(),
                last_active: AtomicI64::new(chrono::Utc::now().timestamp()),
            }));
            self.procs
                .lock()
                .unwrap()
                .insert(l.profile_id.clone(), Arc::clone(&rp));
            (self.on_change)(info);

            // Watch adopted PID so closing an adopted browser still transitions UI to Stopped.
            let procs_reap = Arc::clone(&self.procs);
            let store_reap = Arc::clone(&self.store);
            let on_change_reap = Arc::clone(&self.on_change);
            let prof_id = l.profile_id;
            let pid = l.pid;
            let start_time = l.pid_start_time;
            if let Ok(handle) = tokio::runtime::Handle::try_current() {
                handle.spawn(async move {
                    loop {
                        tokio::time::sleep(Duration::from_secs(2)).await;
                        if !process::same_process(pid, &start_time) {
                            let removed = {
                                let mut map = procs_reap.lock().unwrap();
                                match map.get(&prof_id) {
                                    Some(cur) if Arc::ptr_eq(cur, &rp) => map.remove(&prof_id),
                                    _ => None,
                                }
                            };
                            if removed.is_some() {
                                let _ = store_reap.delete_launch(&prof_id);
                                (on_change_reap)(Info {
                                    profile_id: prof_id,
                                    state: State::Stopped,
                                    mode: None,
                                    pid: 0,
                                    cdp_port: 0,
                                    error: String::new(),
                                });
                            }
                            break;
                        }
                    }
                });
            }
        }
    }

    fn load_upstream(&self, proxy_id: &str) -> Result<Upstream, String> {
        let px = self.store.get_proxy(proxy_id).map_err(|e| e.to_string())?;
        let password = match self.secrets.get(SERVICE_PROXY, proxy_id) {
            Ok(b) => String::from_utf8(b).map_err(|e| format!("invalid proxy password utf8: {e}"))?,
            Err(StorageError::SecretNotFound) => String::new(),
            Err(e) => return Err(format!("read proxy secret: {e}")),
        };
        Ok(Upstream {
            scheme: px.scheme,
            host: px.host,
            port: px.port as u16,
            username: px.username,
            password,
        })
    }

    fn load_or_create_cookie_key(&self, profile_id: &str) -> Result<Vec<u8>, String> {
        match self.secrets.get(SERVICE_COOKIE_KEY, profile_id) {
            Ok(k) if k.len() == 32 => return Ok(k),
            Ok(_) | Err(StorageError::SecretNotFound) => {}
            Err(e) => return Err(format!("read cookie key: {e}")),
        }
        let mut key = vec![0u8; 32];
        getrandom::getrandom(&mut key).map_err(|e| e.to_string())?;
        self.secrets
            .set(SERVICE_COOKIE_KEY, profile_id, &key)
            .map_err(|e| e.to_string())?;
        Ok(key)
    }

    #[allow(dead_code)]
    fn _uptime(&self, profile_id: &str) -> Option<Duration> {
        self.procs
            .lock()
            .unwrap()
            .get(profile_id)
            .map(|p| p.lock().unwrap().started.elapsed())
    }
}

fn spawn_browser(
    spec: &LaunchSpec,
    log_path: &Path,
) -> Result<(Child, Option<Arc<cdppipe::Conn>>), String> {
    if let Some(parent) = log_path.parent() {
        let _ = fs::create_dir_all(parent);
    }
    let log_file = File::create(log_path).map_err(|e| format!("open browser log: {e}"))?;
    let log_err = log_file.try_clone().map_err(|e| e.to_string())?;

    let mut cmd = Command::new(&spec.binary);
    cmd.args(&spec.args)
        .stdin(Stdio::null())
        .stdout(Stdio::from(log_file))
        .stderr(Stdio::from(log_err));
    for k in &spec.env_unset {
        cmd.env_remove(k);
    }
    for (k, v) in &spec.env {
        cmd.env(k, v);
    }

    #[cfg(unix)]
    {
        use std::os::fd::{FromRawFd, RawFd};
        use std::os::unix::process::CommandExt;

        let mut parent_cdp: Option<(File, File)> = None;
        let mut child_fds: Vec<(RawFd, RawFd)> = Vec::new();
        let mut extra_close_parent: Vec<File> = Vec::new();

        if spec.cdp_pipe {
            let (in_r, in_w) = os_pipe()?;
            let (out_r, out_w) = os_pipe()?;
            // Chrome --remote-debugging-pipe reads from FD 3 and writes to FD 4.
            child_fds.push((in_r, 3));
            child_fds.push((out_w, 4));
            extra_close_parent.push(unsafe { File::from_raw_fd(in_r) });
            extra_close_parent.push(unsafe { File::from_raw_fd(out_w) });
            parent_cdp = Some(unsafe { (File::from_raw_fd(in_w), File::from_raw_fd(out_r)) });
        }

        let base_fd: RawFd = if spec.cdp_pipe { 5 } else { 3 };
        for (i, payload) in spec.pipes.iter().enumerate() {
            let (r, w) = os_pipe()?;
            let mut wf = unsafe { File::from_raw_fd(w) };
            let _ = wf.write_all(payload);
            drop(wf);
            child_fds.push((r, base_fd + i as RawFd));
            extra_close_parent.push(unsafe { File::from_raw_fd(r) });
        }

        unsafe {
            cmd.pre_exec(move || {
                libc::setpgid(0, 0);
                // Two-phase relocation avoids dup2 clobbering any source FD that lies in the target range.
                let max_dst = child_fds.iter().map(|&(_, d)| d).max().unwrap_or(3);
                let safe_base = max_dst + 16;
                let mut relocated: Vec<(RawFd, RawFd)> = Vec::with_capacity(child_fds.len());
                for &(src, dst) in &child_fds {
                    let tmp = libc::fcntl(src, libc::F_DUPFD_CLOEXEC, safe_base);
                    if tmp < 0 {
                        return Err(std::io::Error::last_os_error());
                    }
                    relocated.push((tmp, dst));
                }
                for &(tmp, dst) in &relocated {
                    if libc::dup2(tmp, dst) < 0 {
                        return Err(std::io::Error::last_os_error());
                    }
                    libc::fcntl(dst, libc::F_SETFD, 0);
                }
                Ok(())
            });
        }

        let child = cmd
            .spawn()
            .map_err(|e| format!("spawn {}: {e}", spec.binary.display()))?;
        drop(extra_close_parent);
        let cdp_conn = parent_cdp.map(|(w, r)| cdppipe::Conn::new(w, r));
        Ok((child, cdp_conn))
    }
    #[cfg(not(unix))]
    {
        // shortcut: Windows pipe inheritance for --remote-debugging-pipe requires CreateProcess PROC_THREAD_ATTRIBUTE_HANDLE_LIST, upgrade when building Windows release
        let child = cmd
            .spawn()
            .map_err(|e| format!("spawn {}: {e}", spec.binary.display()))?;
        Ok((child, None))
    }
}

#[cfg(unix)]
fn os_pipe() -> Result<(std::os::fd::RawFd, std::os::fd::RawFd), String> {
    let mut fds = [0i32; 2];
    if unsafe { libc::pipe(fds.as_mut_ptr()) } != 0 {
        return Err(std::io::Error::last_os_error().to_string());
    }
    Ok((fds[0], fds[1]))
}
