// SPDX-License-Identifier: AGPL-3.0-or-later
use std::sync::Mutex;
use std::time::Duration;

use native_bridge::sys;

#[derive(Default)]
struct Budget {
    active: usize,
    reserved: u64,
}

static BOOTS: Mutex<Budget> = Mutex::new(Budget {
    active: 0,
    reserved: 0,
});

impl Budget {
    fn wait_limit(&self) -> Duration {
        let memory_wait = Duration::from_secs(120);
        if self.active == 0 {
            memory_wait
        } else {
            crate::adb::BOOT_TIMEOUT + memory_wait
        }
    }

    fn reserve(&mut self, charge: u64, available: Option<u64>, max_active: usize) -> bool {
        let enough = match available {
            Some(mib) => mib >= 768 + self.reserved + charge,
            None => self.active == 0,
        };
        if self.active >= max_active || !enough {
            return false;
        }
        self.active += 1;
        self.reserved += charge;
        true
    }
}

pub(crate) struct BootPermit(u64);

impl Drop for BootPermit {
    fn drop(&mut self) {
        let mut budget = BOOTS.lock().unwrap();
        budget.active -= 1;
        budget.reserved -= self.0;
    }
}

pub(crate) async fn acquire(ram_mb: i32) -> Result<BootPermit, String> {
    // Budget the boot working set, not the balloonable guest address space.
    let charge = if ram_mb > 0 {
        ram_mb.min(1024) as u64
    } else {
        1024
    };
    static QUEUE: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
    let _turn = QUEUE.lock().await;
    let limit = BOOTS.lock().unwrap().wait_limit();
    tokio::time::timeout(limit, async {
        loop {
            let memory = sys::host_memory().ok();
            let compact_mac = cfg!(target_os = "macos")
                && memory
                    .as_ref()
                    .is_none_or(|m| m.total_bytes <= 16_i64 << 30);
            let available = memory
                .filter(|m| m.used_bytes > 0 && m.avail_bytes >= 0)
                .map(|m| m.avail_bytes as u64 >> 20);
            if BOOTS
                .lock()
                .unwrap()
                .reserve(charge, available, if compact_mac { 1 } else { 2 })
            {
                return BootPermit(charge);
            }
            tokio::time::sleep(Duration::from_millis(250)).await;
        }
    })
    .await
    .map_err(|_| "Mobile boot queue timed out. Free RAM or wait for other devices to boot.".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn queue_allows_an_active_boot_to_finish_before_memory_timeout() {
        let mut budget = Budget::default();
        assert_eq!(budget.wait_limit(), Duration::from_secs(120));
        assert!(budget.reserve(1024, None, 1));
        assert!(!budget.reserve(1024, Some(8192), 1));
        assert!(budget.wait_limit() > crate::adb::BOOT_TIMEOUT);
    }

    #[test]
    fn reserves_host_headroom_and_limits_overlap() {
        let mut budget = Budget::default();
        assert!(!budget.reserve(1024, Some(1791), 2));
        assert!(budget.reserve(1024, Some(1792), 2));
        assert!(!budget.reserve(1024, Some(2048), 2));
        assert!(!budget.reserve(1024, None, 2));
        assert!(budget.reserve(1024, Some(4096), 2));
        assert!(!budget.reserve(1024, Some(8192), 2));
        assert!(Budget::default().reserve(1024, None, 2));
    }
}
