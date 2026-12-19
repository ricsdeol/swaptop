use std::collections::HashSet;
use std::time::Instant;

use crate::app::{AppState, PROCESS_HISTORY_LEN};
use crate::platform::MemSnapshot;

impl AppState {
    pub(crate) fn apply_snapshot(&mut self, snapshot: MemSnapshot) {
        // 1. History
        self.push_history(&snapshot);
        self.push_process_history(&snapshot);

        // 2. Domain data
        self.devices = snapshot.devices.clone();
        self.processes = snapshot.processes.clone();

        // 3. Domain-specific reactions (delegated to other modules)
        self.on_processes_updated();
        self.on_devices_updated();

        // 4. Snapshot metadata
        self.current = Some(snapshot);
        self.last_collect_completed = Instant::now();

        // 5. Clear stale errors
        self.clear_stale_errors();
    }

    fn push_history(&mut self, snapshot: &MemSnapshot) {
        self.ram_history
            .push_back((snapshot.timestamp, snapshot.ram.used));
        self.swap_history
            .push_back((snapshot.timestamp, snapshot.swap.used));
        while self.ram_history.len() > self.max_history {
            self.ram_history.pop_front();
        }
        while self.swap_history.len() > self.max_history {
            self.swap_history.pop_front();
        }
    }

    fn push_process_history(&mut self, snapshot: &MemSnapshot) {
        // The bridge skips process collection while the Processes tab is hidden.
        if snapshot.processes.is_empty() {
            return;
        }
        let live_pids: HashSet<u32> = snapshot
            .processes
            .iter()
            .map(|process| process.pid)
            .collect();
        self.process_history
            .retain(|pid, _| live_pids.contains(pid));

        for process in &snapshot.processes {
            let history = self.process_history.entry(process.pid).or_default();
            history
                .rss_history
                .push_back((snapshot.timestamp, process.rss));
            history
                .swap_history
                .push_back((snapshot.timestamp, process.swap));
            if history.rss_history.len() > PROCESS_HISTORY_LEN {
                history.rss_history.pop_front();
            }
            if history.swap_history.len() > PROCESS_HISTORY_LEN {
                history.swap_history.pop_front();
            }
        }
    }

    fn clear_stale_errors(&mut self) {
        if self
            .error_msg
            .as_ref()
            .is_some_and(|(_, raised_at)| raised_at.elapsed().as_secs() >= 5)
        {
            self.error_msg = None;
        }
    }
}

