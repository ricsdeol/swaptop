pub(crate) mod create_swap;
mod inactive_cache;
mod proc_reader;
mod swap_syscalls;

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

use sysinfo::System;

use super::swap_discovery::{discover_inactive_swap_files, has_swap_magic};
use super::{
    Capabilities, CreateSwapJob, CreateSwapRequest, PlatformError, PlatformProvider, ProcessRow,
    Result, SwapDevice, SwapInfo, SwapKind, error::SignalRefused,
};
use inactive_cache::InactiveDeviceCache;
use proc_reader::ProcReader;

const LINUX_SCAN_DIRS: &[(&str, &[&str])] = &[
    ("/", &["swap*", "*.swap", "*.img"]),
    ("/var", &["swap*", "*.swap"]),
    ("/mnt", &["swap*", "*.swap"]),
];

const INACTIVE_DISCOVERY_INTERVAL: Duration = Duration::from_secs(15);

pub struct LinuxBackend {
    sys: System,
    proc_reader: ProcReader,
    inactive_devices: InactiveDeviceCache,
}

impl LinuxBackend {
    pub fn new() -> Result<Self> {
        Ok(Self {
            sys: System::new()?,
            proc_reader: ProcReader::new(),
            inactive_devices: InactiveDeviceCache::new(INACTIVE_DISCOVERY_INTERVAL),
        })
    }
}

impl PlatformProvider for LinuxBackend {
    fn system_ram(&mut self) -> Result<SwapInfo> {
        self.sys.refresh_memory();
        Ok(SwapInfo::new(
            self.sys.total_memory(),
            self.sys.used_memory(),
        ))
    }

    fn system_swap(&mut self) -> Result<SwapInfo> {
        self.sys.refresh_memory();
        Ok(SwapInfo::new(self.sys.total_swap(), self.sys.used_swap()))
    }

    fn swap_devices(&mut self) -> Result<Vec<SwapDevice>> {
        let content = std::fs::read_to_string("/proc/swaps")?;
        let mut devices = parse_proc_swaps(&content);

        let active_paths: std::collections::HashSet<PathBuf> = devices
            .iter()
            .flat_map(|device| {
                let canonical = std::fs::canonicalize(&device.path).ok();
                std::iter::once(device.path.clone()).chain(canonical)
            })
            .collect();

        let inactive = self
            .inactive_devices
            .devices(Instant::now(), || discover_inactive_devices(&active_paths));
        devices.extend(still_inactive(inactive, &active_paths));

        Ok(devices)
    }

    fn process_list(&mut self) -> Result<Vec<ProcessRow>> {
        Ok(self.proc_reader.collect())
    }

    fn swap_on(&self, device: &Path, priority: Option<i16>) -> Result<()> {
        swap_syscalls::swapon(device, swap_syscalls::swapon_flags(priority))
            .map_err(PlatformError::Swapon)
    }

    fn swap_off(&self, device: &Path) -> Result<()> {
        swap_syscalls::swapoff(device).map_err(PlatformError::Swapoff)
    }

    fn swap_reset(&self, device: &Path, priority: Option<i16>) -> Result<()> {
        self.swap_off(device)?;
        // Blocking is fine here: the bridge owns a dedicated std::thread.
        std::thread::sleep(std::time::Duration::from_millis(100));
        self.swap_on(device, priority)
    }

    fn kill_process(&self, pid: u32) -> Result<()> {
        use nix::sys::signal::{Signal, kill};
        let target = signal_target(pid)?;
        kill(target, Signal::SIGTERM).map_err(|errno| PlatformError::Kill(errno.into()))
    }

    fn capabilities(&self) -> Capabilities {
        Capabilities {
            can_swap_on: true,
            has_per_process: true,
        }
    }

    fn invalidate_device_cache(&self) {
        self.inactive_devices.invalidate();
    }

    fn prepare_create_swap(&self, request: CreateSwapRequest) -> CreateSwapJob {
        let devices_changed = self.inactive_devices.invalidation_flag();
        Box::new(move |report| {
            create_swap::run_create_swap_steps(request, report);
            devices_changed.store(true, Ordering::Release);
        })
    }
}

