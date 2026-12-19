use std::path::PathBuf;

use crate::actions::DeviceOpKind;
use crate::platform::CreateSwapRequest;

/// Work the reducer asks the platform bridge to do. Pure data: deciding to send one is
/// the reducer's job, running it is the bridge's.
#[derive(Debug, Clone, PartialEq)]
pub enum PlatformCommand {
    Collect {
        include_processes: bool,
    },
    DeviceOp {
        path: PathBuf,
        kind: DeviceOpKind,
        priority: Option<i16>,
    },
    CreateSwap(CreateSwapRequest),
    KillProcess {
        pid: u32,
    },
    ListPathCompletions {
        partial: String,
    },
    Shutdown,
}
