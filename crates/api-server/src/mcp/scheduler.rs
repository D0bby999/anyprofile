// SPDX-License-Identifier: AGPL-3.0-or-later

//! Per-device FIFO scheduler on Tokio: serializes operations targeting the same Android VM
//! without blocking sibling devices, while bounding queued callers (`MAX_PENDING`).

use std::collections::HashMap;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use tokio::sync::{OwnedMutexGuard, Mutex as AsyncMutex};

pub const MAX_PENDING_PER_DEVICE: usize = 32;

struct DeviceLane {
    lock: Arc<AsyncMutex<()>>,
    pending: AtomicUsize,
}

#[derive(Default)]
pub struct MobileScheduler {
    lanes: Mutex<HashMap<String, Arc<DeviceLane>>>,
}

pub struct DevicePermit {
    _guard: OwnedMutexGuard<()>,
    lane: Arc<DeviceLane>,
}

impl Drop for DevicePermit {
    fn drop(&mut self) {
        self.lane.pending.fetch_sub(1, Ordering::AcqRel);
    }
}

impl MobileScheduler {
    pub fn new() -> Self {
        Self::default()
    }

    pub async fn acquire(&self, device_id: &str) -> Result<DevicePermit, String> {
        let lane = {
            let mut map = self.lanes.lock().unwrap();
            Arc::clone(
                map.entry(device_id.to_string())
                    .or_insert_with(|| {
                        Arc::new(DeviceLane {
                            lock: Arc::new(AsyncMutex::new(())),
                            pending: AtomicUsize::new(0),
                        })
                    }),
            )
        };
        let prev = lane.pending.fetch_add(1, Ordering::AcqRel);
        if prev >= MAX_PENDING_PER_DEVICE {
            lane.pending.fetch_sub(1, Ordering::AcqRel);
            return Err(format!(
                "device {device_id} queue is full (>{MAX_PENDING_PER_DEVICE} pending operations)"
            ));
        }
        // If cancelled while waiting for the lock, drop guard restores pending count.
        struct CancelGuard(Arc<DeviceLane>, bool);
        impl Drop for CancelGuard {
            fn drop(&mut self) {
                if !self.1 {
                    self.0.pending.fetch_sub(1, Ordering::AcqRel);
                }
            }
        }
        let mut cancel = CancelGuard(Arc::clone(&lane), false);
        let guard = Arc::clone(&lane.lock).lock_owned().await;
        cancel.1 = true;
        Ok(DevicePermit {
            _guard: guard,
            lane,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[tokio::test]
    async fn serializes_same_device_fifo_without_blocking_other_devices() {
        let sched = Arc::new(MobileScheduler::new());
        let order = Arc::new(Mutex::new(Vec::<&'static str>::new()));

        let p1 = sched.acquire("d1").await.unwrap();
        let s2 = Arc::clone(&sched);
        let o2 = Arc::clone(&order);
        let t_d1_second = tokio::spawn(async move {
            let _p = s2.acquire("d1").await.unwrap();
            o2.lock().unwrap().push("d1-second");
        });

        let s3 = Arc::clone(&sched);
        let o3 = Arc::clone(&order);
        let t_d2 = tokio::spawn(async move {
            let _p = s3.acquire("d2").await.unwrap();
            o3.lock().unwrap().push("d2-parallel");
        });

        // d2 must finish while d1 still holds p1.
        t_d2.await.unwrap();
        assert_eq!(*order.lock().unwrap(), vec!["d2-parallel"]);

        tokio::time::sleep(Duration::from_millis(15)).await;
        order.lock().unwrap().push("d1-first");
        drop(p1);
        t_d1_second.await.unwrap();
        assert_eq!(
            *order.lock().unwrap(),
            vec!["d2-parallel", "d1-first", "d1-second"]
        );
    }
}
