use std::cmp::Ordering;
use std::collections::{HashMap, HashSet, VecDeque};
use std::time::{Duration, Instant};

use crate::actions::{SortColumn, SortDirection};
use crate::platform::ProcessRow;

/// Two samples further apart than this say nothing about the current rate, e.g. the first
/// ones after the Processes tab was hidden for a while.
const MAX_RATE_SAMPLE_GAP: Duration = Duration::from_secs(5);

const UNKNOWN_GROUP: &str = "(unknown)";

/// Bytes per second the swap of a process grew (positive) or shrank (negative) between its
/// two latest samples, or `None` without two recent ones.
pub fn swap_rate(swap_history: &VecDeque<(Instant, u64)>) -> Option<f64> {
    let mut latest = swap_history.iter().rev();
    let (current_at, current) = latest.next()?;
    let (previous_at, previous) = latest.next()?;
    let elapsed = current_at.duration_since(*previous_at);
    if elapsed.is_zero() || elapsed > MAX_RATE_SAMPLE_GAP {
        return None;
    }
    #[expect(
        clippy::cast_precision_loss,
        reason = "a rate shown with three significant digits does not need 64 bits of mantissa"
    )]
    let delta = *current as f64 - *previous as f64;
    Some(delta / elapsed.as_secs_f64())
}

/// Orders two rates in `direction`, always leaving a missing rate last.
pub fn compare_rates(left: Option<f64>, right: Option<f64>, direction: SortDirection) -> Ordering {
    match (left, right) {
        (Some(left), Some(right)) => {
            let ordering = left.total_cmp(&right);
            if direction == SortDirection::Desc {
                ordering.reverse()
            } else {
                ordering
            }
        }
        (Some(_), None) => Ordering::Less,
        (None, Some(_)) => Ordering::Greater,
        (None, None) => Ordering::Equal,
    }
}

/// How the Processes table folds rows together.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum GroupBy {
    #[default]
    None,
    App,
    User,
    Cgroup,
}

impl GroupBy {
    pub fn next(self) -> Self {
        match self {
            Self::None => Self::App,
            Self::App => Self::User,
            Self::User => Self::Cgroup,
            Self::Cgroup => Self::None,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::None => "none",
            Self::App => "app",
            Self::User => "user",
            Self::Cgroup => "cgroup",
        }
    }

    fn key_of(self, process: &ProcessRow) -> String {
        match self {
            Self::None | Self::App => process.name.clone(),
            Self::User if process.user.is_empty() => "?".to_string(),
            Self::User => process.user.clone(),
            Self::Cgroup => process
                .cgroup
                .clone()
                .unwrap_or_else(|| UNKNOWN_GROUP.to_string()),
        }
    }
}

/// The name a cgroup path is shown under: its last component, the unit or container.
fn cgroup_label(path: &str) -> &str {
    match path.rsplit('/').find(|component| !component.is_empty()) {
        Some(component) => component,
        None if path == UNKNOWN_GROUP => path,
        None => "/",
    }
}

/// The processes of one group, summed over those that passed the filter.
#[derive(Debug, Clone, PartialEq)]
pub struct ProcessGroup {
    /// Identifies the group across refreshes, so its expansion survives them.
    pub key: String,
    pub label: String,
    pub process_count: usize,
    pub rss: u64,
    pub swap: u64,
    /// Sum of the rates that are known; `None` when no member has one.
    pub swap_rate: Option<f64>,
    pub cpu_percent: f32,
    pub expanded: bool,
    lowest_pid: u32,
    members: Vec<usize>,
}

/// A row of the table: an index into the groups or into the processes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VisibleRow {
    Group(usize),
    Process(usize),
}

/// What the footer of the table reports about the rows that passed the filter.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ProcessSummary {
    pub process_count: usize,
    pub group_count: usize,
    pub total_swap: u64,
    /// Names of the processes whose swap grows fastest on the whole system, fastest first.
    pub swapping_out: Vec<String>,
}

pub struct RowLayout<'a> {
    pub processes: &'a [ProcessRow],
    /// Indices into `processes` that passed the filter, in the order of the sort.
    pub matching: &'a [usize],
    pub group_by: GroupBy,
    pub swap_rates: &'a HashMap<u32, f64>,
    pub expanded_groups: &'a HashSet<String>,
    pub sort_column: SortColumn,
    pub sort_direction: SortDirection,
}

