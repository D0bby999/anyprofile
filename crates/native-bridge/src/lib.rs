// SPDX-License-Identifier: AGPL-3.0-or-later

//! OS-specific bridges: Keychain/CredMan, APFS clonefile, process/FD control, window management, host telemetry.

pub mod disk;
pub mod fs_cow;
pub mod keychain;
pub mod process;
pub mod sys;
pub mod window;

pub use keychain::SystemKeychain;

#[cfg(test)]
mod tests {
    use std::fs;

    use tempfile::tempdir;

    use crate::{disk, fs_cow, process, sys};

    #[test]
    fn clone_or_copy_and_disk_usage() {
        let dir = tempdir().unwrap();
        let src = dir.path().join("a.bin");
        let dst = dir.path().join("b.bin");
        fs::write(&src, vec![42u8; 64 * 1024]).unwrap();
        fs_cow::clone_or_copy(&src, &dst).unwrap();
        assert_eq!(fs::read(&dst).unwrap().len(), 64 * 1024);
        assert!(disk::unique_dir_size(&[dir.path()]) > 0);
    }

    #[test]
    fn process_and_host_memory_smoke() {
        let me = std::process::id() as i32;
        assert!(process::alive(me));
        let st = process::pid_start_time(me).unwrap();
        assert!(process::same_process(me, &st));

        let mem = sys::host_memory().unwrap();
        #[cfg(target_os = "macos")]
        {
            assert!(mem.total_bytes > 0);
            assert!(mem.avail_bytes >= 0);
        }
        let _ = mem;
    }
}
