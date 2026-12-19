use std::time::Instant;

use crate::actions::{DeviceOp, DeviceOpKind, OpStatus, PendingDeviceOp};
use crate::app::{AppState, ConfirmOffDelete, Overlay, RunningDeviceOp};
use crate::commands::PlatformCommand;

impl AppState {
    // ── Callback para snapshot.rs ─────────────────────────────────────────────

    pub(crate) fn on_devices_updated(&mut self) {
        if !self.devices.is_empty() {
            self.selected_dev = self.selected_dev.min(self.devices.len() - 1);
        }
    }

    // ── Handlers ─────────────────────────────────────────────────────────────

    pub(crate) fn handle_device_up(&mut self) {
        self.selected_dev = self.selected_dev.saturating_sub(1);
    }

    pub(crate) fn handle_device_down(&mut self) {
        if !self.devices.is_empty() {
            self.selected_dev = (self.selected_dev + 1).min(self.devices.len() - 1);
        }
    }

    pub(crate) fn handle_request_confirm(&mut self, kind: DeviceOpKind) {
        if let Some(device) = self.devices.get(self.selected_dev) {
            let pending = PendingDeviceOp {
                path: device.path.clone(),
                kind,
                priority: device.active.then_some(device.priority),
            };
            self.open_overlay(Overlay::ConfirmDeviceOp(pending));
        }
    }

    pub(crate) fn handle_cancel_confirm(&mut self) {
        self.close_overlay_if(|overlay| matches!(overlay, Overlay::ConfirmDeviceOp(_)));
    }

    pub(crate) fn handle_execute_device_op(
        &mut self,
        path: std::path::PathBuf,
        kind: DeviceOpKind,
        priority: Option<i16>,
    ) -> PlatformCommand {
        self.close_overlay_if(|overlay| {
            matches!(
                overlay,
                Overlay::ConfirmDeviceOp(_) | Overlay::ConfirmOffDelete(_)
            )
        });
        self.device_op = Some(RunningDeviceOp {
            op: DeviceOp {
                path: path.clone(),
                kind,
                status: OpStatus::Running,
            },
            started: Instant::now(),
        });
        PlatformCommand::DeviceOp {
            path,
            kind,
            priority,
        }
    }

    /// Keeps the start of the running operation, so the elapsed time survives its updates.
    pub(crate) fn handle_device_op_update(&mut self, device_op: DeviceOp) {
        if let OpStatus::Error(ref message) = device_op.status {
            self.error_msg = Some((message.clone(), Instant::now()));
        }
        let started = self
            .device_op
            .as_ref()
            .map_or_else(Instant::now, |running| running.started);
        self.device_op = Some(RunningDeviceOp {
            op: device_op,
            started,
        });
    }

    pub(crate) fn handle_request_confirm_off_delete(&mut self) {
        if let Some(device) = self.devices.get(self.selected_dev) {
            let confirm = ConfirmOffDelete {
                path: device.path.clone(),
                delete_file: false,
                active: device.active,
            };
            self.open_overlay(Overlay::ConfirmOffDelete(confirm));
        }
    }

    pub(crate) fn handle_toggle_confirm_delete_file(&mut self) {
        if let Overlay::ConfirmOffDelete(modal) = &mut self.overlay {
            modal.delete_file = !modal.delete_file;
        }
    }

    pub(crate) fn handle_cancel_confirm_off_delete(&mut self) {
        self.close_overlay_if(|overlay| matches!(overlay, Overlay::ConfirmOffDelete(_)));
    }
}