// ── Tests ─────────────────────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;
    use crate::actions::Action;
    use crate::app::test_helpers::*;
    use crate::platform::{SwapDevice, SwapKind};

    #[test]
    fn update_snapshot_appends_to_history() {
        let mut state = AppState::new(make_caps(), false);
        assert!(state.ram_history.is_empty());
        state.handle_action(Action::UpdateSnapshot(make_snapshot()));
        assert_eq!(state.ram_history.len(), 1);
        assert_eq!(state.swap_history.len(), 1);
        assert!(state.current.is_some());
    }

    #[test]
    fn history_is_capped_at_max_history() {
        let mut state = AppState::new(make_caps(), false);
        state.max_history = 3;
        for _ in 0..6 {
            state.handle_action(Action::UpdateSnapshot(make_snapshot()));
        }
        assert_eq!(state.ram_history.len(), 3);
        assert_eq!(state.swap_history.len(), 3);
    }

    #[test]
    fn update_snapshot_does_not_clear_fresh_error() {
        let mut state = AppState::new(make_caps(), false);
        // A fresh error (< 5 s old) must NOT be cleared by UpdateSnapshot.
        state.handle_action(Action::SetError("previous error".to_string()));
        state.handle_action(Action::UpdateSnapshot(make_snapshot()));
        assert!(state.error_msg.is_some());
    }

    #[test]
    fn update_snapshot_clears_stale_error() {
        use std::time::Duration;
        let mut state = AppState::new(make_caps(), false);
        // Simulate an error older than 5 seconds.
        state.error_msg = Some((
            "stale error".into(),
            Instant::now() - Duration::from_secs(6),
        ));
        state.handle_action(Action::UpdateSnapshot(make_snapshot()));
        assert!(state.error_msg.is_none());
    }

    #[test]
    fn update_snapshot_stores_current_devices() {
        let mut state = AppState::new(make_caps(), false);
        let mut snapshot = make_snapshot();
        snapshot.devices = vec![SwapDevice {
            path: "/dev/sda2".into(),
            total: 4 * 1024 * 1024 * 1024,
            used: 1024 * 1024 * 1024,
            priority: -1,
            kind: SwapKind::Partition,
            active: true,
        }];
        state.handle_action(Action::UpdateSnapshot(snapshot));
        assert_eq!(state.devices.len(), 1);
    }

    #[test]
    fn history_values_match_snapshot_used_bytes() {
        let mut state = AppState::new(make_caps(), false);
        let snapshot = make_snapshot();
        let expected_ram = snapshot.ram.used;
        let expected_swap = snapshot.swap.used;
        state.handle_action(Action::UpdateSnapshot(snapshot));
        assert_eq!(
            state.ram_history.back().map(|(_, v)| *v),
            Some(expected_ram)
        );
        assert_eq!(
            state.swap_history.back().map(|(_, v)| *v),
            Some(expected_swap)
        );
    }

    #[test]
    fn update_snapshot_sorts_by_swap_desc_by_default() {
        let mut state = AppState::new(make_caps(), false);
        let mut snapshot = make_snapshot();
        snapshot.processes = vec![
            make_process(1, "a", 100),
            make_process(2, "b", 500),
            make_process(3, "c", 200),
        ];
        state.handle_action(Action::UpdateSnapshot(snapshot));
        assert_eq!(state.processes[0].swap, 500);
        assert_eq!(state.processes[1].swap, 200);
        assert_eq!(state.processes[2].swap, 100);
    }

    #[test]
    fn update_snapshot_clamps_selected_row_when_list_shrinks() {
        let mut state = AppState::new(make_caps(), false);
        let mut snapshot = make_snapshot();
        snapshot.processes = vec![
            make_process(1, "a", 0),
            make_process(2, "b", 0),
            make_process(3, "c", 0),
        ];
        state.handle_action(Action::UpdateSnapshot(snapshot));
        state.selected_row = 2;
        // Now snapshot with only 1 process
        let mut next_snapshot = make_snapshot();
        next_snapshot.processes = vec![make_process(1, "a", 0)];
        state.handle_action(Action::UpdateSnapshot(next_snapshot));
        assert_eq!(state.selected_row, 0);
    }

    #[test]
    fn update_snapshot_clamps_selected_dev_when_list_shrinks() {
        let mut state = AppState::new(make_caps(), false);
        state.devices = vec![make_device("/dev/sda2"), make_device("/swapfile")];
        state.selected_dev = 1;
        // Snapshot with only 1 device
        let mut snapshot = make_snapshot();
        snapshot.devices = vec![make_device("/dev/sda2")];
        state.handle_action(Action::UpdateSnapshot(snapshot));
        assert_eq!(state.selected_dev, 0);
    }

    #[test]
    fn snapshot_appends_process_history_for_each_row() {
        let mut state = AppState::new(make_caps(), false);
        let mut snapshot = make_snapshot();
        snapshot.processes = vec![make_process(1, "a", 100), make_process(2, "b", 200)];
        state.handle_action(Action::UpdateSnapshot(snapshot));
        assert!(state.process_history.contains_key(&1));
        assert!(state.process_history.contains_key(&2));
        assert_eq!(state.process_history[&1].rss_history.len(), 1);
        assert_eq!(state.process_history[&1].swap_history.len(), 1);
    }

    #[test]
    fn process_history_capped_at_history_len() {
        let mut state = AppState::new(make_caps(), false);
        for _ in 0..1000 {
            let mut snapshot = make_snapshot();
            snapshot.processes = vec![make_process(1, "a", 100)];
            state.handle_action(Action::UpdateSnapshot(snapshot));
        }
        assert_eq!(state.process_history[&1].rss_history.len(), 900);
        assert_eq!(state.process_history[&1].swap_history.len(), 900);
    }

    #[test]
    fn process_history_evicts_pids_missing_from_process_list() {
        let mut state = AppState::new(make_caps(), false);
        let mut snapshot = make_snapshot();
        snapshot.processes = vec![make_process(1, "a", 100), make_process(2, "b", 100)];
        state.handle_action(Action::UpdateSnapshot(snapshot));

        let mut next_snapshot = make_snapshot();
        next_snapshot.processes = vec![make_process(2, "b", 100)];
        state.handle_action(Action::UpdateSnapshot(next_snapshot));

        assert!(!state.process_history.contains_key(&1));
        assert_eq!(state.process_history[&2].rss_history.len(), 2);
    }

    #[test]
    fn process_history_retained_when_snapshot_has_no_processes() {
        let mut state = AppState::new(make_caps(), false);
        let mut snapshot = make_snapshot();
        snapshot.processes = vec![make_process(1, "a", 100)];
        state.handle_action(Action::UpdateSnapshot(snapshot));

        let next_snapshot = make_snapshot(); // processes = vec![]
        state.handle_action(Action::UpdateSnapshot(next_snapshot));

        assert!(state.process_history.contains_key(&1));
        assert_eq!(state.process_history[&1].rss_history.len(), 1);
    }

    #[test]
    fn process_history_resumed_when_pid_returns() {
        let mut state = AppState::new(make_caps(), false);
        let mut snapshot = make_snapshot();
        snapshot.processes = vec![make_process(1, "a", 100)];
        state.handle_action(Action::UpdateSnapshot(snapshot.clone()));
        state.handle_action(Action::UpdateSnapshot(make_snapshot())); // empty
        state.handle_action(Action::UpdateSnapshot(snapshot)); // returns

        assert_eq!(state.process_history[&1].rss_history.len(), 2);
    }
}
