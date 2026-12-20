use std::path::Path;

use super::{Capabilities, PlatformError, PlatformProvider, Result, SwapDevice, SwapInfo};

/// Backend for platforms swaptop does not manage yet: every operation reports `Unsupported`.
pub struct UnsupportedBackend {
    reason: &'static str,
    can_swap_on: bool,
}

impl UnsupportedBackend {
    pub fn new(reason: &'static str, can_swap_on: bool) -> Self {
        Self {
            reason,
            can_swap_on,
        }
    }

    fn unsupported<T>(&self) -> Result<T> {
        Err(PlatformError::Unsupported(self.reason))
    }
}

impl PlatformProvider for UnsupportedBackend {
    fn system_ram(&mut self) -> Result<SwapInfo> {
        self.unsupported()
    }
    fn system_swap(&mut self) -> Result<SwapInfo> {
        self.unsupported()
    }
    fn swap_devices(&mut self) -> Result<Vec<SwapDevice>> {
        self.unsupported()
    }
    fn swap_on(&self, _device: &Path, _priority: Option<i16>) -> Result<()> {
        self.unsupported()
    }
    fn swap_off(&self, _device: &Path) -> Result<()> {
        self.unsupported()
    }
    fn kill_process(&self, _pid: u32) -> Result<()> {
        self.unsupported()
    }
    fn capabilities(&self) -> Capabilities {
        Capabilities {
            can_swap_on: self.can_swap_on,
            has_per_process: false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn backend() -> UnsupportedBackend {
        UnsupportedBackend::new("Plan 9 backend not yet implemented", true)
    }

    fn unsupported_message<T: std::fmt::Debug>(result: Result<T>) -> &'static str {
        match result {
            Err(PlatformError::Unsupported(message)) => message,
            other => panic!("expected Unsupported, got {other:?}"),
        }
    }

    #[test]
    fn every_operation_reports_the_reason_it_was_built_with() {
        let mut backend = backend();
        let device = Path::new("/dev/sda1");
        let expected = "Plan 9 backend not yet implemented";

        assert_eq!(unsupported_message(backend.system_ram()), expected);
        assert_eq!(unsupported_message(backend.system_swap()), expected);
        assert_eq!(unsupported_message(backend.swap_devices()), expected);
        assert_eq!(unsupported_message(backend.swap_on(device, None)), expected);
        assert_eq!(unsupported_message(backend.swap_off(device)), expected);
        assert_eq!(unsupported_message(backend.kill_process(2)), expected);
    }

    #[test]
    fn boot_configuration_is_unsupported_and_unknown() {
        let mut backend = backend();

        assert!(backend.boot_origins(&[]).is_none());
        assert!(matches!(
            backend.persist_swap(Path::new("/swapfile"), None),
            Err(PlatformError::Unsupported(_))
        ));
        assert!(matches!(
            backend.unpersist_swap(Path::new("/swapfile")),
            Err(PlatformError::Unsupported(_))
        ));
        assert_eq!(backend.inspect_swap_target("/swapfile").filesystem, None);
    }

    #[test]
    fn capabilities_follow_the_constructor_and_never_offer_per_process() {
        let capabilities =
            UnsupportedBackend::new("macOS backend not yet implemented", false).capabilities();

        assert!(!capabilities.can_swap_on);
        assert!(!capabilities.has_per_process);
        assert!(backend().capabilities().can_swap_on);
    }
}
