use std::collections::HashMap;
use std::time::Instant;

use crate::platform::ProcessRow;

/// Fields extracted from `/proc/{pid}/status`.
#[derive(Debug, PartialEq)]
struct StatusInfo {
    name: String,
    parent_pid: u32,
    uid: u32,
    rss: u64,
    swap: u64,
}

pub struct ProcReader {
    prev_ticks: HashMap<u32, u64>,
    prev_time: Instant,
    uid_cache: HashMap<u32, String>,
    clock_ticks: f64,
}

impl ProcReader {
    pub fn new() -> Self {
        let clock_ticks = nix::unistd::sysconf(nix::unistd::SysconfVar::CLK_TCK)
            .ok()
            .flatten()
            .unwrap_or(100) as f64;
        Self {
            prev_ticks: HashMap::new(),
            prev_time: Instant::now(),
            uid_cache: HashMap::new(),
            clock_ticks,
        }
    }

    /// `include_cgroups` adds one `/proc/<pid>/cgroup` read per process, so it stays off
    /// unless the cgroup grouping is showing.
    pub fn collect(&mut self, include_cgroups: bool) -> Vec<ProcessRow> {
        let now = Instant::now();
        let elapsed_secs = now.duration_since(self.prev_time).as_secs_f64();

        let Ok(entries) = std::fs::read_dir("/proc") else {
            return Vec::new();
        };

        let mut rows = Vec::new();
        let mut sampled_ticks: HashMap<u32, u64> = HashMap::new();
        for pid in entries.flatten().filter_map(|entry| pid_of(&entry)) {
            if let Some((row, ticks)) = self.read_process(pid, elapsed_secs, include_cgroups) {
                sampled_ticks.insert(pid, ticks);
                rows.push(row);
            }
        }

        self.prev_ticks = sampled_ticks;
        self.prev_time = now;

        rows
    }

    /// The row of one process and its cumulative CPU ticks, or `None` when it vanished
    /// mid-read, is a kernel thread or has an unreadable `/proc` entry.
    fn read_process(
        &mut self,
        pid: u32,
        elapsed_secs: f64,
        include_cgroups: bool,
    ) -> Option<(ProcessRow, u64)> {
        let status = parse_status(&read_proc_file(pid, "status")?)?;
        if is_kernel_thread(pid, status.parent_pid) {
            return None;
        }

        let stat_content = read_proc_file(pid, "stat")?;
        let ticks = parse_stat_cpu_ticks(&stat_content).unwrap_or(0);
        let (state, threads) = parse_stat_threads(&stat_content).unwrap_or(('?', 1));

        let row = ProcessRow {
            pid,
            name: status.name,
            exe_path: read_exe_path(pid),
            user: self.resolve_user(status.uid),
            rss: status.rss,
            swap: status.swap,
            cpu_percent: self.cpu_percent(pid, ticks, elapsed_secs),
            threads: u32::try_from(threads).unwrap_or(u32::MAX),
            status: state,
            start_time: parse_stat_start_time(&stat_content).unwrap_or(0),
            cgroup: include_cgroups
                .then(|| read_proc_file(pid, "cgroup").and_then(|content| parse_cgroup(&content)))
                .flatten(),
            oom_score: read_proc_file(pid, "oom_score")
                .and_then(|content| content.trim().parse().ok()),
        };
        Some((row, ticks))
    }