/// A cached device may have been activated outside swaptop since the last scan.
fn still_inactive<'a>(
    cached: &'a [SwapDevice],
    active_paths: &'a HashSet<PathBuf>,
) -> impl Iterator<Item = SwapDevice> + 'a {
    cached
        .iter()
        .filter(|device| !active_paths.contains(&device.path))
        .cloned()
}

/// Swap files and swap-formatted block devices that `/proc/swaps` does not list.
fn discover_inactive_devices(active_paths: &HashSet<PathBuf>) -> Vec<SwapDevice> {
    let mut devices = discover_inactive_swap_files(active_paths, LINUX_SCAN_DIRS);
    if let Ok(entries) = std::fs::read_dir("/dev/") {
        for entry in entries.filter_map(|entry| entry.ok()) {
            let path = entry.path();
            if active_paths.contains(&path) {
                continue;
            }
            if let Some(device) = probe_swap_device(&path) {
                devices.push(device);
            }
        }
    }
    devices
}

// ── Parsing ───────────────────────────────────────────────────────────────────

/// Parse the contents of `/proc/swaps` into a list of `SwapDevice`s.
///
/// Exposed as `pub(crate)` so it can be unit-tested without touching the
/// filesystem or requiring a real `LinuxBackend`.
pub(crate) fn parse_proc_swaps(content: &str) -> Vec<SwapDevice> {
    content
        .lines()
        .skip(1)
        .filter_map(parse_swap_line)
        .collect()
}

fn parse_swap_line(line: &str) -> Option<SwapDevice> {
    let mut parts = line.split_whitespace();
    let raw_path = parts.next()?;
    let type_str = parts.next()?;
    let total = kilobytes_to_bytes(parts.next()?)?;
    let used = kilobytes_to_bytes(parts.next()?)?;
    let priority = parts.next()?.parse::<i16>().ok()?;

    let path = PathBuf::from(raw_path);
    let kind = if raw_path.contains("zram") {
        SwapKind::Zram
    } else {
        match type_str {
            "partition" => SwapKind::Partition,
            _ => SwapKind::File,
        }
    };

    Some(SwapDevice {
        path,
        total,
        used,
        priority,
        kind,
        active: true,
    })
}

/// A size the kernel could never report (beyond `u64` bytes) drops the whole line.
fn kilobytes_to_bytes(field: &str) -> Option<u64> {
    field.parse::<u64>().ok()?.checked_mul(1024)
}

/// Check if `path` is a block device with swap magic header.
/// Returns `None` silently on any I/O or permission error.
fn probe_swap_device(path: &Path) -> Option<SwapDevice> {
    if !is_block_device(path) {
        return None;
    }
    let mut file = std::fs::File::open(path).ok()?;
    if !has_swap_magic(&mut file).ok()? {
        return None;
    }
    // `metadata().len()` returns 0 for block devices on Linux, so ask the open fd.
    let size = block_device_size(&file)?;
    Some(SwapDevice {
        path: path.to_path_buf(),
        total: size,
        used: 0,
        priority: 0,
        kind: SwapKind::Partition,
        active: false,
    })
}

/// Size in bytes of the open device. For a block device the kernel reports its capacity
/// as the end offset, the same value `BLKGETSIZE64` returns.
fn block_device_size(file: &std::fs::File) -> Option<u64> {
    use std::io::{Seek, SeekFrom};
    let mut handle = file;
    handle.seek(SeekFrom::End(0)).ok()
}

fn signal_target(pid: u32) -> std::result::Result<nix::unistd::Pid, SignalRefused> {
    let raw_pid = i32::try_from(pid).map_err(|_| SignalRefused::OutOfRange(pid))?;
    match raw_pid {
        0 => Err(SignalRefused::ProcessGroup),
        1 => Err(SignalRefused::Init),
        _ if pid == std::process::id() => Err(SignalRefused::Swaptop),
        _ => Ok(nix::unistd::Pid::from_raw(raw_pid)),
    }
}

fn is_block_device(path: &Path) -> bool {
    use nix::sys::stat::SFlag;
    nix::sys::stat::stat(path)
        .map(|file_stat| {
            SFlag::from_bits_truncate(file_stat.st_mode) & SFlag::S_IFMT == SFlag::S_IFBLK
        })
        .unwrap_or(false)
}

