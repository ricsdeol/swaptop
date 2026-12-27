use std::path::PathBuf;

use crate::app::{AppState, Overlay, Tab, TableRow, explain};
use crate::help;
use crate::platform::TunableId;

/// The Overview panels `i` can explain, in the order `j`/`k` walk them.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum OverviewPanel {
    Ram,
    Swap,
    #[default]
    Verdict,
    Pressure,
    Activity,
}

impl OverviewPanel {
    pub const ALL: [Self; 5] = [
        Self::Ram,
        Self::Swap,
        Self::Verdict,
        Self::Pressure,
        Self::Activity,
    ];

    /// The panels that live in the boxes, which a short terminal collapses or hides.
    fn is_metrics(self) -> bool {
        matches!(self, Self::Pressure | Self::Activity)
    }

    /// The panel `delta` steps away among those on screen, stopping at both ends.
    fn moved(self, delta: i8, metrics_visible: bool) -> Self {
        let shown: Vec<Self> = Self::ALL
            .into_iter()
            .filter(|panel| metrics_visible || !panel.is_metrics())
            .collect();
        let position = shown.iter().position(|panel| *panel == self).unwrap_or(0);
        let moved = if delta < 0 {
            position.saturating_sub(1)
        } else {
            (position + 1).min(shown.len() - 1)
        };
        shown[moved]
    }

    /// Where the focus goes when the panel it is on disappears.
    fn visible_or_verdict(self, metrics_visible: bool) -> Self {
        if self.is_metrics() && !metrics_visible {
            Self::Verdict
        } else {
            self
        }
    }
}

/// What an explanation is about. An identity, not a copy of the values: the popover reads
/// the live state, so a process that ends or a device that goes away is still found out.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ExplainTarget {
    Process { pid: u32 },
    Device { path: PathBuf },
    Panel(OverviewPanel),
    Tunable(TunableId),
    SwapSetup,
}

const NOTHING_TO_EXPLAIN: &str = "Nothing is selected to explain";
const GROUP_ROW_HINT: &str =
    "A group has no single value to explain: unfold it with \u{2192} and pick a process";

impl AppState {
    pub(crate) fn handle_open_help(&mut self) {
        self.open_overlay(Overlay::Help { scroll: 0 });
    }

    pub(crate) fn handle_close_help(&mut self) {
        self.close_overlay_if(|overlay| matches!(overlay, Overlay::Help { .. }));
    }

    /// The last row can scroll up to the top, never further, so `k` answers right away after
    /// pressing `j` past the end.
    pub(crate) fn handle_help_scroll(&mut self, delta: i16) {
        let last_row = help::line_count(self.active_tab).saturating_sub(1);
        if let Overlay::Help { scroll } = &mut self.overlay {
            *scroll = scroll
                .saturating_add_signed(isize::from(delta))
                .min(last_row);
        }
    }

    pub(crate) fn handle_explain_selected(&mut self) {
        let target = match self.active_tab {
            Tab::Overview => Some(ExplainTarget::Panel(self.overview_panel)),
            Tab::Processes => match self.visible_row(self.selected_row) {
                Some(TableRow::Process(process)) => {
                    Some(ExplainTarget::Process { pid: process.pid })
                }
                Some(TableRow::Group(_)) => {
                    self.set_error(GROUP_ROW_HINT.to_string());
                    return;
                }
                None => None,
            },
            Tab::Tuning if self.tuning.setup_focused() => Some(ExplainTarget::SwapSetup),
            Tab::Tuning => Some(ExplainTarget::Tunable(self.tuning.selected_id())),
            Tab::Devices => {
                self.devices
                    .get(self.selected_device)
                    .map(|device| ExplainTarget::Device {
                        path: device.path.clone(),
                    })
            }
        };
        match target {
            Some(target) => self.open_overlay(Overlay::Explain { target, scroll: 0 }),
            None => self.set_error(NOTHING_TO_EXPLAIN.to_string()),
        }
    }

    pub(crate) fn handle_close_explain(&mut self) {
        self.close_overlay_if(|overlay| matches!(overlay, Overlay::Explain { .. }));
    }

    /// Like the help, the last row can scroll up to the top and no further.
    pub(crate) fn handle_explain_scroll(&mut self, delta: i16) {
        let Overlay::Explain { target, scroll } = &self.overlay else {
            return;
        };
        let last_row = explain::row_count(self, target).saturating_sub(1);
        let moved = scroll
            .saturating_add_signed(isize::from(delta))
            .min(last_row);
        if let Overlay::Explain { scroll, .. } = &mut self.overlay {
            *scroll = moved;
        }
    }

