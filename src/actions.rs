use std::path::PathBuf;

use crate::app::Tab;
use crate::create_swap::CreateSwapField;
use crate::platform::{
    BootOrigins, CreateSwapProgress, MemSnapshot, TargetInspection, TuningSnapshot,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DeviceOpKind {
    On,
    Off,
    OffAndDelete,
    DeleteOnly,
    Reset,
    AddToFstab,
    RemoveFromFstab,
    /// `swapoff`, then the file's `/etc/fstab` line is removed, then the file is deleted.
    OffDeleteAndRemoveFstab,
    /// The file's `/etc/fstab` line is removed, then the file is deleted.
    DeleteAndRemoveFstab,
}

impl DeviceOpKind {
    /// The command the operation runs, as shown in the status bar while it is in flight.
    pub fn command_label(self) -> &'static str {
        match self {
            Self::On => "swapon",
            Self::Off => "swapoff",
            Self::OffAndDelete => "swapoff+rm",
            Self::DeleteOnly => "rm",
            Self::Reset => "reset",
            Self::AddToFstab => "fstab+",
            Self::RemoveFromFstab => "fstab-",
            Self::OffDeleteAndRemoveFstab => "swapoff+rm+fstab",
            Self::DeleteAndRemoveFstab => "rm+fstab",
        }
    }

    /// The verb of the confirmation question.
    pub fn confirmation_label(self) -> &'static str {
        match self {
            Self::On => "Activate",
            Self::Off => "Deactivate",
            Self::OffAndDelete => "Deactivate & Delete",
            Self::DeleteOnly => "Delete File",
            Self::Reset => "Reset",
            Self::AddToFstab => "Add to fstab",
            Self::RemoveFromFstab => "Remove from fstab",
            Self::OffDeleteAndRemoveFstab => "Deactivate, Delete & Clean fstab",
            Self::DeleteAndRemoveFstab => "Delete File & fstab Line",
        }
    }
}

/// An operation on one device: held by the confirmation modal until the user agrees, then
/// carried by the action and the platform command that run it.
#[derive(Debug, Clone, PartialEq)]
pub struct DeviceOpRequest {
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
    SwapRate,
    Cpu,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SortDirection {
    Asc,
    Desc,
}

#[derive(Debug, Clone)]
#[expect(
    clippy::large_enum_variant,
    reason = "one snapshot a second goes through the channel; boxing it would touch every test that builds one"
)]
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
    ExecuteDeviceOp(DeviceOpRequest),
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
    /// Opens the detail of the selected process; on a group row it folds or unfolds the group.
    OpenSelectedProcessDetail,
    CycleProcessGrouping,
    ExpandSelectedGroup,
    CollapseSelectedGroup,
    CloseProcessDetail,
    ConfirmKillProcess,
    CancelKillProcess,
    KillProcess {
        pid: u32,
    },
    KillProcessResult {
        pid: u32,
        result: Result<(), String>,
    },
    OpenHelp,
    CloseHelp,
    /// Rows to scroll the help by; negative scrolls up.
    HelpScroll(i16),
    /// Opens the explanation of what is selected on the active tab.
    ExplainSelected,
    CloseExplain,
    /// Rows to scroll the explanation by; negative scrolls up.
    ExplainScroll(i16),
    OverviewPanelUp,
    OverviewPanelDown,
    /// `b` on the Devices tab: asks to add the selected device to `/etc/fstab`, or to remove it.
    RequestBootEntry,
    ToggleConfirmRemoveFstabLine,
    /// `None` when the backend could not read the boot configuration, which makes every
    /// device's origin unknown again instead of keeping a stale answer.
    UpdateBootOrigins(Option<BootOrigins>),
    CreateSwapToggleOnBoot,
    CreateSwapTargetInspected(TargetInspection),
    TuningLoaded(TuningSnapshot),
    TuningUp,
    TuningDown,
    TuningStartEdit,
    TuningEditChar(char),
    TuningEditBackspace,
    TuningEditCancel,
    TuningEditSubmit,
    TuningPersist,
    TuningUndo,
}

#[cfg(test)]
mod tests {
    use super::*;
    use rstest::rstest;

    #[rstest]
    #[case::on(DeviceOpKind::On, "swapon", "Activate")]
    #[case::off(DeviceOpKind::Off, "swapoff", "Deactivate")]
    #[case::off_and_delete(DeviceOpKind::OffAndDelete, "swapoff+rm", "Deactivate & Delete")]
    #[case::delete_only(DeviceOpKind::DeleteOnly, "rm", "Delete File")]
    #[case::reset(DeviceOpKind::Reset, "reset", "Reset")]
    #[case::add_to_fstab(DeviceOpKind::AddToFstab, "fstab+", "Add to fstab")]
    #[case::remove_from_fstab(DeviceOpKind::RemoveFromFstab, "fstab-", "Remove from fstab")]
    #[case::off_delete_and_remove_fstab(
        DeviceOpKind::OffDeleteAndRemoveFstab,
        "swapoff+rm+fstab",
        "Deactivate, Delete & Clean fstab"
    )]
    #[case::delete_and_remove_fstab(
        DeviceOpKind::DeleteAndRemoveFstab,
        "rm+fstab",
        "Delete File & fstab Line"
    )]
    fn device_op_kind_labels(
        #[case] kind: DeviceOpKind,
        #[case] command: &str,
        #[case] confirmation: &str,
    ) {
        assert_eq!(kind.command_label(), command);
        assert_eq!(kind.confirmation_label(), confirmation);
    }
}