    /// CPU use since the previous collection; a process first seen now has no baseline.
    fn cpu_percent(&self, pid: u32, ticks: u64, elapsed_secs: f64) -> f32 {
        let Some(&previous_ticks) = self.prev_ticks.get(&pid) else {
            return 0.0;
        };
        if elapsed_secs <= 0.0 {
            return 0.0;
        }
        let delta_ticks = ticks.saturating_sub(previous_ticks) as f64;
        #[expect(
            clippy::cast_possible_truncation,
            reason = "a CPU percentage needs no more than f32 precision"
        )]
        let percent = (delta_ticks / self.clock_ticks / elapsed_secs * 100.0) as f32;
        percent
    }

    fn resolve_user(&mut self, uid: u32) -> String {
        if let Some(name) = self.uid_cache.get(&uid) {
            return name.clone();
        }
        let name = nix::unistd::User::from_uid(nix::unistd::Uid::from_raw(uid))
            .ok()
            .flatten()
            .map(|user| user.name)
            .unwrap_or_default();
        self.uid_cache.insert(uid, name.clone());
        name
    }
}

impl Default for ProcReader {
    fn default() -> Self {
        Self::new()
    }
}

fn pid_of(entry: &std::fs::DirEntry) -> Option<u32> {
    entry.file_name().to_string_lossy().parse().ok()
}

fn read_proc_file(pid: u32, file: &str) -> Option<String> {
    std::fs::read_to_string(format!("/proc/{pid}/{file}")).ok()
}

fn read_exe_path(pid: u32) -> Option<String> {
    std::fs::read_link(format!("/proc/{pid}/exe"))
        .ok()
        .map(|exe| exe.to_string_lossy().to_string())
}

/// The path of the process's cgroup: the unified (v2) `0::` entry, else the systemd
/// named hierarchy of a v1 or hybrid host.
fn parse_cgroup(content: &str) -> Option<String> {
    let path_of = |prefix: &str| {
        content
            .lines()
            .find_map(|line| line.strip_prefix(prefix))
            .map(str::to_string)
    };
    path_of("0::").or_else(|| {
        content
            .lines()
            .filter_map(|line| line.splitn(3, ':').nth(2).zip(line.split(':').nth(1)))
            .find(|(_, controllers)| *controllers == "name=systemd")
            .map(|(path, _)| path.to_string())
    })
}

const KTHREADD_PID: u32 = 2;

/// Kernel threads are `kthreadd` (pid 2) and its children. Their `Name:` in
/// `/proc/<pid>/status` carries no brackets, unlike `ps` output.
fn is_kernel_thread(pid: u32, parent_pid: u32) -> bool {
    pid == KTHREADD_PID || parent_pid == KTHREADD_PID
}

fn parse_status(content: &str) -> Option<StatusInfo> {
    let mut name: Option<String> = None;
    let mut parent_pid: u32 = 0;
    let mut uid: Option<u32> = None;
    let mut rss: u64 = 0;
    let mut swap: u64 = 0;

    for line in content.lines() {
        if let Some(value) = line.strip_prefix("Name:\t") {
            name = Some(value.to_string());
        } else if let Some(value) = line.strip_prefix("PPid:\t") {
            parent_pid = value.trim().parse().unwrap_or(0);
        } else if let Some(value) = line.strip_prefix("Uid:\t") {
            uid = value.split_whitespace().next()?.parse().ok();
        } else if let Some(value) = line.strip_prefix("VmRSS:") {
            rss = parse_kb_value(value);
        } else if let Some(value) = line.strip_prefix("VmSwap:") {
            swap = parse_kb_value(value);
        }
    }

    Some(StatusInfo {
        name: name?,
        parent_pid,
        uid: uid?,
        rss,
        swap,
    })
}

fn parse_kb_value(text: &str) -> u64 {
    text.split_whitespace()
        .next()
        .and_then(|amount| amount.parse::<u64>().ok())
        .unwrap_or(0)
        * 1024
}

fn parse_stat_cpu_ticks(content: &str) -> Option<u64> {
    let after_comm = content.rfind(')')? + 1;
    let fields: Vec<&str> = content[after_comm..].split_whitespace().collect();
    let user_ticks: u64 = fields.get(11)?.parse().ok()?;
    let system_ticks: u64 = fields.get(12)?.parse().ok()?;
    Some(user_ticks + system_ticks)
}

