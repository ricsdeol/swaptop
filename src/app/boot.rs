use crate::actions::{DeviceOpKind, DeviceOpRequest};
use crate::app::{AppState, Overlay};
use crate::platform::fstab;
use crate::platform::{BootOrigin, SwapDevice, SwapKind};

/// How a device stands for the next boot, as the Devices tab shows it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BootStatus<'a> {
    /// The boot configuration has not been read yet.
    Unknown,
    From(&'a BootOrigin),
    /// Active now and listed nowhere: it will not be there after a reboot.
    Lost,
    /// An active zram nothing swaptop knows brings up. Distros have their own ways to create
    /// one, so it is not called lost.
    Untraced,
    /// Nothing is expected to bring it up: an inactive device.
    NotListed,
}

const ZRAM_NOT_LISTED: &str =
    "A zram device is not listed in /etc/fstab: swaptop cannot tell how it starts at boot";

impl AppState {
    pub fn boot_status(&self, device: &SwapDevice) -> BootStatus<'_> {
        let Some(origins) = &self.boot_origins else {
            return BootStatus::Unknown;
        };
        match origins.get(&device.path) {
            Some(origin) => BootStatus::From(origin),
            None if device.active && device.kind == SwapKind::Zram => BootStatus::Untraced,
            None if device.active => BootStatus::Lost,
            None => BootStatus::NotListed,
        }
    }

    /// The `/etc/fstab` line of `device`, when that is where it comes from.
    pub fn fstab_line_of(&self, device: &SwapDevice) -> Option<&str> {
        match self.boot_status(device) {
            BootStatus::From(BootOrigin::Fstab { line }) => Some(line),
            _ => None,
        }
    }

    pub(crate) fn handle_request_boot_entry(&mut self) {
        let Some(device) = self.devices.get(self.selected_device) else {
            return;
        };
        match self.boot_entry_request(device) {
            Ok(request) => self.open_overlay(Overlay::ConfirmDeviceOp(request)),
            Err(message) => self.set_error(message),
        }
    }

    /// Removes the line the device has, or adds the one it lacks; says why when it can do neither.
    fn boot_entry_request(&self, device: &SwapDevice) -> Result<DeviceOpRequest, String> {
        let request = |kind, priority| DeviceOpRequest {
            path: device.path.clone(),
            kind,
            priority,
        };
        match self.boot_status(device) {
            BootStatus::Unknown => Err("Boot configuration not read yet".to_string()),
            BootStatus::From(BootOrigin::Fstab { .. }) => {
                Ok(request(DeviceOpKind::RemoveFromFstab, None))
            }
            BootStatus::From(BootOrigin::ZramGenerator) => {
                Err("Created at boot by zram-generator: swaptop only edits /etc/fstab".to_string())
            }
            BootStatus::From(BootOrigin::SystemdUnit { unit }) => Err(format!(
                "Started at boot by {unit}: swaptop only edits /etc/fstab"
            )),
            BootStatus::Untraced | BootStatus::NotListed | BootStatus::Lost
                if device.kind == SwapKind::Zram =>
            {
                Err(ZRAM_NOT_LISTED.to_string())
            }
            BootStatus::Untraced | BootStatus::NotListed | BootStatus::Lost => {
                let priority = device.active.then_some(device.priority);
                fstab::swap_line(&device.path, priority).map_err(|refusal| refusal.to_string())?;
                Ok(request(DeviceOpKind::AddToFstab, priority))
            }
        }
    }

    pub(crate) fn handle_toggle_remove_fstab_line(&mut self) {
        if let Overlay::ConfirmOffDelete(modal) = &mut self.overlay
            && modal.fstab_line.is_some()
        {
            modal.remove_fstab_line = !modal.remove_fstab_line;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::actions::Action;
    use crate::app::test_helpers::*;
    use crate::platform::BootOrigins;
    use std::path::PathBuf;

    fn state_with(devices: Vec<SwapDevice>, origins: &[(&str, BootOrigin)]) -> AppState {
        let mut state = AppState::new(make_caps(), true);
        state.devices = devices;
        let origins: BootOrigins = origins
            .iter()
            .map(|(path, origin)| (PathBuf::from(path), origin.clone()))
            .collect();
        state.handle_action(Action::UpdateBootOrigins(Some(origins)));
        state
    }

    fn fstab_origin(line: &str) -> BootOrigin {
        BootOrigin::Fstab { line: line.into() }
    }

    fn zram(path: &str) -> SwapDevice {
        SwapDevice {
            kind: SwapKind::Zram,
            ..make_device(path)
        }
    }

    fn file(path: &str) -> SwapDevice {
        SwapDevice {
            kind: SwapKind::File,
            ..make_device(path)
        }
    }

    fn pending(state: &AppState) -> Option<&DeviceOpRequest> {
        match &state.overlay {
            Overlay::ConfirmDeviceOp(request) => Some(request),
            _ => None,
        }
    }

    fn error_of(state: &AppState) -> Option<&str> {
        state
            .error_message
            .as_ref()
            .map(|(message, _)| message.as_str())
    }

    #[test]
    fn before_the_first_read_every_device_is_unknown() {
        let state = AppState::new(make_caps(), true);

        assert_eq!(
            state.boot_status(&make_device("/swapfile")),
            BootStatus::Unknown
        );
    }

    #[test]
    fn an_active_device_nothing_lists_is_lost() {
        let state = state_with(vec![file("/swap1")], &[]);

        assert_eq!(state.boot_status(&file("/swap1")), BootStatus::Lost);
    }

    #[test]
    fn an_inactive_device_nothing_lists_is_just_not_listed() {
        let inactive = SwapDevice {
            active: false,
            ..file("/swap1")
        };
        let state = state_with(vec![inactive.clone()], &[]);

        assert_eq!(state.boot_status(&inactive), BootStatus::NotListed);
    }

    #[test]
    fn an_active_zram_nothing_lists_is_untraced_not_lost() {
        let state = state_with(vec![zram("/dev/zram1")], &[]);

        assert_eq!(state.boot_status(&zram("/dev/zram1")), BootStatus::Untraced);
    }

    #[test]
    fn a_listed_device_reports_its_origin() {
        let state = state_with(
            vec![file("/swap1")],
            &[("/swap1", fstab_origin("/swap1 none swap sw 0 0"))],
        );

        assert_eq!(
            state.fstab_line_of(&file("/swap1")),
            Some("/swap1 none swap sw 0 0")
        );
    }

    #[test]
    fn b_on_a_lost_device_proposes_adding_it_with_its_priority() {
        let mut state = state_with(
            vec![SwapDevice {
                priority: 0,
                ..file("/swap1")
            }],
            &[],
        );

        state.handle_action(Action::RequestBootEntry);

        assert_eq!(
            pending(&state),
            Some(&DeviceOpRequest {
                path: "/swap1".into(),
                kind: DeviceOpKind::AddToFstab,
                priority: Some(0),
            })
        );
    }

    #[test]
    fn b_on_an_inactive_device_proposes_adding_it_without_a_priority() {
        let mut state = state_with(
            vec![SwapDevice {
                active: false,
                ..file("/swap1")
            }],
            &[],
        );

        state.handle_action(Action::RequestBootEntry);

        assert_eq!(pending(&state).unwrap().priority, None);
    }

    #[test]
    fn b_on_a_device_in_fstab_proposes_removing_it() {
        let mut state = state_with(
            vec![file("/swap1")],
            &[("/swap1", fstab_origin("/swap1 none swap sw 0 0"))],
        );

        state.handle_action(Action::RequestBootEntry);

        assert_eq!(pending(&state).unwrap().kind, DeviceOpKind::RemoveFromFstab);
    }

    #[test]
    fn b_says_why_it_cannot_touch_a_generated_or_unit_origin() {
        let mut generated = state_with(
            vec![zram("/dev/zram0")],
            &[("/dev/zram0", BootOrigin::ZramGenerator)],
        );
        generated.handle_action(Action::RequestBootEntry);
        assert!(pending(&generated).is_none());
        assert_eq!(
            error_of(&generated),
            Some("Created at boot by zram-generator: swaptop only edits /etc/fstab")
        );

        let mut unit = state_with(
            vec![file("/swap1")],
            &[(
                "/swap1",
                BootOrigin::SystemdUnit {
                    unit: "swap1.swap".into(),
                },
            )],
        );
        unit.handle_action(Action::RequestBootEntry);
        assert_eq!(
            error_of(&unit),
            Some("Started at boot by swap1.swap: swaptop only edits /etc/fstab")
        );
    }

    #[test]
    fn b_refuses_a_zram_device_nothing_lists() {
        let mut state = state_with(vec![zram("/dev/zram1")], &[]);

        state.handle_action(Action::RequestBootEntry);

        assert!(pending(&state).is_none());
        assert_eq!(error_of(&state), Some(ZRAM_NOT_LISTED));
    }

    #[test]
    fn b_waits_for_the_first_read_of_the_boot_configuration() {
        let mut state = AppState::new(make_caps(), true);
        state.devices = vec![file("/swap1")];

        state.handle_action(Action::RequestBootEntry);

        assert_eq!(error_of(&state), Some("Boot configuration not read yet"));
    }

    #[test]
    fn b_refuses_a_path_fstab_cannot_hold() {
        let mut state = state_with(vec![file("/swap\n1")], &[]);

        state.handle_action(Action::RequestBootEntry);

        assert!(pending(&state).is_none());
        assert!(error_of(&state).unwrap().contains("control characters"));
    }

    #[test]
    fn b_without_devices_does_nothing() {
        let mut state = state_with(vec![], &[]);

        state.handle_action(Action::RequestBootEntry);

        assert!(pending(&state).is_none());
        assert!(error_of(&state).is_none());
    }
}
