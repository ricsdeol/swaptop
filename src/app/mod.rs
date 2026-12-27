use std::collections::{HashMap, HashSet, VecDeque};
use std::path::PathBuf;
use std::time::Instant;

use crate::actions::{Action, DeviceOp, DeviceOpRequest, SortColumn, SortDirection};
use crate::commands::PlatformCommand;
use crate::create_swap::CreateSwapModal;
use crate::platform::{BootOrigins, Capabilities, ProcessRow, SwapDevice, SwapInfo, ZswapStatus};

pub use advice::{Advice, RuleId, SwapSetup, advise, classify_swap_setup, suggestion_for};
pub use boot::BootStatus;
pub use help::{ExplainTarget, OverviewPanel};
pub use memory_health::MemoryHealth;
pub(crate) use overflow::FULL_PERCENT;
pub use overflow::{Overflow, find_overflow};
pub use process_groups::{GroupBy, ProcessGroup, ProcessSummary};
pub use swap_size::{SizeSuggestion, suggest_size};
pub use tuning::TuningState;
pub use usage_history::UsageHistory;
pub use verdict::Verdict;

use process_groups::{RowLayout, VisibleRow};
use verdict::PressureLevel;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tab {
    Overview,
    Processes,
    Devices,
    Tuning,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConfirmOffDelete {
    pub path: PathBuf,
    pub delete_file: bool,
    pub active: bool,
    /// The `/etc/fstab` line of the file, when it has one.
    pub fstab_line: Option<String>,
    /// Whether deleting the file also takes `fstab_line` out of `/etc/fstab`.
    pub remove_fstab_line: bool,
}

/// The modal or exclusive mode that owns the keyboard. One at a time: opening another
/// while one is open does nothing, and closing returns to `None`.
#[derive(Debug, Default)]
pub enum Overlay {
    #[default]
    None,
    Filter,
    ConfirmDeviceOp(DeviceOpRequest),
    ConfirmOffDelete(ConfirmOffDelete),
    CreateSwap(Box<CreateSwapModal>),
    ProcessDetail {
        pid: u32,
        confirm_kill: bool,
    },
    /// The key reference of the active tab, scrolled `scroll` rows down.
    Help {
        scroll: usize,
    },
    /// What the selected element means and whether its value is worrying, scrolled `scroll`
    /// rows down.
    Explain {
        target: ExplainTarget,
        scroll: usize,
    },
    /// The value being typed for the selected setting of the Tuning tab.
    TuningEdit(String),
}

/// The device operation the bridge is running, or the last one it finished.
#[derive(Debug, Clone)]
pub struct RunningDeviceOp {
    pub operation: DeviceOp,
    pub started: Instant,
}

pub const PROCESS_HISTORY_LEN: usize = 900;

/// How many names the table footer gives for the processes swapping out fastest.
const SWAPPING_OUT_SHOWN: usize = 3;

/// A row of the Processes table as the UI draws it.
#[derive(Debug, Clone, Copy)]
pub enum TableRow<'a> {
    Group(&'a ProcessGroup),
    Process(&'a ProcessRow),
}

#[derive(Debug, Clone, Default)]
pub struct ProcessHistory {
    pub rss_history: VecDeque<(Instant, u64)>,
    pub swap_history: VecDeque<(Instant, u64)>,
    pub start_time: u64,
}

/// RAM and swap totals of the latest snapshot.
#[derive(Debug, Clone)]
pub struct MemoryUsage {
    pub ram: SwapInfo,
    pub swap: SwapInfo,
    /// RAM available to applications without swapping, in bytes.
    pub available: Option<u64>,
}

pub struct AppState {
    pub active_tab: Tab,
    pub ram_history: UsageHistory,
    pub swap_history: UsageHistory,
    pub health: MemoryHealth,
    pub verdict: Option<Verdict>,
    /// The Overview panel `i` explains.
    pub overview_panel: OverviewPanel,
    /// False when the terminal is too short to show the Pressure and Activity panels.
    overview_metrics_visible: bool,
    pub max_history: usize,
    pub current: Option<MemoryUsage>,
    pub devices: Vec<SwapDevice>,
    pub zswap: Option<ZswapStatus>,
    pub capabilities: Capabilities,
    pub error_message: Option<(String, Instant)>,
    pub start_time: Instant,
    pub should_quit: bool,
    pub selected_device: usize,
    pub device_op: Option<RunningDeviceOp>,
    /// `None` until the bridge has read the boot configuration once.
    boot_origins: Option<BootOrigins>,
    processes: Vec<ProcessRow>,
    /// Bytes per second of swap growth of each process with two recent samples, recomputed
    /// with every snapshot.
    swap_rates: HashMap<u32, f64>,
    /// Whether the collection in flight reads processes only for the verdict to name one.
    collecting_processes_for_verdict: bool,
    group_by: GroupBy,
    /// Keys of the groups the user opened; kept across refreshes, dropped when the grouping
    /// changes because keys of different modes can collide.
    expanded_groups: HashSet<String>,
    groups: Vec<ProcessGroup>,
    /// The table rows, rebuilt whenever the processes, the filter, the sort order, the
    /// grouping or an expansion change, so each frame reads them without filtering again.
    visible_rows: Vec<VisibleRow>,
    summary: ProcessSummary,
    pub sort_column: SortColumn,
    pub sort_direction: SortDirection,
    pub selected_row: usize,
    /// Kept after the filter mode closes, so the table stays filtered.
    filter_text: String,
    pub overlay: Overlay,
    pub is_root: bool,
    pub tuning: TuningState,
    pub collect_in_progress: bool,
    pub last_collect_completed: Instant,
    pub process_history: HashMap<u32, ProcessHistory>,
    needs_redraw: bool,
}

impl AppState {
    pub fn new(capabilities: Capabilities, is_root: bool) -> Self {
        Self {
            active_tab: Tab::Overview,
            ram_history: UsageHistory::default(),
            swap_history: UsageHistory::default(),
            health: MemoryHealth::default(),
            verdict: None,
            overview_panel: OverviewPanel::default(),
            overview_metrics_visible: true,
            max_history: 3600,
            current: None,
            devices: Vec::new(),
            zswap: None,
            capabilities,
            error_message: None,
            start_time: Instant::now(),
            should_quit: false,
            selected_device: 0,
            device_op: None,
            boot_origins: None,
            processes: Vec::new(),
            swap_rates: HashMap::new(),
            collecting_processes_for_verdict: false,
            group_by: GroupBy::None,
            expanded_groups: HashSet::new(),
            groups: Vec::new(),
            visible_rows: Vec::new(),
            summary: ProcessSummary::default(),
            sort_column: SortColumn::Swap,
            sort_direction: SortDirection::Desc,
            selected_row: 0,
            filter_text: String::new(),
            overlay: Overlay::None,
            is_root,
            tuning: TuningState::default(),
            collect_in_progress: false,
            last_collect_completed: Instant::now(),
            process_history: HashMap::new(),
            needs_redraw: true,
        }
    }

    /// Asks for a frame without changing state, e.g. after a terminal resize.
    pub fn request_redraw(&mut self) {
        self.needs_redraw = true;
    }

    /// Reports whether a frame is due and clears the request; the main loop calls it right
    /// before drawing so the UI stays read-only.
    pub fn take_redraw(&mut self) -> bool {
        std::mem::take(&mut self.needs_redraw)
    }

    /// Work that became due because time passed, not because an action arrived: the wizard
    /// asks about its path a moment after the last keystroke, not on every one.
    pub fn due_command(&mut self, now: Instant) -> Option<PlatformCommand> {
        self.due_target_inspection(now)
    }

    pub(crate) fn set_error(&mut self, message: String) {
        self.error_message = Some((message, Instant::now()));
    }

    pub(crate) fn open_overlay(&mut self, overlay: Overlay) {
        if matches!(self.overlay, Overlay::None) {
            self.overlay = overlay;
        }
    }

    /// Closes the current overlay only when `is_target` recognises it, so a late action
    /// never closes a different modal.
    pub(crate) fn close_overlay_if(&mut self, is_target: impl FnOnce(&Overlay) -> bool) {
        if is_target(&self.overlay) {
            self.overlay = Overlay::None;
        }
    }

    #[cfg(test)]
    pub(crate) fn create_swap_modal(&self) -> Option<&CreateSwapModal> {
        match &self.overlay {
            Overlay::CreateSwap(modal) => Some(modal),
            _ => None,
        }
    }

    pub(crate) fn create_swap_modal_mut(&mut self) -> Option<&mut CreateSwapModal> {
        match &mut self.overlay {
            Overlay::CreateSwap(modal) => Some(modal),
            _ => None,
        }
    }

    /// Marks the collection in progress right away so the next tick does not queue another
    /// one before the bridge reports `CollectStarted`.
    fn handle_tick(&mut self) -> Option<PlatformCommand> {
        if self.collect_in_progress {
            return None;
        }
        Some(self.start_collect())
    }

    fn start_collect(&mut self) -> PlatformCommand {
        self.collect_in_progress = true;
        let on_processes_tab = self.active_tab == Tab::Processes;
        self.collecting_processes_for_verdict = !on_processes_tab && self.memory_is_stressed();
        PlatformCommand::Collect {
            include_processes: on_processes_tab || self.collecting_processes_for_verdict,
            include_cgroups: on_processes_tab && self.group_by == GroupBy::Cgroup,
        }
    }

    /// Whether the verdict is watch or high, the only states in which it names a process and
    /// so needs the processes collected on every tab.
    fn memory_is_stressed(&self) -> bool {
        self.verdict
            .is_some_and(|verdict| verdict.level != PressureLevel::Ok)
    }

    pub fn processes(&self) -> &[ProcessRow] {
        &self.processes
    }

    pub fn filter_text(&self) -> &str {
        &self.filter_text
    }

    pub fn group_by(&self) -> GroupBy {
        self.group_by
    }

    pub fn is_grouped(&self) -> bool {
        self.group_by != GroupBy::None
    }

    pub fn summary(&self) -> &ProcessSummary {
        &self.summary
    }

    pub fn visible_rows(&self) -> impl ExactSizeIterator<Item = TableRow<'_>> {
        self.visible_rows.iter().map(|row| self.table_row(*row))
    }

    pub fn visible_row(&self, position: usize) -> Option<TableRow<'_>> {
        self.visible_rows
            .get(position)
            .map(|row| self.table_row(*row))
    }

    fn table_row(&self, row: VisibleRow) -> TableRow<'_> {
        match row {
            VisibleRow::Group(index) => TableRow::Group(&self.groups[index]),
            VisibleRow::Process(index) => TableRow::Process(&self.processes[index]),
        }
    }

    pub fn filtered_len(&self) -> usize {
        self.visible_rows.len()
    }

    /// Bytes per second the swap of `pid` grew (positive) or shrank, from its two latest
    /// samples; `None` for a process seen once or not sampled recently.
    pub fn process_swap_rate(&self, pid: u32) -> Option<f64> {
        self.swap_rates.get(&pid).copied()
    }

    /// The processes whose swap grows fastest, fastest first, with their rate in bytes per
    /// second; those with a flat or shrinking swap are left out. Looks at every process, not
    /// only the ones the filter shows.
    pub fn top_swap_out(&self, limit: usize) -> Vec<(&ProcessRow, f64)> {
        let mut growing: Vec<_> = self
            .processes
            .iter()
            .filter_map(|process| {
                let rate = self.process_swap_rate(process.pid)?;
                (rate > 0.0).then_some((process, rate))
            })
            .collect();
        growing.sort_by(|(_, left_rate), (_, right_rate)| right_rate.total_cmp(left_rate));
        growing.truncate(limit);
        growing
    }

    /// The process whose swap grows fastest, with its rate in bytes per second, for the verdict
    /// to name; `None` while memory is calm, even on the Processes tab, which collects them.
    pub fn biggest_swap_out(&self) -> Option<(&ProcessRow, f64)> {
        if !self.memory_is_stressed() {
            return None;
        }
        self.top_swap_out(1).into_iter().next()
    }

    fn swapping_out_names(&self) -> Vec<String> {
        let mut names: Vec<String> = Vec::new();
        for (process, _) in self.top_swap_out(usize::MAX) {
            if names.len() == SWAPPING_OUT_SHOWN {
                break;
            }
            if !names.contains(&process.name) {
                names.push(process.name.clone());
            }
        }
        names
    }

    pub(crate) fn refresh_visible_rows(&mut self) {
        let filter_lower = self.filter_text.to_lowercase();
        let matching: Vec<usize> = self
            .processes
            .iter()
            .enumerate()
            .filter(|(_, process)| {
                filter_lower.is_empty()
                    || process.name.to_lowercase().contains(&filter_lower)
                    || process
                        .exe_path
                        .as_ref()
                        .is_some_and(|exe_path| exe_path.to_lowercase().contains(&filter_lower))
            })
            .map(|(row, _)| row)
            .collect();
        let layout = RowLayout {
            processes: &self.processes,
            matching: &matching,
            group_by: self.group_by,
            swap_rates: &self.swap_rates,
            expanded_groups: &self.expanded_groups,
            sort_column: self.sort_column,
            sort_direction: self.sort_direction,
        };
        let (groups, rows) = layout.build();
        let mut summary = layout.summarize(groups.len());
        summary.swapping_out = self.swapping_out_names();
        self.summary = summary;
        self.groups = groups;
        self.visible_rows = rows;
    }

    pub(crate) fn sort_processes(&mut self) {
        let sort_column = self.sort_column;
        let sort_direction = self.sort_direction;
        let swap_rates = &self.swap_rates;
        self.processes.sort_by(|left, right| {
            let ordering = match sort_column {
                SortColumn::Pid => left.pid.cmp(&right.pid),
                SortColumn::Name => left.name.cmp(&right.name),
                SortColumn::User => left.user.cmp(&right.user),
                SortColumn::Rss => left.rss.cmp(&right.rss),
                SortColumn::Swap => left.swap.cmp(&right.swap),
                SortColumn::SwapRate => {
                    return process_groups::compare_rates(
                        swap_rates.get(&left.pid).copied(),
                        swap_rates.get(&right.pid).copied(),
                        sort_direction,
                    );
                }
                SortColumn::Cpu => left
                    .cpu_percent
                    .partial_cmp(&right.cpu_percent)
                    .unwrap_or(std::cmp::Ordering::Equal),
            };
            if sort_direction == SortDirection::Desc {
                ordering.reverse()
            } else {
                ordering
            }
        });
        self.refresh_visible_rows();
    }

    /// Applies `action` to the state and returns the platform work it calls for, if any.
    pub fn handle_action(&mut self, action: Action) -> Option<PlatformCommand> {
        // Even a Tick that changes nothing moves the on-screen clocks forward.
        self.needs_redraw = true;
        let previous_tab = self.active_tab;
        match action {
            Action::Tick => return self.handle_tick(),
            Action::ExecuteDeviceOp(request) => {
                return Some(self.handle_execute_device_op(request));
            }
            Action::CreateSwapSubmit => return self.handle_create_swap_submit(),
            Action::CreateSwapProgress(progress) => {
                return self.handle_create_swap_progress(progress);
            }
            Action::KillProcess { pid } => return Some(PlatformCommand::KillProcess { pid }),
            Action::TuningEditSubmit => return self.handle_tuning_edit_submit(),
            Action::TuningPersist => return self.handle_tuning_persist(),
            Action::TuningUndo => return self.handle_tuning_undo(),
            Action::CycleProcessGrouping => return self.handle_cycle_process_grouping(),
            Action::RequestPathCompletions(partial) => {
                return Some(PlatformCommand::ListPathCompletions { partial });
            }
            Action::Quit => self.should_quit = true,
            Action::NextTab => {
                self.active_tab = match self.active_tab {
                    Tab::Overview => Tab::Processes,
                    Tab::Processes => Tab::Devices,
                    Tab::Devices => Tab::Tuning,
                    Tab::Tuning => Tab::Overview,
                };
            }
            Action::PrevTab => {
                self.active_tab = match self.active_tab {
                    Tab::Overview => Tab::Tuning,
                    Tab::Processes => Tab::Overview,
                    Tab::Devices => Tab::Processes,
                    Tab::Tuning => Tab::Devices,
                };
            }
            Action::SelectTab(tab) => self.active_tab = tab,
            Action::UpdateSnapshot(snapshot) => self.apply_snapshot(snapshot),
            Action::SetError(message) => self.set_error(message),
            Action::CollectStarted => {
                self.collect_in_progress = true;
            }
            Action::CollectFinished => {
                self.collect_in_progress = false;
            }
            Action::DeviceUp => self.handle_device_up(),
            Action::DeviceDown => self.handle_device_down(),
            Action::RequestConfirm(kind) => self.handle_request_confirm(kind),
            Action::CancelConfirm => self.handle_cancel_confirm(),
            Action::DeviceOpUpdate(device_op) => self.handle_device_op_update(device_op),
            Action::NavigateUp => self.handle_navigate_up(),
            Action::NavigateDown => self.handle_navigate_down(),
            Action::SortBy(column) => self.handle_sort_by(column),
            Action::EnterFilterMode => self.handle_enter_filter_mode(),
            Action::FilterChar(character) => self.handle_filter_char(character),
            Action::FilterBackspace => self.handle_filter_backspace(),
            Action::ExitFilterMode => self.handle_exit_filter_mode(),
            Action::OpenCreateSwap => self.handle_open_create_swap(),
            Action::CloseCreateSwap => self.handle_close_create_swap(),
            Action::CreateSwapReturnToForm => self.handle_create_swap_return_to_form(),
            Action::CreateSwapFocusField(field) => self.handle_create_swap_focus_field(field),
            Action::CreateSwapInputEvent(event) => self.handle_create_swap_input_event(event),
            Action::CreateSwapToggleUnit => self.handle_create_swap_toggle_unit(),
            Action::CreateSwapToggleActivate => self.handle_create_swap_toggle_activate(),
            Action::CreateSwapSetCompletions(items) => {
                self.handle_create_swap_set_completions(items);
            }
            Action::CreateSwapCompletionMove(delta) => {
                self.handle_create_swap_completion_move(delta);
            }
            Action::CreateSwapApplyCompletion => self.handle_create_swap_apply_completion(),
            Action::CreateSwapClearCompletions => self.handle_create_swap_clear_completions(),
            Action::RequestConfirmOffDelete => self.handle_request_confirm_off_delete(),
            Action::ToggleConfirmDeleteFile => self.handle_toggle_confirm_delete_file(),
            Action::CancelConfirmOffDelete => self.handle_cancel_confirm_off_delete(),
            Action::OpenSelectedProcessDetail => self.handle_open_selected_process_detail(),
            Action::ExpandSelectedGroup => self.set_selected_group_expanded(true),
            Action::CollapseSelectedGroup => self.set_selected_group_expanded(false),
            Action::CloseProcessDetail => self.handle_close_process_detail(),
            Action::ConfirmKillProcess => self.handle_confirm_kill_process(),
            Action::CancelKillProcess => self.handle_cancel_kill_process(),
            Action::KillProcessResult { pid, result } => {
                self.handle_kill_process_result(pid, result);
            }
            Action::OpenHelp => self.handle_open_help(),
            Action::CloseHelp => self.handle_close_help(),
            Action::HelpScroll(delta) => self.handle_help_scroll(delta),
            Action::ExplainSelected => self.handle_explain_selected(),
            Action::CloseExplain => self.handle_close_explain(),
            Action::ExplainScroll(delta) => self.handle_explain_scroll(delta),
            Action::OverviewPanelUp => self.handle_move_overview_panel(-1),
            Action::OverviewPanelDown => self.handle_move_overview_panel(1),
            Action::RequestBootEntry => self.handle_request_boot_entry(),
            Action::ToggleConfirmRemoveFstabLine => self.handle_toggle_remove_fstab_line(),
            Action::UpdateBootOrigins(origins) => self.boot_origins = origins,
            Action::CreateSwapToggleOnBoot => self.handle_create_swap_toggle_on_boot(),
            Action::CreateSwapTargetInspected(inspection) => {
                self.handle_create_swap_target_inspected(inspection);
            }
            Action::TuningLoaded(snapshot) => self.handle_tuning_loaded(snapshot),
            Action::TuningUp => self.handle_tuning_up(),
            Action::TuningDown => self.handle_tuning_down(),
            Action::TuningStartEdit => self.handle_tuning_start_edit(),
            Action::TuningEditChar(character) => self.handle_tuning_edit_char(character),
            Action::TuningEditBackspace => self.handle_tuning_edit_backspace(),
            Action::TuningEditCancel => self.handle_tuning_edit_cancel(),
        }
        (self.active_tab == Tab::Tuning && previous_tab != Tab::Tuning)
            .then_some(PlatformCommand::LoadTuning)
    }
}

