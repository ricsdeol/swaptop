use std::path::PathBuf;

use crate::app::Tab;
use crate::create_swap::CreateSwapField;
use crate::platform::{CreateSwapProgress, MemSnapshot};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DeviceOpKind {
    On,
    Off,
    OffAndDelete,
    DeleteOnly,
    Reset,
}

/// Operation awaiting confirmation, bound to the device it was requested for.
#[derive(Debug, Clone, PartialEq)]
pub struct PendingDeviceOp {
    pub path: PathBuf,
    pub kind: DeviceOpKind,
    /// Priority to restore when the operation re-activates the device; `None` keeps the kernel default.
    pub priority: Option<i16>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum OpStatus {
    Running,
    Done,
    Error(String),
}

#[derive(Debug, Clone)]
pub struct DeviceOp {
    pub path: PathBuf,
    pub kind: DeviceOpKind,
    pub status: OpStatus,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SortColumn {
    Pid,
    Name,
    User,
    Rss,
    Swap,
    Cpu,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SortDir {
    Asc,
    Desc,
}

// ── Actions ───────────────────────────────────────────────────────────────────

#[derive(Debug, Clone)]
pub enum Action {
    // Global
    Quit,
    NextTab,
    PrevTab,
    SelectTab(Tab),
    UpdateSnapshot(MemSnapshot),
    SetError(String),
    /// Periodic heartbeat; the reducer answers with a collection unless one is pending.
    Tick,
    CollectStarted,
    CollectFinished,
    DeviceUp,
    DeviceDown,
    RequestConfirm(DeviceOpKind),
    CancelConfirm,
    ExecuteDeviceOp {
        path: PathBuf,
        kind: DeviceOpKind,
        priority: Option<i16>,
    },
    DeviceOpUpdate(DeviceOp),
    NavigateUp,
    NavigateDown,
    SortBy(SortColumn),
    EnterFilterMode,
    FilterChar(char),
    FilterBackspace,
    ExitFilterMode,
    OpenCreateSwap,
    CloseCreateSwap,
    CreateSwapReturnToForm,
    CreateSwapFocusField(CreateSwapField),
    CreateSwapInputEvent(crossterm::event::Event),
    CreateSwapToggleUnit,
    CreateSwapToggleActivate,
    /// Starts the creation from the form, or the activation of the existing swap file the
    /// backend found; which one depends on the modal mode.
    CreateSwapSubmit,
    CreateSwapProgress(CreateSwapProgress),
    RequestPathCompletions(String),
    CreateSwapSetCompletions(Vec<String>),
    CreateSwapCompletionMove(i16),
    CreateSwapApplyCompletion,
    CreateSwapClearCompletions,
    RequestConfirmOffDelete,
    ToggleConfirmDeleteFile,
    CancelConfirmOffDelete,
    OpenSelectedProcessDetail,
    CloseProcessDetail,
    ConfirmKillProcess,
    CancelKillProcess,
    KillProcess {
        pid: u32,
    },
    KillProcessResult {
        pid: u32,
        success: bool,
        msg: Option<String>,
    },
}