    pub(crate) fn handle_move_overview_panel(&mut self, delta: i8) {
        self.overview_panel = self
            .overview_panel
            .moved(delta, self.overview_metrics_visible);
    }

    /// Told by the main loop before each frame, because only the layout knows whether the
    /// Pressure and Activity boxes fit. A focus left on a hidden one moves to the verdict.
    pub fn set_overview_metrics_visible(&mut self, visible: bool) {
        self.overview_metrics_visible = visible;
        let panel = self.overview_panel.visible_or_verdict(visible);
        if panel != self.overview_panel {
            self.overview_panel = panel;
            self.request_redraw();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::actions::Action;
    use crate::app::test_helpers::*;

    fn state_on(tab: Tab) -> AppState {
        let mut state = AppState::new(make_caps(), false);
        let mut snapshot = make_snapshot();
        snapshot.devices = vec![make_device("/dev/sda2"), make_device("/swapfile")];
        snapshot.processes = vec![
            make_process(42, "firefox", 1024),
            make_process(7, "bash", 0),
        ];
        state.handle_action(Action::UpdateSnapshot(snapshot));
        state.active_tab = tab;
        state
    }

    fn scroll_of(state: &AppState) -> Option<usize> {
        match state.overlay {
            Overlay::Help { scroll } => Some(scroll),
            _ => None,
        }
    }

    #[test]
    fn help_opens_at_the_top_on_every_tab_and_closes_again() {
        for tab in [Tab::Overview, Tab::Processes, Tab::Devices] {
            let mut state = state_on(tab);
            state.handle_action(Action::OpenHelp);
            assert_eq!(scroll_of(&state), Some(0), "{tab:?}");

            state.handle_action(Action::CloseHelp);
            assert!(matches!(state.overlay, Overlay::None), "{tab:?}");
        }
    }

    #[test]
    fn scrolling_stops_at_both_ends() {
        let mut state = state_on(Tab::Overview);
        state.handle_action(Action::OpenHelp);

        state.handle_action(Action::HelpScroll(-1));
        assert_eq!(scroll_of(&state), Some(0));

        state.handle_action(Action::HelpScroll(i16::MAX));
        let last_row = help::line_count(Tab::Overview) - 1;
        assert_eq!(scroll_of(&state), Some(last_row));

        state.handle_action(Action::HelpScroll(-1));
        assert_eq!(scroll_of(&state), Some(last_row - 1));
    }

    #[test]
    fn scrolling_does_nothing_without_the_help_open() {
        let mut state = state_on(Tab::Overview);
        state.handle_action(Action::HelpScroll(3));
        assert!(matches!(state.overlay, Overlay::None));
    }

    #[test]
    fn help_does_not_replace_an_open_overlay() {
        let mut state = state_on(Tab::Processes);
        state.handle_action(Action::EnterFilterMode);
        state.handle_action(Action::OpenHelp);
        assert!(matches!(state.overlay, Overlay::Filter));
    }

    #[test]
    fn closing_the_help_leaves_another_overlay_alone() {
        let mut state = state_on(Tab::Processes);
        state.handle_action(Action::EnterFilterMode);
        state.handle_action(Action::CloseHelp);
        assert!(matches!(state.overlay, Overlay::Filter));
    }

    #[test]
    fn panels_are_walked_top_down_and_stop_at_the_ends() {
        let mut state = state_on(Tab::Overview);
        assert_eq!(state.overview_panel, OverviewPanel::Verdict);

        state.handle_action(Action::OverviewPanelDown);
        assert_eq!(state.overview_panel, OverviewPanel::Pressure);
        state.handle_action(Action::OverviewPanelDown);
        state.handle_action(Action::OverviewPanelDown);
        assert_eq!(state.overview_panel, OverviewPanel::Activity);

        for _ in 0..OverviewPanel::ALL.len() {
            state.handle_action(Action::OverviewPanelUp);
        }
        assert_eq!(state.overview_panel, OverviewPanel::Ram);
    }

    fn target_of(state: &AppState) -> Option<&ExplainTarget> {
        match &state.overlay {
            Overlay::Explain { target, .. } => Some(target),
            _ => None,
        }
    }

    #[test]
    fn a_short_terminal_skips_the_panels_it_hides() {
        let mut state = state_on(Tab::Overview);
        state.set_overview_metrics_visible(false);

        state.handle_action(Action::OverviewPanelDown);
        assert_eq!(state.overview_panel, OverviewPanel::Verdict);

        state.handle_action(Action::OverviewPanelUp);
        state.handle_action(Action::OverviewPanelUp);
        state.handle_action(Action::OverviewPanelUp);
        assert_eq!(state.overview_panel, OverviewPanel::Ram);
    }

    #[test]
    fn hiding_the_panels_moves_a_focus_that_was_on_one() {
        let mut state = state_on(Tab::Overview);
        state.handle_action(Action::OverviewPanelDown);
        assert_eq!(state.overview_panel, OverviewPanel::Pressure);
        state.take_redraw();

        state.set_overview_metrics_visible(false);

        assert_eq!(state.overview_panel, OverviewPanel::Verdict);
        assert!(state.take_redraw());
    }

    #[test]
    fn explaining_on_the_overview_targets_the_focused_panel() {
        let mut state = state_on(Tab::Overview);
        state.handle_action(Action::OverviewPanelUp);

        state.handle_action(Action::ExplainSelected);

        assert_eq!(
            target_of(&state),
            Some(&ExplainTarget::Panel(OverviewPanel::Swap))
        );
    }

    #[test]
    fn explaining_a_process_targets_its_pid() {
        let mut state = state_on(Tab::Processes);
        state.handle_action(Action::NavigateDown);

        state.handle_action(Action::ExplainSelected);

        assert_eq!(target_of(&state), Some(&ExplainTarget::Process { pid: 7 }));
    }

    #[test]
    fn explaining_a_device_targets_its_path_not_its_row() {
        let mut state = state_on(Tab::Devices);
        state.handle_action(Action::DeviceDown);

        state.handle_action(Action::ExplainSelected);

        assert_eq!(
            target_of(&state),
            Some(&ExplainTarget::Device {
                path: "/swapfile".into()
            })
        );
    }

    #[test]
    fn explaining_on_the_tuning_tab_targets_the_selected_setting() {
        let mut state = state_on(Tab::Tuning);
        state.handle_action(Action::TuningDown);

        state.handle_action(Action::ExplainSelected);

        assert_eq!(
            target_of(&state),
            Some(&ExplainTarget::Tunable(TunableId::VfsCachePressure))
        );
    }

    #[test]
    fn the_explanation_scrolls_to_its_last_row_and_no_further() {
        let mut state = state_on(Tab::Overview);
        state.handle_action(Action::ExplainSelected);
        let target = target_of(&state).cloned().unwrap();
        let last_row = explain::row_count(&state, &target) - 1;

        state.handle_action(Action::ExplainScroll(-1));
        assert!(matches!(state.overlay, Overlay::Explain { scroll: 0, .. }));

        state.handle_action(Action::ExplainScroll(i16::MAX));
        assert!(matches!(state.overlay, Overlay::Explain { scroll, .. } if scroll == last_row));

        state.handle_action(Action::ExplainScroll(-1));
        assert!(matches!(state.overlay, Overlay::Explain { scroll, .. } if scroll == last_row - 1));
    }

    #[test]
    fn scrolling_an_explanation_does_nothing_without_one_open() {
        let mut state = state_on(Tab::Overview);
        state.handle_action(Action::ExplainScroll(3));
        assert!(matches!(state.overlay, Overlay::None));
    }

    #[test]
    fn explaining_a_group_row_says_to_unfold_it() {
        let mut state = state_on(Tab::Processes);
        state.handle_action(Action::CycleProcessGrouping);

        state.handle_action(Action::ExplainSelected);

        assert!(target_of(&state).is_none());
        assert!(
            state
                .error_message
                .as_ref()
                .is_some_and(|(message, _)| message.contains("unfold"))
        );
    }

    #[test]
    fn explaining_an_empty_table_reports_nothing_selected() {
        for tab in [Tab::Processes, Tab::Devices] {
            let mut state = AppState::new(make_caps(), false);
            state.active_tab = tab;

            state.handle_action(Action::ExplainSelected);

            assert!(target_of(&state).is_none(), "{tab:?}");
            assert!(state.error_message.is_some(), "{tab:?}");
        }
    }

    #[test]
    fn closing_an_explanation_returns_to_the_screen() {
        let mut state = state_on(Tab::Overview);
        state.handle_action(Action::ExplainSelected);
        assert!(target_of(&state).is_some());

        state.handle_action(Action::CloseExplain);

        assert!(matches!(state.overlay, Overlay::None));
    }
}
