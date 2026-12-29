// SPDX-License-Identifier: AGPL-3.0-or-later
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn main() {
    let code = anyprofile_desktop::run();
    if code != 0 {
        std::process::exit(code);
    }
}
