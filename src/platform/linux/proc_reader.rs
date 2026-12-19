use std::collections::HashMap;
use std::time::Instant;

use crate::platform::ProcessRow;

/// Fields extracted from `/proc/{pid}/status`.
#[derive(Debug, PartialEq)]
struct StatusInfo {
    name: String,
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

    pub fn collect(&mut self) -> Vec<ProcessRow> {
        let now = Instant::now();
        let delta_secs = now.duration_since(self.prev_time).as_secs_f64();

        let mut rows = Vec::new();
        let mut new_ticks: HashMap<u32, u64> = HashMap::new();

        let entries = match std::fs::read_dir("/proc") {
            Ok(entries) => entries,
            Err(_) => return rows,
        };

        for entry in entries.flatten() {
            let file_name = entry.file_name();
            let name_str = file_name.to_string_lossy();
            let pid: u32 = match name_str.parse() {
                Ok(pid) => pid,
                Err(_) => continue,
            };

            let status_path = format!("/proc/{pid}/status");
            let status_content = match std::fs::read_to_string(&status_path) {
                Ok(content) => content,
                Err(_) => continue,
            };

            let status_info = match parse_status(&status_content) {
                Some(status_info) => status_info,
                None => continue,
            };

            if is_kernel_thread(&status_info.name) {
                continue;
            }

            let stat_path = format!("/proc/{pid}/stat");
            let stat_content = match std::fs::read_to_string(&stat_path) {
                Ok(content) => content,
                Err(_) => continue,
            };

            let ticks = parse_stat_cpu_ticks(&stat_content).unwrap_or(0);
            let (state, threads) = parse_stat_threads(&stat_content).unwrap_or(('?', 1));
            new_ticks.insert(pid, ticks);

            let cpu_pct = if delta_secs > 0.0 {
                if let Some(&previous_ticks) = self.prev_ticks.get(&pid) {
                    let delta_ticks = ticks.saturating_sub(previous_ticks) as f64;
                    (delta_ticks / self.clock_ticks / delta_secs * 100.0) as f32
                } else {
                    0.0
                }
            } else {
                0.0
            };

            let user = self.resolve_user(status_info.uid);
            let exe_path = std::fs::read_link(format!("/proc/{pid}/exe"))
                .ok()
                .map(|exe| exe.to_string_lossy().to_string());

            rows.push(ProcessRow {
                pid,
                name: status_info.name,
                exe_path,
                user,
                rss: status_info.rss,
                swap: status_info.swap,
                cpu_pct,
                threads: threads as u32,
                status: state,
            });
        }

        self.prev_ticks = new_ticks;
        self.prev_time = now;

        rows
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

fn is_kernel_thread(name: &str) -> bool {
    name.starts_with('[') && name.ends_with(']')
}

fn parse_status(content: &str) -> Option<StatusInfo> {
    let mut name: Option<String> = None;
    let mut uid: Option<u32> = None;
    let mut rss: u64 = 0;
    let mut swap: u64 = 0;

    for line in content.lines() {
        if let Some(value) = line.strip_prefix("Name:\t") {
            name = Some(value.to_string());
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

    // ── parse_status tests ────────────────────────────────────────────────────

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
        let status_info = parse_status(content).unwrap();
        assert_eq!(status_info.name, "firefox");
        assert_eq!(status_info.uid, 1000);
        assert_eq!(status_info.rss, 524288 * 1024);
        assert_eq!(status_info.swap, 131072 * 1024);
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

    #[test]
    fn parse_status_handles_kernel_thread_without_vm_fields() {
        let content = "\
Name:\t[kworker/0:0]
State:\tI (idle)
Pid:\t42
Uid:\t0\t0\t0\t0
Gid:\t0\t0\t0\t0
Threads:\t1
";
        let status_info = parse_status(content).unwrap();
        assert_eq!(status_info.name, "[kworker/0:0]");
        assert_eq!(status_info.uid, 0);
        assert_eq!(status_info.rss, 0);
        assert_eq!(status_info.swap, 0);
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
        let status_info = parse_status(content).unwrap();
        assert_eq!(status_info.swap, 0);
    }

    // ── parse_stat_cpu_ticks tests ────────────────────────────────────────────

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

    #[test]
    fn kernel_thread_filter_matches_bracketed_names() {
        assert!(is_kernel_thread("[kworker/0:0]"));
        assert!(is_kernel_thread("[migration/0]"));
        assert!(is_kernel_thread("[kswapd0]"));
    }

    #[test]
    fn kernel_thread_filter_rejects_regular_processes() {
        assert!(!is_kernel_thread("firefox"));
        assert!(!is_kernel_thread("kswapd0"));
        assert!(!is_kernel_thread("[incomplete"));
        assert!(!is_kernel_thread("trailing]"));
    }

    // ── parse_stat_threads tests ────────────────────────────────────────────

    #[test]
    fn parse_stat_threads_extracts_state_and_num_threads() {
        let content = "1234 (firefox) S 1000 1234 1234 0 -1 4194304 \
                       1000 0 100 0 54321 12345 0 0 20 0 4 0 1000 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0";
        let (state, threads) = parse_stat_threads(content).unwrap();
        assert_eq!(state, 'S');
        assert_eq!(threads, 4);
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
                let status_info = parse_status(&content);
                prop_assert!(status_info.is_some(), "parse_status returned None for valid input");
                let status_info = status_info.unwrap();
                prop_assert_eq!(&status_info.name, &name);
                prop_assert_eq!(status_info.uid, uid);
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
