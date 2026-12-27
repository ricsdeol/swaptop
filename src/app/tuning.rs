use std::collections::HashMap;

use crate::app::{AppState, Overlay, suggestion_for};
use crate::commands::PlatformCommand;
use crate::platform::tuning::{Tunable, TunableRejected};
use crate::platform::{TunableChange, TunableId, TuningSnapshot};

/// What the user typed is capped so a held key cannot grow the buffer without bound.
const MAX_EDIT_LENGTH: usize = 12;
const SETUP_HAS_NOTHING_TO_CHANGE: &str =
    "The swap setup block has nothing to change: j goes back to the settings";

/// The Tuning tab: the last reading, the selected row and what this session changed.
#[derive(Debug, Default)]
pub struct TuningState {
    snapshot: Option<TuningSnapshot>,
    pub selected: usize,
    /// Each setting's value on the first reading of the session, which `u` restores.
    baseline: HashMap<TunableId, i64>,
    /// The focus is on the swap setup block above the table, not on a row.
    setup_focused: bool,
    /// False when the terminal is too short to show that block.
    setup_visible: bool,
}

impl TuningState {
    pub fn snapshot(&self) -> Option<&TuningSnapshot> {
        self.snapshot.as_ref()
    }

    pub fn setup_focused(&self) -> bool {
        self.setup_focused
    }

    pub fn selected_id(&self) -> TunableId {
        TunableId::ALL
            .get(self.selected)
            .copied()
            .unwrap_or(TunableId::Swappiness)
    }

    pub fn selected_tunable(&self) -> &'static Tunable {
        self.selected_id().tunable()
    }

    /// True while the setting differs from its value when this session started.
    pub fn is_changed(&self, id: TunableId) -> bool {
        self.baseline
            .get(&id)
            .zip(self.current_number(id))
            .is_some_and(|(baseline, current)| *baseline != current)
    }

    pub fn changed_count(&self) -> usize {
        TunableId::ALL
            .into_iter()
            .filter(|id| self.is_changed(*id))
            .count()
    }

    fn current_number(&self, id: TunableId) -> Option<i64> {
        self.snapshot()?.current(id)?.parse().ok()
    }
}

impl AppState {
    pub(crate) fn handle_tuning_loaded(&mut self, snapshot: TuningSnapshot) {
        for id in TunableId::ALL
            .into_iter()
            .filter(|id| id.tunable().range.is_some())
        {
            if let Some(value) = snapshot.current(id).and_then(|text| text.parse().ok()) {
                self.tuning.baseline.entry(id).or_insert(value);
            }
        }
        self.tuning.snapshot = Some(snapshot);
    }

    pub(crate) fn handle_tuning_up(&mut self) {
        if self.tuning.selected == 0 {
            self.tuning.setup_focused = self.tuning.setup_visible;
        } else {
            self.tuning.selected -= 1;
        }
    }

    pub(crate) fn handle_tuning_down(&mut self) {
        if self.tuning.setup_focused {
            self.tuning.setup_focused = false;
        } else {
            self.tuning.selected = (self.tuning.selected + 1).min(TunableId::ALL.len() - 1);
        }
    }

    /// Told by the main loop before each frame, like the Overview panels: a focus left on a
    /// hidden block goes back to the table.
    pub fn set_tuning_setup_visible(&mut self, visible: bool) {
        self.tuning.setup_visible = visible;
        if !visible && std::mem::take(&mut self.tuning.setup_focused) {
            self.request_redraw();
        }
    }

    pub(crate) fn handle_tuning_start_edit(&mut self) {
        if self.tuning.setup_focused {
            self.set_error(SETUP_HAS_NOTHING_TO_CHANGE.to_string());
            return;
        }
        let tunable = self.tuning.selected_tunable();
        if tunable.range.is_none() {
            self.set_error(TunableRejected::ReadOnly { name: tunable.name }.to_string());
            return;
        }
        match self
            .tuning
            .snapshot()
            .and_then(|snapshot| snapshot.current(tunable.id))
        {
            Some(current) => {
                let text = suggestion_for(self, tunable.id)
                    .and_then(|advice| advice.suggestion)
                    .map_or_else(|| current.to_string(), |change| change.value.to_string());
                self.open_overlay(Overlay::TuningEdit(text));
            }
            None => self.set_error(format!("{} is not available on this kernel", tunable.name)),
        }
    }

    pub(crate) fn handle_tuning_edit_char(&mut self, character: char) {
        if let Overlay::TuningEdit(text) = &mut self.overlay
            && text.len() < MAX_EDIT_LENGTH
        {
            text.push(character);
        }
    }

    pub(crate) fn handle_tuning_edit_backspace(&mut self) {
        if let Overlay::TuningEdit(text) = &mut self.overlay {
            text.pop();
        }
    }