pub mod advice;
mod boot;
mod create_swap;
mod devices;
pub(crate) mod explain;
pub(crate) mod help;
pub(crate) mod memory_health;
mod overflow;
mod process_groups;
mod processes;
mod snapshot;
mod swap_size;
mod tuning;
mod usage_history;
pub(crate) mod verdict;

#[cfg(test)]
pub(crate) mod test_helpers {
    use super::*;
    use crate::platform::{MemSnapshot, SwapKind, TunableId, TuningSnapshot};

    pub fn make_caps() -> Capabilities {
        Capabilities {
            can_swap_on: true,
            has_per_process: true,
        }
    }

    pub fn make_snapshot() -> MemSnapshot {
        MemSnapshot {
            timestamp: Instant::now(),
            ram: SwapInfo::new(16 * 1024 * 1024 * 1024, 8 * 1024 * 1024 * 1024),
            swap: SwapInfo::new(4 * 1024 * 1024 * 1024, 1024 * 1024 * 1024),
            kernel: Default::default(),
            devices: vec![],
            processes: vec![],
            zswap: None,
        }
    }

    pub fn make_device(path: &str) -> SwapDevice {
        SwapDevice {
            path: path.into(),
            total: 4 * 1024 * 1024 * 1024,
            used: 1024 * 1024 * 1024,
            priority: -1,
            kind: SwapKind::Partition,
            active: true,
            compressed: None,
        }
    }

