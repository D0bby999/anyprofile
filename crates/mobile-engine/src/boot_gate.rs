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
    fn reserve(&mut self, charge: u64, available: Option<u64>) -> bool {
        let enough = match available {
            Some(mib) => mib >= 768 + self.reserved + charge,
            None => self.active == 0,
        };
        if self.active >= 2 || !enough {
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
    tokio::time::timeout(Duration::from_secs(120), async {
        loop {
            let available = sys::host_memory()
                .ok()
                .filter(|m| m.used_bytes > 0 && m.avail_bytes >= 0)
                .map(|m| m.avail_bytes as u64 >> 20);
            if BOOTS.lock().unwrap().reserve(charge, available) {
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
    fn reserves_host_headroom_and_limits_overlap() {
        let mut budget = Budget::default();
        assert!(!budget.reserve(1024, Some(1791)));
        assert!(budget.reserve(1024, Some(1792)));
        assert!(!budget.reserve(1024, Some(2048)));
        assert!(!budget.reserve(1024, None));
        assert!(budget.reserve(1024, Some(4096)));
        assert!(!budget.reserve(1024, Some(8192)));
        assert!(Budget::default().reserve(1024, None));
    }
}