    pub(crate) fn handle_tuning_edit_cancel(&mut self) {
        self.close_overlay_if(|overlay| matches!(overlay, Overlay::TuningEdit(_)));
    }

    /// The value shows as applied right away, so a second edit compares with what was asked
    /// for; the reload that follows every write corrects it if the kernel refused.
    pub(crate) fn handle_tuning_edit_submit(&mut self) -> Option<PlatformCommand> {
        let Overlay::TuningEdit(text) = &self.overlay else {
            return None;
        };
        let text = text.clone();
        let tunable = self.tuning.selected_tunable();
        let value = match tunable.parse(&text) {
            Ok(value) => value,
            Err(rejected) => {
                self.set_error(rejected.to_string());
                return None;
            }
        };
        self.overlay = Overlay::None;

        if self.tuning.current_number(tunable.id) == Some(value) {
            return None;
        }
        if let Some(snapshot) = &mut self.tuning.snapshot {
            snapshot.set_current(tunable.id, value);
        }
        Some(PlatformCommand::ApplyTunables {
            changes: vec![TunableChange {
                id: tunable.id,
                value,
            }],
        })
    }

    pub(crate) fn handle_tuning_persist(&mut self) -> Option<PlatformCommand> {
        if self.tuning.setup_focused {
            self.set_error(SETUP_HAS_NOTHING_TO_CHANGE.to_string());
            return None;
        }
        let tunable = self.tuning.selected_tunable();
        if !tunable.persists_in_sysctl_d() {
            self.set_error(format!(
                "{name} persists on the kernel command line: add {name}=<value> to it",
                name = tunable.name
            ));
            return None;
        }
        match self.tuning.current_number(tunable.id) {
            Some(value) => Some(PlatformCommand::PersistTunable(TunableChange {
                id: tunable.id,
                value,
            })),
            None => {
                self.set_error(format!("{} is not available on this kernel", tunable.name));
                None
            }
        }
    }

