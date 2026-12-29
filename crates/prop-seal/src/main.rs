// SPDX-License-Identifier: AGPL-3.0-or-later

mod proparea;

#[cfg(target_os = "linux")]
fn run() {
    use std::fs::{self, OpenOptions};
    use std::os::fd::AsRawFd;
    use std::path::Path;

    const PROP_DIR: &str = "/dev/__properties__";
    // Do not seal ro.debuggable/ro.adb.secure (breaks keyless adbd) or ro.hardware/ro.product.board (breaks A12 init/RanchuHwc).
    const SEAL_TARGETS: &[(&str, &str)] = &[
        ("ro.boot.verifiedbootstate", "green"),
        ("ro.boot.vbmeta.device_state", "locked"),
        ("ro.boot.flash.locked", "1"),
        ("ro.boot.veritymode", "enforcing"),
        ("ro.boot.selinux", "enforcing"),
        ("ro.boot.warranty_bit", "0"),
        ("ro.warranty_bit", "0"),
        ("ro.oem_unlock_supported", "0"),
        ("sys.oem_unlock_allowed", "0"),
        ("ro.boot.serialconsole", "0"),
        ("init.svc.console", "stopped"),
        ("ro.build.tags", "release-keys"),
        ("ro.boot.qemu", "0"),
        ("ro.kernel.qemu", "0"),
    ];

    let Ok(entries) = fs::read_dir(PROP_DIR) else {
        return;
    };
    let files: Vec<std::path::PathBuf> = entries
        .flatten()
        .filter(|e| e.file_type().map(|t| !t.is_dir()).unwrap_or(false))
        .filter(|e| {
            let n = e.file_name();
            n != "properties_serial" && n != "property_info"
        })
        .map(|e| e.path())
        .collect();

    // Only seal real user-profile boots (leave builder/warm userdebug VMs untouched).
    let is_user = files.iter().any(|p| {
        fs::read(p)
            .ok()
            .and_then(|b| proparea::read_prop_in_area(&b, "ro.build.type"))
            .is_some_and(|v| v == "user")
    });
    if !is_user {
        return;
    }

    let mut patched = false;
    for path in &files {
        if patch_file(path, SEAL_TARGETS) {
            patched = true;
        }
    }
    if patched {
        bump_global_serial(Path::new(PROP_DIR).join("properties_serial").as_path());
    }

    fn map_rw(path: &Path) -> Option<(fs::File, *mut u8, usize)> {
        let f = OpenOptions::new().read(true).write(true).open(path).ok()?;
        let sz = f.metadata().ok()?.len() as usize;
        if sz < proparea::PROP_AREA_HDR_SIZE {
            return None;
        }
        let ptr = unsafe {
            libc::mmap(
                std::ptr::null_mut(),
                sz,
                libc::PROT_READ | libc::PROT_WRITE,
                libc::MAP_SHARED,
                f.as_raw_fd(),
                0,
            )
        };
        if ptr == libc::MAP_FAILED {
            return None;
        }
        Some((f, ptr as *mut u8, sz))
    }

    fn patch_file(path: &Path, targets: &[(&str, &str)]) -> bool {
        let Some((_f, ptr, sz)) = map_rw(path) else {
            return false;
        };
        let slice = unsafe { std::slice::from_raw_parts_mut(ptr, sz) };
        let mut changed = false;
        if proparea::valid_prop_area(slice).is_ok() {
            for &(k, v) in targets {
                if let Ok(true) = proparea::patch_prop_in_area(slice, k, v) {
                    changed = true;
                }
            }
        }
        unsafe {
            libc::munmap(ptr as *mut libc::c_void, sz);
        }
        changed
    }

    fn bump_global_serial(path: &Path) {
        let Some((_f, ptr, sz)) = map_rw(path) else {
            return;
        };
        let slice = unsafe { std::slice::from_raw_parts_mut(ptr, sz) };
        if proparea::valid_prop_area(slice).is_ok() {
            let s = u32::from_le_bytes(slice[4..8].try_into().unwrap());
            slice[4..8].copy_from_slice(&s.wrapping_add(1).to_le_bytes());
        }
        unsafe {
            libc::munmap(ptr as *mut libc::c_void, sz);
        }
    }
}

#[cfg(not(target_os = "linux"))]
fn run() {}

fn main() {
    run();
}