// ── Tests ─────────────────────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::TempDir;
    use rstest::rstest;

    #[rstest]
    #[case::empty(0)]
    #[case::one_page(4096)]
    #[case::odd_size(12_345)]
    fn block_device_size_reports_the_file_length(#[case] length: u64) {
        let temp_dir = TempDir::new();
        let path = temp_dir.join("device.img");
        std::fs::File::create(&path)
            .unwrap()
            .set_len(length)
            .unwrap();
        let file = std::fs::File::open(&path).unwrap();

        assert_eq!(block_device_size(&file), Some(length));
    }

    #[rstest]
    #[case::process_group(0, SignalRefused::ProcessGroup)]
    #[case::init(1, SignalRefused::Init)]
    #[case::first_negative_as_i32(2_147_483_648, SignalRefused::OutOfRange(2_147_483_648))]
    #[case::max(u32::MAX, SignalRefused::OutOfRange(u32::MAX))]
    fn signal_target_refuses_dangerous_pids(#[case] pid: u32, #[case] expected: SignalRefused) {
        assert_eq!(signal_target(pid), Err(expected));
    }

    #[test]
    fn signal_target_refuses_swaptop_itself() {
        assert_eq!(
            signal_target(std::process::id()),
            Err(SignalRefused::Swaptop)
        );
    }

    #[test]
    fn signal_target_accepts_an_ordinary_pid() {
        assert_eq!(signal_target(1234), Ok(nix::unistd::Pid::from_raw(1234)));
    }

    fn cached_device(path: &str) -> SwapDevice {
        SwapDevice {
            path: PathBuf::from(path),
            total: 4096,
            used: 0,
            priority: 0,
            kind: SwapKind::Partition,
            active: false,
        }
    }

    #[test]
    fn cached_device_that_became_active_is_not_listed_twice() {
        let cached = [cached_device("/dev/sda3"), cached_device("/dev/sdb1")];
        let active_paths: HashSet<PathBuf> = [PathBuf::from("/dev/sda3")].into_iter().collect();

        let remaining: Vec<PathBuf> = still_inactive(&cached, &active_paths)
            .map(|device| device.path)
            .collect();

        assert_eq!(remaining, vec![PathBuf::from("/dev/sdb1")]);
    }

    #[test]
    fn finished_create_swap_job_invalidates_the_inactive_device_cache() {
        let directory = TempDir::new();
        let backend = LinuxBackend::new().unwrap();
        let devices_changed = backend.inactive_devices.invalidation_flag();
        // The parent directory does not exist, so the job stops at step 0, before any command.
        let job = backend.prepare_create_swap(CreateSwapRequest {
            path: directory.join("missing_parent").join("swapfile"),
            size_bytes: 4096,
            priority: crate::platform::SwapPriority::try_from(-1).unwrap(),
            plan: crate::platform::CreateSwapPlan::Full {
                activate_after: false,
            },
        });
        assert!(!devices_changed.load(Ordering::Acquire));

        job(&mut |_progress| {});

        assert!(devices_changed.load(Ordering::Acquire));
    }

    const HEADER: &str = "Filename\t\t\t\tType\t\tSize\t\tUsed\t\tPriority\n";

    #[test]
    fn parse_returns_empty_for_header_only() {
        let devices = parse_proc_swaps(HEADER);
        assert!(devices.is_empty());
    }

    #[test]
    fn parse_returns_empty_for_blank_content() {
        assert!(parse_proc_swaps("").is_empty());
    }

    #[test]
    fn parse_detects_partition_kind() {
        let content = format!("{HEADER}/dev/sda2\t\tpartition\t4194300\t102400\t-1\n");
        let devices = parse_proc_swaps(&content);
        assert_eq!(devices.len(), 1);
        assert!(matches!(devices[0].kind, SwapKind::Partition));
        assert_eq!(devices[0].priority, -1);
    }

    #[test]
    fn parse_converts_kilobytes_to_bytes() {
        let content = format!("{HEADER}/swapfile\t\tfile\t2097152\t512000\t0\n");
        let devices = parse_proc_swaps(&content);
        assert_eq!(devices[0].total, 2_097_152 * 1024);
        assert_eq!(devices[0].used, 512_000 * 1024);
    }

    #[test]
    fn parse_detects_zram_kind() {
        let content = format!("{HEADER}/dev/zram0\t\tpartition\t524284\t0\t100\n");
        let devices = parse_proc_swaps(&content);
        assert_eq!(devices.len(), 1);
        assert!(matches!(devices[0].kind, SwapKind::Zram));
    }

    #[test]
    fn parse_detects_file_kind() {
        let content = format!("{HEADER}/swapfile\t\tfile\t1048572\t0\t0\n");
        let devices = parse_proc_swaps(&content);
        assert!(matches!(devices[0].kind, SwapKind::File));
    }

    #[test]
    fn parse_skips_malformed_lines() {
        let content = format!("{HEADER}bad line here\n");
        assert!(parse_proc_swaps(&content).is_empty());
    }

    #[test]
    fn parse_handles_multiple_devices() {
        let content = format!(
            "{HEADER}\
             /dev/sda2\t\tpartition\t4194300\t102400\t-1\n\
             /swapfile\t\tfile\t2097152\t0\t0\n\
             /dev/zram0\t\tpartition\t524284\t200000\t100\n"
        );
        let devices = parse_proc_swaps(&content);
        assert_eq!(devices.len(), 3);
    }

    #[rstest]
    #[case::total(format!("/swapfile file {} 0 -1", u64::MAX / 1024 + 1))]
    #[case::used(format!("/swapfile file 4 {} -1", u64::MAX / 1024 + 1))]
    fn parse_drops_a_line_whose_size_overflows_bytes(#[case] line: String) {
        assert!(parse_proc_swaps(&format!("{HEADER}{line}\n")).is_empty());
    }

    #[test]
    fn parse_keeps_the_largest_size_that_fits_in_bytes() {
        let content = format!("{HEADER}/swapfile file {} 0 -1\n", u64::MAX / 1024);
        assert_eq!(
            parse_proc_swaps(&content)[0].total,
            18_446_744_073_709_550_592
        );
    }

    mod proptests {
        use super::*;
        use proptest::prelude::*;

        proptest! {
            #[test]
            fn any_size_in_kilobytes_never_panics(
                total_kb in any::<u64>(),
                used_kb in any::<u64>(),
            ) {
                let content = format!("{HEADER}/swapfile file {total_kb} {used_kb} -1\n");
                let devices = parse_proc_swaps(&content);
                let fits = total_kb <= u64::MAX / 1024 && used_kb <= u64::MAX / 1024;
                prop_assert_eq!(devices.len(), usize::from(fits));
            }

            #[test]
            fn valid_line_always_produces_device(
                total_kb in 1_u64..10_000_000u64,
                used_kb in 0_u64..10_000_000u64,
                priority in -100_i16..100i16,
            ) {
                let used_kb = used_kb.min(total_kb);
                let line = format!("/dev/sda2\t\tpartition\t{total_kb}\t{used_kb}\t{priority}\n");
                let content = format!("{HEADER}{line}");
                let devices = parse_proc_swaps(&content);
                prop_assert_eq!(devices.len(), 1);
            }

            #[test]
            fn malformed_lines_never_panic(line in ".*") {
                let content = format!("{HEADER}{line}\n");
                let _ = parse_proc_swaps(&content);
            }

            #[test]
            fn parsed_bytes_are_kb_times_1024(
                total_kb in 1_u64..10_000_000u64,
                used_kb in 0_u64..10_000_000u64,
            ) {
                let used_kb = used_kb.min(total_kb);
                let line = format!("/dev/sda2\t\tpartition\t{total_kb}\t{used_kb}\t-1\n");
                let content = format!("{HEADER}{line}");
                let devices = parse_proc_swaps(&content);
                prop_assert_eq!(devices.len(), 1);
                prop_assert_eq!(devices[0].total, total_kb * 1024);
                prop_assert_eq!(devices[0].used,  used_kb  * 1024);
            }
        }
    }
}