    /// The readings of a zram machine: swappiness 60 with nothing persisted, page-cluster 0
    /// from a sysctl.d file, zswap off and enabled on the kernel command line.
    /// Root on the Tuning tab with swap on zram only and `vm.swappiness` at 15, so one rule
    /// suggests 180.
    pub fn make_zram_tuning_state() -> AppState {
        let mut state = AppState::new(make_caps(), true);
        let mut snapshot = make_snapshot();
        let mut zram = make_device("/dev/zram0");
        zram.kind = SwapKind::Zram;
        snapshot.devices = vec![zram];
        state.handle_action(Action::UpdateSnapshot(snapshot));
        state.handle_action(Action::TuningLoaded(make_tuning_snapshot_with(
            TunableId::Swappiness,
            "15",
        )));
        state.active_tab = Tab::Tuning;
        state
    }

    pub fn make_tuning_snapshot() -> TuningSnapshot {
        use crate::platform::tuning::{Persisted, PersistedOrigin, TunableReading};
        let reading = |current: Option<&str>, persisted: Option<Persisted>| TunableReading {
            current: current.map(str::to_string),
            persisted,
        };
        let from_file = |value: &str| Persisted {
            origin: PersistedOrigin::File("/etc/sysctl.d/99-zram.conf".into()),
            value: value.to_string(),
        };
        TuningSnapshot::new(
            [
                (TunableId::Swappiness, reading(Some("60"), None)),
                (TunableId::VfsCachePressure, reading(Some("100"), None)),
                (
                    TunableId::WatermarkScaleFactor,
                    reading(Some("125"), Some(from_file("125"))),
                ),
                (
                    TunableId::PageCluster,
                    reading(Some("0"), Some(from_file("0"))),
                ),
                (TunableId::MinFreeKbytes, reading(None, None)),
                (
                    TunableId::ZswapEnabled,
                    reading(
                        Some("N"),
                        Some(Persisted {
                            origin: PersistedOrigin::KernelCmdline,
                            value: "1".to_string(),
                        }),
                    ),
                ),
                (TunableId::ZswapCompressor, reading(Some("zstd"), None)),
                (TunableId::ZswapMaxPoolPercent, reading(Some("20"), None)),
                (TunableId::ZswapShrinkerEnabled, reading(Some("Y"), None)),
                (
                    TunableId::ZswapAcceptThresholdPercent,
                    reading(Some("90"), None),
                ),
            ]
            .into(),
        )
    }

