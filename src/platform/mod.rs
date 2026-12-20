pub mod boot;
pub mod error;
pub mod factory;
pub mod fstab;
#[cfg(target_os = "linux")]
pub mod linux;
pub mod path_completions;
#[cfg(target_os = "linux")]
pub(crate) mod swap_discovery;
pub mod swap_target;
pub mod types;
#[cfg(any(not(target_os = "linux"), test))]
pub mod unsupported;

pub use boot::{BootOrigin, BootOrigins};
pub use error::{PlatformError, Result};
pub use swap_target::{ExistingTarget, TargetInspection, required_space};
pub use types::*;

use std::path::Path;

use tokio_util::sync::CancellationToken;

/// Swap control and signalling other users' processes need root; the UI warns up front.
pub fn running_as_root() -> bool {
    #[cfg(unix)]
    return nix::unistd::geteuid().is_root();
    #[cfg(not(unix))]
    return false;
}

/// Checks `cancel` between steps and stops, removing what it created, once it is set.
pub type CreateSwapJob =
    Box<dyn FnOnce(&CancellationToken, &mut dyn FnMut(CreateSwapProgress)) + Send>;

pub trait PlatformProvider: Send + Sync {
    fn system_swap(&mut self) -> Result<SwapInfo>;
    fn system_ram(&mut self) -> Result<SwapInfo>;
    fn swap_devices(&mut self) -> Result<Vec<SwapDevice>>;
    /// `None` when the zswap module is absent. Never an error: a collection must not fail on it.
    fn zswap_status(&mut self) -> Option<ZswapStatus> {
        None
    }
    /// `include_cgroups` asks for the cgroup path of each process, which costs a read per process.
    fn process_list(&mut self, _include_cgroups: bool) -> Result<Vec<ProcessRow>> {
        Ok(vec![])
    }
    fn swap_on(&self, device: &Path, priority: Option<i16>) -> Result<()>;
    fn swap_off(&self, device: &Path) -> Result<()>;
    fn swap_reset(&self, device: &Path, priority: Option<i16>) -> Result<()> {
        self.swap_off(device)?;
        self.swap_on(device, priority)
    }
    fn kill_process(&self, pid: u32) -> Result<()>;
    /// Refuses anything but a regular file, before a swapoff that would precede its deletion.
    fn check_swap_file_deletable(&self, _path: &Path) -> Result<()> {
        Err(PlatformError::Unsupported(
            "deleting swap files is not supported on this platform",
        ))
    }
    fn delete_swap_file(&self, _path: &Path) -> Result<()> {
        Err(PlatformError::Unsupported(
            "deleting swap files is not supported on this platform",
        ))
    }
    fn capabilities(&self) -> Capabilities;
    /// What brings each of `devices` up at boot. `None` when the platform cannot tell, so a
    /// failed read never makes every device look lost.
    fn boot_origins(&mut self, _devices: &[SwapDevice]) -> Option<BootOrigins> {
        None
    }
    /// Makes the device swap again after a reboot; `priority` is written only when a user
    /// could have asked for it.
    fn persist_swap(&self, _path: &Path, _priority: Option<i16>) -> Result<()> {
        Err(PlatformError::Unsupported(
            "persisting swap at boot is not supported on this platform",
        ))
    }
    /// Takes the one boot entry that names the device out of the boot configuration.
    fn unpersist_swap(&self, _path: &Path) -> Result<()> {
        Err(PlatformError::Unsupported(
            "persisting swap at boot is not supported on this platform",
        ))
    }
    /// Facts about the place a swap file typed in the wizard would go.
    fn inspect_swap_target(&self, path: &str) -> TargetInspection {
        TargetInspection::unknown(path.to_string())
    }
    /// Drops any cached device discovery so the next `swap_devices` sees the current system.
    fn invalidate_device_cache(&self) {}
    /// Builds the self-contained work of one swap-file creation. The bridge runs it on its own
    /// thread, so the backend never learns about the channel that carries the progress.
    fn prepare_create_swap(&self, _request: CreateSwapRequest) -> CreateSwapJob {
        Box::new(|_cancel, report| {
            report(CreateSwapProgress::StepUpdate {
                step: StepId::TargetFile,
                status: StepStatus::Error(
                    PlatformError::Unsupported(
                        "creating swap files is not supported on this platform",
                    )
                    .to_string(),
                ),
            });
        })
    }
}
