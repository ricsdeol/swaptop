//! Create-swap wizard state types.
//!
//! All types for the create-swap modal live here. The background step runner
//! that performs the actual file operations lives in `platform::linux::create_swap`.

use std::path::PathBuf;

use crate::platform::{CreateSwapRequest, StepId, StepStatus, SwapPriority};

/// Operating mode of the create-swap modal.
#[derive(Debug)]
pub enum CreateSwapMode {
    Form {
        focused_field: CreateSwapField,
    },
    Progress {
        steps: Vec<CreateSwapStep>,
        request: CreateSwapRequest,
    },
    /// File exists and already has swap magic — ask user to just activate it.
    ConfirmActivateOnly {
        path: PathBuf,
        size_bytes: u64,
        priority: SwapPriority,
    },
}

/// Focusable fields in the form. Ordered to match navigation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CreateSwapField {
    Path,
    Size,
    SizeUnit,
    Priority,
    ActivateAfter,
    Submit,
}

impl CreateSwapField {
    pub fn next(self) -> Self {
        match self {
            Self::Path => Self::Size,
            Self::Size => Self::SizeUnit,
            Self::SizeUnit => Self::Priority,
            Self::Priority => Self::ActivateAfter,
            Self::ActivateAfter => Self::Submit,
            Self::Submit => Self::Path,
        }
    }

    pub fn prev(self) -> Self {
        match self {
            Self::Path => Self::Submit,
            Self::Size => Self::Path,
            Self::SizeUnit => Self::Size,
            Self::Priority => Self::SizeUnit,
            Self::ActivateAfter => Self::Priority,
            Self::Submit => Self::ActivateAfter,
        }
    }

    /// Whether the field takes typed characters, as opposed to a toggle or a button.
    pub fn is_text_input(self) -> bool {
        matches!(self, Self::Path | Self::Size | Self::Priority)
    }
}

/// Size unit selector, in binary multiples (1 MiB = 1024 * 1024 bytes).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SizeUnit {
    Mib,
    Gib,
}

impl SizeUnit {
    pub fn label(self) -> &'static str {
        match self {
            Self::Mib => "MiB",
            Self::Gib => "GiB",
        }
    }

    pub fn multiplier(self) -> u64 {
        match self {
            Self::Mib => 1024 * 1024,
            Self::Gib => 1024 * 1024 * 1024,
        }
    }

    pub fn toggled(self) -> Self {
        match self {
            Self::Mib => Self::Gib,
            Self::Gib => Self::Mib,
        }
    }
}

/// A single wizard step.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CreateSwapStep {
    pub id: StepId,
    pub status: StepStatus,
}

/// Where a creation stands, read from its steps.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CreationOutcome {
    Running,
    Failed,
    Succeeded,
}

impl CreationOutcome {
    pub fn of(steps: &[CreateSwapStep]) -> Self {
        if steps
            .iter()
            .any(|step| matches!(step.status, StepStatus::Error(_)))
        {
            Self::Failed
        } else if steps.iter().all(|step| step.status == StepStatus::Done) {
            Self::Succeeded
        } else {
            Self::Running
        }
    }
}

/// Path suggestions for the path field and the one highlighted for `Tab` to apply.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct PathCompletions {
    pub items: Vec<String>,
    pub selected: Option<usize>,
}

impl PathCompletions {
    pub fn replace(&mut self, items: Vec<String>) {
        self.selected = if items.is_empty() { None } else { Some(0) };
        self.items = items;
    }

    pub fn clear(&mut self) {
        self.items.clear();
        self.selected = None;
    }

    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }

    /// Moves the highlight by `delta` rows, wrapping around both ends.
    pub fn step(&mut self, delta: i16) {
        let count = self.items.len();
        if count == 0 {
            return;
        }
        let current_index = self.selected.unwrap_or(0);
        let distance = usize::from(delta.unsigned_abs()) % count;
        let next_index = if delta >= 0 {
            (current_index + distance) % count
        } else {
            (current_index + count - distance) % count
        };
        self.selected = Some(next_index);
    }

    pub fn selected_item(&self) -> Option<&String> {
        self.selected.and_then(|index| self.items.get(index))
    }
}

/// Full modal state stored in `AppState`.
///
/// Not `Clone` — contains `tui_input::Input` state that should never be
/// duplicated. The reducer updates it in place.
#[derive(Debug)]
pub struct CreateSwapModal {
    pub mode: CreateSwapMode,
    pub path_input: tui_input::Input,
    pub size_input: tui_input::Input,
    pub priority_input: tui_input::Input,
    pub size_unit: SizeUnit,
    pub activate_after: bool,
    pub validation_error: Option<String>,
    pub completions: PathCompletions,
}