    /// `make_tuning_snapshot` with one setting's live value replaced.
    pub fn make_tuning_snapshot_with(id: TunableId, value: &str) -> TuningSnapshot {
        use crate::platform::tuning::TunableReading;
        let base = make_tuning_snapshot();
        TuningSnapshot::new(
            TunableId::ALL
                .into_iter()
                .map(|each| {
                    let mut reading = base.reading(each).cloned().unwrap_or_default();
                    if each == id {
                        reading = TunableReading {
                            current: Some(value.to_string()),
                            ..reading
                        };
                    }
                    (each, reading)
                })
                .collect(),
        )
    }

    pub fn make_process(pid: u32, name: &str, swap: u64) -> ProcessRow {
        ProcessRow {
            pid,
            name: name.to_string(),
            exe_path: None,
            user: "user".to_string(),
            rss: 0,
            swap,
            cpu_percent: 0.0,
            threads: 1,
            status: 'S',
            ..ProcessRow::default()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use test_helpers::*;

    #[test]
    fn quit_action_sets_should_quit() {
        let mut state = AppState::new(make_caps(), false);
        assert!(!state.should_quit);
        state.handle_action(Action::Quit);
        assert!(state.should_quit);
    }

    #[test]
    fn next_tab_cycles_forward_through_all_tabs() {
        let mut state = AppState::new(make_caps(), false);
        state.handle_action(Action::NextTab);
        assert_eq!(state.active_tab, Tab::Processes);
        state.handle_action(Action::NextTab);
        assert_eq!(state.active_tab, Tab::Devices);
        state.handle_action(Action::NextTab);
        assert_eq!(state.active_tab, Tab::Tuning);
        state.handle_action(Action::NextTab);
        assert_eq!(state.active_tab, Tab::Overview);
    }

    #[test]
    fn prev_tab_wraps_backward_from_overview() {
        let mut state = AppState::new(make_caps(), false);
        state.handle_action(Action::PrevTab);
        assert_eq!(state.active_tab, Tab::Tuning);
        state.handle_action(Action::PrevTab);
        assert_eq!(state.active_tab, Tab::Devices);
    }

    #[test]
    fn select_tab_jumps_directly() {
        let mut state = AppState::new(make_caps(), false);
        state.handle_action(Action::SelectTab(Tab::Devices));
        assert_eq!(state.active_tab, Tab::Devices);
        state.handle_action(Action::SelectTab(Tab::Overview));
        assert_eq!(state.active_tab, Tab::Overview);
    }

    #[test]
    fn opening_an_overlay_while_another_is_open_keeps_the_first() {
        let mut state = AppState::new(make_caps(), true);
        let mut snapshot = make_snapshot();
        snapshot.devices = vec![make_device("/dev/sda2")];
        snapshot.processes = vec![make_process(42, "bash", 0)];
        state.handle_action(Action::UpdateSnapshot(snapshot));
        state.handle_action(Action::RequestConfirm(crate::actions::DeviceOpKind::Off));

        state.handle_action(Action::OpenSelectedProcessDetail);
        state.handle_action(Action::EnterFilterMode);
        state.handle_action(Action::OpenCreateSwap);

        assert!(
            matches!(&state.overlay, Overlay::ConfirmDeviceOp(pending) if pending.path == std::path::Path::new("/dev/sda2")),
            "got {:?}",
            state.overlay
        );
    }

    #[rstest::rstest]
    #[case::filter(Action::EnterFilterMode, Action::ExitFilterMode)]
    #[case::create_swap(Action::OpenCreateSwap, Action::CloseCreateSwap)]
    #[case::process_detail(Action::OpenSelectedProcessDetail, Action::CloseProcessDetail)]
    #[case::device_confirm(
        Action::RequestConfirm(crate::actions::DeviceOpKind::Off),
        Action::CancelConfirm
    )]
    #[case::off_delete(Action::RequestConfirmOffDelete, Action::CancelConfirmOffDelete)]
    fn closing_an_overlay_returns_to_none(#[case] open: Action, #[case] close: Action) {
        let mut state = AppState::new(make_caps(), true);
        let mut snapshot = make_snapshot();
        snapshot.devices = vec![make_device("/swapfile")];
        snapshot.processes = vec![make_process(42, "bash", 0)];
        state.handle_action(Action::UpdateSnapshot(snapshot));
        state.handle_action(open);
        assert!(!matches!(state.overlay, Overlay::None));

        state.handle_action(close);

        assert!(
            matches!(state.overlay, Overlay::None),
            "got {:?}",
            state.overlay
        );
    }

