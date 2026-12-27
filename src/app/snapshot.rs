use std::collections::HashSet;
use std::time::Instant;

use crate::app::verdict::PressureLevel;
use crate::app::{AppState, MemoryUsage, PROCESS_HISTORY_LEN, ProcessHistory, Tab, Verdict};
use crate::platform::{MemSnapshot, ProcessRow};

impl AppState {
    pub(crate) fn apply_snapshot(&mut self, snapshot: MemSnapshot) {
        let MemSnapshot {
            timestamp,
            ram,
            swap,
            kernel,
            devices,
            processes,
            zswap,
        } = snapshot;

        let elapsed_secs = timestamp.duration_since(self.start_time).as_secs_f64();
        self.ram_history
            .push(elapsed_secs, ram.used, ram.total, self.max_history);
        self.swap_history
            .push(elapsed_secs, swap.used, swap.total, self.max_history);
        self.health.push(timestamp, &kernel, self.max_history);
        self.health
            .push_zswap(timestamp, zswap.as_ref().and_then(|zswap| zswap.counters));
        let verdict = Verdict::assess(&self.health, &swap);
        let processes = if self.is_late_stressed_collection(verdict) {
            Vec::new()
        } else {
            processes
        };
        self.push_process_history(timestamp, &processes);

        self.devices = devices;
        self.zswap = zswap;
        self.processes = processes;

        self.on_processes_updated();
        self.on_devices_updated();

        let usage = MemoryUsage {
            ram,
            swap,
            available: kernel.available,
        };
        self.verdict = Some(verdict);
        self.current = Some(usage);
        self.last_collect_completed = Instant::now();

        self.clear_stale_errors();
    }

    /// A collection asked for only because memory was stressed can land after the verdict
    /// went back to ok. Nothing shows those processes any more, so they are dropped instead
    /// of lingering until the next tick.
    fn is_late_stressed_collection(&self, verdict: Verdict) -> bool {
        self.collecting_processes_for_verdict
            && verdict.level == PressureLevel::Ok
            && self.active_tab != Tab::Processes
    }

