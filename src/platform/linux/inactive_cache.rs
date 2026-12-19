use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use crate::platform::SwapDevice;

/// Remembers the result of the expensive inactive-device scan (`/dev` header probes and
/// swap-file lookups) between collections, so the one-second tick only reads `/proc/swaps`.
pub(super) struct InactiveDeviceCache {
    refresh_interval: Duration,
    entry: Option<CacheEntry>,
    invalidated: Arc<AtomicBool>,
}

struct CacheEntry {
    discovered_at: Instant,
    devices: Vec<SwapDevice>,
}

impl InactiveDeviceCache {
    pub(super) fn new(refresh_interval: Duration) -> Self {
        Self {
            refresh_interval,
            entry: None,
            invalidated: Arc::new(AtomicBool::new(false)),
        }
    }

    /// Lets code running on another thread (the create-swap job) force the next refresh.
    pub(super) fn invalidation_flag(&self) -> Arc<AtomicBool> {
        Arc::clone(&self.invalidated)
    }

    pub(super) fn invalidate(&self) {
        self.invalidated.store(true, Ordering::Release);
    }

    pub(super) fn devices(
        &mut self,
        now: Instant,
        discover: impl FnOnce() -> Vec<SwapDevice>,
    ) -> &[SwapDevice] {
        let invalidated = self.invalidated.swap(false, Ordering::AcqRel);
        let is_fresh = self.entry.as_ref().is_some_and(|entry| {
            now.saturating_duration_since(entry.discovered_at) < self.refresh_interval
        });
        if invalidated || !is_fresh {
            self.entry = Some(CacheEntry {
                discovered_at: now,
                devices: discover(),
            });
        }
        self.entry
            .as_ref()
            .map_or(&[][..], |entry| entry.devices.as_slice())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::platform::SwapKind;
    use std::cell::Cell;
    use std::path::PathBuf;

    const REFRESH_INTERVAL: Duration = Duration::from_secs(15);

    fn inactive_device(path: &str) -> SwapDevice {
        SwapDevice {
            path: PathBuf::from(path),
            total: 4096,
            used: 0,
            priority: 0,
            kind: SwapKind::Partition,
            active: false,
        }
    }

    fn paths(devices: &[SwapDevice]) -> Vec<PathBuf> {
        devices.iter().map(|device| device.path.clone()).collect()
    }

    #[test]
    fn first_lookup_runs_the_discovery() {
        let mut cache = InactiveDeviceCache::new(REFRESH_INTERVAL);
        let runs = Cell::new(0);

        let devices = cache.devices(Instant::now(), || {
            runs.set(runs.get() + 1);
            vec![inactive_device("/dev/sda3")]
        });

        assert_eq!(paths(devices), vec![PathBuf::from("/dev/sda3")]);
        assert_eq!(runs.get(), 1);
    }

    #[test]
    fn lookup_within_the_interval_reuses_the_cached_devices() {
        let mut cache = InactiveDeviceCache::new(REFRESH_INTERVAL);
        let start = Instant::now();
        let runs = Cell::new(0);
        let discover = || {
            runs.set(runs.get() + 1);
            vec![inactive_device("/dev/sda3")]
        };

        cache.devices(start, discover);
        let devices = cache.devices(start + Duration::from_secs(14), || {
            runs.set(runs.get() + 1);
            vec![]
        });

        assert_eq!(paths(devices), vec![PathBuf::from("/dev/sda3")]);
        assert_eq!(runs.get(), 1);
    }

    #[test]
    fn lookup_once_the_interval_elapsed_discovers_again() {
        let mut cache = InactiveDeviceCache::new(REFRESH_INTERVAL);
        let start = Instant::now();
        cache.devices(start, || vec![inactive_device("/dev/sda3")]);

        let devices = cache.devices(start + REFRESH_INTERVAL, || {
            vec![inactive_device("/dev/sdb1")]
        });

        assert_eq!(paths(devices), vec![PathBuf::from("/dev/sdb1")]);
    }

    #[test]
    fn invalidation_forces_discovery_inside_the_interval() {
        let mut cache = InactiveDeviceCache::new(REFRESH_INTERVAL);
        let start = Instant::now();
        cache.devices(start, || vec![inactive_device("/dev/sda3")]);

        cache.invalidate();
        let devices = cache.devices(start + Duration::from_secs(1), || {
            vec![inactive_device("/swapfile")]
        });

        assert_eq!(paths(devices), vec![PathBuf::from("/swapfile")]);
    }

    #[test]
    fn invalidation_through_the_shared_flag_forces_discovery() {
        let mut cache = InactiveDeviceCache::new(REFRESH_INTERVAL);
        let start = Instant::now();
        cache.devices(start, || vec![inactive_device("/dev/sda3")]);

        cache.invalidation_flag().store(true, Ordering::Release);
        let devices = cache.devices(start + Duration::from_secs(1), Vec::new);

        assert!(devices.is_empty());
    }

    #[test]
    fn invalidation_is_consumed_by_the_refresh_it_caused() {
        let mut cache = InactiveDeviceCache::new(REFRESH_INTERVAL);
        let start = Instant::now();
        cache.invalidate();
        cache.devices(start, || vec![inactive_device("/dev/sda3")]);

        let runs = Cell::new(0);
        let devices = cache.devices(start + Duration::from_secs(1), || {
            runs.set(runs.get() + 1);
            vec![]
        });

        assert_eq!(paths(devices), vec![PathBuf::from("/dev/sda3")]);
        assert_eq!(runs.get(), 0);
    }
}
