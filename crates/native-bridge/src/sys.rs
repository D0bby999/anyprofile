// SPDX-License-Identifier: AGPL-3.0-or-later

use std::path::Path;
#[cfg(target_os = "macos")]
use std::process::Command;
#[cfg(any(target_os = "macos", windows))]
use std::sync::Mutex;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct HostMemory {
    pub total_bytes: i64,
    pub used_bytes: i64,
    pub avail_bytes: i64,
}

pub fn free_bytes(dir: &Path) -> std::io::Result<i64> {
    #[cfg(unix)]
    {
        use std::ffi::CString;
        use std::os::unix::ffi::OsStrExt;
        let c = CString::new(dir.as_os_str().as_bytes())
            .map_err(|_| std::io::Error::new(std::io::ErrorKind::InvalidInput, "invalid path"))?;
        let mut st: libc::statfs = unsafe { std::mem::zeroed() };
        if unsafe { libc::statfs(c.as_ptr(), &mut st) } != 0 {
            return Err(std::io::Error::last_os_error());
        }
        Ok((st.f_bavail as i64) * (st.f_bsize as i64))
    }
    #[cfg(windows)]
    {
        use std::ffi::OsStr;
        use std::os::windows::ffi::OsStrExt;
        use windows_sys::Win32::Storage::FileSystem::GetDiskFreeSpaceExW;
        let wide: Vec<u16> = OsStr::new(dir.as_os_str())
            .encode_wide()
            .chain(std::iter::once(0))
            .collect();
        let mut free: u64 = 0;
        let ok = unsafe {
            GetDiskFreeSpaceExW(
                wide.as_ptr(),
                &mut free,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
            )
        };
        if ok == 0 {
            return Err(std::io::Error::last_os_error());
        }
        Ok(free as i64)
    }
    #[cfg(not(any(unix, windows)))]
    {
        let _ = dir;
        Ok(0)
    }
}

pub fn total_ram() -> std::io::Result<i64> {
    #[cfg(target_os = "macos")]
    {
        let name = c"hw.memsize";
        let mut mem: u64 = 0;
        let mut len = std::mem::size_of::<u64>();
        let rc = unsafe {
            libc::sysctlbyname(
                name.as_ptr(),
                &mut mem as *mut u64 as *mut libc::c_void,
                &mut len,
                std::ptr::null_mut(),
                0,
            )
        };
        if rc != 0 {
            return Err(std::io::Error::last_os_error());
        }
        Ok(mem as i64)
    }
    #[cfg(windows)]
    {
        use windows_sys::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
        let mut st: MEMORYSTATUSEX = unsafe { std::mem::zeroed() };
        st.dwLength = std::mem::size_of::<MEMORYSTATUSEX>() as u32;
        if unsafe { GlobalMemoryStatusEx(&mut st) } == 0 {
            return Err(std::io::Error::last_os_error());
        }
        Ok(st.ullTotalPhys as i64)
    }
    #[cfg(not(any(target_os = "macos", windows)))]
    {
        Ok(0)
    }
}

pub fn host_memory() -> std::io::Result<HostMemory> {
    #[cfg(target_os = "macos")]
    {
        let total = total_ram()?;
        if let Some((used, avail)) = darwin_vm_memory() {
            let u = (used as i64).min(total);
            let a = (avail as i64).min(total.saturating_sub(0));
            return Ok(HostMemory {
                total_bytes: total,
                used_bytes: u,
                avail_bytes: if a > total { total - u } else { a },
            });
        }
        Ok(HostMemory {
            total_bytes: total,
            used_bytes: 0,
            avail_bytes: total,
        })
    }
    #[cfg(windows)]
    {
        use windows_sys::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
        let mut st: MEMORYSTATUSEX = unsafe { std::mem::zeroed() };
        st.dwLength = std::mem::size_of::<MEMORYSTATUSEX>() as u32;
        if unsafe { GlobalMemoryStatusEx(&mut st) } == 0 {
            return Err(std::io::Error::last_os_error());
        }
        let total = st.ullTotalPhys as i64;
        let avail = st.ullAvailPhys as i64;
        Ok(HostMemory {
            total_bytes: total,
            used_bytes: total.saturating_sub(avail),
            avail_bytes: avail,
        })
    }
    #[cfg(not(any(target_os = "macos", windows)))]
    {
        Ok(HostMemory::default())
    }
}