    fn push_process_history(&mut self, sampled_at: Instant, processes: &[ProcessRow]) {
        if processes.is_empty() {
            return;
        }
        let live_pids: HashSet<u32> = processes.iter().map(|process| process.pid).collect();
        self.process_history
            .retain(|pid, _| live_pids.contains(pid));

        for process in processes {
            let history = self.process_history.entry(process.pid).or_default();
            if history.start_time != process.start_time {
                *history = ProcessHistory {
                    start_time: process.start_time,
                    ..ProcessHistory::default()
                };
            }
            history.rss_history.push_back((sampled_at, process.rss));
            history.swap_history.push_back((sampled_at, process.swap));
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
            .error_message
            .as_ref()
            .is_some_and(|(_, raised_at)| raised_at.elapsed().as_secs() >= 5)
        {
            self.error_message = None;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::actions::Action;
    use crate::app::test_helpers::*;
    use crate::app::verdict::{PressureLevel, VerdictKind};
    use crate::platform::{KernelMemoryStats, SwapDevice, SwapInfo, SwapKind, VmCounters};

    #[test]
    fn update_snapshot_appends_to_history() {
        let mut state = AppState::new(make_caps(), false);
        assert!(state.ram_history.points().is_empty());
        state.handle_action(Action::UpdateSnapshot(make_snapshot()));
        assert_eq!(state.ram_history.points().len(), 1);
        assert_eq!(state.swap_history.points().len(), 1);
        assert!(state.current.is_some());
    }

    #[test]
    fn history_is_capped_at_max_history() {
        let mut state = AppState::new(make_caps(), false);
        state.max_history = 3;
        for _ in 0..6 {
            state.handle_action(Action::UpdateSnapshot(make_snapshot()));
        }
        assert_eq!(state.ram_history.points().len(), 3);
        assert_eq!(state.swap_history.points().len(), 3);
    }

    #[test]
    fn update_snapshot_does_not_clear_fresh_error() {
        let mut state = AppState::new(make_caps(), false);
        // A fresh error (< 5 s old) must NOT be cleared by UpdateSnapshot.
        state.handle_action(Action::SetError("previous error".to_string()));
        state.handle_action(Action::UpdateSnapshot(make_snapshot()));
        assert!(state.error_message.is_some());
    }

    #[test]
    fn update_snapshot_clears_stale_error() {
        use std::time::Duration;
        let mut state = AppState::new(make_caps(), false);
        // Simulate an error older than 5 seconds.
        state.error_message = Some((
            "stale error".into(),
            Instant::now() - Duration::from_secs(6),
        ));
        state.handle_action(Action::UpdateSnapshot(make_snapshot()));
        assert!(state.error_message.is_none());
    }

    fn snapshot_with_counters(state: &AppState, second: u64, swap_in: u64) -> MemSnapshot {
        let mut snapshot = make_snapshot();
        snapshot.timestamp = state.start_time + std::time::Duration::from_secs(second);
        snapshot.kernel = KernelMemoryStats {
            available: Some(5 * 1024),
            counters: Some(VmCounters {
                swap_in,
                swap_out: 0,
                major_faults: 0,
            }),
            ..KernelMemoryStats::default()
        };
        snapshot
    }

    #[test]
    fn snapshot_keeps_the_available_memory_next_to_the_totals() {
        let mut state = AppState::new(make_caps(), false);

        state.handle_action(Action::UpdateSnapshot(snapshot_with_counters(&state, 0, 0)));

        assert_eq!(state.current.unwrap().available, Some(5 * 1024));
    }

    #[test]
    fn snapshots_feed_the_health_history_and_the_verdict() {
        let mut state = AppState::new(make_caps(), false);

        state.handle_action(Action::UpdateSnapshot(snapshot_with_counters(&state, 0, 0)));
        assert!(state.health.activity.is_none());
        assert_eq!(
            state.verdict.unwrap().kind,
            VerdictKind::Measuring {
                swap_used: 1024 * 1024 * 1024
            }
        );

        state.handle_action(Action::UpdateSnapshot(snapshot_with_counters(
            &state, 2, 400,
        )));
        assert_eq!(state.health.activity.unwrap().latest.swap_in, 200.0);
        assert_eq!(state.verdict.unwrap().level, PressureLevel::Watch);
    }

    #[test]
    fn health_history_is_capped_at_max_history() {
        let mut state = AppState::new(make_caps(), false);
        state.max_history = 3;
        for second in 0..8 {
            state.handle_action(Action::UpdateSnapshot(snapshot_with_counters(
                &state,
                second,
                second * 10,
            )));
        }
        assert_eq!(state.health.swap_in.recent(100).count(), 3);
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
            compressed: None,
        }];
        state.handle_action(Action::UpdateSnapshot(snapshot));
        assert_eq!(state.devices.len(), 1);
    }

    #[test]
    fn snapshot_adds_chart_points_in_seconds_since_start_and_percent() {
        let mut state = AppState::new(make_caps(), false);
        let mut snapshot = make_snapshot();
        state.start_time = snapshot.timestamp - std::time::Duration::from_secs(2);
        snapshot.ram = SwapInfo::new(16 * 1024, 4 * 1024);
        snapshot.swap = SwapInfo::new(8 * 1024, 6 * 1024);

        state.handle_action(Action::UpdateSnapshot(snapshot));

        assert_eq!(state.ram_history.points(), &[(2.0, 25.0)]);
        assert_eq!(state.swap_history.points(), &[(2.0, 75.0)]);
    }

    #[test]
    fn snapshot_keeps_the_latest_totals_in_current() {
        let mut state = AppState::new(make_caps(), false);
        let mut snapshot = make_snapshot();
        snapshot.ram = SwapInfo::new(16 * 1024, 4 * 1024);
        snapshot.swap = SwapInfo::new(8 * 1024, 6 * 1024);
        snapshot.devices = vec![make_device("/dev/sda2"), make_device("/swapfile")];

        state.handle_action(Action::UpdateSnapshot(snapshot));

        let current = state.current.as_ref().unwrap();
        assert_eq!((current.ram.total, current.ram.used), (16 * 1024, 4 * 1024));
        assert_eq!(
            (current.swap.total, current.swap.used),
            (8 * 1024, 6 * 1024)
        );
        let device_paths: Vec<_> = state
            .devices
            .iter()
            .map(|device| device.path.clone())
            .collect();
        assert_eq!(
            device_paths,
            vec![
                std::path::PathBuf::from("/dev/sda2"),
                std::path::PathBuf::from("/swapfile")
            ]
        );
    }

    #[test]
    fn a_swap_total_change_rescales_the_swap_chart() {
        let mut state = AppState::new(make_caps(), false);
        let mut first = make_snapshot();
        state.start_time = first.timestamp;
        first.swap = SwapInfo::new(4 * 1024, 2 * 1024);
        let mut second = make_snapshot();
        second.timestamp = first.timestamp + std::time::Duration::from_secs(1);
        second.swap = SwapInfo::new(8 * 1024, 2 * 1024);

        state.handle_action(Action::UpdateSnapshot(first));
        state.handle_action(Action::UpdateSnapshot(second));

        assert_eq!(state.swap_history.points(), &[(0.0, 25.0), (1.0, 25.0)]);
    }

    #[test]
    fn update_snapshot_sorts_by_swap_descending_by_default() {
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
    fn update_snapshot_clamps_selected_device_when_list_shrinks() {
        let mut state = AppState::new(make_caps(), false);
        state.devices = vec![make_device("/dev/sda2"), make_device("/swapfile")];
        state.selected_device = 1;
        // Snapshot with only 1 device
        let mut snapshot = make_snapshot();
        snapshot.devices = vec![make_device("/dev/sda2")];
        state.handle_action(Action::UpdateSnapshot(snapshot));
        assert_eq!(state.selected_device, 0);
    }

    #[test]
    fn a_reused_pid_starts_a_new_history() {
        let mut state = AppState::new(make_caps(), false);
        let mut original = make_process(7, "old", 5000);
        original.start_time = 100;
        let mut reuse = make_process(7, "new", 10);
        reuse.start_time = 900;
        let mut first = make_snapshot();
        first.processes = vec![original.clone()];
        let mut second = make_snapshot();
        second.timestamp = first.timestamp + std::time::Duration::from_secs(1);
        second.processes = vec![original];
        let mut third = make_snapshot();
        third.timestamp = first.timestamp + std::time::Duration::from_secs(2);
        third.processes = vec![reuse];

        state.handle_action(Action::UpdateSnapshot(first));
        state.handle_action(Action::UpdateSnapshot(second));
        assert_eq!(state.process_history[&7].swap_history.len(), 2);
        state.handle_action(Action::UpdateSnapshot(third));

        assert_eq!(state.process_history[&7].swap_history.len(), 1);
        assert_eq!(state.process_swap_rate(7), None);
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
