use crate::actions::{SortColumn, SortDirection};
use crate::app::process_groups::swap_rate;
use crate::app::{AppState, GroupBy, Overlay, Tab, TableRow};
use crate::commands::PlatformCommand;

impl AppState {
    pub(crate) fn on_processes_updated(&mut self) {
        self.swap_rates = self
            .process_history
            .iter()
            .filter_map(|(pid, history)| Some((*pid, swap_rate(&history.swap_history)?)))
            .collect();
        self.sort_processes();
        let len = self.filtered_len();
        self.selected_row = if len > 0 {
            self.selected_row.min(len - 1)
        } else {
            0
        };
    }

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
        if column == self.sort_column {
            self.sort_direction = if self.sort_direction == SortDirection::Asc {
                SortDirection::Desc
            } else {
                SortDirection::Asc
            };
        } else {
            self.sort_column = column;
            self.sort_direction = SortDirection::Desc;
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
        match self.visible_row(self.selected_row) {
            Some(TableRow::Process(process)) => {
                let pid = process.pid;
                self.open_overlay(Overlay::ProcessDetail {
                    pid,
                    confirm_kill: false,
                });
            }
            Some(TableRow::Group(group)) => {
                let expanded = !group.expanded;
                self.set_selected_group_expanded(expanded);
            }
            None => {}
        }
    }

    pub(crate) fn set_selected_group_expanded(&mut self, expanded: bool) {
        let Some(TableRow::Group(group)) = self.visible_row(self.selected_row) else {
            return;
        };
        let key = group.key.clone();
        if expanded {
            self.expanded_groups.insert(key);
        } else {
            self.expanded_groups.remove(&key);
        }
        self.refresh_visible_rows();
    }

