// SPDX-License-Identifier: AGPL-3.0-or-later

use std::fs;
use std::path::Path;
#[cfg(any(unix, windows))]
use std::process::Command;

pub fn set_private_umask() {
    #[cfg(unix)]
    unsafe {
        libc::umask(0o077);
    }
}

pub fn alive(pid: i32) -> bool {
    if pid <= 0 {
        return false;
    }
    #[cfg(unix)]
    unsafe {
        if libc::kill(pid, 0) == 0 {
            return true;
        }
        std::io::Error::last_os_error().raw_os_error() == Some(libc::EPERM)
    }
    #[cfg(windows)]
    {
        use windows_sys::Win32::Foundation::{CloseHandle, STILL_ACTIVE};
        use windows_sys::Win32::System::Threading::{
            GetExitCodeProcess, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION,
        };
        unsafe {
            let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid as u32);
            if h.is_null() {
                return false;
            }
            let mut code: u32 = 0;
            let ok = GetExitCodeProcess(h, &mut code) != 0 && code == STILL_ACTIVE as u32;
            CloseHandle(h);
            ok
        }
    }
    #[cfg(not(any(unix, windows)))]
    {
        false
    }
}

pub fn pid_start_time(pid: i32) -> std::io::Result<String> {
    #[cfg(target_os = "macos")]
    {
        // Match Go's SysctlKinfoProc start time using libproc PROC_PIDTBSDINFO (136 bytes).
        const PROC_PIDTBSDINFO: libc::c_int = 3;
        #[repr(C)]
        struct ProcBsdInfo {
            pbi_flags: u32,
            pbi_status: u32,
            pbi_xstatus: u32,
            pbi_pid: u32,
            pbi_ppid: u32,
            pbi_uid: u32,
            pbi_gid: u32,
            pbi_ruid: u32,
            pbi_rgid: u32,
            pbi_svuid: u32,
            pbi_svgid: u32,
            rfu_1: u32,
            pbi_comm: [u8; 16],
            pbi_name: [u8; 32],
            pbi_nfiles: u32,
            pbi_pgid: u32,
            pbi_pjobc: u32,
            e_tdev: u32,
            e_tpgid: u32,
            pbi_nice: i32,
            pbi_start_tvsec: u64,
            pbi_start_tvusec: u64,
        }
        unsafe extern "C" {
            fn proc_pidinfo(
                pid: libc::c_int,
                flavor: libc::c_int,
                arg: u64,
                buffer: *mut libc::c_void,
                buffersize: libc::c_int,
            ) -> libc::c_int;
        }
        let mut info: ProcBsdInfo = unsafe { std::mem::zeroed() };
        let sz = std::mem::size_of::<ProcBsdInfo>() as libc::c_int;
        let rc = unsafe {
            proc_pidinfo(
                pid,
                PROC_PIDTBSDINFO,
                0,
                &mut info as *mut ProcBsdInfo as *mut libc::c_void,
                sz,
            )
        };
        if rc <= 0 || info.pbi_pid as i32 != pid {
            return Err(std::io::Error::new(
                std::io::ErrorKind::NotFound,
                format!("pid {pid} not found"),
            ));
        }
        Ok(format!("{}.{}", info.pbi_start_tvsec, info.pbi_start_tvusec))
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = pid;
        Ok(String::new())
    }
}

pub fn same_process(pid: i32, start_time: &str) -> bool {
    if !alive(pid) {
        return false;
    }
    if start_time.is_empty() {
        return true;
    }
    pid_start_time(pid).is_ok_and(|st| st == start_time)
}

pub fn singleton_pid(user_data_dir: &Path) -> i32 {
    let Ok(target) = fs::read_link(user_data_dir.join("SingletonLock")) else {
        return 0;
    };
    let s = target.to_string_lossy();
    let Some((_, tail)) = s.rsplit_once('-') else {
        return 0;
    };
    tail.parse::<i32>().unwrap_or(0)
}

pub fn is_headless_pid(pid: i32) -> bool {
    if pid <= 0 {
        return false;
    }
    #[cfg(unix)]
    {
        Command::new("ps")
            .args(["-p", &pid.to_string(), "-o", "args="])
            .output()
            .ok()
            .is_some_and(|o| String::from_utf8_lossy(&o.stdout).contains("--headless"))
    }
    #[cfg(not(unix))]
    {
        false
    }
}

pub fn signal_group(pid: i32, sig: i32) {
    if pid <= 0 {
        return;
    }
    #[cfg(unix)]
    unsafe {
        if libc::kill(-pid, sig) != 0 {
            let _ = libc::kill(pid, sig);
        }
    }
    #[cfg(not(unix))]
    {
        let _ = sig;
    }
}

pub fn ask_quit_pid(pid: i32) {
    if pid <= 0 {
        return;
    }
    #[cfg(unix)]
    unsafe {
        let _ = libc::kill(pid, libc::SIGHUP);
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        let _ = Command::new("taskkill")
            .args(["/PID", &pid.to_string(), "/T"])
            .creation_flags(CREATE_NO_WINDOW)
            .output();
    }
}

pub fn kill_tree(pid: i32) {
    if pid <= 0 {
        return;
    }
    #[cfg(unix)]
    {
        signal_group(pid, libc::SIGKILL);
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        let _ = Command::new("taskkill")
            .args(["/PID", &pid.to_string(), "/T", "/F"])
            .creation_flags(CREATE_NO_WINDOW)
            .output();
    }
}
