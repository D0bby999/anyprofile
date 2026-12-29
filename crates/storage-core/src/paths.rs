// SPDX-License-Identifier: AGPL-3.0-or-later

use std::fs;
use std::path::{Path, PathBuf};

use crate::error::{Result, StorageError};

pub const ENV_DATA_DIR: &str = "ANYPROFILE_DATA_DIR";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Dirs {
    pub root: PathBuf,
}

impl Dirs {
    pub fn new(root: impl Into<PathBuf>) -> Self {
        Self { root: root.into() }
    }

    pub fn default_dirs() -> Result<Self> {
        if let Ok(v) = std::env::var(ENV_DATA_DIR)
            && !v.is_empty()
        {
            let p = PathBuf::from(&v);
            if p.is_absolute() {
                return Ok(Self { root: p });
            }
        }
        // Match Go's os.UserConfigDir(): ~/Library/Application Support on macOS,
        // %AppData% on Windows, $XDG_CONFIG_HOME / ~/.config on Linux.
        let base = dirs::config_dir()
            .ok_or_else(|| StorageError::Other("cannot determine user config directory".into()))?;
        Ok(Self {
            root: base.join("AnyProfile"),
        })
    }

    pub fn db(&self) -> PathBuf {
        self.root.join("anyprofile.db")
    }

    pub fn vault(&self) -> PathBuf {
        self.root.join("secrets.vault")
    }

    pub fn engines(&self) -> PathBuf {
        self.root.join("engines")
    }

    pub fn engine(&self, id: &str, ver: &str) -> PathBuf {
        self.engines().join(id).join(ver)
    }

    pub fn profiles(&self) -> PathBuf {
        self.root.join("profiles")
    }

    pub fn profile(&self, id: &str) -> PathBuf {
        self.profiles().join(id)
    }

    pub fn logs(&self) -> PathBuf {
        self.root.join("logs")
    }

    pub fn backups(&self) -> PathBuf {
        self.root.join("backups")
    }

    pub fn snapshots(&self) -> PathBuf {
        self.root.join("snapshots")
    }

    pub fn profile_snapshots(&self, id: &str) -> PathBuf {
        self.snapshots().join(id)
    }

    pub fn extensions(&self) -> PathBuf {
        self.root.join("extensions")
    }

    pub fn extension(&self, id: &str) -> PathBuf {
        self.extensions().join(id)
    }

    pub fn uploads(&self) -> PathBuf {
        self.root.join("uploads")
    }

    pub fn recipes(&self) -> PathBuf {
        self.root.join("recipes")
    }

    pub fn pro(&self) -> PathBuf {
        self.root.join("pro")
    }

    pub fn tools(&self) -> PathBuf {
        self.root.join("tools")
    }

    pub fn mobile(&self) -> PathBuf {
        self.root.join("mobile")
    }

    pub fn mobile_devices(&self) -> PathBuf {
        self.mobile().join("devices")
    }

    pub fn mobile_device(&self, id: &str) -> PathBuf {
        self.mobile_devices().join(id)
    }

    pub fn mobile_backups(&self) -> PathBuf {
        self.mobile().join("backups")
    }

    pub fn mobile_backup(&self, id: &str) -> PathBuf {
        self.mobile_backups().join(id)
    }

    pub fn mobile_runtime(&self) -> PathBuf {
        self.mobile().join("runtime")
    }

    pub fn purging(&self) -> PathBuf {
        self.root.join(".purging")
    }

    pub fn ensure(&self) -> Result<()> {
        let all = [
            self.root.clone(),
            self.engines(),
            self.profiles(),
            self.logs(),
            self.backups(),
            self.snapshots(),
            self.extensions(),
            self.uploads(),
            self.recipes(),
            self.mobile_devices(),
            self.mobile_backups(),
        ];
        for p in &all {
            fs::create_dir_all(p)?;
            chmod_private_dir(p)?;
        }
        Ok(())
    }
}

#[cfg(unix)]
fn chmod_private_dir(path: &Path) -> std::io::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    fs::set_permissions(path, fs::Permissions::from_mode(0o700))
}

#[cfg(not(unix))]
fn chmod_private_dir(_path: &Path) -> std::io::Result<()> {
    Ok(())
}