    #[test]
    fn closing_a_different_overlay_keeps_the_open_one() {
        let mut state = AppState::new(make_caps(), true);
        state.handle_action(Action::OpenCreateSwap);

        state.handle_action(Action::ExitFilterMode);
        state.handle_action(Action::CancelConfirm);
        state.handle_action(Action::CloseProcessDetail);

        assert!(state.create_swap_modal().is_some());
    }

    const COLLECT_WITHOUT_PROCESSES: Option<PlatformCommand> = Some(PlatformCommand::Collect {
        include_processes: false,
        include_cgroups: false,
    });

    #[test]
    fn tick_when_idle_requests_a_collection_and_marks_it_in_progress() {
        let mut state = AppState::new(make_caps(), false);
        assert_eq!(state.handle_action(Action::Tick), COLLECT_WITHOUT_PROCESSES);
        assert!(state.collect_in_progress);
    }

    #[test]
    fn tick_requests_nothing_while_a_collection_is_pending() {
        let mut state = AppState::new(make_caps(), false);
        state.handle_action(Action::Tick);
        assert_eq!(state.handle_action(Action::Tick), None);
        assert_eq!(state.handle_action(Action::Tick), None);
    }

    #[test]
    fn tick_requests_nothing_between_started_and_finished() {
        let mut state = AppState::new(make_caps(), false);
        state.handle_action(Action::CollectStarted);
        assert_eq!(state.handle_action(Action::Tick), None);
    }

