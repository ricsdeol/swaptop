use std::time::Instant;

use crate::actions::{SortColumn, SortDir};
use crate::app::{AppState, Overlay};

impl AppState {
    // ── Callback para snapshot.rs ─────────────────────────────────────────────

    pub(crate) fn on_processes_updated(&mut self) {
        self.sort_processes();
        let len = self.filtered_len();
        self.selected_row = if len > 0 {
            self.selected_row.min(len - 1)
        } else {
            0
        };
    }

    // ── Handlers ─────────────────────────────────────────────────────────────

    pub(crate) fn handle_navigate_up(&mut self) {
        self.selected_row = self.selected_row.saturating_sub(1);
    }

    pub(crate) fn handle_navigate_down(&mut self) {
        let len = self.filtered_len();
        if len > 0 {
            self.selected_row = (self.selected_row + 1).min(len - 1);
        }
    }

    pub(crate) fn handle_sort_by(&mut self, column: SortColumn) {
        if column == self.sort_col {
            self.sort_dir = if self.sort_dir == SortDir::Asc {
                SortDir::Desc
            } else {
                SortDir::Asc
            };
        } else {
            self.sort_col = column;
            self.sort_dir = SortDir::Desc;
        }
        self.sort_processes();
    }

    pub(crate) fn handle_enter_filter_mode(&mut self) {
        self.open_overlay(Overlay::Filter);
    }

    pub(crate) fn handle_filter_char(&mut self, character: char) {
        self.filter_text.push(character);
        self.refresh_visible_rows();
        self.selected_row = 0;
    }

    pub(crate) fn handle_filter_backspace(&mut self) {
        self.filter_text.pop();
        self.refresh_visible_rows();
        self.selected_row = 0;
    }

    pub(crate) fn handle_exit_filter_mode(&mut self) {
        self.close_overlay_if(|overlay| matches!(overlay, Overlay::Filter));
    }

    pub(crate) fn handle_open_selected_process_detail(&mut self) {
        let Some(pid) = self
            .visible_process(self.selected_row)
            .map(|process| process.pid)
        else {
            return;
        };
        self.open_overlay(Overlay::ProcessDetail {
            pid,
            confirm_kill: false,
        });
    }

    pub(crate) fn handle_close_process_detail(&mut self) {
        self.close_overlay_if(|overlay| matches!(overlay, Overlay::ProcessDetail { .. }));
    }

    pub(crate) fn handle_confirm_kill_process(&mut self) {
        self.set_confirm_kill(true);
    }

    pub(crate) fn handle_cancel_kill_process(&mut self) {
        self.set_confirm_kill(false);
    }

    fn set_confirm_kill(&mut self, confirming: bool) {
        if let Overlay::ProcessDetail { confirm_kill, .. } = &mut self.overlay {
            *confirm_kill = confirming;
        }
    }

    pub(crate) fn handle_kill_process_result(
        &mut self,
        pid: u32,
        success: bool,
        msg: Option<String>,
    ) {
        if !success {
            let text = msg.unwrap_or_else(|| format!("Failed to kill PID {pid}"));
            self.error_msg = Some((text, Instant::now()));
        }
        let Overlay::ProcessDetail {
            pid: open_pid,
            confirm_kill,
        } = &mut self.overlay
        else {
            return;
        };
        if *open_pid != pid {
            return;
        }
        *confirm_kill = false;
        if success {
            self.overlay = Overlay::None;
        }
    }
}

