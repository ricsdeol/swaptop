use std::path::PathBuf;
use std::time::Instant;

use crate::app::{AppState, Overlay};
use crate::commands::PlatformCommand;
use crate::create_swap::{
    CreateSwapField, CreateSwapModal, CreateSwapMode, CreateSwapStep, CreationOutcome,
};
use crate::platform::{
    CreateSwapPlan, CreateSwapProgress, CreateSwapRequest, ExistingTarget, PlatformError, StepId,
    StepStatus, SwapPriority, TargetInspection, required_space,
};

const PRIORITY_ERROR: &str = "Priority must be an integer between -1 and 32767";
const BTRFS_COPY_ON_WRITE_ERROR: &str =
    "btrfs directory is copy-on-write: run chattr +C on it first, swapon refuses such a file";

fn validate_form(modal: &CreateSwapModal) -> Result<CreateSwapRequest, String> {
    let path = modal.path_input.value().trim();
    if path.is_empty() {
        return Err("Path is required".to_string());
    }
    if path
        .chars()
        .any(|character| character.is_whitespace() || character.is_control())
    {
        return Err("Path cannot contain spaces, tabs, or control characters".to_string());
    }
    let path_text = path.to_string();
    let path = PathBuf::from(path);
    if !path.is_absolute() {
        return Err("Path must be absolute".to_string());
    }
    let size_value: u64 = modal
        .size_input
        .value()
        .trim()
        .parse()
        .map_err(|_| "Size must be a positive integer")?;
    if size_value == 0 {
        return Err("Size must be greater than zero".to_string());
    }
    let size_bytes = size_value
        .checked_mul(modal.size_unit.multiplier())
        .ok_or("Size too large")?;
    let priority = modal
        .priority_input
        .value()
        .trim()
        .parse::<i32>()
        .ok()
        .and_then(|value| SwapPriority::try_from(value).ok())
        .ok_or(PRIORITY_ERROR)?;
    if let Some(inspection) = modal.target.exact(&path_text) {
        check_target_fits(inspection, size_bytes)?;
    }
    Ok(CreateSwapRequest {
        path,
        size_bytes,
        priority,
        plan: CreateSwapPlan::Full {
            activate_after: modal.activate_after,
        },
    })
}

/// What the backend already told the wizard rules the creation out, so it is refused before
/// anything is written. A swap file already at the path is only activated, so it needs no room.
fn check_target_fits(inspection: &TargetInspection, size_bytes: u64) -> Result<(), String> {
    if inspection.existing == ExistingTarget::SwapFile {
        return Ok(());
    }
    if inspection.is_btrfs() && inspection.btrfs_nodatacow == Some(false) {
        return Err(BTRFS_COPY_ON_WRITE_ERROR.to_string());
    }
    let required = required_space(size_bytes);
    match inspection.free_bytes {
        Some(available) if available < required => Err(PlatformError::InsufficientSpace {
            required,
            available,
        }
        .to_string()),
        _ => Ok(()),
    }
}

/// An activation-only run starts with every creation step already done. The fstab step is
/// listed only when it was asked for, and it waits for the others.
fn initial_steps(plan: CreateSwapPlan, add_to_fstab: bool) -> Vec<CreateSwapStep> {
    StepId::ALL
        .into_iter()
        .filter(|step| add_to_fstab || *step != StepId::Fstab)
        .map(|step| CreateSwapStep {
            id: step,
            status: match plan {
                CreateSwapPlan::ActivateOnly if !matches!(step, StepId::Swapon | StepId::Fstab) => {
                    StepStatus::Done
                }
                _ => StepStatus::Pending,
            },
        })
        .collect()
}

/// The fstab step starts once everything before it is done, and the bridge writes the line.
fn start_fstab_step(modal: &mut CreateSwapModal) -> Option<PlatformCommand> {
    let CreateSwapMode::Progress { steps, request } = &mut modal.mode else {
        return None;
    };
    let creation_done = steps
        .iter()
        .filter(|step| step.id != StepId::Fstab)
        .all(|step| step.status == StepStatus::Done);
    let fstab_step = steps
        .iter_mut()
        .find(|step| step.id == StepId::Fstab && step.status == StepStatus::Pending)?;
    if !creation_done {
        return None;
    }
    fstab_step.status = StepStatus::Running;
    Some(PlatformCommand::PersistNewSwap {
        path: request.path.clone(),
        priority: Some(request.priority.get()).filter(|priority| *priority >= 0),
    })
}

impl AppState {
    pub(crate) fn handle_open_create_swap(&mut self) {
        self.open_overlay(Overlay::CreateSwap(Box::default()));
    }

    /// A running job keeps going whatever the UI does, so its progress must stay on screen.
    pub(crate) fn handle_close_create_swap(&mut self) {
        self.close_overlay_if(|overlay| match overlay {
            Overlay::CreateSwap(modal) => match &modal.mode {
                CreateSwapMode::Progress { steps, .. } => {
                    CreationOutcome::of(steps) != CreationOutcome::Running
                }
                _ => true,
            },
            _ => false,
        });
    }

    pub(crate) fn handle_create_swap_return_to_form(&mut self) {
        if let Some(modal) = self.create_swap_modal_mut() {
            modal.mode = CreateSwapMode::Form {
                focused_field: CreateSwapField::Submit,
            };
        }
    }

    pub(crate) fn handle_create_swap_focus_field(&mut self, field: CreateSwapField) {
        if let Some(modal) = self.create_swap_modal_mut()
            && let CreateSwapMode::Form { focused_field } = &mut modal.mode
        {
            modal.completions.clear();
            *focused_field = field;
        }
    }

