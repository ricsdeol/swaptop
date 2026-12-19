use std::path::Path;

use super::{Capabilities, PlatformError, PlatformProvider, Result, SwapDevice, SwapInfo};

pub struct WindowsBackend;

impl WindowsBackend {
    pub fn new() -> Self {
        Self
    }
}

impl PlatformProvider for WindowsBackend {
    fn system_ram(&mut self) -> Result<SwapInfo> {
        Err(PlatformError::Unsupported(
            "Windows backend not yet implemented",
        ))
    }
    fn system_swap(&mut self) -> Result<SwapInfo> {
        Err(PlatformError::Unsupported(
            "Windows backend not yet implemented",
        ))
    }
    fn swap_devices(&mut self) -> Result<Vec<SwapDevice>> {
        Err(PlatformError::Unsupported(
            "Windows backend not yet implemented",
        ))
    }
    fn swap_on(&self, _device: &Path, _priority: Option<i16>) -> Result<()> {
        Err(PlatformError::Unsupported("not supported on Windows"))
    }
    fn swap_off(&self, _device: &Path) -> Result<()> {
        Err(PlatformError::Unsupported("not supported on Windows"))
    }
    fn kill_process(&self, _pid: u32) -> Result<()> {
        Err(PlatformError::Unsupported(
            "kill_process not supported on Windows",
        ))
    }
    fn capabilities(&self) -> Capabilities {
        Capabilities {
            can_swap_on: false,
            has_per_process: false,
        }
    }
}
