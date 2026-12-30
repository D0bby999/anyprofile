// SPDX-License-Identifier: AGPL-3.0-or-later

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Rect {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
}

#[cfg(target_os = "macos")]
mod imp {
    use super::Rect;
    use std::process::Command;

    pub fn activate(pid: i32) -> bool {
        if pid <= 0 {
            return false;
        }
        Command::new("osascript")
            .args([
                "-e",
                &format!(
                    "tell application \"System Events\" to set frontmost of first process whose unix id is {pid} to true"
                ),
            ])
            .status()
            .is_ok_and(|s| s.success())
    }

    pub fn work_area() -> Option<Rect> {
        let out = Command::new("osascript")
            .args(["-e", "tell application \"Finder\" to get bounds of window of desktop"])
            .output()
            .ok()?;
        let s = String::from_utf8_lossy(&out.stdout);
        let nums: Vec<i32> = s
            .split(',')
            .filter_map(|p| p.trim().parse::<i32>().ok())
            .collect();
        if nums.len() == 4 && nums[2] > nums[0] && nums[3] > nums[1] {
            // Finder desktop bounds include menu bar (~28pt) and Dock (~75pt).
            let top = nums[1] + 28;
            let h = (nums[3] - top - 75).max(400);
            Some(Rect {
                x: nums[0],
                y: top,
                w: nums[2] - nums[0],
                h,
            })
        } else {
            None
        }
    }

    pub fn set_hidden(pid: i32, hide: bool) -> bool {
        if pid <= 0 {
            return false;
        }
        let val = if hide { "false" } else { "true" };
        Command::new("osascript")
            .args([
                "-e",
                &format!(
                    "tell application \"System Events\" to set visible of first process whose unix id is {pid} to {val}"
                ),
            ])
            .status()
            .is_ok_and(|s| s.success())
    }
}

#[cfg(windows)]
mod imp {
    use super::Rect;
    use windows_sys::Win32::Foundation::RECT;
    use windows_sys::Win32::UI::WindowsAndMessaging::{SPI_GETWORKAREA, SystemParametersInfoW};

    pub fn activate(_pid: i32) -> bool {
        false
    }

    pub fn work_area() -> Option<Rect> {
        let mut r = RECT {
            left: 0,
            top: 0,
            right: 0,
            bottom: 0,
        };
        let ok = unsafe {
            SystemParametersInfoW(SPI_GETWORKAREA, 0, (&mut r as *mut RECT).cast(), 0) != 0
        };
        if ok && r.right > r.left && r.bottom > r.top {
            Some(Rect {
                x: r.left,
                y: r.top,
                w: r.right - r.left,
                h: r.bottom - r.top,
            })
        } else {
            None
        }
    }

    pub fn set_hidden(_pid: i32, _hide: bool) -> bool {
        false
    }
}

#[cfg(not(any(target_os = "macos", windows)))]
mod imp {
    use super::Rect;

    pub fn activate(_pid: i32) -> bool {
        false
    }

    pub fn work_area() -> Option<Rect> {
        None
    }

    pub fn set_hidden(_pid: i32, _hide: bool) -> bool {
        false
    }
}

pub fn activate(pid: i32) -> bool {
    imp::activate(pid)
}

pub fn work_area() -> Option<Rect> {
    imp::work_area()
}

pub fn set_hidden(pid: i32, hide: bool) -> bool {
    imp::set_hidden(pid, hide)
}