    pub(crate) fn handle_create_swap_input_event(&mut self, event: crossterm::event::Event) {
        if let Some(modal) = self.create_swap_modal_mut()
            && let CreateSwapMode::Form { focused_field } = modal.mode
        {
            modal.completions.clear();
            use tui_input::backend::crossterm::EventHandler;
            let target = match focused_field {
                CreateSwapField::Path => Some(&mut modal.path_input),
                CreateSwapField::Size => Some(&mut modal.size_input),
                CreateSwapField::Priority => Some(&mut modal.priority_input),
                _ => None,
            };
            if let Some(input) = target {
                let _ = input.handle_event(&event);
            }
            if focused_field == CreateSwapField::Path {
                modal.target.path_edited(Instant::now());
            }
        }
    }

    pub(crate) fn handle_create_swap_toggle_unit(&mut self) {
        if let Some(modal) = self.create_swap_modal_mut() {
            modal.completions.clear();
            modal.size_unit = modal.size_unit.toggled();
        }
    }

    pub(crate) fn handle_create_swap_toggle_activate(&mut self) {
        if let Some(modal) = self.create_swap_modal_mut() {
            modal.completions.clear();
            modal.activate_after = !modal.activate_after;
        }
    }

    pub(crate) fn handle_create_swap_toggle_on_boot(&mut self) {
        if let Some(modal) = self.create_swap_modal_mut() {
            modal.completions.clear();
            modal.on_boot = !modal.on_boot;
        }
    }

    pub(crate) fn handle_create_swap_target_inspected(&mut self, inspection: TargetInspection) {
        if let Some(modal) = self.create_swap_modal_mut() {
            let current_path = modal.path_input.value().trim().to_string();
            modal.target.accept(inspection, &current_path);
        }
    }

    /// Asks the backend about the typed path once it has rested for a moment.
    pub(crate) fn due_target_inspection(&mut self, now: Instant) -> Option<PlatformCommand> {
        let modal = self.create_swap_modal_mut()?;
        if !matches!(modal.mode, CreateSwapMode::Form { .. }) {
            return None;
        }
        let path = modal.path_input.value().trim().to_string();
        modal
            .target
            .due_request(&path, now)
            .map(|path| PlatformCommand::InspectSwapTarget { path })
    }

    pub(crate) fn handle_create_swap_submit(&mut self) -> Option<PlatformCommand> {
        let modal = self.create_swap_modal_mut()?;
        let request = match &modal.mode {
            CreateSwapMode::Form { .. } => match validate_form(modal) {
                Ok(request) => request,
                Err(message) => {
                    modal.validation_error = Some(message);
                    return None;
                }
            },
            CreateSwapMode::ConfirmActivateOnly {
                path,
                size_bytes,
                priority,
            } => CreateSwapRequest {
                path: path.clone(),
                size_bytes: *size_bytes,
                priority: *priority,
                plan: CreateSwapPlan::ActivateOnly,
            },
            CreateSwapMode::Progress { .. } => return None,
        };
        modal.validation_error = None;
        modal.mode = CreateSwapMode::Progress {
            steps: initial_steps(request.plan, modal.on_boot),
            request: request.clone(),
        };
        Some(PlatformCommand::CreateSwap(request))
    }

    pub(crate) fn handle_create_swap_progress(
        &mut self,
        progress: CreateSwapProgress,
    ) -> Option<PlatformCommand> {
        let modal = self.create_swap_modal_mut()?;
        match progress {
            CreateSwapProgress::StepUpdate { step, status } => {
                if let CreateSwapMode::Progress { steps, .. } = &mut modal.mode
                    && let Some(entry) = steps.iter_mut().find(|entry| entry.id == step)
                {
                    entry.status = status;
                }
            }
            CreateSwapProgress::ConfirmActivateOnly { path, size_bytes } => {
                if let CreateSwapMode::Progress { request, .. } = &modal.mode {
                    modal.mode = CreateSwapMode::ConfirmActivateOnly {
                        path,
                        size_bytes,
                        priority: request.priority,
                    };
                }
            }
            CreateSwapProgress::JobEnded => {
                // The fstab step is the bridge's, not the job's: it may still be running.
                if let CreateSwapMode::Progress { steps, .. } = &mut modal.mode
                    && CreationOutcome::of(steps) == CreationOutcome::Running
                    && let Some(unfinished) = steps
                        .iter_mut()
                        .filter(|step| step.id != StepId::Fstab)
                        .find(|step| step.status != StepStatus::Done)
                {
                    unfinished.status =
                        StepStatus::Error("creation stopped unexpectedly".to_string());
                }
            }
        }
        start_fstab_step(modal)
    }

    pub(crate) fn handle_create_swap_set_completions(&mut self, items: Vec<String>) {
        if let Some(modal) = self.create_swap_modal_mut() {
            modal.completions.replace(items);
        }
    }

    pub(crate) fn handle_create_swap_completion_move(&mut self, delta: i16) {
        if let Some(modal) = self.create_swap_modal_mut() {
            modal.completions.step(delta);
        }
    }

    pub(crate) fn handle_create_swap_apply_completion(&mut self) {
        if let Some(modal) = self.create_swap_modal_mut() {
            if let Some(value) = modal.completions.selected_item().cloned() {
                modal.path_input = tui_input::Input::from(value);
                modal.target.path_edited(Instant::now());
            }
            modal.completions.clear();
        }
    }