    #[test]
    fn tick_requests_a_collection_again_after_collect_finished() {
        let mut state = AppState::new(make_caps(), false);
        state.handle_action(Action::Tick);
        state.handle_action(Action::CollectStarted);
        state.handle_action(Action::CollectFinished);
        assert_eq!(state.handle_action(Action::Tick), COLLECT_WITHOUT_PROCESSES);
    }

    #[rstest::rstest]
    #[case::overview(Tab::Overview, false)]
    #[case::processes(Tab::Processes, true)]
    #[case::devices(Tab::Devices, false)]
    #[case::tuning(Tab::Tuning, false)]
    fn tick_collects_processes_only_on_the_processes_tab(
        #[case] tab: Tab,
        #[case] include_processes: bool,
    ) {
        let mut state = AppState::new(make_caps(), false);
        state.handle_action(Action::SelectTab(tab));
        assert_eq!(
            state.handle_action(Action::Tick),
            Some(PlatformCommand::Collect {
                include_processes,
                include_cgroups: false
            })
        );
    }

    fn verdict_at(level: PressureLevel) -> Verdict {
        Verdict {
            level,
            kind: verdict::VerdictKind::SwapActive,
        }
    }

    #[rstest::rstest]
    #[case::calm_overview(Tab::Overview, Some(PressureLevel::Ok), false)]
    #[case::no_verdict_yet(Tab::Overview, None, false)]
    #[case::watch_overview(Tab::Overview, Some(PressureLevel::Watch), true)]
    #[case::high_overview(Tab::Overview, Some(PressureLevel::High), true)]
    #[case::watch_devices(Tab::Devices, Some(PressureLevel::Watch), true)]
    #[case::high_tuning(Tab::Tuning, Some(PressureLevel::High), true)]
    #[case::calm_processes(Tab::Processes, Some(PressureLevel::Ok), true)]
    fn tick_collects_processes_off_the_processes_tab_only_while_memory_is_stressed(
        #[case] tab: Tab,
        #[case] level: Option<PressureLevel>,
        #[case] include_processes: bool,
    ) {
        let mut state = AppState::new(make_caps(), false);
        state.active_tab = tab;
        state.verdict = level.map(verdict_at);

        assert_eq!(
            state.handle_action(Action::Tick),
            Some(PlatformCommand::Collect {
                include_processes,
                include_cgroups: false
            })
        );
    }