impl RowLayout<'_> {
    pub fn build(&self) -> (Vec<ProcessGroup>, Vec<VisibleRow>) {
        if self.group_by == GroupBy::None {
            let rows = self.matching.iter().copied().map(VisibleRow::Process);
            return (Vec::new(), rows.collect());
        }
        let mut groups = self.group_processes();
        groups.sort_by(|left, right| self.compare_groups(left, right));

        let mut rows = Vec::new();
        for (index, group) in groups.iter().enumerate() {
            rows.push(VisibleRow::Group(index));
            if group.expanded {
                rows.extend(group.members.iter().copied().map(VisibleRow::Process));
            }
        }
        (groups, rows)
    }

    fn group_processes(&self) -> Vec<ProcessGroup> {
        let mut position_of: HashMap<String, usize> = HashMap::new();
        let mut groups: Vec<ProcessGroup> = Vec::new();
        for &index in self.matching {
            let process = &self.processes[index];
            let key = self.group_by.key_of(process);
            let position = *position_of.entry(key.clone()).or_insert_with(|| {
                let label = if self.group_by == GroupBy::Cgroup {
                    cgroup_label(&key).to_string()
                } else {
                    key.clone()
                };
                groups.push(ProcessGroup {
                    expanded: self.expanded_groups.contains(&key),
                    key,
                    label,
                    process_count: 0,
                    rss: 0,
                    swap: 0,
                    swap_rate: None,
                    cpu_percent: 0.0,
                    lowest_pid: process.pid,
                    members: Vec::new(),
                });
                groups.len() - 1
            });
            let group = &mut groups[position];
            group.process_count += 1;
            group.rss += process.rss;
            group.swap += process.swap;
            group.cpu_percent += process.cpu_percent;
            group.lowest_pid = group.lowest_pid.min(process.pid);
            if let Some(rate) = self.swap_rates.get(&process.pid) {
                group.swap_rate = Some(group.swap_rate.unwrap_or(0.0) + rate);
            }
            group.members.push(index);
        }
        groups
    }

    fn compare_groups(&self, left: &ProcessGroup, right: &ProcessGroup) -> Ordering {
        let ordering = match self.sort_column {
            SortColumn::Pid => left.lowest_pid.cmp(&right.lowest_pid),
            SortColumn::Name | SortColumn::User => left.label.cmp(&right.label),
            SortColumn::Rss => left.rss.cmp(&right.rss),
            SortColumn::Swap => left.swap.cmp(&right.swap),
            SortColumn::SwapRate => {
                return compare_rates(left.swap_rate, right.swap_rate, self.sort_direction);
            }
            SortColumn::Cpu => left
                .cpu_percent
                .partial_cmp(&right.cpu_percent)
                .unwrap_or(Ordering::Equal),
        };
        if self.sort_direction == SortDirection::Desc {
            ordering.reverse()
        } else {
            ordering
        }
    }

    pub fn summarize(&self, group_count: usize) -> ProcessSummary {
        ProcessSummary {
            process_count: self.matching.len(),
            group_count,
            total_swap: self
                .matching
                .iter()
                .map(|&index| self.processes[index].swap)
                .sum(),
            swapping_out: Vec::new(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::test_helpers::make_process;
    use rstest::rstest;

    fn history(samples: &[(u64, u64)]) -> VecDeque<(Instant, u64)> {
        let origin = Instant::now();
        samples
            .iter()
            .map(|&(seconds, bytes)| (origin + Duration::from_secs(seconds), bytes))
            .collect()
    }

    #[rstest]
    #[case::growing(&[(0, 1000), (1, 3000)], Some(2000.0))]
    #[case::shrinking(&[(0, 3000), (1, 1000)], Some(-2000.0))]
    #[case::unchanged(&[(0, 500), (1, 500)], Some(0.0))]
    #[case::uses_only_the_last_two(&[(0, 0), (1, 100), (3, 300)], Some(100.0))]
    #[case::two_seconds_apart(&[(0, 0), (2, 1000)], Some(500.0))]
    #[case::a_single_sample(&[(0, 500)], None)]
    #[case::no_sample(&[], None)]
    #[case::samples_too_far_apart(&[(0, 0), (60, 1000)], None)]
    fn swap_rate_comes_from_the_last_two_samples(
        #[case] samples: &[(u64, u64)],
        #[case] expected: Option<f64>,
    ) {
        assert_eq!(swap_rate(&history(samples)), expected);
    }

    #[test]
    fn swap_rate_is_missing_for_two_samples_at_the_same_instant() {
        let at = Instant::now();
        let samples: VecDeque<_> = [(at, 1), (at, 2)].into();
        assert_eq!(swap_rate(&samples), None);
    }

    #[rstest]
    #[case::desc_biggest_first(Some(5.0), Some(1.0), SortDirection::Desc, Ordering::Less)]
    #[case::asc_smallest_first(Some(5.0), Some(1.0), SortDirection::Asc, Ordering::Greater)]
    #[case::missing_last_desc(None, Some(1.0), SortDirection::Desc, Ordering::Greater)]
    #[case::missing_last_asc(None, Some(1.0), SortDirection::Asc, Ordering::Greater)]
    #[case::present_before_missing(Some(-9.0), None, SortDirection::Asc, Ordering::Less)]
    #[case::both_missing(None, None, SortDirection::Desc, Ordering::Equal)]
    fn compare_rates_keeps_missing_rates_last(
        #[case] left: Option<f64>,
        #[case] right: Option<f64>,
        #[case] direction: SortDirection,
        #[case] expected: Ordering,
    ) {
        assert_eq!(compare_rates(left, right, direction), expected);
    }

    #[test]
    fn grouping_cycles_through_every_mode_and_back() {
        let modes: Vec<_> = std::iter::successors(Some(GroupBy::None), |mode| {
            Some(mode.next()).filter(|next| *next != GroupBy::None)
        })
        .collect();
        assert_eq!(
            modes,
            vec![GroupBy::None, GroupBy::App, GroupBy::User, GroupBy::Cgroup]
        );
        assert_eq!(GroupBy::Cgroup.next(), GroupBy::None);
    }

    #[rstest]
    #[case::unit("/user.slice/user-1000.slice/app-chrome-1.scope", "app-chrome-1.scope")]
    #[case::trailing_slash("/system.slice/cron.service/", "cron.service")]
    #[case::root("/", "/")]
    #[case::unknown("(unknown)", "(unknown)")]
    fn cgroup_label_is_the_last_path_component(#[case] path: &str, #[case] expected: &str) {
        assert_eq!(cgroup_label(path), expected);
    }

    fn process(pid: u32, name: &str, user: &str, rss: u64, swap: u64) -> ProcessRow {
        ProcessRow {
            user: user.to_string(),
            rss,
            swap,
            cpu_percent: 1.5,
            ..make_process(pid, name, swap)
        }
    }

    struct Fixture {
        processes: Vec<ProcessRow>,
        swap_rates: HashMap<u32, f64>,
        expanded_groups: HashSet<String>,
        group_by: GroupBy,
        sort_column: SortColumn,
        sort_direction: SortDirection,
    }

    impl Fixture {
        fn new(group_by: GroupBy) -> Self {
            let mut cgroup_process = process(4, "bash", "root", 5, 0);
            cgroup_process.cgroup = Some("/system.slice/ssh.service".into());
            Self {
                processes: vec![
                    process(1, "chrome", "ana", 100, 300),
                    process(2, "chrome", "ana", 50, 100),
                    process(3, "insync", "bob", 10, 400),
                    cgroup_process,
                ],
                swap_rates: HashMap::new(),
                expanded_groups: HashSet::new(),
                group_by,
                sort_column: SortColumn::Swap,
                sort_direction: SortDirection::Desc,
            }
        }

        fn layout<'a>(&'a self, matching: &'a [usize]) -> RowLayout<'a> {
            RowLayout {
                processes: &self.processes,
                matching,
                group_by: self.group_by,
                swap_rates: &self.swap_rates,
                expanded_groups: &self.expanded_groups,
                sort_column: self.sort_column,
                sort_direction: self.sort_direction,
            }
        }
    }

    const EVERY_PROCESS: [usize; 4] = [0, 1, 2, 3];

    #[test]
    fn without_grouping_every_matching_process_is_a_row() {
        let fixture = Fixture::new(GroupBy::None);

        let (groups, rows) = fixture.layout(&[0, 2]).build();

        assert!(groups.is_empty());
        assert_eq!(rows, vec![VisibleRow::Process(0), VisibleRow::Process(2)]);
    }

    #[test]
    fn grouping_by_app_sums_the_members_and_counts_them() {
        let fixture = Fixture::new(GroupBy::App);

        let (groups, rows) = fixture.layout(&EVERY_PROCESS).build();

        let chrome = groups.iter().find(|group| group.label == "chrome").unwrap();
        assert_eq!(
            (
                chrome.process_count,
                chrome.rss,
                chrome.swap,
                chrome.cpu_percent
            ),
            (2, 150, 400, 3.0)
        );
        assert_eq!(groups.len(), 3);
        assert_eq!(rows.len(), 3, "collapsed groups show no members");
    }

    #[test]
    fn groups_follow_the_sort_column_and_direction() {
        let mut fixture = Fixture::new(GroupBy::App);
        fixture.processes[2].swap = 900;

        let (groups, _) = fixture.layout(&EVERY_PROCESS).build();
        let by_swap: Vec<_> = groups.iter().map(|group| group.label.as_str()).collect();
        assert_eq!(by_swap, vec!["insync", "chrome", "bash"]);

        fixture.sort_direction = SortDirection::Asc;
        let (groups, _) = fixture.layout(&EVERY_PROCESS).build();
        let ascending: Vec<_> = groups.iter().map(|group| group.label.as_str()).collect();
        assert_eq!(ascending, vec!["bash", "chrome", "insync"]);
    }

    #[rstest]
    #[case::name(SortColumn::Name, SortDirection::Asc, vec!["bash", "chrome", "insync"])]
    #[case::pid_lowest_member(SortColumn::Pid, SortDirection::Asc, vec!["chrome", "insync", "bash"])]
    #[case::rss(SortColumn::Rss, SortDirection::Desc, vec!["chrome", "insync", "bash"])]
    fn groups_sort_by_the_aggregate_of_the_column(
        #[case] column: SortColumn,
        #[case] direction: SortDirection,
        #[case] expected: Vec<&str>,
    ) {
        let mut fixture = Fixture::new(GroupBy::App);
        fixture.sort_column = column;
        fixture.sort_direction = direction;

        let (groups, _) = fixture.layout(&EVERY_PROCESS).build();

        let labels: Vec<_> = groups.iter().map(|group| group.label.as_str()).collect();
        assert_eq!(labels, expected);
    }

    #[test]
    fn groups_sort_by_summed_rate_with_unknown_rates_last() {
        let mut fixture = Fixture::new(GroupBy::App);
        fixture.sort_column = SortColumn::SwapRate;
        fixture.swap_rates = HashMap::from([(1, 10.0), (2, 5.0), (3, 100.0)]);

        let (groups, _) = fixture.layout(&EVERY_PROCESS).build();

        let ranked: Vec<_> = groups
            .iter()
            .map(|group| (group.label.as_str(), group.swap_rate))
            .collect();
        assert_eq!(
            ranked,
            vec![
                ("insync", Some(100.0)),
                ("chrome", Some(15.0)),
                ("bash", None)
            ]
        );
    }

    #[test]
    fn an_expanded_group_lists_its_members_in_the_order_given() {
        let mut fixture = Fixture::new(GroupBy::App);
        fixture.expanded_groups.insert("chrome".into());

        let (groups, rows) = fixture.layout(&EVERY_PROCESS).build();

        let chrome = groups
            .iter()
            .position(|group| group.label == "chrome")
            .unwrap();
        let at = rows
            .iter()
            .position(|row| *row == VisibleRow::Group(chrome))
            .unwrap();
        assert_eq!(
            &rows[at..at + 3],
            &[
                VisibleRow::Group(chrome),
                VisibleRow::Process(0),
                VisibleRow::Process(1)
            ]
        );
        assert!(groups[chrome].expanded);
    }

    #[test]
    fn grouping_by_user_uses_the_owner() {
        let fixture = Fixture::new(GroupBy::User);

        let (groups, _) = fixture.layout(&EVERY_PROCESS).build();

        let ana = groups.iter().find(|group| group.key == "ana").unwrap();
        assert_eq!(ana.process_count, 2);
        assert_eq!(groups.len(), 3);
    }

    #[test]
    fn grouping_by_cgroup_labels_the_unit_and_gathers_unreadable_ones() {
        let fixture = Fixture::new(GroupBy::Cgroup);

        let (groups, _) = fixture.layout(&EVERY_PROCESS).build();

        let labels: Vec<_> = groups.iter().map(|group| group.label.as_str()).collect();
        assert!(labels.contains(&"ssh.service"), "{labels:?}");
        let unknown = groups
            .iter()
            .find(|group| group.label == "(unknown)")
            .unwrap();
        assert_eq!(unknown.process_count, 3);
        assert_eq!(unknown.key, "(unknown)");
    }

    #[test]
    fn a_blank_user_is_grouped_as_unknown() {
        let mut fixture = Fixture::new(GroupBy::User);
        fixture.processes[0].user = String::new();

        let (groups, _) = fixture.layout(&EVERY_PROCESS).build();

        assert!(groups.iter().any(|group| group.key == "?"));
    }

    #[test]
    fn groups_cover_only_the_processes_that_matched() {
        let fixture = Fixture::new(GroupBy::App);

        let (groups, _) = fixture.layout(&[1]).build();

        assert_eq!(groups.len(), 1);
        assert_eq!((groups[0].process_count, groups[0].swap), (1, 100));
    }

    #[test]
    fn the_summary_counts_rows_and_totals_their_swap() {
        let fixture = Fixture::new(GroupBy::None);

        let summary = fixture.layout(&[0, 2, 3]).summarize(0);

        assert_eq!(
            (
                summary.process_count,
                summary.group_count,
                summary.total_swap
            ),
            (3, 0, 700)
        );
    }
}