/// Clock ticks after boot at which the process started (field 22): with the pid it
/// tells a process from a later one that reused the pid.
fn parse_stat_start_time(content: &str) -> Option<u64> {
    let after_comm = content.rfind(')')? + 1;
    content[after_comm..]
        .split_whitespace()
        .nth(19)?
        .parse()
        .ok()
}

fn parse_stat_threads(content: &str) -> Option<(char, u64)> {
    let after_comm = content.rfind(')')? + 1;
    let fields: Vec<&str> = content[after_comm..].split_whitespace().collect();
    let state = fields.first()?.chars().next()?;
    let thread_count = fields.get(17)?.parse().ok()?;
    Some((state, thread_count))
}

#[cfg(test)]
mod tests {
    use super::*;
    use rstest::rstest;

    fn reader_with_baseline(pid: u32, ticks: u64) -> ProcReader {
        let mut reader = ProcReader::new();
        reader.clock_ticks = 100.0;
        reader.prev_ticks.insert(pid, ticks);
        reader
    }

    #[test]
    fn cpu_percent_is_the_tick_delta_over_the_elapsed_time() {
        let reader = reader_with_baseline(7, 100);

        assert_eq!(reader.cpu_percent(7, 200, 2.0), 50.0);
    }

    #[test]
    fn cpu_percent_is_zero_for_a_process_without_a_baseline() {
        let reader = reader_with_baseline(7, 100);

        assert_eq!(reader.cpu_percent(8, 200, 2.0), 0.0);
    }

    #[test]
    fn cpu_percent_is_zero_when_no_time_elapsed() {
        let reader = reader_with_baseline(7, 100);

        assert_eq!(reader.cpu_percent(7, 200, 0.0), 0.0);
    }

    #[test]
    fn cpu_percent_ignores_a_tick_counter_that_went_backwards() {
        let reader = reader_with_baseline(7, 500);

        assert_eq!(reader.cpu_percent(7, 100, 1.0), 0.0);
    }

    #[test]
    fn collect_lists_the_running_test_process_and_remembers_its_ticks() {
        let mut reader = ProcReader::new();

        let rows = reader.collect(false);

        let own_pid = std::process::id();
        assert!(rows.iter().any(|row| row.pid == own_pid));
        assert!(reader.prev_ticks.contains_key(&own_pid));
    }

    #[test]
    fn collect_reads_cgroups_only_when_asked() {
        let own_pid = std::process::id();
        let mut reader = ProcReader::new();

        let without = reader.collect(false);
        let with = reader.collect(true);

        let find = |rows: &[ProcessRow]| rows.iter().find(|row| row.pid == own_pid).cloned();
        let own_cgroup = std::fs::read_to_string("/proc/self/cgroup")
            .ok()
            .and_then(|content| parse_cgroup(&content));
        assert!(find(&without).unwrap().cgroup.is_none());
        assert_eq!(find(&with).unwrap().cgroup, own_cgroup);
        assert!(find(&with).unwrap().oom_score.is_some());
    }