    #[test]
    fn cgroups_are_still_read_only_on_the_processes_tab() {
        let mut state = AppState::new(make_caps(), false);
        state.group_by = GroupBy::Cgroup;
        state.verdict = Some(verdict_at(PressureLevel::High));

        assert_eq!(
            state.handle_action(Action::Tick),
            Some(PlatformCommand::Collect {
                include_processes: true,
                include_cgroups: false
            })
        );
    }

    #[test]
    fn a_new_state_asks_for_its_first_frame_once() {
        let mut state = AppState::new(make_caps(), false);
        assert!(state.take_redraw());
        assert!(!state.take_redraw());
    }

    #[test]
    fn request_redraw_asks_for_one_frame() {
        let mut state = AppState::new(make_caps(), false);
        state.take_redraw();

        state.request_redraw();

        assert!(state.take_redraw());
        assert!(!state.take_redraw());
    }

    #[rstest::rstest]
    #[case::tick(Action::Tick)]
    #[case::snapshot(Action::UpdateSnapshot(make_snapshot()))]
    #[case::collect_started(Action::CollectStarted)]
    #[case::collect_finished(Action::CollectFinished)]
    #[case::navigate(Action::NavigateDown)]
    #[case::next_tab(Action::NextTab)]
    #[case::filter_char(Action::FilterChar('x'))]
    #[case::error(Action::SetError("boom".to_string()))]
    #[case::device_op(Action::ExecuteDeviceOp(DeviceOpRequest {
        path: "/swapfile".into(),
        kind: crate::actions::DeviceOpKind::On,
        priority: None,
    }))]
    #[case::kill(Action::KillProcess { pid: 4242 })]
    #[case::create_swap_submit(Action::CreateSwapSubmit)]
    fn every_action_asks_for_a_frame(#[case] action: Action) {
        let mut state = AppState::new(make_caps(), true);
        state.take_redraw();

        state.handle_action(action);

        assert!(state.take_redraw());
    }

    #[test]
    fn tick_during_a_collection_still_asks_for_a_frame_for_the_clocks() {
        let mut state = AppState::new(make_caps(), false);
        state.handle_action(Action::Tick);
        state.take_redraw();

        assert_eq!(state.handle_action(Action::Tick), None);

        assert!(state.take_redraw());
    }

    #[test]
    fn kill_process_asks_the_bridge_to_signal_the_pid() {
        let mut state = AppState::new(make_caps(), false);
        assert_eq!(
            state.handle_action(Action::KillProcess { pid: 4242 }),
            Some(PlatformCommand::KillProcess { pid: 4242 })
        );
    }

    #[test]
    fn path_completion_request_asks_the_bridge_to_list_the_partial_path() {
        let mut state = AppState::new(make_caps(), false);
        assert_eq!(
            state.handle_action(Action::RequestPathCompletions("/sw".to_string())),
            Some(PlatformCommand::ListPathCompletions {
                partial: "/sw".to_string()
            })
        );
    }

    #[rstest::rstest]
    #[case::quit(Action::Quit)]
    #[case::next_tab(Action::NextTab)]
    #[case::collect_finished(Action::CollectFinished)]
    #[case::open_create_swap(Action::OpenCreateSwap)]
    #[case::kill_result(Action::KillProcessResult { pid: 1, result: Ok(()) })]
    fn state_only_actions_request_no_platform_work(#[case] action: Action) {
        let mut state = AppState::new(make_caps(), false);
        assert_eq!(state.handle_action(action), None);
    }
}