#[cfg(target_os = "macos")]
fn darwin_vm_memory() -> Option<(u64, u64)> {
    #[repr(C)]
    #[derive(Default)]
    struct VmStats64 {
        free_count: u32,
        active_count: u32,
        inactive_count: u32,
        wire_count: u32,
        zero_fill_count: u64,
        reactivations: u64,
        pageins: u64,
        pageouts: u64,
        faults: u64,
        cow_faults: u64,
        lookups: u64,
        hits: u64,
        purges: u64,
        purgeable_count: u32,
        speculative_count: u32,
        decompressions: u64,
        compressions: u64,
        swapins: u64,
        swapouts: u64,
        compressor_page_count: u32,
        throttled_count: u32,
        external_page_count: u32,
        internal_page_count: u32,
        total_uncompressed_pages_in_compressor: u64,
    }

    const HOST_VM_INFO64: libc::c_int = 4;
    const HOST_VM_INFO64_COUNT: u32 =
        (std::mem::size_of::<VmStats64>() / std::mem::size_of::<u32>()) as u32;

    unsafe extern "C" {
        fn mach_host_self() -> u32;
        fn host_page_size(host: u32, page_size: *mut usize) -> i32;
        fn host_statistics64(
            host: u32,
            flavor: libc::c_int,
            info: *mut VmStats64,
            count: *mut u32,
        ) -> i32;
    }

    let host = unsafe { mach_host_self() };
    let mut page_size: usize = 0;
    if unsafe { host_page_size(host, &mut page_size) } != 0 || page_size == 0 {
        return None;
    }
    let mut vm = VmStats64::default();
    let mut count = HOST_VM_INFO64_COUNT;
    if unsafe { host_statistics64(host, HOST_VM_INFO64, &mut vm, &mut count) } != 0 {
        return None;
    }
    let ps = page_size as u64;
    // Activity Monitor formula: active + wired + compressor = pressure;
    // free + inactive + speculative = reclaimable for VMs.
    let used = (vm.active_count as u64 + vm.wire_count as u64 + vm.compressor_page_count as u64) * ps;
    let avail =
        (vm.free_count as u64 + vm.inactive_count as u64 + vm.speculative_count as u64) * ps;
    Some((used, avail))
}

#[cfg(any(target_os = "macos", windows))]
#[derive(Default)]
struct CpuSample {
    busy: u64,
    total: u64,
    has: bool,
    last_pct: f64,
}

#[cfg(any(target_os = "macos", windows))]
static CPU_SAMPLE: Mutex<CpuSample> = Mutex::new(CpuSample {
    busy: 0,
    total: 0,
    has: false,
    last_pct: 0.0,
});

pub fn host_cpu_percent() -> f64 {
    #[cfg(target_os = "macos")]
    {
        const HOST_CPU_LOAD_INFO: libc::c_int = 3;
        const HOST_CPU_LOAD_INFO_COUNT: u32 = 4;

        unsafe extern "C" {
            fn mach_host_self() -> u32;
            fn host_statistics(
                host: u32,
                flavor: libc::c_int,
                info: *mut u32,
                count: *mut u32,
            ) -> i32;
        }

        let host = unsafe { mach_host_self() };
        let mut ticks = [0u32; 4];
        let mut count = HOST_CPU_LOAD_INFO_COUNT;
        if unsafe { host_statistics(host, HOST_CPU_LOAD_INFO, ticks.as_mut_ptr(), &mut count) } != 0
        {
            return 0.0;
        }
        let u = ticks[0] as u64;
        let s = ticks[1] as u64;
        let i = ticks[2] as u64;
        let n = ticks[3] as u64;
        let busy = u + s + n;
        let total = busy + i;

        CPU_SAMPLE.lock().unwrap().update(busy, total)
    }
    #[cfg(windows)]
    {
        use windows_sys::Win32::{Foundation::FILETIME, System::Threading::GetSystemTimes};
        let zero = FILETIME { dwLowDateTime: 0, dwHighDateTime: 0 };
        let (mut idle, mut kernel, mut user) = (zero, zero, zero);
        if unsafe { GetSystemTimes(&mut idle, &mut kernel, &mut user) } == 0 {
            return 0.0;
        }
        let ticks = |t: FILETIME| (u64::from(t.dwHighDateTime) << 32) | u64::from(t.dwLowDateTime);
        let total = ticks(kernel) + ticks(user);
        CPU_SAMPLE.lock().unwrap().update(total.saturating_sub(ticks(idle)), total)
    }
    #[cfg(not(any(target_os = "macos", windows)))]
    {
        0.0
    }
}

#[cfg(any(target_os = "macos", windows))]
impl CpuSample {
    fn update(&mut self, busy: u64, total: u64) -> f64 {
        if total > self.total {
            if self.has {
                let db = busy.saturating_sub(self.busy) as f64;
                let dt = (total - self.total) as f64;
                self.last_pct = (1000.0 * db / dt).round().min(1000.0) / 10.0;
            }
            self.busy = busy;
            self.total = total;
            self.has = true;
        }
        self.last_pct
    }
}

#[cfg(all(test, any(target_os = "macos", windows)))]
#[test]
fn cpu_uses_deltas_and_ignores_duplicate_samples() {
    let mut sample = CpuSample::default();
    assert_eq!(sample.update(100, 1000), 0.0);
    assert_eq!(sample.update(190, 1100), 90.0);
    assert_eq!(sample.update(190, 1100), 90.0);
    assert_eq!(sample.update(190, 1200), 0.0);
}

pub fn os_version() -> String {
    #[cfg(target_os = "macos")]
    {
        Command::new("sw_vers")
            .arg("-productVersion")
            .output()
            .ok()
            .map(|o| format!("macOS {}", String::from_utf8_lossy(&o.stdout).trim()))
            .unwrap_or_else(|| "macOS".into())
    }
    #[cfg(windows)]
    {
        "Windows".into()
    }
    #[cfg(not(any(target_os = "macos", windows)))]
    {
        std::env::consts::OS.into()
    }
}