// ── Tests ─────────────────────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;
    use crate::actions::Action;
    use crate::app::test_helpers::*;

    fn detail(state: &AppState) -> Option<(u32, bool)> {
        match state.overlay {
            Overlay::ProcessDetail { pid, confirm_kill } => Some((pid, confirm_kill)),
            _ => None,
        }
    }

    fn type_filter(state: &mut AppState, text: &str) {
        for character in text.chars() {
            state.handle_action(Action::FilterChar(character));
        }
    }

    fn visible_pids(state: &AppState) -> Vec<u32> {
        state
            .visible_processes()
            .map(|process| process.pid)
            .collect()
    }

    fn state_with_processes(processes: Vec<crate::platform::ProcessRow>) -> AppState {
        let mut state = AppState::new(make_caps(), false);
        let mut snapshot = make_snapshot();
        snapshot.processes = processes;
        state.handle_action(Action::UpdateSnapshot(snapshot));
        state
    }

    fn firefox_bash_fish() -> Vec<crate::platform::ProcessRow> {
        vec![
            make_process(1, "firefox", 300),
            make_process(2, "bash", 200),
            make_process(3, "fish", 100),
        ]
    }

    #[test]
    fn visible_processes_follow_each_filter_edit() {
        let mut state = state_with_processes(firefox_bash_fish());

        type_filter(&mut state, "f");
        assert_eq!(visible_pids(&state), vec![1, 3]);
        type_filter(&mut state, "ir");
        assert_eq!(visible_pids(&state), vec![1]);
        state.handle_action(Action::FilterBackspace);
        state.handle_action(Action::FilterBackspace);
        assert_eq!(visible_pids(&state), vec![1, 3]);
        state.handle_action(Action::FilterBackspace);
        assert_eq!(visible_pids(&state), vec![1, 2, 3]);
    }

    #[test]
    fn visible_processes_follow_a_new_snapshot() {
        let mut state = state_with_processes(firefox_bash_fish());
        type_filter(&mut state, "fi");

        let mut snapshot = make_snapshot();
        snapshot.processes = vec![
            make_process(7, "vim", 900),
            make_process(8, "finder", 50),
            make_process(9, "fio", 70),
        ];
        state.handle_action(Action::UpdateSnapshot(snapshot));

        assert_eq!(visible_pids(&state), vec![9, 8]);
        assert_eq!(state.filtered_len(), 2);
    }

    #[test]
    fn visible_processes_follow_a_sort_change() {
        let mut state = state_with_processes(firefox_bash_fish());
        type_filter(&mut state, "f");

        state.handle_action(Action::SortBy(SortColumn::Pid));
        assert_eq!(visible_pids(&state), vec![3, 1]);
        state.handle_action(Action::SortBy(SortColumn::Pid));
        assert_eq!(visible_pids(&state), vec![1, 3]);
    }

    #[test]
    fn visible_processes_match_the_filter_ignoring_case() {
        let mut state = state_with_processes(vec![
            make_process(1, "FireFox", 300),
            make_process(2, "bash", 200),
        ]);
        type_filter(&mut state, "fIRE");
        assert_eq!(visible_pids(&state), vec![1]);
    }

    fn state_with_detail(pid: u32, confirm_kill: bool) -> AppState {
        let mut state = AppState::new(make_caps(), false);
        state.overlay = Overlay::ProcessDetail { pid, confirm_kill };
        state
    }

    #[test]
    fn sort_col_defaults_to_swap() {
        let state = AppState::new(make_caps(), false);
        assert_eq!(state.sort_col, SortColumn::Swap);
    }

    #[test]
    fn sort_dir_defaults_to_desc() {
        let state = AppState::new(make_caps(), false);
        assert_eq!(state.sort_dir, SortDir::Desc);
    }

    #[test]
    fn sort_by_same_column_toggles_direction() {
        let mut state = AppState::new(make_caps(), false);
        // starts Swap/Desc
        state.handle_action(Action::SortBy(SortColumn::Swap));
        assert_eq!(state.sort_col, SortColumn::Swap);
        assert_eq!(state.sort_dir, SortDir::Asc);
    }

    #[test]
    fn sort_by_different_column_resets_to_desc() {
        let mut state = AppState::new(make_caps(), false);
        state.handle_action(Action::SortBy(SortColumn::Cpu));
        assert_eq!(state.sort_col, SortColumn::Cpu);
        assert_eq!(state.sort_dir, SortDir::Desc);
    }

    #[test]
    fn navigate_down_increments_selected_row() {
        let mut state = AppState::new(make_caps(), false);
        let mut snapshot = make_snapshot();
        snapshot.processes = vec![make_process(1, "a", 0), make_process(2, "b", 0)];
        state.handle_action(Action::UpdateSnapshot(snapshot));
        state.handle_action(Action::NavigateDown);
        assert_eq!(state.selected_row, 1);
    }

    #[test]
    fn navigate_down_clamps_at_last_row() {
        let mut state = AppState::new(make_caps(), false);
        let mut snapshot = make_snapshot();
        snapshot.processes = vec![make_process(1, "a", 0), make_process(2, "b", 0)];
        state.handle_action(Action::UpdateSnapshot(snapshot));
        state.handle_action(Action::NavigateDown);
        state.handle_action(Action::NavigateDown); // beyond end
        assert_eq!(state.selected_row, 1);
    }

    #[test]
    fn navigate_up_decrements_selected_row() {
        let mut state = AppState::new(make_caps(), false);
        let mut snapshot = make_snapshot();
        snapshot.processes = vec![make_process(1, "a", 0), make_process(2, "b", 0)];
        state.handle_action(Action::UpdateSnapshot(snapshot));
        state.handle_action(Action::NavigateDown);
        state.handle_action(Action::NavigateUp);
        assert_eq!(state.selected_row, 0);
    }

    #[test]
    fn navigate_up_clamps_at_zero() {
        let mut state = AppState::new(make_caps(), false);
        state.handle_action(Action::NavigateUp);
        assert_eq!(state.selected_row, 0);
    }

    #[test]
    fn enter_filter_mode_sets_flag() {
        let mut state = AppState::new(make_caps(), false);
        state.handle_action(Action::EnterFilterMode);
        assert!(matches!(state.overlay, Overlay::Filter));
    }

    #[test]
    fn filter_char_appends_and_resets_selection() {
        let mut state = AppState::new(make_caps(), false);
        let mut snapshot = make_snapshot();
        snapshot.processes = vec![make_process(1, "a", 0), make_process(2, "b", 0)];
        state.handle_action(Action::UpdateSnapshot(snapshot));
        state.selected_row = 1;
        state.handle_action(Action::FilterChar('f'));
        assert_eq!(state.filter_text(), "f");
        assert_eq!(state.selected_row, 0);
    }

    #[test]
    fn filter_backspace_removes_last_char() {
        let mut state = AppState::new(make_caps(), false);
        type_filter(&mut state, "fi");
        state.handle_action(Action::FilterBackspace);
        assert_eq!(state.filter_text(), "f");
    }

    #[test]
    fn exit_filter_mode_clears_flag_keeps_text() {
        let mut state = AppState::new(make_caps(), false);
        state.overlay = Overlay::Filter;
        type_filter(&mut state, "fox");
        state.handle_action(Action::ExitFilterMode);
        assert!(matches!(state.overlay, Overlay::None));
        assert_eq!(state.filter_text(), "fox");
    }

    #[test]
    fn filtered_len_with_empty_filter_returns_all() {
        let mut state = AppState::new(make_caps(), false);
        let mut snapshot = make_snapshot();
        snapshot.processes = vec![make_process(1, "firefox", 0), make_process(2, "bash", 0)];
        state.handle_action(Action::UpdateSnapshot(snapshot));
        assert_eq!(state.filtered_len(), 2);
    }

    #[test]
    fn filtered_len_with_filter_returns_matches() {
        let mut state = AppState::new(make_caps(), false);
        let mut snapshot = make_snapshot();
        snapshot.processes = vec![make_process(1, "firefox", 0), make_process(2, "bash", 0)];
        state.handle_action(Action::UpdateSnapshot(snapshot));
        type_filter(&mut state, "fire");
        assert_eq!(state.filtered_len(), 1);
    }

    #[test]
    fn filtered_len_matches_by_exe_path() {
        let mut state = AppState::new(make_caps(), false);
        let mut snapshot = make_snapshot();
        let mut firefox = make_process(1, "firefox", 0);
        firefox.exe_path = Some("/opt/firefox/firefox".into());
        let mut bash = make_process(2, "bash", 0);
        bash.exe_path = Some("/bin/bash".into());
        snapshot.processes = vec![firefox, bash];
        state.handle_action(Action::UpdateSnapshot(snapshot));
        type_filter(&mut state, "/opt/firefox");
        assert_eq!(state.filtered_len(), 1);
    }

    #[test]
    fn open_selected_process_detail_uses_selected_row() {
        let mut state = AppState::new(make_caps(), false);
        let mut snapshot = make_snapshot();
        snapshot.processes = vec![make_process(10, "a", 0), make_process(42, "b", 100)];
        state.handle_action(Action::UpdateSnapshot(snapshot));
        state.selected_row = 1;
        state.handle_action(Action::OpenSelectedProcessDetail);
        assert_eq!(detail(&state), Some((10, false)));
    }

    #[test]
    fn open_selected_process_detail_respects_filter() {
        let mut state = AppState::new(make_caps(), false);
        let mut snapshot = make_snapshot();
        snapshot.processes = vec![make_process(10, "bash", 0), make_process(42, "firefox", 0)];
        state.handle_action(Action::UpdateSnapshot(snapshot));
        type_filter(&mut state, "fire");
        state.handle_action(Action::OpenSelectedProcessDetail);
        assert_eq!(detail(&state), Some((42, false)));
    }

    #[test]
    fn open_selected_process_detail_with_no_processes_does_nothing() {
        let mut state = AppState::new(make_caps(), false);
        state.handle_action(Action::OpenSelectedProcessDetail);
        assert_eq!(detail(&state), None);
    }

    #[rstest::rstest]
    #[case::confirming(true)]
    #[case::not_confirming(false)]
    fn close_process_detail_returns_to_no_overlay(#[case] confirm_kill: bool) {
        let mut state = state_with_detail(42, confirm_kill);
        state.handle_action(Action::CloseProcessDetail);
        assert!(matches!(state.overlay, Overlay::None));
    }

    #[test]
    fn confirm_kill_process_sets_flag() {
        let mut state = state_with_detail(42, false);
        state.handle_action(Action::ConfirmKillProcess);
        assert_eq!(detail(&state), Some((42, true)));
    }

    #[test]
    fn confirm_kill_without_detail_opens_nothing() {
        let mut state = AppState::new(make_caps(), false);
        state.handle_action(Action::ConfirmKillProcess);
        assert!(matches!(state.overlay, Overlay::None));
    }

    #[test]
    fn cancel_kill_process_keeps_modal_open() {
        let mut state = state_with_detail(42, true);
        state.handle_action(Action::CancelKillProcess);
        assert_eq!(detail(&state), Some((42, false)));
    }

    #[test]
    fn kill_process_result_for_other_pid_keeps_current_modal() {
        let mut state = state_with_detail(7, true);
        state.handle_action(Action::KillProcessResult {
            pid: 42,
            success: true,
            msg: None,
        });
        assert_eq!(detail(&state), Some((7, true)));
    }

    #[test]
    fn kill_process_result_success_closes_modal() {
        let mut state = state_with_detail(42, true);
        state.handle_action(Action::KillProcessResult {
            pid: 42,
            success: true,
            msg: None,
        });
        assert!(matches!(state.overlay, Overlay::None));
        assert!(state.error_msg.is_none());
    }

    #[test]
    fn kill_process_result_failure_keeps_modal_and_sets_error() {
        let mut state = state_with_detail(42, true);
        state.handle_action(Action::KillProcessResult {
            pid: 42,
            success: false,
            msg: Some("Permission denied".into()),
        });
        assert_eq!(detail(&state), Some((42, false)));
        assert!(state.error_msg.is_some());
    }

    #[test]
    fn kill_process_result_after_the_detail_closed_only_reports_the_error() {
        let mut state = AppState::new(make_caps(), false);
        state.handle_action(Action::KillProcessResult {
            pid: 42,
            success: false,
            msg: Some("Permission denied".into()),
        });
        assert!(matches!(state.overlay, Overlay::None));
        assert!(matches!(&state.error_msg, Some((message, _)) if message == "Permission denied"));
    }
}