    #[rstest]
    #[case::unified(
        "0::/user.slice/user-1000.slice/app-gnome-insync-123.scope\n",
        Some("/user.slice/user-1000.slice/app-gnome-insync-123.scope")
    )]
    #[case::root("0::/\n", Some("/"))]
    #[case::hybrid_prefers_unified(
        "12:cpu:/foo\n1:name=systemd:/user.slice/session-2.scope\n0::/user.slice/unified.scope\n",
        Some("/user.slice/unified.scope")
    )]
    #[case::v1_uses_the_systemd_hierarchy(
        "12:cpu:/foo\n1:name=systemd:/system.slice/cron.service\n",
        Some("/system.slice/cron.service")
    )]
    #[case::v1_without_systemd("12:cpu:/foo\n", None)]
    #[case::empty("", None)]
    fn parse_cgroup_picks_the_process_path(#[case] content: &str, #[case] expected: Option<&str>) {
        assert_eq!(parse_cgroup(content).as_deref(), expected);
    }

    #[test]
    fn parse_status_extracts_all_fields() {
        let content = "\
Name:\tfirefox
Umask:\t0022
State:\tS (sleeping)
Tgid:\t1234
Pid:\t1234
Uid:\t1000\t1000\t1000\t1000
Gid:\t1000\t1000\t1000\t1000
VmPeak:\t 3145728 kB
VmSize:\t 2097152 kB
VmRSS:\t  524288 kB
VmSwap:\t  131072 kB
Threads:\t4
";
        let parsed_status = parse_status(content).unwrap();
        assert_eq!(parsed_status.name, "firefox");
        assert_eq!(parsed_status.uid, 1000);
        assert_eq!(parsed_status.rss, 524288 * 1024);
        assert_eq!(parsed_status.swap, 131072 * 1024);
    }

    #[test]
    fn parse_status_returns_none_when_name_missing() {
        let content = "\
Uid:\t1000\t1000\t1000\t1000
VmSize:\t 2097152 kB
VmRSS:\t  524288 kB
VmSwap:\t  131072 kB
";
        assert!(parse_status(content).is_none());
    }

    const KWORKER_STATUS: &str = "\
Name:\tkworker/0:0
Umask:\t0000
State:\tI (idle)
Tgid:\t42
Ngid:\t0
Pid:\t42
PPid:\t2
TracerPid:\t0
Uid:\t0\t0\t0\t0
Gid:\t0\t0\t0\t0
FDSize:\t64
Threads:\t1
";

    const FIREFOX_STATUS: &str = "\
Name:\tfirefox
State:\tS (sleeping)
Tgid:\t1234
Pid:\t1234
PPid:\t1
Uid:\t1000\t1000\t1000\t1000
VmRSS:\t  524288 kB
VmSwap:\t  131072 kB
";

    #[test]
    fn parse_status_handles_kernel_thread_without_vm_fields() {
        let parsed_status = parse_status(KWORKER_STATUS).unwrap();
        assert_eq!(parsed_status.name, "kworker/0:0");
        assert_eq!(parsed_status.parent_pid, 2);
        assert_eq!(parsed_status.uid, 0);
        assert_eq!(parsed_status.rss, 0);
        assert_eq!(parsed_status.swap, 0);
    }

    #[test]
    fn parse_status_defaults_parent_pid_to_zero_when_missing() {
        let content = "Name:\tbash\nUid:\t1000\t1000\t1000\t1000\n";
        assert_eq!(parse_status(content).unwrap().parent_pid, 0);
    }

    #[test]
    fn parse_status_handles_zero_swap() {
        let content = "\
Name:\tbash
Uid:\t1000\t1000\t1000\t1000
VmSize:\t 102400 kB
VmRSS:\t   51200 kB
VmSwap:\t       0 kB
";
        let parsed_status = parse_status(content).unwrap();
        assert_eq!(parsed_status.swap, 0);
    }

    #[test]
    fn parse_stat_extracts_utime_plus_stime() {
        let content = "1234 (firefox) S 1000 1234 1234 0 -1 4194304 \
                       1000 0 100 0 54321 12345 0 0 20 0 4 0 1000 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0";
        let ticks = parse_stat_cpu_ticks(content).unwrap();
        assert_eq!(ticks, 54321 + 12345);
    }

    #[test]
    fn parse_stat_handles_comm_with_spaces() {
        let content = "5678 (Web Content) S 1000 5678 5678 0 -1 4194304 \
                       500 0 50 0 11111 22222 0 0 20 0 1 0 2000 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0";
        let ticks = parse_stat_cpu_ticks(content).unwrap();
        assert_eq!(ticks, 11111 + 22222);
    }

    #[test]
    fn parse_stat_handles_comm_with_parentheses() {
        let content = "9999 (my (app) name) S 1000 9999 9999 0 -1 4194304 \
                       200 0 10 0 100 200 0 0 20 0 1 0 3000 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0";
        let ticks = parse_stat_cpu_ticks(content).unwrap();
        assert_eq!(ticks, 100 + 200);
    }

    #[test]
    fn parse_stat_returns_none_for_garbage() {
        assert!(parse_stat_cpu_ticks("not a stat line").is_none());
    }

    #[rstest]
    #[case::kthreadd_itself(2, 0, true)]
    #[case::kernel_worker(42, 2, true)]
    #[case::init(1, 0, false)]
    #[case::user_process(1234, 1, false)]
    #[case::child_of_ordinary_process(2000, 1999, false)]
    fn kernel_thread_filter_uses_pid_and_parent_pid(
        #[case] pid: u32,
        #[case] parent_pid: u32,
        #[case] expected: bool,
    ) {
        assert_eq!(is_kernel_thread(pid, parent_pid), expected);
    }

    #[test]
    fn realistic_kworker_status_is_filtered_and_firefox_is_kept() {
        let kworker = parse_status(KWORKER_STATUS).unwrap();
        assert!(is_kernel_thread(42, kworker.parent_pid));

        let firefox = parse_status(FIREFOX_STATUS).unwrap();
        assert!(!is_kernel_thread(1234, firefox.parent_pid));
    }

    #[test]
    fn parse_stat_threads_extracts_state_and_num_threads() {
        let content = "1234 (firefox) S 1000 1234 1234 0 -1 4194304 \
                       1000 0 100 0 54321 12345 0 0 20 0 4 0 1000 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0";
        let (state, threads) = parse_stat_threads(content).unwrap();
        assert_eq!(state, 'S');
        assert_eq!(threads, 4);
    }

    #[test]
    fn parse_stat_start_time_reads_field_twenty_two() {
        let content = "1234 (fire fox) S 1000 1234 1234 0 -1 4194304 \
                       1000 0 100 0 54321 12345 0 0 20 0 4 0 987654 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0";
        assert_eq!(parse_stat_start_time(content), Some(987654));
        assert_eq!(parse_stat_start_time("garbage"), None);
    }

    #[test]
    fn parse_stat_threads_returns_none_for_garbage() {
        assert!(parse_stat_threads("not a stat line").is_none());
    }

    mod proptests {
        use super::*;
        use proptest::prelude::*;

        proptest! {
            #[test]
            fn parse_status_extracts_name_and_uid(
                name in "[a-zA-Z_][a-zA-Z0-9_]{0,15}",
                uid in 0_u32..65534u32,
            ) {
                let content = format!(
                    "Name:\t{name}\nUid:\t{uid}\t{uid}\t{uid}\t{uid}\nVmRSS:\t 0 kB\nVmSize:\t 0 kB\nVmSwap:\t 0 kB\n"
                );
                let parsed_status = parse_status(&content);
                prop_assert!(parsed_status.is_some(), "parse_status returned None for valid input");
                let parsed_status = parsed_status.unwrap();
                prop_assert_eq!(&parsed_status.name, &name);
                prop_assert_eq!(parsed_status.uid, uid);
            }

            #[test]
            fn parse_status_never_panics(content in ".*") {
                let _ = parse_status(&content);
            }

            #[test]
            fn parse_stat_sums_utime_and_stime(
                user_ticks in 0_u64..1_000_000u64,
                system_ticks in 0_u64..1_000_000u64,
            ) {
                let content = format!(
                    "1234 (test) S 1000 1234 1234 0 -1 4194304 \
                     1000 0 100 0 {user_ticks} {system_ticks} 0 0 20 0 4 0 1000 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0"
                );
                let result = parse_stat_cpu_ticks(&content);
                prop_assert_eq!(result, Some(user_ticks + system_ticks));
            }
        }
    }
}