    pub(crate) fn handle_create_swap_clear_completions(&mut self) {
        if let Some(modal) = self.create_swap_modal_mut() {
            modal.completions.clear();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::actions::Action;
    use crate::app::test_helpers::*;
    use crate::create_swap::SizeUnit;
    use crossterm::event::{Event, KeyCode, KeyEvent};
    use rstest::rstest;
    use std::time::Duration;
    use tui_input::Input;

    fn state_with_form(path: &str, size: &str, priority: &str) -> AppState {
        let mut state = AppState::new(make_caps(), false);
        state.handle_action(Action::OpenCreateSwap);
        let modal = state.create_swap_modal_mut().unwrap();
        modal.path_input = Input::from(path);
        modal.size_input = Input::from(size);
        modal.priority_input = Input::from(priority);
        state
    }

    fn modal(state: &AppState) -> &CreateSwapModal {
        state.create_swap_modal().unwrap()
    }

    fn priority(value: i32) -> SwapPriority {
        SwapPriority::try_from(value).unwrap()
    }

    /// A valid submit, then the backend reporting an existing swap file at `/detected`.
    fn state_confirming_activate_only() -> AppState {
        let mut state = state_with_form("/swapfile", "2", "5");
        state.handle_action(Action::CreateSwapSubmit);
        state.handle_action(Action::CreateSwapProgress(
            CreateSwapProgress::ConfirmActivateOnly {
                path: PathBuf::from("/detected"),
                size_bytes: 4096,
            },
        ));
        state
    }

    fn typed(character: char) -> Action {
        Action::CreateSwapInputEvent(Event::Key(KeyEvent::from(KeyCode::Char(character))))
    }

    #[test]
    fn open_create_swap_initializes_modal() {
        let mut state = AppState::new(make_caps(), false);
        state.handle_action(Action::OpenCreateSwap);
        assert!(state.create_swap_modal().is_some());
    }

    #[test]
    fn close_create_swap_clears_modal() {
        let mut state = AppState::new(make_caps(), false);
        state.handle_action(Action::OpenCreateSwap);
        state.handle_action(Action::CloseCreateSwap);
        assert!(state.create_swap_modal().is_none());
    }

    fn state_creating() -> AppState {
        let mut state = state_with_form("/swapfile", "2", "0");
        state.handle_action(Action::CreateSwapSubmit);
        state
    }

    fn report(state: &mut AppState, step: StepId, status: StepStatus) {
        state.handle_action(Action::CreateSwapProgress(CreateSwapProgress::StepUpdate {
            step,
            status,
        }));
    }

    fn steps_of(state: &AppState) -> Vec<(StepId, StepStatus)> {
        match state.create_swap_modal().map(|modal| &modal.mode) {
            Some(CreateSwapMode::Progress { steps, .. }) => steps
                .iter()
                .map(|step| (step.id, step.status.clone()))
                .collect(),
            _ => Vec::new(),
        }
    }

    #[test]
    fn a_job_that_ends_mid_creation_fails_the_step_it_was_on() {
        let mut state = state_creating();
        report(&mut state, StepId::TargetFile, StepStatus::Done);
        report(&mut state, StepId::DiskSpace, StepStatus::Running);

        state.handle_action(Action::CreateSwapProgress(CreateSwapProgress::JobEnded));

        let steps = steps_of(&state);
        assert_eq!(steps[0], (StepId::TargetFile, StepStatus::Done));
        assert_eq!(
            steps[1],
            (
                StepId::DiskSpace,
                StepStatus::Error("creation stopped unexpectedly".to_string())
            )
        );
        assert_eq!(steps[2], (StepId::Filesystem, StepStatus::Pending));
    }

    #[test]
    fn a_job_that_ends_after_reporting_every_step_changes_nothing() {
        let mut state = state_creating();
        for step in StepId::ALL {
            report(&mut state, step, StepStatus::Done);
        }
        let before = steps_of(&state);

        state.handle_action(Action::CreateSwapProgress(CreateSwapProgress::JobEnded));

        assert_eq!(steps_of(&state), before);
    }

    #[test]
    fn close_is_ignored_while_the_creation_runs() {
        let mut state = state_creating();
        report(&mut state, StepId::Allocate, StepStatus::Running);

        state.handle_action(Action::CloseCreateSwap);

        assert!(matches!(
            state.create_swap_modal().map(|modal| &modal.mode),
            Some(CreateSwapMode::Progress { .. })
        ));
    }

    #[test]
    fn close_works_once_every_step_is_done() {
        let mut state = state_creating();
        for step in StepId::ALL {
            report(&mut state, step, StepStatus::Done);
        }

        state.handle_action(Action::CloseCreateSwap);

        assert!(state.create_swap_modal().is_none());
    }

    #[test]
    fn close_works_after_a_failed_step() {
        let mut state = state_creating();
        report(
            &mut state,
            StepId::Mkswap,
            StepStatus::Error("boom".to_string()),
        );

        state.handle_action(Action::CloseCreateSwap);

        assert!(state.create_swap_modal().is_none());
    }

    #[test]
    fn focus_field_updates_form_focus() {
        let mut state = AppState::new(make_caps(), false);
        state.handle_action(Action::OpenCreateSwap);
        state.handle_action(Action::CreateSwapFocusField(CreateSwapField::Size));
        let modal = state.create_swap_modal().unwrap();
        match modal.mode {
            CreateSwapMode::Form { focused_field } => {
                assert_eq!(focused_field, CreateSwapField::Size);
            }
            _ => panic!("expected Form mode"),
        }
    }

    #[test]
    fn toggle_unit_flips_mib_gib() {
        let mut state = AppState::new(make_caps(), false);
        state.handle_action(Action::OpenCreateSwap);
        let before = state.create_swap_modal().unwrap().size_unit;
        assert_eq!(before, SizeUnit::Gib);
        state.handle_action(Action::CreateSwapToggleUnit);
        assert_eq!(state.create_swap_modal().unwrap().size_unit, SizeUnit::Mib);
    }

    #[test]
    fn toggle_activate_flips_boolean() {
        let mut state = AppState::new(make_caps(), false);
        state.handle_action(Action::OpenCreateSwap);
        assert!(state.create_swap_modal().unwrap().activate_after);
        state.handle_action(Action::CreateSwapToggleActivate);
        assert!(!state.create_swap_modal().unwrap().activate_after);
    }

    #[test]
    fn submit_lists_every_step_id_as_pending() {
        let mut state = state_with_form("/swapfile", "2", "0");
        state.handle_action(Action::CreateSwapSubmit);
        match &modal(&state).mode {
            CreateSwapMode::Progress { steps, .. } => {
                let ids: Vec<StepId> = steps.iter().map(|step| step.id).collect();
                assert_eq!(ids, StepId::ALL.to_vec());
                assert!(steps.iter().all(|step| step.status == StepStatus::Pending));
            }
            _ => panic!("expected Progress mode"),
        }
    }

    #[test]
    fn submit_returns_the_validated_create_swap_request() {
        let mut state = state_with_form("  /swapfile  ", "2", "5");
        let command = state.handle_action(Action::CreateSwapSubmit);
        assert_eq!(
            command,
            Some(PlatformCommand::CreateSwap(CreateSwapRequest {
                path: PathBuf::from("/swapfile"),
                size_bytes: 2_147_483_648,
                priority: priority(5),
                plan: CreateSwapPlan::Full {
                    activate_after: true
                },
            }))
        );
    }

    #[test]
    fn submit_in_megabytes_without_activation_builds_the_matching_request() {
        let mut state = state_with_form("/swapfile", "512", "0");
        state.handle_action(Action::CreateSwapToggleUnit);
        state.handle_action(Action::CreateSwapToggleActivate);
        let command = state.handle_action(Action::CreateSwapSubmit);
        assert_eq!(
            command,
            Some(PlatformCommand::CreateSwap(CreateSwapRequest {
                path: PathBuf::from("/swapfile"),
                size_bytes: 536_870_912,
                priority: priority(0),
                plan: CreateSwapPlan::Full {
                    activate_after: false
                },
            }))
        );
    }

    #[test]
    fn invalid_submit_returns_no_command() {
        let mut state = state_with_form("relative", "2", "0");
        assert_eq!(state.handle_action(Action::CreateSwapSubmit), None);
    }

    #[test]
    fn submit_while_creation_runs_does_not_start_a_second_job() {
        let mut state = state_with_form("/swapfile", "2", "0");
        state.handle_action(Action::CreateSwapSubmit);
        assert_eq!(state.handle_action(Action::CreateSwapSubmit), None);
    }

    #[test]
    fn largest_size_that_fits_in_bytes_is_accepted() {
        let mut state = state_with_form("/swapfile", "17179869183", "0");
        let command = state.handle_action(Action::CreateSwapSubmit);
        assert!(matches!(
            command,
            Some(PlatformCommand::CreateSwap(CreateSwapRequest {
                size_bytes: 18_446_744_072_635_809_792,
                ..
            }))
        ));
    }

    #[rstest]
    #[case::kernel_default("-1", -1)]
    #[case::highest("32767", 32767)]
    fn submit_accepts_priority_at_the_range_edges(#[case] input: &str, #[case] expected: i32) {
        let mut state = state_with_form("/swapfile", "2", input);
        let command = state.handle_action(Action::CreateSwapSubmit);
        assert!(
            matches!(
                &command,
                Some(PlatformCommand::CreateSwap(request)) if request.priority == priority(expected)
            ),
            "unexpected command: {command:?}"
        );
    }

    #[rstest]
    #[case::above_highest("32768")]
    #[case::below_kernel_default("-2")]
    #[case::not_a_number("high")]
    #[case::beyond_i32("99999999999")]
    fn submit_rejects_priority_outside_the_range(#[case] input: &str) {
        let mut state = state_with_form("/swapfile", "2", input);
        let command = state.handle_action(Action::CreateSwapSubmit);
        assert_eq!(command, None);
        assert_eq!(
            modal(&state).validation_error.as_deref(),
            Some("Priority must be an integer between -1 and 32767")
        );
        assert!(matches!(modal(&state).mode, CreateSwapMode::Form { .. }));
    }

    #[test]
    fn activate_only_submit_uses_the_detected_file_without_revalidating_the_form() {
        let mut state = state_confirming_activate_only();
        {
            let modal = state.create_swap_modal_mut().unwrap();
            modal.path_input = Input::from("relative path");
            modal.size_input = Input::from("abc");
            modal.priority_input = Input::from("99999");
        }

        let command = state.handle_action(Action::CreateSwapSubmit);

        assert_eq!(
            command,
            Some(PlatformCommand::CreateSwap(CreateSwapRequest {
                path: PathBuf::from("/detected"),
                size_bytes: 4096,
                priority: priority(5),
                plan: CreateSwapPlan::ActivateOnly,
            }))
        );
        assert!(modal(&state).validation_error.is_none());
    }

    #[test]
    fn activate_only_submit_leaves_only_swapon_and_the_fstab_step_to_run() {
        let mut state = state_confirming_activate_only();
        state.handle_action(Action::CreateSwapSubmit);
        match &modal(&state).mode {
            CreateSwapMode::Progress { steps, .. } => {
                let pending: Vec<StepId> = steps
                    .iter()
                    .filter(|step| step.status != StepStatus::Done)
                    .map(|step| step.id)
                    .collect();
                assert_eq!(pending, vec![StepId::Swapon, StepId::Fstab]);
            }
            _ => panic!("expected Progress mode"),
        }
    }

    #[test]
    fn step_update_outside_progress_is_ignored() {
        let mut state = AppState::new(make_caps(), false);
        state.handle_action(Action::OpenCreateSwap);
        state.handle_action(Action::CreateSwapProgress(CreateSwapProgress::StepUpdate {
            step: StepId::Swapon,
            status: StepStatus::Done,
        }));
        assert!(matches!(modal(&state).mode, CreateSwapMode::Form { .. }));
    }

    #[test]
    fn step_update_without_modal_is_ignored() {
        let mut state = AppState::new(make_caps(), false);
        state.handle_action(Action::CreateSwapProgress(CreateSwapProgress::StepUpdate {
            step: StepId::Swapon,
            status: StepStatus::Done,
        }));
        assert!(state.create_swap_modal().is_none());
    }

    #[test]
    fn input_event_types_into_the_focused_field_and_clears_completions() {
        let mut state = AppState::new(make_caps(), false);
        state.handle_action(Action::OpenCreateSwap);
        state.handle_action(Action::CreateSwapSetCompletions(vec![
            "/swapfile".to_string(),
        ]));

        state.handle_action(typed('/'));
        state.handle_action(typed('s'));

        let modal = modal(&state);
        assert_eq!(modal.path_input.value(), "/s");
        assert!(modal.completions.is_empty());
        assert_eq!(modal.completions.selected, None);
    }

    #[test]
    fn input_event_on_the_submit_field_changes_no_input() {
        let mut state = state_with_form("/swapfile", "2", "0");
        state.handle_action(Action::CreateSwapFocusField(CreateSwapField::Submit));

        state.handle_action(typed('9'));

        let modal = modal(&state);
        assert_eq!(modal.path_input.value(), "/swapfile");
        assert_eq!(modal.size_input.value(), "2");
        assert_eq!(modal.priority_input.value(), "0");
    }

    #[test]
    fn step_update_replaces_status_of_that_step() {
        let mut state = AppState::new(make_caps(), false);
        state.handle_action(Action::OpenCreateSwap);
        state.create_swap_modal_mut().unwrap().path_input = Input::from("/swapfile");
        state.handle_action(Action::CreateSwapSubmit);
        state.handle_action(Action::CreateSwapProgress(CreateSwapProgress::StepUpdate {
            step: StepId::Allocate,
            status: StepStatus::Running,
        }));
        let modal = state.create_swap_modal().unwrap();
        match &modal.mode {
            CreateSwapMode::Progress { steps, .. } => {
                assert_eq!(steps[3].id, StepId::Allocate);
                assert_eq!(steps[3].status, StepStatus::Running);
                assert_eq!(steps[0].status, StepStatus::Pending);
            }
            _ => panic!("expected Progress mode"),
        }
    }

    #[test]
    fn return_to_form_preserves_inputs_and_validation_error() {
        let mut state = AppState::new(make_caps(), false);
        state.handle_action(Action::OpenCreateSwap);
        {
            let modal = state.create_swap_modal_mut().unwrap();
            modal.path_input = Input::from("/swapfile");
            modal.validation_error = Some("some prior error".to_string());
        }
        state.handle_action(Action::CreateSwapSubmit);
        state.handle_action(Action::CreateSwapReturnToForm);
        let modal = state.create_swap_modal().unwrap();
        match modal.mode {
            CreateSwapMode::Form { focused_field } => {
                assert_eq!(focused_field, CreateSwapField::Submit);
            }
            _ => panic!("expected Form mode"),
        }
    }

    #[test]
    fn confirm_activate_only_keeps_the_submitted_priority() {
        let state = state_confirming_activate_only();
        match &modal(&state).mode {
            CreateSwapMode::ConfirmActivateOnly {
                path,
                size_bytes,
                priority: confirmed_priority,
            } => {
                assert_eq!(path, &PathBuf::from("/detected"));
                assert_eq!(*size_bytes, 4096);
                assert_eq!(*confirmed_priority, priority(5));
            }
            _ => panic!("expected ConfirmActivateOnly mode"),
        }
    }

    #[test]
    fn set_completions_stores_and_selects_first() {
        let mut state = AppState::new(make_caps(), false);
        state.handle_action(Action::OpenCreateSwap);
        state.handle_action(Action::CreateSwapSetCompletions(vec![
            "/swapfile".to_string(),
            "/swap.img".to_string(),
        ]));
        let modal = state.create_swap_modal().unwrap();
        assert_eq!(modal.completions.items.len(), 2);
        assert_eq!(modal.completions.selected, Some(0));
    }

    #[test]
    fn set_completions_empty_sets_selected_completion_none() {
        let mut state = AppState::new(make_caps(), false);
        state.handle_action(Action::OpenCreateSwap);
        state.handle_action(Action::CreateSwapSetCompletions(vec![]));
        let modal = state.create_swap_modal().unwrap();
        assert!(modal.completions.is_empty());
        assert_eq!(modal.completions.selected, None);
    }

    #[test]
    fn completion_move_wraps_forward() {
        let mut state = AppState::new(make_caps(), false);
        state.handle_action(Action::OpenCreateSwap);
        state.handle_action(Action::CreateSwapSetCompletions(vec![
            "a".to_string(),
            "b".to_string(),
            "c".to_string(),
        ]));
        state.handle_action(Action::CreateSwapCompletionMove(1));
        assert_eq!(
            state.create_swap_modal().unwrap().completions.selected,
            Some(1)
        );
        state.handle_action(Action::CreateSwapCompletionMove(1));
        assert_eq!(
            state.create_swap_modal().unwrap().completions.selected,
            Some(2)
        );
        state.handle_action(Action::CreateSwapCompletionMove(1));
        assert_eq!(
            state.create_swap_modal().unwrap().completions.selected,
            Some(0)
        ); // wrap
    }

    #[test]
    fn completion_move_wraps_backward() {
        let mut state = AppState::new(make_caps(), false);
        state.handle_action(Action::OpenCreateSwap);
        state.handle_action(Action::CreateSwapSetCompletions(vec![
            "a".to_string(),
            "b".to_string(),
        ]));
        state.handle_action(Action::CreateSwapCompletionMove(-1));
        assert_eq!(
            state.create_swap_modal().unwrap().completions.selected,
            Some(1)
        ); // wrap
    }

    #[test]
    fn apply_completion_sets_path_and_clears() {
        let mut state = AppState::new(make_caps(), false);
        state.handle_action(Action::OpenCreateSwap);
        state.handle_action(Action::CreateSwapSetCompletions(vec![
            "/swapfile".to_string(),
            "/swap.img".to_string(),
        ]));
        state.handle_action(Action::CreateSwapCompletionMove(1)); // select /swap.img
        state.handle_action(Action::CreateSwapApplyCompletion);
        let modal = state.create_swap_modal().unwrap();
        assert_eq!(modal.path_input.value(), "/swap.img");
        assert!(modal.completions.is_empty());
        assert_eq!(modal.completions.selected, None);
    }

    #[test]
    fn clear_completions_resets_state() {
        let mut state = AppState::new(make_caps(), false);
        state.handle_action(Action::OpenCreateSwap);
        state.handle_action(Action::CreateSwapSetCompletions(vec!["x".to_string()]));
        state.handle_action(Action::CreateSwapClearCompletions);
        let modal = state.create_swap_modal().unwrap();
        assert!(modal.completions.is_empty());
        assert_eq!(modal.completions.selected, None);
    }

    #[test]
    fn create_swap_submit_rejects_empty_path() {
        let mut state = AppState::new(make_caps(), false);
        state.handle_action(Action::OpenCreateSwap);
        state.handle_action(Action::CreateSwapSubmit);
        let modal = state.create_swap_modal().unwrap();
        assert!(modal.validation_error.is_some());
        assert!(matches!(modal.mode, CreateSwapMode::Form { .. }));
    }

    #[test]
    fn create_swap_submit_rejects_relative_path() {
        let mut state = AppState::new(make_caps(), false);
        state.handle_action(Action::OpenCreateSwap);
        state.create_swap_modal_mut().unwrap().path_input = Input::from("relative/path");
        state.handle_action(Action::CreateSwapSubmit);
        let modal = state.create_swap_modal().unwrap();
        assert_eq!(
            modal.validation_error.as_deref(),
            Some("Path must be absolute")
        );
    }

    #[test]
    fn create_swap_submit_rejects_zero_size() {
        let mut state = AppState::new(make_caps(), false);
        state.handle_action(Action::OpenCreateSwap);
        state.create_swap_modal_mut().unwrap().path_input = Input::from("/swapfile");
        state.create_swap_modal_mut().unwrap().size_input = Input::from("0");
        state.handle_action(Action::CreateSwapSubmit);
        assert_eq!(
            state
                .create_swap_modal()
                .unwrap()
                .validation_error
                .as_deref(),
            Some("Size must be greater than zero")
        );
    }

    #[test]
    fn create_swap_submit_rejects_non_numeric_size() {
        let mut state = AppState::new(make_caps(), false);
        state.handle_action(Action::OpenCreateSwap);
        state.create_swap_modal_mut().unwrap().path_input = Input::from("/swapfile");
        state.create_swap_modal_mut().unwrap().size_input = Input::from("abc");
        state.handle_action(Action::CreateSwapSubmit);
        assert_eq!(
            state
                .create_swap_modal()
                .unwrap()
                .validation_error
                .as_deref(),
            Some("Size must be a positive integer")
        );
    }

    #[test]
    fn create_swap_submit_rejects_size_whose_bytes_overflow() {
        let mut state = AppState::new(make_caps(), false);
        state.handle_action(Action::OpenCreateSwap);
        state.create_swap_modal_mut().unwrap().path_input = Input::from("/swapfile");
        state.create_swap_modal_mut().unwrap().size_input = Input::from("17179869184");
        state.handle_action(Action::CreateSwapSubmit);
        let modal = state.create_swap_modal().unwrap();
        assert_eq!(modal.validation_error.as_deref(), Some("Size too large"));
        assert!(matches!(modal.mode, CreateSwapMode::Form { .. }));
    }

    #[test]
    fn create_swap_submit_valid_transitions_to_progress() {
        let mut state = AppState::new(make_caps(), false);
        state.handle_action(Action::OpenCreateSwap);
        state.create_swap_modal_mut().unwrap().path_input = Input::from("/swapfile");
        state.create_swap_modal_mut().unwrap().size_input = Input::from("2048");
        state.create_swap_modal_mut().unwrap().priority_input = Input::from("-1");
        state.handle_action(Action::CreateSwapSubmit);
        assert!(matches!(
            state.create_swap_modal().unwrap().mode,
            CreateSwapMode::Progress { .. }
        ));
        assert!(
            state
                .create_swap_modal()
                .unwrap()
                .validation_error
                .is_none()
        );
    }

    const GIB: u64 = 1024 * 1024 * 1024;

    fn inspection(path: &str) -> TargetInspection {
        TargetInspection {
            path: path.into(),
            directory_exists: true,
            filesystem: Some("ext4".into()),
            free_bytes: Some(10 * GIB),
            existing: ExistingTarget::Missing,
            btrfs_nodatacow: None,
        }
    }

    fn state_inspected(path: &str, size: &str, found: TargetInspection) -> AppState {
        let mut state = state_with_form(path, size, "0");
        state.handle_action(Action::CreateSwapTargetInspected(found));
        state
    }

    fn validation_error(state: &AppState) -> Option<&str> {
        modal(state).validation_error.as_deref()
    }

    #[test]
    fn a_size_that_does_not_fit_is_refused_before_anything_runs() {
        let mut state = state_inspected(
            "/swapfile",
            "10",
            TargetInspection {
                free_bytes: Some(10 * GIB),
                ..inspection("/swapfile")
            },
        );

        let command = state.handle_action(Action::CreateSwapSubmit);

        assert_eq!(command, None);
        assert_eq!(
            validation_error(&state),
            Some("not enough space: need 11 GiB (incl. 10% margin), have 10 GiB")
        );
        assert!(matches!(modal(&state).mode, CreateSwapMode::Form { .. }));
    }

    #[test]
    fn a_size_that_fits_with_the_margin_is_accepted() {
        let mut state = state_inspected("/swapfile", "9", inspection("/swapfile"));

        let command = state.handle_action(Action::CreateSwapSubmit);

        assert!(matches!(command, Some(PlatformCommand::CreateSwap(_))));
    }

    #[test]
    fn an_existing_swap_file_is_activated_even_on_a_full_disk() {
        let mut state = state_inspected(
            "/swapfile",
            "10",
            TargetInspection {
                free_bytes: Some(0),
                existing: ExistingTarget::SwapFile,
                ..inspection("/swapfile")
            },
        );

        let command = state.handle_action(Action::CreateSwapSubmit);

        assert!(matches!(command, Some(PlatformCommand::CreateSwap(_))));
    }

    #[test]
    fn without_an_answer_for_this_path_the_backend_gets_the_last_word() {
        let mut state = state_with_form("/other", "100", "0");
        state.handle_action(Action::CreateSwapTargetInspected(inspection("/swapfile")));

        let command = state.handle_action(Action::CreateSwapSubmit);

        assert!(matches!(command, Some(PlatformCommand::CreateSwap(_))));
    }

    #[test]
    fn a_copy_on_write_btrfs_directory_is_refused() {
        let mut state = state_inspected(
            "/swapfile",
            "1",
            TargetInspection {
                filesystem: Some("btrfs".into()),
                btrfs_nodatacow: Some(false),
                ..inspection("/swapfile")
            },
        );

        state.handle_action(Action::CreateSwapSubmit);

        assert!(validation_error(&state).unwrap().contains("chattr +C"));
    }

    #[rstest]
    #[case::nodatacow(Some(true))]
    #[case::unknown(None)]
    fn a_btrfs_directory_that_is_or_may_be_nodatacow_is_not_refused(
        #[case] nodatacow: Option<bool>,
    ) {
        let mut state = state_inspected(
            "/swapfile",
            "1",
            TargetInspection {
                filesystem: Some("btrfs".into()),
                btrfs_nodatacow: nodatacow,
                ..inspection("/swapfile")
            },
        );

        let command = state.handle_action(Action::CreateSwapSubmit);

        assert!(matches!(command, Some(PlatformCommand::CreateSwap(_))));
    }

    #[test]
    fn an_answer_for_a_path_no_longer_typed_is_dropped() {
        let mut state = state_with_form("/swapfile", "1", "0");

        state.handle_action(Action::CreateSwapTargetInspected(inspection("/old")));

        assert!(modal(&state).target.for_display("/old").is_none());
    }

    #[test]
    fn typing_in_the_path_asks_about_it_only_after_the_debounce() {
        let mut state = state_with_form("", "1", "0");
        state.handle_action(typed('/'));
        let typed_at = Instant::now();

        assert_eq!(state.due_command(typed_at), None);
        let command = state.due_command(typed_at + Duration::from_millis(300));

        assert_eq!(
            command,
            Some(PlatformCommand::InspectSwapTarget { path: "/".into() })
        );
    }

    #[test]
    fn the_same_path_is_not_asked_about_twice() {
        let mut state = state_with_form("", "1", "0");
        state.handle_action(typed('/'));
        let later = Instant::now() + Duration::from_millis(300);
        assert!(state.due_command(later).is_some());

        state.handle_action(typed('s'));
        state.handle_action(Action::CreateSwapInputEvent(Event::Key(KeyEvent::from(
            KeyCode::Backspace,
        ))));

        assert_eq!(state.due_command(later + Duration::from_secs(1)), None);
    }

    #[test]
    fn editing_the_size_does_not_ask_about_the_path() {
        let mut state = state_with_form("/swapfile", "1", "0");
        state.handle_action(Action::CreateSwapFocusField(CreateSwapField::Size));
        state.handle_action(typed('0'));

        assert_eq!(
            state.due_command(Instant::now() + Duration::from_secs(1)),
            None
        );
    }

    #[test]
    fn applying_a_completion_asks_about_the_new_path() {
        let mut state = state_with_form("/sw", "1", "0");
        state.handle_action(Action::CreateSwapSetCompletions(vec!["/swapfile".into()]));
        state.handle_action(Action::CreateSwapApplyCompletion);

        let command = state.due_command(Instant::now() + Duration::from_millis(300));

        assert_eq!(
            command,
            Some(PlatformCommand::InspectSwapTarget {
                path: "/swapfile".into()
            })
        );
    }

    #[test]
    fn nothing_is_asked_outside_the_form_or_without_a_modal() {
        let later = Instant::now() + Duration::from_secs(1);
        assert_eq!(AppState::new(make_caps(), true).due_command(later), None);

        let mut creating = state_creating();
        assert_eq!(creating.due_command(later), None);
    }

    #[test]
    fn clearing_the_path_forgets_the_answer() {
        let mut state = state_inspected("/swapfile", "1", inspection("/swapfile"));
        state.create_swap_modal_mut().unwrap().path_input = Input::from("");
        state.handle_action(Action::CreateSwapFocusField(CreateSwapField::Path));
        state.handle_action(Action::CreateSwapInputEvent(Event::Key(KeyEvent::from(
            KeyCode::Backspace,
        ))));

        state.due_command(Instant::now() + Duration::from_secs(1));

        assert!(modal(&state).target.for_display("/swapfile").is_none());
    }

    #[test]
    fn on_boot_starts_ticked_and_toggles() {
        let mut state = state_with_form("/swapfile", "1", "0");
        assert!(modal(&state).on_boot);

        state.handle_action(Action::CreateSwapToggleOnBoot);

        assert!(!modal(&state).on_boot);
    }

    fn step_ids(state: &AppState) -> Vec<StepId> {
        steps_of(state).into_iter().map(|(id, _)| id).collect()
    }

    #[test]
    fn the_fstab_step_is_listed_only_when_on_boot_is_ticked() {
        let mut with = state_with_form("/swapfile", "1", "0");
        with.handle_action(Action::CreateSwapSubmit);
        let mut without = state_with_form("/swapfile", "1", "0");
        without.handle_action(Action::CreateSwapToggleOnBoot);
        without.handle_action(Action::CreateSwapSubmit);

        assert_eq!(step_ids(&with).last(), Some(&StepId::Fstab));
        assert!(!step_ids(&without).contains(&StepId::Fstab));
    }

    fn finish_creation(state: &mut AppState) -> Option<PlatformCommand> {
        let mut command = None;
        for step in StepId::ALL
            .into_iter()
            .filter(|step| *step != StepId::Fstab)
        {
            command =
                state.handle_action(Action::CreateSwapProgress(CreateSwapProgress::StepUpdate {
                    step,
                    status: StepStatus::Done,
                }));
        }
        command
    }

    #[test]
    fn once_the_swap_is_created_the_reducer_asks_the_bridge_for_the_fstab_line() {
        let mut state = state_with_form("/swapfile", "1", "7");
        state.handle_action(Action::CreateSwapSubmit);

        let command = finish_creation(&mut state);

        assert_eq!(
            command,
            Some(PlatformCommand::PersistNewSwap {
                path: "/swapfile".into(),
                priority: Some(7),
            })
        );
        assert_eq!(
            steps_of(&state).last(),
            Some(&(StepId::Fstab, StepStatus::Running))
        );
    }

    #[test]
    fn the_kernel_default_priority_is_not_written_to_fstab() {
        let mut state = state_with_form("/swapfile", "1", "-1");
        state.handle_action(Action::CreateSwapSubmit);

        let command = finish_creation(&mut state);

        assert_eq!(
            command,
            Some(PlatformCommand::PersistNewSwap {
                path: "/swapfile".into(),
                priority: None,
            })
        );
    }

    #[test]
    fn the_fstab_line_waits_for_every_creation_step() {
        let mut state = state_with_form("/swapfile", "1", "0");
        state.handle_action(Action::CreateSwapSubmit);

        let command =
            state.handle_action(Action::CreateSwapProgress(CreateSwapProgress::StepUpdate {
                step: StepId::TargetFile,
                status: StepStatus::Done,
            }));

        assert_eq!(command, None);
    }

    #[test]
    fn a_failed_creation_never_asks_for_the_fstab_line() {
        let mut state = state_with_form("/swapfile", "1", "0");
        state.handle_action(Action::CreateSwapSubmit);
        report(&mut state, StepId::TargetFile, StepStatus::Done);

        let command =
            state.handle_action(Action::CreateSwapProgress(CreateSwapProgress::StepUpdate {
                step: StepId::DiskSpace,
                status: StepStatus::Error("no space".into()),
            }));

        assert_eq!(command, None);
    }

    #[test]
    fn the_fstab_line_is_asked_for_once() {
        let mut state = state_with_form("/swapfile", "1", "0");
        state.handle_action(Action::CreateSwapSubmit);
        assert!(finish_creation(&mut state).is_some());

        let again = state.handle_action(Action::CreateSwapProgress(CreateSwapProgress::JobEnded));

        assert_eq!(again, None);
    }

    #[test]
    fn the_job_ending_does_not_fail_the_fstab_step_that_is_still_running() {
        let mut state = state_with_form("/swapfile", "1", "0");
        state.handle_action(Action::CreateSwapSubmit);
        finish_creation(&mut state);

        state.handle_action(Action::CreateSwapProgress(CreateSwapProgress::JobEnded));

        assert_eq!(
            steps_of(&state).last(),
            Some(&(StepId::Fstab, StepStatus::Running))
        );
    }

    #[test]
    fn the_fstab_result_completes_or_fails_the_wizard() {
        let mut state = state_with_form("/swapfile", "1", "0");
        state.handle_action(Action::CreateSwapSubmit);
        finish_creation(&mut state);

        report(&mut state, StepId::Fstab, StepStatus::Done);

        let steps: Vec<_> = steps_of(&state)
            .into_iter()
            .map(|(_, status)| status)
            .collect();
        assert!(steps.iter().all(|status| *status == StepStatus::Done));
    }

    #[test]
    fn activating_an_existing_file_also_persists_it() {
        let mut state = state_confirming_activate_only();
        state.handle_action(Action::CreateSwapSubmit);

        let command =
            state.handle_action(Action::CreateSwapProgress(CreateSwapProgress::StepUpdate {
                step: StepId::Swapon,
                status: StepStatus::Done,
            }));

        assert_eq!(
            command,
            Some(PlatformCommand::PersistNewSwap {
                path: "/detected".into(),
                priority: Some(5),
            })
        );
    }

    #[test]
    fn without_on_boot_nothing_is_persisted() {
        let mut state = state_with_form("/swapfile", "1", "0");
        state.handle_action(Action::CreateSwapToggleOnBoot);
        state.handle_action(Action::CreateSwapSubmit);

        assert_eq!(finish_creation(&mut state), None);
    }
}
