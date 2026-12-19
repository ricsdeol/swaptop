use std::path::PathBuf;

use crate::create_swap::CreateSwapField;
use crate::platform::{CreateSwapProgress, MemSnapshot};

#[derive(Debug, Clone, PartialEq)]
pub enum DeviceOpKind {
    On,
    Off,
    OffAndDelete,
    DeleteOnly,
    Reset,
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

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum SortColumn {
    Pid,
    Name,
    User,
    Rss,
    Swap,
    Cpu,
}

#[derive(Debug, Clone, Copy, PartialEq)]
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
    SelectTab(usize),
    UpdateSnapshot(MemSnapshot),
    SetError(String),
    CollectStarted,
    CollectFinished,
    DeviceUp,
    DeviceDown,
    RequestConfirm(DeviceOpKind),
    CancelConfirm,
    ExecuteDeviceOp {
        path: PathBuf,
        kind: DeviceOpKind,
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
    CreateSwapSubmit {
        activate_only: bool,
    },
    CreateSwapProgress(CreateSwapProgress),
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

// ── Tests ─────────────────────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    #[test]
    fn device_op_kind_is_clone_and_partialeq() {
        let kind = DeviceOpKind::On;
        assert_eq!(kind.clone(), DeviceOpKind::On);
        assert_ne!(kind, DeviceOpKind::Off);
    }

    #[test]
    fn op_status_error_holds_message() {
        let status = OpStatus::Error("swapon failed: EPERM".to_string());
        assert!(
            matches!(status, OpStatus::Error(ref message) if message == "swapon failed: EPERM")
        );
    }

    #[test]
    fn device_op_fields_are_accessible() {
        let device_op = DeviceOp {
            path: PathBuf::from("/dev/sda2"),
            kind: DeviceOpKind::Off,
            status: OpStatus::Running,
        };
        assert_eq!(device_op.path, PathBuf::from("/dev/sda2"));
        assert_eq!(device_op.kind, DeviceOpKind::Off);
        assert_eq!(device_op.status, OpStatus::Running);
    }

    #[test]
    fn open_create_swap_is_constructible() {
        let action = Action::OpenCreateSwap;
        assert!(matches!(action, Action::OpenCreateSwap));
    }

    #[test]
    fn create_swap_submit_carries_activate_only_flag() {
        let action = Action::CreateSwapSubmit {
            activate_only: true,
        };
        match action {
            Action::CreateSwapSubmit { activate_only } => assert!(activate_only),
            _ => panic!("wrong variant"),
        }
    }

    #[test]
    fn create_swap_progress_carries_step_update() {
        use crate::platform::StepStatus;
        let action = Action::CreateSwapProgress(CreateSwapProgress::StepUpdate {
            index: 3,
            status: StepStatus::Done,
        });
        match action {
            Action::CreateSwapProgress(CreateSwapProgress::StepUpdate { index, status }) => {
                assert_eq!(index, 3);
                assert_eq!(status, StepStatus::Done);
            }
            _ => panic!("wrong variant"),
        }
    }
}