    /// Cycles none, app, user, cgroup. The cgroup of each process is only collected while
    /// that grouping shows, so entering it asks for a collection right away instead of
    /// waiting for the next tick to fill the groups in.
    pub(crate) fn handle_cycle_process_grouping(&mut self) -> Option<PlatformCommand> {
        self.group_by = self.group_by.next();
        self.expanded_groups.clear();
        self.selected_row = 0;
        self.refresh_visible_rows();
        let needs_cgroups = self.group_by == GroupBy::Cgroup && self.active_tab == Tab::Processes;
        (needs_cgroups && !self.collect_in_progress).then(|| self.start_collect())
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

    pub(crate) fn handle_kill_process_result(&mut self, pid: u32, result: Result<(), String>) {
        let killed = result.is_ok();
        if let Err(message) = result {
            self.set_error(message);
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
        if killed {
            self.overlay = Overlay::None;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::actions::Action;
    use crate::app::Verdict;
    use crate::app::test_helpers::*;
    use crate::app::verdict::{PressureLevel, VerdictKind};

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
            .visible_rows()
            .filter_map(|row| match row {
                TableRow::Process(process) => Some(process.pid),
                TableRow::Group(_) => None,
            })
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
    fn sort_column_defaults_to_swap() {
        let state = AppState::new(make_caps(), false);
        assert_eq!(state.sort_column, SortColumn::Swap);
    }

    #[test]
    fn sort_direction_defaults_to_desc() {
        let state = AppState::new(make_caps(), false);
        assert_eq!(state.sort_direction, SortDirection::Desc);
    }

    #[test]
    fn sort_by_same_column_toggles_direction() {
        let mut state = AppState::new(make_caps(), false);
        // starts Swap/Desc
        state.handle_action(Action::SortBy(SortColumn::Swap));
        assert_eq!(state.sort_column, SortColumn::Swap);
        assert_eq!(state.sort_direction, SortDirection::Asc);
    }

    #[test]
    fn sort_by_different_column_resets_to_desc() {
        let mut state = AppState::new(make_caps(), false);
        state.handle_action(Action::SortBy(SortColumn::Cpu));
        assert_eq!(state.sort_column, SortColumn::Cpu);
        assert_eq!(state.sort_direction, SortDirection::Desc);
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
            result: Ok(()),
        });
        assert_eq!(detail(&state), Some((7, true)));
    }

    #[test]
    fn kill_process_result_success_closes_modal() {
        let mut state = state_with_detail(42, true);
        state.handle_action(Action::KillProcessResult {
            pid: 42,
            result: Ok(()),
        });
        assert!(matches!(state.overlay, Overlay::None));
        assert!(state.error_message.is_none());
    }

    #[test]
    fn kill_process_result_failure_keeps_modal_and_sets_error() {
        let mut state = state_with_detail(42, true);
        state.handle_action(Action::KillProcessResult {
            pid: 42,
            result: Err("Permission denied".into()),
        });
        assert_eq!(detail(&state), Some((42, false)));
        assert!(state.error_message.is_some());
    }

    #[test]
    fn kill_process_result_after_the_detail_closed_only_reports_the_error() {
        let mut state = AppState::new(make_caps(), false);
        state.handle_action(Action::KillProcessResult {
            pid: 42,
            result: Err("Permission denied".into()),
        });
        assert!(matches!(state.overlay, Overlay::None));
        assert!(
            matches!(&state.error_message, Some((message, _)) if message == "Permission denied")
        );
    }

    fn grouped_state(group_by: GroupBy) -> AppState {
        let mut state = state_with_processes(vec![
            make_process(1, "chrome", 300),
            make_process(2, "chrome", 100),
            make_process(3, "insync", 500),
            make_process(4, "bash", 0),
        ]);
        while state.group_by() != group_by {
            state.handle_action(Action::CycleProcessGrouping);
        }
        state
    }

    fn row_labels(state: &AppState) -> Vec<String> {
        state
            .visible_rows()
            .map(|row| match row {
                TableRow::Group(group) => format!("group:{}", group.label),
                TableRow::Process(process) => format!("pid:{}", process.pid),
            })
            .collect()
    }

    #[test]
    fn grouping_cycles_none_app_user_cgroup_and_back() {
        let mut state = AppState::new(make_caps(), false);
        let seen: Vec<_> = (0..5)
            .map(|_| {
                state.handle_action(Action::CycleProcessGrouping);
                state.group_by()
            })
            .collect();
        assert_eq!(
            seen,
            vec![
                GroupBy::App,
                GroupBy::User,
                GroupBy::Cgroup,
                GroupBy::None,
                GroupBy::App
            ]
        );
    }

    #[test]
    fn grouped_rows_start_collapsed_and_sorted_by_the_aggregate() {
        let state = grouped_state(GroupBy::App);

        assert_eq!(
            row_labels(&state),
            vec!["group:insync", "group:chrome", "group:bash"]
        );
        assert_eq!(state.summary().group_count, 3);
        assert_eq!(state.summary().process_count, 4);
    }

    #[test]
    fn enter_on_a_group_expands_and_collapses_it() {
        let mut state = grouped_state(GroupBy::App);
        state.selected_row = 1;

        state.handle_action(Action::OpenSelectedProcessDetail);
        assert_eq!(
            row_labels(&state),
            vec![
                "group:insync",
                "group:chrome",
                "pid:1",
                "pid:2",
                "group:bash"
            ]
        );
        assert!(matches!(state.overlay, Overlay::None));

        state.handle_action(Action::OpenSelectedProcessDetail);
        assert_eq!(state.filtered_len(), 3);
    }

    #[test]
    fn enter_on_a_process_inside_an_expanded_group_opens_its_detail() {
        let mut state = grouped_state(GroupBy::App);
        state.selected_row = 1;
        state.handle_action(Action::ExpandSelectedGroup);
        state.selected_row = 3;

        state.handle_action(Action::OpenSelectedProcessDetail);

        assert_eq!(detail(&state), Some((2, false)));
    }

    #[test]
    fn right_expands_and_left_collapses_the_selected_group() {
        let mut state = grouped_state(GroupBy::App);

        state.handle_action(Action::ExpandSelectedGroup);
        assert_eq!(state.filtered_len(), 4);
        state.handle_action(Action::ExpandSelectedGroup);
        assert_eq!(state.filtered_len(), 4);
        state.handle_action(Action::CollapseSelectedGroup);
        assert_eq!(state.filtered_len(), 3);
    }

    #[test]
    fn expansion_and_collapse_keys_do_nothing_on_a_process_row() {
        let mut state = state_with_processes(firefox_bash_fish());

        state.handle_action(Action::ExpandSelectedGroup);
        state.handle_action(Action::CollapseSelectedGroup);

        assert_eq!(state.filtered_len(), 3);
    }

    #[test]
    fn an_expanded_group_stays_expanded_across_snapshots() {
        let mut state = grouped_state(GroupBy::App);
        state.selected_row = 1;
        state.handle_action(Action::ExpandSelectedGroup);

        let mut snapshot = make_snapshot();
        snapshot.processes = vec![
            make_process(1, "chrome", 10),
            make_process(2, "chrome", 20),
            make_process(3, "insync", 500),
        ];
        state.handle_action(Action::UpdateSnapshot(snapshot));

        assert_eq!(
            row_labels(&state),
            vec!["group:insync", "group:chrome", "pid:2", "pid:1"]
        );
    }

    #[test]
    fn changing_the_grouping_forgets_expansions_and_returns_to_the_top() {
        let mut state = grouped_state(GroupBy::App);
        state.selected_row = 1;
        state.handle_action(Action::ExpandSelectedGroup);

        state.handle_action(Action::CycleProcessGrouping);

        assert_eq!(state.group_by(), GroupBy::User);
        assert_eq!(state.selected_row, 0);
        assert_eq!(row_labels(&state), vec!["group:user"]);
    }

    #[test]
    fn a_group_shows_when_any_member_matches_the_filter() {
        let mut state = grouped_state(GroupBy::App);
        state.handle_action(Action::ExpandSelectedGroup);
        type_filter(&mut state, "chr");

        assert_eq!(row_labels(&state), vec!["group:chrome"]);
        assert_eq!(state.summary().process_count, 2);
        state.handle_action(Action::FilterBackspace);
        state.handle_action(Action::FilterBackspace);
        state.handle_action(Action::FilterBackspace);
        type_filter(&mut state, "xyz");
        assert!(row_labels(&state).is_empty());
    }

    #[test]
    fn entering_the_cgroup_grouping_asks_for_the_cgroups_right_away() {
        let mut state = AppState::new(make_caps(), false);
        state.active_tab = Tab::Processes;
        state.handle_action(Action::CycleProcessGrouping);
        state.handle_action(Action::CycleProcessGrouping);

        let command = state.handle_action(Action::CycleProcessGrouping);

        assert_eq!(
            command,
            Some(PlatformCommand::Collect {
                include_processes: true,
                include_cgroups: true
            })
        );
        assert!(state.collect_in_progress);
    }

    #[test]
    fn entering_the_cgroup_grouping_waits_for_a_collection_already_running() {
        let mut state = AppState::new(make_caps(), false);
        state.active_tab = Tab::Processes;
        state.collect_in_progress = true;
        for _ in 0..2 {
            state.handle_action(Action::CycleProcessGrouping);
        }

        assert_eq!(state.handle_action(Action::CycleProcessGrouping), None);
    }

    #[rstest::rstest]
    #[case::none(GroupBy::None, false)]
    #[case::app(GroupBy::App, false)]
    #[case::user(GroupBy::User, false)]
    #[case::cgroup(GroupBy::Cgroup, true)]
    fn ticks_collect_cgroups_only_while_they_are_grouped_by(
        #[case] group_by: GroupBy,
        #[case] expected: bool,
    ) {
        let mut state = AppState::new(make_caps(), false);
        state.active_tab = Tab::Processes;
        state.group_by = group_by;

        assert_eq!(
            state.handle_action(Action::Tick),
            Some(PlatformCommand::Collect {
                include_processes: true,
                include_cgroups: expected
            })
        );
    }

    fn snapshot_after(
        seconds: u64,
        processes: Vec<crate::platform::ProcessRow>,
        base: std::time::Instant,
    ) -> Action {
        let mut snapshot = make_snapshot();
        snapshot.timestamp = base + std::time::Duration::from_secs(seconds);
        snapshot.processes = processes;
        Action::UpdateSnapshot(snapshot)
    }

    #[test]
    fn a_process_seen_twice_has_a_swap_rate_and_one_seen_once_has_none() {
        let mut state = AppState::new(make_caps(), false);
        let base = std::time::Instant::now();
        state.handle_action(snapshot_after(0, vec![make_process(1, "a", 1000)], base));
        assert_eq!(state.process_swap_rate(1), None);

        state.handle_action(snapshot_after(
            1,
            vec![make_process(1, "a", 3000), make_process(2, "b", 5)],
            base,
        ));

        assert_eq!(state.process_swap_rate(1), Some(2000.0));
        assert_eq!(state.process_swap_rate(2), None);
    }

    #[test]
    fn sorting_by_swap_rate_puts_the_fastest_first_and_unknown_rates_last() {
        let mut state = AppState::new(make_caps(), false);
        let base = std::time::Instant::now();
        state.handle_action(snapshot_after(
            0,
            vec![
                make_process(1, "slow", 0),
                make_process(2, "fast", 0),
                make_process(3, "shrinking", 9000),
            ],
            base,
        ));
        state.handle_action(snapshot_after(
            1,
            vec![
                make_process(1, "slow", 10),
                make_process(2, "fast", 5000),
                make_process(3, "shrinking", 1000),
                make_process(4, "new", 99999),
            ],
            base,
        ));

        state.handle_action(Action::SortBy(SortColumn::SwapRate));
        assert_eq!(visible_pids(&state), vec![2, 1, 3, 4]);
        state.handle_action(Action::SortBy(SortColumn::SwapRate));
        assert_eq!(visible_pids(&state), vec![3, 1, 2, 4]);
    }

    #[test]
    fn top_swap_out_lists_only_growing_swaps_fastest_first() {
        let mut state = AppState::new(make_caps(), false);
        let base = std::time::Instant::now();
        state.handle_action(snapshot_after(
            0,
            vec![
                make_process(1, "a", 0),
                make_process(2, "b", 0),
                make_process(3, "c", 500),
            ],
            base,
        ));
        state.handle_action(snapshot_after(
            1,
            vec![
                make_process(1, "a", 100),
                make_process(2, "b", 900),
                make_process(3, "c", 100),
            ],
            base,
        ));

        let top: Vec<_> = state
            .top_swap_out(5)
            .into_iter()
            .map(|(process, rate)| (process.pid, rate))
            .collect();

        assert_eq!(top, vec![(2, 900.0), (1, 100.0)]);
        assert_eq!(state.top_swap_out(1).len(), 1);
        assert_eq!(state.summary().swapping_out, vec!["b", "a"]);
    }

    fn stressed_state_with_two_samples() -> (AppState, std::time::Instant) {
        let mut state = AppState::new(make_caps(), false);
        let base = std::time::Instant::now();
        state.handle_action(snapshot_after(
            0,
            vec![make_process(1, "slow", 0), make_process(2, "fast", 0)],
            base,
        ));
        state.handle_action(snapshot_after(
            1,
            vec![make_process(1, "slow", 1000), make_process(2, "fast", 9000)],
            base,
        ));
        state.verdict = Some(Verdict {
            level: PressureLevel::Watch,
            kind: VerdictKind::SwapActive,
        });
        (state, base)
    }

    #[test]
    fn the_biggest_swap_out_is_the_fastest_growing_process_while_memory_is_stressed() {
        let (state, _) = stressed_state_with_two_samples();

        let (process, rate) = state.biggest_swap_out().unwrap();

        assert_eq!((process.name.as_str(), rate), ("fast", 9000.0));
    }

    #[test]
    fn no_swap_out_is_named_while_memory_is_calm() {
        let (mut state, _) = stressed_state_with_two_samples();
        state.verdict = Some(Verdict {
            level: PressureLevel::Ok,
            kind: VerdictKind::NoSwapInUse,
        });

        assert!(state.biggest_swap_out().is_none());
    }

    #[test]
    fn no_swap_out_is_named_when_no_swap_is_growing() {
        let mut state = AppState::new(make_caps(), false);
        let base = std::time::Instant::now();
        state.handle_action(snapshot_after(0, vec![make_process(1, "a", 5000)], base));
        state.handle_action(snapshot_after(1, vec![make_process(1, "a", 5000)], base));
        state.verdict = Some(Verdict {
            level: PressureLevel::High,
            kind: VerdictKind::SwapActive,
        });

        assert!(state.biggest_swap_out().is_none());
    }

    #[test]
    fn a_stressed_collection_landing_after_the_verdict_went_ok_is_dropped() {
        let (mut state, base) = stressed_state_with_two_samples();
        state.handle_action(Action::Tick);

        state.handle_action(snapshot_after(
            2,
            vec![make_process(2, "fast", 18_000)],
            base,
        ));

        assert_eq!(state.verdict.unwrap().level, PressureLevel::Ok);
        assert!(state.processes().is_empty());
        assert_eq!(state.process_history[&2].swap_history.len(), 2);
    }

    #[test]
    fn a_collection_for_the_processes_tab_is_kept_whatever_the_verdict() {
        let (mut state, base) = stressed_state_with_two_samples();
        state.active_tab = Tab::Processes;
        state.handle_action(Action::Tick);

        state.handle_action(snapshot_after(
            2,
            vec![make_process(2, "fast", 18_000)],
            base,
        ));

        assert_eq!(state.processes().len(), 1);
        assert_eq!(state.process_history[&2].swap_history.len(), 3);
    }

    #[test]
    fn back_to_ok_the_collection_stops_and_old_samples_make_no_rate_when_memory_tightens_again() {
        let (mut state, base) = stressed_state_with_two_samples();
        assert_eq!(
            state.handle_action(Action::Tick),
            Some(PlatformCommand::Collect {
                include_processes: true,
                include_cgroups: false
            })
        );

        state.handle_action(Action::CollectFinished);
        state.handle_action(snapshot_after(2, vec![], base));
        assert_eq!(state.verdict.unwrap().level, PressureLevel::Ok);
        assert!(state.biggest_swap_out().is_none());
        assert_eq!(
            state.handle_action(Action::Tick),
            Some(PlatformCommand::Collect {
                include_processes: false,
                include_cgroups: false
            })
        );

        state.handle_action(snapshot_after(
            200,
            vec![make_process(2, "fast", 900_000)],
            base,
        ));
        state.verdict = Some(Verdict {
            level: PressureLevel::Watch,
            kind: VerdictKind::SwapActive,
        });
        assert!(state.biggest_swap_out().is_none());
    }

    #[test]
    fn a_rate_is_dropped_when_the_last_two_samples_are_far_apart() {
        let mut state = AppState::new(make_caps(), false);
        let base = std::time::Instant::now();
        state.handle_action(snapshot_after(0, vec![make_process(1, "a", 0)], base));
        state.handle_action(snapshot_after(120, vec![make_process(1, "a", 9000)], base));

        assert_eq!(state.process_swap_rate(1), None);
    }
}