impl Default for CreateSwapModal {
    fn default() -> Self {
        Self {
            mode: CreateSwapMode::Form {
                focused_field: CreateSwapField::Path,
            },
            path_input: tui_input::Input::default(),
            size_input: tui_input::Input::from("2"),
            priority_input: tui_input::Input::from("0"),
            size_unit: SizeUnit::Gib,
            activate_after: true,
            validation_error: None,
            completions: PathCompletions::default(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn completions(items: &[&str]) -> PathCompletions {
        let mut completions = PathCompletions::default();
        completions.replace(items.iter().map(ToString::to_string).collect());
        completions
    }

    #[test]
    fn replacing_completions_highlights_the_first_one() {
        let completions = completions(&["/a", "/b"]);

        assert_eq!(completions.selected, Some(0));
        assert_eq!(completions.selected_item().map(String::as_str), Some("/a"));
    }

    #[test]
    fn replacing_completions_with_nothing_clears_the_highlight() {
        let mut completions = completions(&["/a"]);

        completions.replace(Vec::new());

        assert_eq!(completions, PathCompletions::default());
    }

    #[test]
    fn stepping_wraps_around_both_ends() {
        let mut completions = completions(&["/a", "/b", "/c"]);

        completions.step(-1);
        assert_eq!(completions.selected, Some(2));
        completions.step(1);
        assert_eq!(completions.selected, Some(0));
        completions.step(7);
        assert_eq!(completions.selected, Some(1));
    }

    #[test]
    fn stepping_without_items_changes_nothing() {
        let mut completions = PathCompletions::default();

        completions.step(1);

        assert_eq!(completions.selected, None);
    }

    #[test]
    fn clearing_completions_drops_items_and_highlight() {
        let mut completions = completions(&["/a"]);

        completions.clear();

        assert_eq!(completions, PathCompletions::default());
    }

    #[test]
    fn default_modal_starts_in_form_mode_focused_on_path() {
        let modal = CreateSwapModal::default();
        match modal.mode {
            CreateSwapMode::Form { focused_field } => {
                assert_eq!(focused_field, CreateSwapField::Path);
            }
            _ => panic!("expected Form mode"),
        }
        assert_eq!(modal.size_unit, SizeUnit::Gib);
        assert!(modal.activate_after);
        assert!(modal.validation_error.is_none());
    }

    #[test]
    fn default_inputs_have_reasonable_values() {
        let modal = CreateSwapModal::default();
        assert_eq!(modal.path_input.value(), "");
        assert_eq!(modal.size_input.value(), "2");
        assert_eq!(modal.priority_input.value(), "0");
    }

    #[rstest::rstest]
    #[case::path(CreateSwapField::Path, true)]
    #[case::size(CreateSwapField::Size, true)]
    #[case::size_unit(CreateSwapField::SizeUnit, false)]
    #[case::priority(CreateSwapField::Priority, true)]
    #[case::activate_after(CreateSwapField::ActivateAfter, false)]
    #[case::submit(CreateSwapField::Submit, false)]
    fn only_path_size_and_priority_take_typed_text(
        #[case] field: CreateSwapField,
        #[case] expected: bool,
    ) {
        assert_eq!(field.is_text_input(), expected);
    }

    #[test]
    fn field_next_wraps_from_submit_to_path() {
        assert_eq!(CreateSwapField::Path.next(), CreateSwapField::Size);
        assert_eq!(CreateSwapField::Size.next(), CreateSwapField::SizeUnit);
        assert_eq!(CreateSwapField::SizeUnit.next(), CreateSwapField::Priority);
        assert_eq!(
            CreateSwapField::Priority.next(),
            CreateSwapField::ActivateAfter
        );
        assert_eq!(
            CreateSwapField::ActivateAfter.next(),
            CreateSwapField::Submit
        );
        assert_eq!(CreateSwapField::Submit.next(), CreateSwapField::Path);
    }

    #[test]
    fn field_prev_wraps_from_path_to_submit() {
        assert_eq!(CreateSwapField::Path.prev(), CreateSwapField::Submit);
        assert_eq!(
            CreateSwapField::Submit.prev(),
            CreateSwapField::ActivateAfter
        );
    }

    fn steps_with(statuses: &[StepStatus]) -> Vec<CreateSwapStep> {
        StepId::ALL
            .into_iter()
            .zip(statuses.iter().cloned())
            .map(|(id, status)| CreateSwapStep { id, status })
            .collect()
    }

    #[rstest::rstest]
    #[case::just_submitted(
        &[StepStatus::Pending, StepStatus::Pending, StepStatus::Pending, StepStatus::Pending,
          StepStatus::Pending, StepStatus::Pending, StepStatus::Pending],
        CreationOutcome::Running
    )]
    #[case::midway(
        &[StepStatus::Done, StepStatus::Done, StepStatus::Running, StepStatus::Pending,
          StepStatus::Pending, StepStatus::Pending, StepStatus::Pending],
        CreationOutcome::Running
    )]
    #[case::waiting_for_swapon(
        &[StepStatus::Done, StepStatus::Done, StepStatus::Done, StepStatus::Done,
          StepStatus::Done, StepStatus::Done, StepStatus::Pending],
        CreationOutcome::Running
    )]
    #[case::failed(
        &[StepStatus::Done, StepStatus::Error("no space".to_string()), StepStatus::Pending,
          StepStatus::Pending, StepStatus::Pending, StepStatus::Pending, StepStatus::Pending],
        CreationOutcome::Failed
    )]
    #[case::every_step_done(
        &[StepStatus::Done, StepStatus::Done, StepStatus::Done, StepStatus::Done,
          StepStatus::Done, StepStatus::Done, StepStatus::Done],
        CreationOutcome::Succeeded
    )]
    fn creation_outcome_follows_the_steps(
        #[case] statuses: &[StepStatus],
        #[case] expected: CreationOutcome,
    ) {
        assert_eq!(CreationOutcome::of(&steps_with(statuses)), expected);
    }

    #[test]
    fn size_unit_toggled_flips_between_mib_and_gib() {
        assert_eq!(SizeUnit::Mib.toggled(), SizeUnit::Gib);
        assert_eq!(SizeUnit::Gib.toggled(), SizeUnit::Mib);
    }

    #[test]
    fn size_unit_label_matches_variant() {
        assert_eq!(SizeUnit::Mib.label(), "MiB");
        assert_eq!(SizeUnit::Gib.label(), "GiB");
    }

    #[test]
    fn size_unit_multiplier_matches_variant() {
        assert_eq!(SizeUnit::Mib.multiplier(), 1_048_576);
        assert_eq!(SizeUnit::Gib.multiplier(), 1_073_741_824);
        assert_eq!(2 * SizeUnit::Gib.multiplier(), 2_147_483_648);
    }
}
