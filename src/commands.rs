use crate::actions::DeviceOpRequest;
use crate::platform::{CreateSwapRequest, TunableChange};

/// Work the reducer asks the platform bridge to do. Pure data: deciding to send one is
/// the reducer's job, running it is the bridge's.
#[derive(Debug, Clone, PartialEq)]
pub enum PlatformCommand {
    Collect {
        include_processes: bool,
        include_cgroups: bool,
    },
    DeviceOp(DeviceOpRequest),
    CreateSwap(CreateSwapRequest),
    KillProcess {
        pid: u32,
    },
    ListPathCompletions {
        partial: String,
    },
    LoadTuning,
    ApplyTunables {
        changes: Vec<TunableChange>,
    },
    PersistTunable(TunableChange),
    Shutdown,
}