// ── Tests ─────────────────────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;
    use crate::actions::Action;
    use crate::app::test_helpers::*;
    use crate::platform::{MemSnapshot, SwapDevice, SwapKind};
    use std::path::PathBuf;

    fn pending_op(state: &AppState) -> Option<&PendingDeviceOp> {
        match &state.overlay {
            Overlay::ConfirmDeviceOp(pending) => Some(pending),
            _ => None,
        }
    }

    fn off_delete(state: &AppState) -> Option<&ConfirmOffDelete> {
        match &state.overlay {
            Overlay::ConfirmOffDelete(confirm) => Some(confirm),
            _ => None,
        }
    }

    #[test]
    fn device_op_update_keeps_the_start_of_the_running_operation() {
        let mut state = AppState::new(make_caps(), false);
        state.handle_action(Action::ExecuteDeviceOp {
            path: "/dev/sda2".into(),
            kind: DeviceOpKind::Off,
            priority: None,
        });
        let started = state.device_op.as_ref().unwrap().started;

        state.handle_action(Action::DeviceOpUpdate(DeviceOp {
            path: "/dev/sda2".into(),
            kind: DeviceOpKind::Off,
            status: OpStatus::Done,
        }));

        assert_eq!(state.device_op.as_ref().unwrap().started, started);
    }

    #[test]
    fn execute_device_op_closes_the_off_delete_confirmation() {
        let mut state = AppState::new(make_caps(), false);
        state.overlay = Overlay::ConfirmOffDelete(ConfirmOffDelete {
            path: "/swapfile".into(),
            delete_file: true,
            active: true,
        });

        state.handle_action(Action::ExecuteDeviceOp {
            path: "/swapfile".into(),
            kind: DeviceOpKind::OffAndDelete,
            priority: None,
        });

        assert!(matches!(state.overlay, Overlay::None));
    }

    #[test]
    fn device_up_decrements_selected_dev_with_floor_at_zero() {
        let mut state = AppState::new(make_caps(), false);
        state.devices = vec![make_device("/dev/sda2"), make_device("/swapfile")];
        state.selected_dev = 1;
        state.handle_action(Action::DeviceUp);
        assert_eq!(state.selected_dev, 0);
        state.handle_action(Action::DeviceUp); // already at 0
        assert_eq!(state.selected_dev, 0);
    }

    #[test]
    fn device_down_increments_selected_dev_capped_at_last() {
        let mut state = AppState::new(make_caps(), false);
        state.devices = vec![make_device("/dev/sda2"), make_device("/swapfile")];
        state.handle_action(Action::DeviceDown);
        assert_eq!(state.selected_dev, 1);
        state.handle_action(Action::DeviceDown); // already at last
        assert_eq!(state.selected_dev, 1);
    }

    #[test]
    fn request_confirm_captures_path_of_selected_device() {
        let mut state = AppState::new(make_caps(), false);
        state.devices = vec![make_device("/dev/sda2"), make_device("/swapfile")];
        state.selected_dev = 1;
        state.handle_action(Action::RequestConfirm(DeviceOpKind::Off));
        assert_eq!(
            pending_op(&state),
            Some(&PendingDeviceOp {
                path: PathBuf::from("/swapfile"),
                kind: DeviceOpKind::Off,
                priority: Some(-1),
            })
        );
    }

    #[test]
    fn request_confirm_reset_on_active_device_carries_its_priority() {
        let mut state = AppState::new(make_caps(), false);
        state.devices = vec![SwapDevice {
            priority: 100,
            ..make_device("/dev/sda2")
        }];
        state.handle_action(Action::RequestConfirm(DeviceOpKind::Reset));
        assert_eq!(pending_op(&state).unwrap().priority, Some(100));
    }

    #[test]
    fn request_confirm_on_inactive_device_carries_no_priority() {
        let mut state = AppState::new(make_caps(), false);
        state.devices = vec![SwapDevice {
            priority: 0,
            active: false,
            ..make_device("/dev/sda3")
        }];
        state.handle_action(Action::RequestConfirm(DeviceOpKind::On));
        assert_eq!(pending_op(&state).unwrap().priority, None);
    }

    #[test]
    fn request_confirm_without_devices_opens_nothing() {
        let mut state = AppState::new(make_caps(), false);
        state.handle_action(Action::RequestConfirm(DeviceOpKind::Off));
        assert!(pending_op(&state).is_none());
    }

    #[test]
    fn pending_confirmation_survives_snapshot_that_reorders_devices() {
        let mut state = AppState::new(make_caps(), false);
        state.devices = vec![make_device("/dev/sda2"), make_device("/swapfile")];
        state.selected_dev = 0;
        state.handle_action(Action::RequestConfirm(DeviceOpKind::Reset));

        state.handle_action(Action::UpdateSnapshot(MemSnapshot {
            devices: vec![make_device("/swapfile"), make_device("/dev/sda2")],
            ..make_snapshot()
        }));

        let pending = pending_op(&state).unwrap();
        assert_eq!(pending.path, PathBuf::from("/dev/sda2"));
    }

    #[test]
    fn cancel_confirm_clears_confirm_action() {
        let mut state = AppState::new(make_caps(), false);
        state.overlay = Overlay::ConfirmDeviceOp(PendingDeviceOp {
            path: "/dev/sda2".into(),
            kind: DeviceOpKind::On,
            priority: None,
        });
        state.handle_action(Action::CancelConfirm);
        assert!(pending_op(&state).is_none());
    }

    #[test]
    fn execute_device_op_sets_running_and_clears_confirm() {
        let mut state = AppState::new(make_caps(), false);
        state.overlay = Overlay::ConfirmDeviceOp(PendingDeviceOp {
            path: "/dev/sda2".into(),
            kind: DeviceOpKind::Off,
            priority: None,
        });
        let command = state.handle_action(Action::ExecuteDeviceOp {
            path: "/dev/sda2".into(),
            kind: DeviceOpKind::Off,
            priority: None,
        });
        assert_eq!(
            command,
            Some(PlatformCommand::DeviceOp {
                path: "/dev/sda2".into(),
                kind: DeviceOpKind::Off,
                priority: None,
            })
        );
        assert!(pending_op(&state).is_none());
        let running = state.device_op.as_ref().unwrap();
        assert_eq!(running.op.status, OpStatus::Running);
        assert_eq!(running.op.path, PathBuf::from("/dev/sda2"));
    }

    #[test]
    fn execute_device_op_forwards_the_kernel_assigned_priority() {
        let mut state = AppState::new(make_caps(), false);
        let command = state.handle_action(Action::ExecuteDeviceOp {
            path: "/swapfile".into(),
            kind: DeviceOpKind::Reset,
            priority: Some(-3),
        });
        assert_eq!(
            command,
            Some(PlatformCommand::DeviceOp {
                path: "/swapfile".into(),
                kind: DeviceOpKind::Reset,
                priority: Some(-3),
            })
        );
    }

    #[test]
    fn device_op_update_replaces_device_op() {
        let mut state = AppState::new(make_caps(), false);
        state.handle_action(Action::DeviceOpUpdate(DeviceOp {
            path: "/dev/sda2".into(),
            kind: DeviceOpKind::Off,
            status: OpStatus::Done,
        }));
        let running = state.device_op.as_ref().unwrap();
        assert_eq!(running.op.status, OpStatus::Done);
    }

    #[test]
    fn device_op_update_with_error_sets_error_msg() {
        let mut state = AppState::new(make_caps(), false);
        state.handle_action(Action::DeviceOpUpdate(DeviceOp {
            path: "/dev/sda2".into(),
            kind: DeviceOpKind::Off,
            status: OpStatus::Error("swapoff failed: EPERM".to_string()),
        }));
        assert!(matches!(&state.error_msg, Some((msg, _)) if msg == "swapoff failed: EPERM"));
        assert!(state.device_op.is_some());
    }

    #[test]
    fn request_confirm_off_delete_opens_modal() {
        let mut state = AppState::new(make_caps(), false);
        state.devices = vec![SwapDevice {
            path: "/swapfile".into(),
            total: 1024,
            used: 0,
            priority: 0,
            kind: SwapKind::File,
            active: true,
        }];
        state.selected_dev = 0;
        state.handle_action(Action::RequestConfirmOffDelete);
        assert_eq!(
            off_delete(&state),
            Some(&ConfirmOffDelete {
                path: PathBuf::from("/swapfile"),
                delete_file: false,
                active: true,
            })
        );
    }

    #[test]
    fn toggle_confirm_delete_file_flips() {
        let mut state = AppState::new(make_caps(), false);
        state.devices = vec![SwapDevice {
            path: "/swapfile".into(),
            total: 1024,
            used: 0,
            priority: 0,
            kind: SwapKind::File,
            active: true,
        }];
        state.selected_dev = 0;
        state.handle_action(Action::RequestConfirmOffDelete);
        assert!(!off_delete(&state).unwrap().delete_file);
        state.handle_action(Action::ToggleConfirmDeleteFile);
        assert!(off_delete(&state).unwrap().delete_file);
        state.handle_action(Action::ToggleConfirmDeleteFile);
        assert!(!off_delete(&state).unwrap().delete_file);
    }

    #[test]
    fn cancel_confirm_off_delete_clears_modal() {
        let mut state = AppState::new(make_caps(), false);
        state.devices = vec![SwapDevice {
            path: "/swapfile".into(),
            total: 1024,
            used: 0,
            priority: 0,
            kind: SwapKind::File,
            active: true,
        }];
        state.selected_dev = 0;
        state.handle_action(Action::RequestConfirmOffDelete);
        assert!(off_delete(&state).is_some());
        state.handle_action(Action::CancelConfirmOffDelete);
        assert!(off_delete(&state).is_none());
    }
}
