// SPDX-License-Identifier: AGPL-3.0-or-later

use std::fs;
use std::path::Path;
use std::process::Command;

#[cfg(unix)]
use std::os::unix::fs::MetadataExt;

pub fn file_disk_bytes(meta: &fs::Metadata) -> i64 {
    #[cfg(unix)]
    {
        let allocated = (meta.blocks() as i64) * 512;
        let len = meta.len() as i64;
        if allocated < len { allocated } else { len }
    }
    #[cfg(not(unix))]
    {
        meta.len() as i64
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
struct PhysExtent {
    dev: u64,
    start: i64,
    end: i64,
}

pub fn unique_dir_size(roots: &[&Path]) -> i64 {
    const EXTENT_THRESHOLD: i64 = 4 << 20;
    let mut small_total: i64 = 0;
    let mut fallback_total: i64 = 0;
    let mut extents: Vec<PhysExtent> = Vec::new();

    for root in roots {
        walk_files(root, &mut |path, meta| {
            let alloc = file_disk_bytes(&meta);
            #[cfg(target_os = "macos")]
            {
                if alloc >= EXTENT_THRESHOLD {
                    if let Some(exts) = scan_apfs_extents(path, meta.dev()) {
                        extents.extend(exts);
                    } else {
                        fallback_total += alloc;
                    }
                    return;
                }
            }
            let _ = (path, EXTENT_THRESHOLD, &mut fallback_total, &mut extents);
            small_total += alloc;
        });
    }

    small_total + fallback_total + merge_extent_bytes(&mut extents)
}

fn walk_files(dir: &Path, cb: &mut impl FnMut(&Path, fs::Metadata)) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let Ok(ft) = entry.file_type() else {
            continue;
        };
        if ft.is_dir() {
            walk_files(&path, cb);
        } else if ft.is_file()
            && let Ok(meta) = entry.metadata()
        {
            cb(&path, meta);
        }
    }
}

#[cfg(target_os = "macos")]
fn scan_apfs_extents(path: &Path, dev: u64) -> Option<Vec<PhysExtent>> {
    use std::os::fd::AsRawFd;

    const F_LOG2PHYS_EXT: libc::c_int = 65;

    let f = fs::File::open(path).ok()?;
    let sz = f.metadata().ok()?.len() as i64;
    if sz == 0 {
        return Some(Vec::new());
    }
    let fd = f.as_raw_fd();
    let mut exts = Vec::new();
    let mut off: i64 = 0;
    let mut l2p = [0u8; 20];

    while off < sz {
        let data_start = unsafe { libc::lseek(fd, off, libc::SEEK_DATA) };
        if data_start < 0 || data_start >= sz {
            break;
        }
        let mut hole_start = unsafe { libc::lseek(fd, data_start, libc::SEEK_HOLE) };
        if hole_start < 0 || hole_start > sz {
            hole_start = sz;
        }
        let mut pos = data_start;
        while pos < hole_start {
            let want = hole_start - pos;
            l2p[0..4].copy_from_slice(&0u32.to_le_bytes());
            l2p[4..12].copy_from_slice(&(want as u64).to_le_bytes());
            l2p[12..20].copy_from_slice(&(pos as u64).to_le_bytes());
            let rc = unsafe { libc::fcntl(fd, F_LOG2PHYS_EXT, l2p.as_mut_ptr()) };
            if rc != 0 {
                return None;
            }
            let mut contig = u64::from_le_bytes(l2p[4..12].try_into().unwrap()) as i64;
            let dev_off = u64::from_le_bytes(l2p[12..20].try_into().unwrap()) as i64;
            if contig <= 0 {
                pos += 4096;
                continue;
            }
            if contig > want {
                contig = want;
            }
            if dev_off > 0 {
                exts.push(PhysExtent {
                    dev,
                    start: dev_off,
                    end: dev_off + contig,
                });
            }
            pos += contig;
        }
        off = hole_start;
    }
    Some(exts)
}

fn merge_extent_bytes(exts: &mut [PhysExtent]) -> i64 {
    if exts.is_empty() {
        return 0;
    }
    exts.sort_unstable();
    let mut total: i64 = 0;
    let mut cur = exts[0];
    for &e in &exts[1..] {
        if e.dev != cur.dev || e.start > cur.end {
            total += cur.end - cur.start;
            cur = e;
        } else if e.end > cur.end {
            cur.end = e.end;
        }
    }
    total += cur.end - cur.start;
    total
}

pub fn filevault_on() -> bool {
    #[cfg(target_os = "macos")]
    {
        Command::new("/usr/bin/fdesetup")
            .arg("status")
            .output()
            .ok()
            .is_some_and(|o| String::from_utf8_lossy(&o.stdout).contains("FileVault is On"))
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = Command::new;
        false
    }
}
