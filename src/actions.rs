use std::path::PathBuf;

use crate::app::Tab;
use crate::create_swap::CreateSwapField;
use crate::platform::{BootOrigins, CreateSwapProgress, MemSnapshot, TargetInspection};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DeviceOpKind {
    On,
    Off,
    OffAndDelete,
    DeleteOnly,
    Reset,
    AddToFstab,
    RemoveFromFstab,
    /// `OffAndDelete`, then the line of the file leaves `/etc/fstab`.
    OffDeleteAndRemoveFstab,
    /// `DeleteOnly`, then the line of the file leaves `/etc/fstab`.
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

    /// Whether the operation also takes the device's line out of `/etc/fstab` once the file is gone.
    pub fn removes_boot_entry_after_delete(self) -> bool {
        matches!(
            self,
            Self::OffDeleteAndRemoveFstab | Self::DeleteAndRemoveFstab
        )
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
    /// `b` on the Devices tab: asks to add the selected device to `/etc/fstab`, or to remove it.
    RequestBootEntry,
    ToggleConfirmRemoveFstabLine,
    UpdateBootOrigins(BootOrigins),
    CreateSwapToggleOnBoot,
    CreateSwapTargetInspected(TargetInspection),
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

    #[test]
    fn only_the_delete_operations_that_say_so_clean_fstab() {
        assert!(DeviceOpKind::OffDeleteAndRemoveFstab.removes_boot_entry_after_delete());
        assert!(DeviceOpKind::DeleteAndRemoveFstab.removes_boot_entry_after_delete());
        assert!(!DeviceOpKind::OffAndDelete.removes_boot_entry_after_delete());
        assert!(!DeviceOpKind::RemoveFromFstab.removes_boot_entry_after_delete());
    }
}
