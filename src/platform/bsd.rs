use std::path::Path;

use super::{Capabilities, PlatformError, PlatformProvider, Result, SwapDevice, SwapInfo};

pub struct BsdBackend;

impl BsdBackend {
    pub fn new() -> Self {
        Self
    }
}

impl PlatformProvider for BsdBackend {
    fn system_ram(&mut self) -> Result<SwapInfo> {
        Err(PlatformError::Unsupported(
            "BSD backend not yet implemented",
        ))
    }
    fn system_swap(&mut self) -> Result<SwapInfo> {
        Err(PlatformError::Unsupported(
            "BSD backend not yet implemented",
        ))
    }
    fn swap_devices(&mut self) -> Result<Vec<SwapDevice>> {
        Err(PlatformError::Unsupported(
            "BSD backend not yet implemented",
        ))
    }
    fn swap_on(&self, _device: &Path, _priority: Option<i16>) -> Result<()> {
        Err(PlatformError::Unsupported(
            "BSD backend not yet implemented",
        ))
    }
    fn swap_off(&self, _device: &Path) -> Result<()> {
        Err(PlatformError::Unsupported(
            "BSD backend not yet implemented",
        ))
    }
    fn kill_process(&self, _pid: u32) -> Result<()> {
        Err(PlatformError::Unsupported(
            "kill_process not supported on this platform",
        ))
    }
    fn capabilities(&self) -> Capabilities {
        Capabilities {
            can_swap_on: true,
            has_per_process: false,
        }
    }
}