    pub(crate) fn handle_tuning_undo(&mut self) -> Option<PlatformCommand> {
        let changes: Vec<TunableChange> = TunableId::ALL
            .into_iter()
            .filter(|id| self.tuning.is_changed(*id))
            .filter_map(|id| {
                let value = *self.tuning.baseline.get(&id)?;
                Some(TunableChange { id, value })
            })
            .collect();
        if changes.is_empty() {
            self.set_error("Nothing to undo: no setting was changed in this session".to_string());
            return None;
        }
        Some(PlatformCommand::ApplyTunables { changes })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::actions::Action;
    use crate::app::test_helpers::*;
    use crate::app::{ExplainTarget, Tab};

    fn tuning_state() -> AppState {
        let mut state = AppState::new(make_caps(), true);
        state.handle_action(Action::TuningLoaded(make_tuning_snapshot()));
        state.active_tab = Tab::Tuning;
        state
    }

    fn select(state: &mut AppState, id: TunableId) {
        state.tuning.selected = TunableId::ALL.iter().position(|each| *each == id).unwrap();
    }

    fn type_text(state: &mut AppState, text: &str) {
        for _ in 0..MAX_EDIT_LENGTH {
            state.handle_action(Action::TuningEditBackspace);
        }
        for character in text.chars() {
            state.handle_action(Action::TuningEditChar(character));
        }
    }

    fn error_text(state: &AppState) -> Option<&str> {
        state
            .error_message
            .as_ref()
            .map(|(message, _)| message.as_str())
    }

    fn swappiness(value: i64) -> TunableChange {
        TunableChange {
            id: TunableId::Swappiness,
            value,
        }
    }

    fn reload_with_swappiness(state: &mut AppState, value: &str) {
        state.handle_action(Action::TuningLoaded(make_tuning_snapshot_with(
            TunableId::Swappiness,
            value,
        )));
    }

    #[test]
    fn k_on_the_first_row_focuses_the_setup_block_and_j_goes_back() {
        let mut state = tuning_state();
        state.set_tuning_setup_visible(true);
        state.handle_action(Action::TuningDown);

        state.handle_action(Action::TuningUp);
        assert!(!state.tuning.setup_focused());
        state.handle_action(Action::TuningUp);
        assert!(state.tuning.setup_focused());
        state.handle_action(Action::TuningUp);
        assert!(state.tuning.setup_focused());

        state.handle_action(Action::TuningDown);
        assert!(!state.tuning.setup_focused());
        assert_eq!(state.tuning.selected, 0);
    }

    #[test]
    fn a_hidden_setup_block_never_holds_the_focus() {
        let mut state = tuning_state();
        state.handle_action(Action::TuningUp);
        assert!(!state.tuning.setup_focused());

        state.set_tuning_setup_visible(true);
        state.handle_action(Action::TuningUp);
        state.take_redraw();
        state.set_tuning_setup_visible(false);

        assert!(!state.tuning.setup_focused());
        assert!(state.take_redraw());
    }

    #[test]
    fn the_focused_setup_block_cannot_be_changed_or_saved() {
        let mut state = tuning_state();
        state.set_tuning_setup_visible(true);
        state.handle_action(Action::TuningUp);

        for action in [Action::TuningStartEdit, Action::TuningPersist] {
            state.error_message = None;
            assert_eq!(state.handle_action(action), None);
            assert!(matches!(state.overlay, Overlay::None));
            assert_eq!(error_text(&state), Some(SETUP_HAS_NOTHING_TO_CHANGE));
        }
    }

    #[test]
    fn explaining_the_focused_block_targets_the_swap_setup() {
        let mut state = tuning_state();
        state.set_tuning_setup_visible(true);
        state.handle_action(Action::TuningUp);

        state.handle_action(Action::ExplainSelected);

        assert!(matches!(
            state.overlay,
            Overlay::Explain {
                target: ExplainTarget::SwapSetup,
                ..
            }
        ));
    }

    #[test]
    fn editing_a_setting_with_a_suggestion_opens_prefilled_with_it() {
        let mut state = make_zram_tuning_state();

        state.handle_action(Action::TuningStartEdit);

        assert!(matches!(&state.overlay, Overlay::TuningEdit(text) if text == "180"));
    }

    #[test]
    fn selection_stays_inside_the_table() {
        let mut state = tuning_state();
        state.handle_action(Action::TuningUp);
        assert_eq!(state.tuning.selected, 0);
        for _ in 0..20 {
            state.handle_action(Action::TuningDown);
        }
        assert_eq!(state.tuning.selected, TunableId::ALL.len() - 1);
    }

    #[test]
    fn entering_the_tab_asks_the_bridge_to_read_the_settings() {
        let mut state = AppState::new(make_caps(), false);

        assert_eq!(
            state.handle_action(Action::SelectTab(Tab::Tuning)),
            Some(PlatformCommand::LoadTuning)
        );
        assert_eq!(state.handle_action(Action::SelectTab(Tab::Tuning)), None);
        state.handle_action(Action::SelectTab(Tab::Devices));
        assert_eq!(
            state.handle_action(Action::NextTab),
            Some(PlatformCommand::LoadTuning)
        );
        state.handle_action(Action::SelectTab(Tab::Overview));
        assert_eq!(
            state.handle_action(Action::PrevTab),
            Some(PlatformCommand::LoadTuning)
        );
    }

    #[test]
    fn editing_opens_prefilled_with_the_current_value() {
        let mut state = tuning_state();

        state.handle_action(Action::TuningStartEdit);

        assert!(matches!(&state.overlay, Overlay::TuningEdit(text) if text == "60"));
    }

    #[test]
    fn a_setting_the_kernel_lacks_cannot_be_edited() {
        let mut state = tuning_state();
        select(&mut state, TunableId::MinFreeKbytes);

        state.handle_action(Action::TuningStartEdit);

        assert!(matches!(state.overlay, Overlay::None));
        assert_eq!(
            error_text(&state),
            Some("vm.min_free_kbytes is not available on this kernel")
        );
    }

    #[test]
    fn zswap_parameters_are_read_only() {
        let mut state = tuning_state();
        select(&mut state, TunableId::ZswapEnabled);

        state.handle_action(Action::TuningStartEdit);

        assert!(matches!(state.overlay, Overlay::None));
        assert_eq!(
            error_text(&state),
            Some("zswap.enabled is read-only here: set it on the kernel command line")
        );
    }

    #[test]
    fn a_valid_value_closes_the_editor_and_asks_the_bridge_to_apply_it() {
        let mut state = tuning_state();
        state.handle_action(Action::TuningStartEdit);
        type_text(&mut state, "10");

        let command = state.handle_action(Action::TuningEditSubmit);

        assert_eq!(
            command,
            Some(PlatformCommand::ApplyTunables {
                changes: vec![swappiness(10)]
            })
        );
        assert!(matches!(state.overlay, Overlay::None));
        assert!(state.tuning.is_changed(TunableId::Swappiness));
    }

    #[test]
    fn an_out_of_range_value_keeps_the_editor_open_and_says_why() {
        let mut state = tuning_state();
        state.handle_action(Action::TuningStartEdit);
        type_text(&mut state, "500");

        let command = state.handle_action(Action::TuningEditSubmit);

        assert_eq!(command, None);
        assert!(matches!(&state.overlay, Overlay::TuningEdit(text) if text == "500"));
        assert_eq!(error_text(&state), Some("vm.swappiness accepts 0 to 200"));
        assert!(!state.tuning.is_changed(TunableId::Swappiness));
    }

    #[test]
    fn submitting_the_value_already_in_place_applies_nothing() {
        let mut state = tuning_state();
        state.handle_action(Action::TuningStartEdit);

        assert_eq!(state.handle_action(Action::TuningEditSubmit), None);
        assert!(matches!(state.overlay, Overlay::None));
        assert_eq!(state.tuning.changed_count(), 0);
    }

    #[test]
    fn cancelling_closes_the_editor_without_a_command() {
        let mut state = tuning_state();
        state.handle_action(Action::TuningStartEdit);
        type_text(&mut state, "5");

        assert_eq!(state.handle_action(Action::TuningEditCancel), None);
        assert!(matches!(state.overlay, Overlay::None));
    }

    #[test]
    fn the_editor_buffer_is_capped() {
        let mut state = tuning_state();
        state.handle_action(Action::TuningStartEdit);
        for _ in 0..50 {
            state.handle_action(Action::TuningEditChar('1'));
        }

        assert!(
            matches!(&state.overlay, Overlay::TuningEdit(text) if text.len() == MAX_EDIT_LENGTH)
        );
    }

    #[test]
    fn undo_restores_the_first_value_of_each_changed_setting() {
        let mut state = tuning_state();
        for value in ["10", "20"] {
            state.handle_action(Action::TuningStartEdit);
            type_text(&mut state, value);
            state.handle_action(Action::TuningEditSubmit);
            reload_with_swappiness(&mut state, value);
        }

        assert_eq!(
            state.handle_action(Action::TuningUndo),
            Some(PlatformCommand::ApplyTunables {
                changes: vec![swappiness(60)]
            })
        );
    }

    #[test]
    fn a_setting_back_at_its_starting_value_leaves_the_undo_list() {
        let mut state = tuning_state();
        state.handle_action(Action::TuningStartEdit);
        type_text(&mut state, "10");
        state.handle_action(Action::TuningEditSubmit);

        reload_with_swappiness(&mut state, "60");

        assert_eq!(state.tuning.changed_count(), 0);
        assert_eq!(state.handle_action(Action::TuningUndo), None);
        assert_eq!(
            error_text(&state),
            Some("Nothing to undo: no setting was changed in this session")
        );
    }

    #[test]
    fn a_second_edit_back_to_the_old_value_is_not_dropped_while_the_first_is_pending() {
        let mut state = tuning_state();
        state.handle_action(Action::TuningStartEdit);
        type_text(&mut state, "10");
        state.handle_action(Action::TuningEditSubmit);

        state.handle_action(Action::TuningStartEdit);
        type_text(&mut state, "60");
        let command = state.handle_action(Action::TuningEditSubmit);

        assert_eq!(
            command,
            Some(PlatformCommand::ApplyTunables {
                changes: vec![swappiness(60)]
            })
        );
    }

    #[test]
    fn undo_goes_back_to_the_first_reading_even_when_a_stale_reload_arrives() {
        let mut state = tuning_state();
        state.handle_action(Action::TuningStartEdit);
        type_text(&mut state, "10");
        state.handle_action(Action::TuningEditSubmit);

        reload_with_swappiness(&mut state, "60");
        reload_with_swappiness(&mut state, "10");

        assert_eq!(
            state.handle_action(Action::TuningUndo),
            Some(PlatformCommand::ApplyTunables {
                changes: vec![swappiness(60)]
            })
        );
    }

    #[test]
    fn read_only_settings_are_never_part_of_the_undo_list() {
        let mut state = tuning_state();
        state.handle_action(Action::TuningLoaded(make_tuning_snapshot_with(
            TunableId::ZswapMaxPoolPercent,
            "30",
        )));

        assert_eq!(state.tuning.changed_count(), 0);
        assert_eq!(state.handle_action(Action::TuningUndo), None);
    }

    #[test]
    fn persist_saves_the_selected_settings_current_value() {
        let mut state = tuning_state();

        assert_eq!(
            state.handle_action(Action::TuningPersist),
            Some(PlatformCommand::PersistTunable(swappiness(60)))
        );
    }

    #[test]
    fn persist_sends_zswap_to_the_kernel_command_line() {
        let mut state = tuning_state();
        select(&mut state, TunableId::ZswapCompressor);

        assert_eq!(state.handle_action(Action::TuningPersist), None);
        assert_eq!(
            error_text(&state),
            Some(
                "zswap.compressor persists on the kernel command line: add zswap.compressor=<value> to it"
            )
        );
    }

    #[test]
    fn persist_needs_a_value_the_kernel_reports() {
        let mut state = tuning_state();
        select(&mut state, TunableId::MinFreeKbytes);

        assert_eq!(state.handle_action(Action::TuningPersist), None);
        assert_eq!(
            error_text(&state),
            Some("vm.min_free_kbytes is not available on this kernel")
        );
    }
}
