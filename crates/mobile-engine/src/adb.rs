// SPDX-License-Identifier: AGPL-3.0-or-later

use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;

use tokio::process::Command;

#[derive(Debug, Clone)]
pub struct Adb {
    pub bin: PathBuf,
    pub serial: String,
}

impl Adb {
    pub fn new(bin: impl Into<PathBuf>, serial: impl Into<String>) -> Self {
        Self {
            bin: bin.into(),
            serial: serial.into(),
        }
    }

    pub fn for_port(bin: impl Into<PathBuf>, port: u16) -> Self {
        Self::new(bin, format!("127.0.0.1:{port}"))
    }

    pub async fn run(&self, args: &[&str], timeout: Duration) -> Result<Vec<u8>, String> {
        let mut full: Vec<&str> = Vec::with_capacity(args.len() + 2);
        if !self.serial.is_empty() {
            full.push("-s");
            full.push(&self.serial);
        }
        full.extend_from_slice(args);

        let child = Command::new(&self.bin)
            .args(&full)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|e| format!("spawn adb: {e}"))?;

        let out = tokio::time::timeout(timeout, child.wait_with_output())
            .await
            .map_err(|_| format!("adb {:?}: timeout", args))?
            .map_err(|e| format!("adb {:?}: {e}", args))?;

        if !out.status.success() {
            let err = String::from_utf8_lossy(&out.stderr);
            let msg = if err.trim().is_empty() {
                String::from_utf8_lossy(&out.stdout).trim().to_string()
            } else {
                err.trim().to_string()
            };
            return Err(format!("adb {:?}: {msg}", args));
        }
        Ok(out.stdout)
    }

    pub async fn connect(&self) -> Result<(), String> {
        let _ = Command::new(&self.bin)
            .args(["connect", &self.serial])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .await;
        Ok(())
    }

    pub async fn disconnect(&self) {
        let _ = Command::new(&self.bin)
            .args(["disconnect", &self.serial])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .await;
    }

    pub async fn shell(&self, cmd: &str, timeout: Duration) -> Result<String, String> {
        let bytes = self.run(&["shell", cmd], timeout).await?;
        Ok(String::from_utf8_lossy(&bytes).into_owned())
    }

    pub async fn push(&self, local: &Path, remote: &str) -> Result<(), String> {
        let local_s = local.to_string_lossy();
        self.run(&["push", &local_s, remote], Duration::from_secs(120))
            .await?;
        Ok(())
    }

    pub async fn pull(&self, remote: &str, local: &Path) -> Result<(), String> {
        let local_s = local.to_string_lossy();
        self.run(&["pull", remote, &local_s], Duration::from_secs(120))
            .await?;
        Ok(())
    }

    pub async fn install(&self, apk: &Path) -> Result<(), String> {
        let s = apk.to_string_lossy();
        self.run(&["install", "-r", "-g", &s], Duration::from_secs(180))
            .await?;
        Ok(())
    }

    pub async fn uninstall(&self, pkg: &str) -> Result<(), String> {
        self.run(&["uninstall", pkg], Duration::from_secs(60))
            .await?;
        Ok(())
    }

    pub async fn screencap_png(&self) -> Result<Vec<u8>, String> {
        self.run(&["exec-out", "screencap", "-p"], Duration::from_secs(15))
            .await
    }

    pub async fn wait_boot(&self, timeout: Duration) -> Result<(), String> {
        let deadline = tokio::time::Instant::now() + timeout;
        loop {
            let _ = self.connect().await;
            if let Ok(out) = self
                .shell("getprop sys.boot_completed", Duration::from_secs(4))
                .await
                && out.trim() == "1"
            {
                return Ok(());
            }
            if tokio::time::Instant::now() >= deadline {
                return Err("android boot timed out".into());
            }
            tokio::time::sleep(Duration::from_millis(750)).await;
        }
    }

    pub async fn list_usb_devices(bin: &Path) -> Result<Vec<String>, String> {
        let out = Command::new(bin)
            .arg("devices")
            .output()
            .await
            .map_err(|e| e.to_string())?;
        let text = String::from_utf8_lossy(&out.stdout);
        let mut serials = Vec::new();
        for line in text.lines().skip(1) {
            let parts: Vec<&str> = line.split_whitespace().collect();
            if parts.len() >= 2
                && parts[1] == "device"
                && !parts[0].starts_with("127.0.0.1:")
                && !parts[0].starts_with("emulator-")
            {
                serials.push(parts[0].to_string());
            }
        }
        Ok(serials)
    }
}
