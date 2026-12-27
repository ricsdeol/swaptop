mod atomic_write;
mod boot_origin;
mod compressed_swap;
pub(crate) mod create_swap;
mod fstab_file;
mod inactive_cache;
mod kernel_stats;
mod proc_reader;
mod swap_syscalls;
mod target_inspection;
mod tuning;

use std::collections::HashSet;
use std::ffi::OsStr;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

use sysinfo::System;

use super::fstab;
use super::swap_discovery::{discover_inactive_swap_files, has_swap_magic};
use super::{
    BootOrigins, Capabilities, CreateSwapJob, CreateSwapRequest, KernelMemoryStats, PlatformError,
    PlatformProvider, ProcessRow, Result, SwapDevice, SwapInfo, SwapKind, TargetInspection,
    TunableChange, TuningSnapshot, ZswapStatus, error::SignalRefused,
};
use boot_origin::{SystemdLayout, UnitSourcesCache};
use fstab_file::FstabFile;
use inactive_cache::InactiveDeviceCache;
use proc_reader::ProcReader;
use tuning::TuningPaths;

const LINUX_SCAN_DIRS: &[(&str, &[&str])] = &[
    ("/", &["swap*", "*.swap", "*.img"]),
    ("/var", &["swap*", "*.swap"]),
    ("/mnt", &["swap*", "*.swap"]),
];

const INACTIVE_DISCOVERY_INTERVAL: Duration = Duration::from_secs(15);
const UNIT_SCAN_INTERVAL: Duration = Duration::from_secs(15);

pub struct LinuxBackend {
    sys: System,
    proc_reader: ProcReader,
    inactive_devices: InactiveDeviceCache,
    tuning_paths: TuningPaths,
    page_size: u64,
    fstab: FstabFile,
    systemd_layout: SystemdLayout,
    unit_sources: UnitSourcesCache,
}

const FALLBACK_PAGE_SIZE: u64 = 4096;

impl LinuxBackend {
    pub fn new() -> Result<Self> {
        Ok(Self {
            sys: System::new()?,
            proc_reader: ProcReader::new(),
            inactive_devices: InactiveDeviceCache::new(INACTIVE_DISCOVERY_INTERVAL),
            tuning_paths: TuningPaths::system(),
            page_size: page_size(),
            fstab: FstabFile::new(fstab::SYSTEM_FSTAB.into()),
            systemd_layout: SystemdLayout::system(),
            unit_sources: UnitSourcesCache::new(UNIT_SCAN_INTERVAL),
        })
    }

    /// A backend that edits `path` instead of `/etc/fstab`, so tests never touch the real one.
    #[cfg(test)]
    fn with_fstab_path(path: PathBuf) -> Result<Self> {
        Ok(Self {
            fstab: FstabFile::new(path),
            ..Self::new()?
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
        let content = std::fs::read("/proc/swaps")?;
        let mut devices = parse_proc_swaps(&content);
        for device in devices
            .iter_mut()
            .filter(|device| device.kind == SwapKind::Zram)
        {
            device.compressed = device
                .path
                .file_name()
                .and_then(OsStr::to_str)
                .and_then(|name| {
                    compressed_swap::read_zram(
                        Path::new(compressed_swap::SYS_BLOCK),
                        name,
                        self.page_size,
                    )
                });
        }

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

    fn kernel_memory_stats(&self) -> KernelMemoryStats {
        KernelMemoryStats {
            available: Some(self.sys.available_memory()),
            ..kernel_stats::read()
        }
    }

    fn kernel_release(&self) -> Option<String> {
        System::kernel_version().ok()
    }

    fn zswap_status(&mut self) -> Option<ZswapStatus> {
        compressed_swap::read_zswap(
            Path::new(compressed_swap::ZSWAP_PARAMETERS),
            Path::new(compressed_swap::MEMINFO),
            Path::new(compressed_swap::VMSTAT),
            Path::new(compressed_swap::ZSWAP_DEBUGFS),
        )
    }

    fn process_list(&mut self, include_cgroups: bool) -> Result<Vec<ProcessRow>> {
        Ok(self.proc_reader.collect(include_cgroups))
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

    fn check_swap_file_deletable(&self, path: &Path) -> Result<()> {
        ensure_regular_file(path)
    }

    fn delete_swap_file(&self, path: &Path) -> Result<()> {
        ensure_regular_file(path)?;
        std::fs::remove_file(path)?;
        Ok(())
    }

    fn capabilities(&self) -> Capabilities {
        Capabilities {
            can_swap_on: true,
            has_per_process: true,
        }
    }

    fn boot_origins(&mut self, devices: &[SwapDevice]) -> Option<BootOrigins> {
        let fstab = std::fs::read(self.fstab.path()).ok()?;
        let layout = &self.systemd_layout;
        let sources = self
            .unit_sources
            .sources(Instant::now(), || boot_origin::read_unit_sources(layout));
        Some(boot_origin::origins(devices, &fstab, sources))
    }

    fn persist_swap(&self, path: &Path, priority: Option<i16>) -> Result<()> {
        self.fstab.add(
            &boot_origin::device_key(path),
            priority,
            &boot_origin::resolve_spec,
        )
    }

    fn unpersist_swap(&self, path: &Path) -> Result<()> {
        self.fstab
            .remove(&boot_origin::device_key(path), &boot_origin::resolve_spec)
    }

    fn inspect_swap_target(&self, path: &str) -> TargetInspection {
        let mounts = std::fs::read_to_string("/proc/mounts").unwrap_or_default();
        target_inspection::inspect(path, &mounts)
    }

    fn read_tuning(&self) -> Result<TuningSnapshot> {
        Ok(tuning::read(&self.tuning_paths))
    }

    fn write_tunable(&self, change: TunableChange) -> Result<()> {
        tuning::write(&self.tuning_paths, change)
    }

    fn persist_tunable(&self, change: TunableChange) -> Result<()> {
        tuning::persist(&self.tuning_paths, change)
    }

    fn invalidate_device_cache(&self) {
        self.inactive_devices.invalidate();
    }

    fn prepare_create_swap(&self, request: CreateSwapRequest) -> CreateSwapJob {
        let devices_changed = self.inactive_devices.invalidation_flag();
        Box::new(move |cancel, report| {
            create_swap::run_create_swap_steps(request, cancel, report);
            devices_changed.store(true, Ordering::Release);
        })
    }
}

fn page_size() -> u64 {
    nix::unistd::sysconf(nix::unistd::SysconfVar::PAGE_SIZE)
        .ok()
        .flatten()
        .and_then(|size| u64::try_from(size).ok())
        .unwrap_or(FALLBACK_PAGE_SIZE)
}

/// The delete runs as root on a path chosen from a list that refreshes every second, so
/// anything that is not a plain file (directory, device, symlink) is refused.
fn ensure_regular_file(path: &Path) -> Result<()> {
    let metadata = std::fs::symlink_metadata(path).map_err(|source| PlatformError::Inspect {
        path: path.to_path_buf(),
        source,
    })?;
    if metadata.is_file() {
        Ok(())
    } else {
        Err(PlatformError::NotRegularFile {
            path: path.to_path_buf(),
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

/// Parse the contents of `/proc/swaps` into a list of `SwapDevice`s.
///
/// Exposed as `pub(crate)` so it can be unit-tested without touching the
/// filesystem or requiring a real `LinuxBackend`.
pub(crate) fn parse_proc_swaps(content: &[u8]) -> Vec<SwapDevice> {
    content
        .split(|byte| *byte == b'\n')
        .skip(1)
        .filter_map(parse_swap_line)
        .collect()
}

/// The path is raw bytes with the kernel's octal escapes; the other fields are ASCII.
fn parse_swap_line(line: &[u8]) -> Option<SwapDevice> {
    let mut parts = line
        .split(|byte| byte.is_ascii_whitespace())
        .filter(|field| !field.is_empty());
    let raw_path = decode_octal_escapes(parts.next()?);
    let mut text_field = || std::str::from_utf8(parts.next()?).ok();
    let type_field = text_field()?;
    let total = kilobytes_to_bytes(text_field()?)?;
    let used = kilobytes_to_bytes(text_field()?)?;
    let priority = text_field()?.parse::<i16>().ok()?;

    let kind = if raw_path.windows(4).any(|window| window == b"zram") {
        SwapKind::Zram
    } else {
        match type_field {
            "partition" => SwapKind::Partition,
            _ => SwapKind::File,
        }
    };

    Some(SwapDevice {
        path: PathBuf::from(OsStr::from_bytes(&raw_path)),
        total,
        used,
        priority,
        kind,
        active: true,
        compressed: None,
    })
}

/// The kernel writes space, tab, newline and backslash in `/proc/swaps` paths as `\ooo`.
/// Anything that is not three octal digits fitting a byte stays as written.
fn decode_octal_escapes(field: &[u8]) -> Vec<u8> {
    let mut decoded = Vec::with_capacity(field.len());
    let mut rest = field;
    while let Some((&first, tail)) = rest.split_first() {
        let escaped = (first == b'\\')
            .then(|| tail.get(..3).and_then(octal_byte))
            .flatten();
        match escaped {
            Some(byte) => {
                decoded.push(byte);
                rest = &tail[3..];
            }
            None => {
                decoded.push(first);
                rest = tail;
            }
        }
    }
    decoded
}

fn octal_byte(digits: &[u8]) -> Option<u8> {
    if !digits.iter().all(|digit| (b'0'..=b'7').contains(digit)) {
        return None;
    }
    u8::from_str_radix(std::str::from_utf8(digits).ok()?, 8).ok()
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
    Some(SwapDevice::inactive(
        path.to_path_buf(),
        size,
        SwapKind::Partition,
    ))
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
            compressed: None,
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

    fn backend_with_fstab(content: &str) -> (TempDir, LinuxBackend) {
        let directory = TempDir::new();
        let path = directory.join("fstab");
        std::fs::write(&path, content).unwrap();
        (directory, LinuxBackend::with_fstab_path(path).unwrap())
    }

    fn file_device(path: &Path) -> SwapDevice {
        SwapDevice {
            kind: SwapKind::File,
            ..cached_device(path.to_str().unwrap())
        }
    }

    #[test]
    fn persisting_and_unpersisting_edit_only_the_configured_fstab() {
        let (directory, backend) = backend_with_fstab("/dev/sda1 / ext4 defaults 0 1\n");
        let swap_file = directory.join("swapfile");
        let fstab_path = directory.join("fstab");

        backend.persist_swap(&swap_file, Some(3)).unwrap();
        let added = std::fs::read_to_string(&fstab_path).unwrap();
        assert_eq!(
            added,
            format!(
                "/dev/sda1 / ext4 defaults 0 1\n{}  none  swap  defaults,pri=3  0  0\n",
                swap_file.display()
            )
        );

        backend.unpersist_swap(&swap_file).unwrap();
        assert_eq!(
            std::fs::read_to_string(&fstab_path).unwrap(),
            "/dev/sda1 / ext4 defaults 0 1\n"
        );
    }

    #[test]
    fn persisting_a_device_that_is_listed_is_refused() {
        let (directory, backend) = backend_with_fstab("");
        let swap_file = directory.join("swapfile");
        backend.persist_swap(&swap_file, None).unwrap();

        let result = backend.persist_swap(&swap_file, None);

        assert!(matches!(
            result,
            Err(PlatformError::Fstab(
                crate::platform::fstab::FstabRefusal::AlreadyPersisted { .. }
            ))
        ));
    }

    #[test]
    fn boot_origins_report_the_fstab_line_of_each_listed_device() {
        let directory = TempDir::new();
        let listed = directory.join("listed");
        let lost = directory.join("lost");
        let content = format!("{} none swap sw 0 0\n", listed.display());
        let (_fstab_directory, mut backend) = backend_with_fstab(&content);

        let origins = backend
            .boot_origins(&[file_device(&listed), file_device(&lost)])
            .unwrap();

        assert_eq!(
            origins.get(&listed),
            Some(&crate::platform::BootOrigin::Fstab {
                line: format!("{} none swap sw 0 0", listed.display())
            })
        );
        assert_eq!(origins.get(&lost), None);
    }

    #[test]
    fn an_unreadable_fstab_reports_no_origins_instead_of_losing_every_device() {
        let directory = TempDir::new();
        let mut backend = LinuxBackend::with_fstab_path(directory.join("missing")).unwrap();

        assert_eq!(backend.boot_origins(&[cached_device("/dev/sda3")]), None);
    }

    #[test]
    fn inspecting_a_target_reads_the_directory_of_the_typed_path() {
        let directory = TempDir::new();
        let backend = LinuxBackend::new().unwrap();
        let typed = directory.join("swapfile");

        let inspection = backend.inspect_swap_target(typed.to_str().unwrap());

        assert!(inspection.directory_exists);
        assert_eq!(inspection.path, typed.to_str().unwrap());
    }

    #[test]
    fn finished_create_swap_job_invalidates_the_inactive_device_cache() {
        let directory = TempDir::new();
        let backend = LinuxBackend::new().unwrap();
        let devices_changed = backend.inactive_devices.invalidation_flag();
        // The parent directory does not exist, so the job stops at the disk space check, before any command.
        let job = backend.prepare_create_swap(CreateSwapRequest {
            path: directory.join("missing_parent").join("swapfile"),
            size_bytes: 4096,
            priority: crate::platform::SwapPriority::try_from(-1).unwrap(),
            plan: crate::platform::CreateSwapPlan::Full {
                activate_after: false,
            },
        });
        assert!(!devices_changed.load(Ordering::Acquire));

        job(
            &tokio_util::sync::CancellationToken::new(),
            &mut |_progress| {},
        );

        assert!(devices_changed.load(Ordering::Acquire));
    }

    fn backend() -> LinuxBackend {
        LinuxBackend::new().unwrap()
    }

    #[test]
    fn delete_swap_file_removes_a_regular_file() {
        let directory = TempDir::new();
        let path = directory.join("swapfile");
        std::fs::write(&path, b"swap").unwrap();

        backend().delete_swap_file(&path).unwrap();

        assert!(!path.exists());
    }

    #[test]
    fn delete_swap_file_refuses_a_directory() {
        let directory = TempDir::new();
        let target = directory.join("not_a_file");
        std::fs::create_dir(&target).unwrap();

        let error = backend().delete_swap_file(&target).unwrap_err();

        assert!(
            matches!(error, PlatformError::NotRegularFile { .. }),
            "{error:?}"
        );
        assert!(target.is_dir());
    }

    #[test]
    fn delete_swap_file_refuses_a_symlink_and_keeps_both_link_and_target() {
        let directory = TempDir::new();
        let real = directory.join("swapfile");
        std::fs::write(&real, b"swap").unwrap();
        let link = directory.join("link");
        std::os::unix::fs::symlink(&real, &link).unwrap();

        let error = backend().delete_swap_file(&link).unwrap_err();

        assert!(
            matches!(error, PlatformError::NotRegularFile { .. }),
            "{error:?}"
        );
        assert!(real.exists());
        assert!(link.symlink_metadata().is_ok());
    }

    #[test]
    fn delete_swap_file_reports_a_missing_file() {
        let directory = TempDir::new();

        let error = backend()
            .delete_swap_file(&directory.join("missing"))
            .unwrap_err();

        assert!(matches!(error, PlatformError::Inspect { .. }), "{error:?}");
    }

    #[test]
    fn check_swap_file_deletable_accepts_a_regular_file_and_keeps_it() {
        let directory = TempDir::new();
        let path = directory.join("swapfile");
        std::fs::write(&path, b"swap").unwrap();

        backend().check_swap_file_deletable(&path).unwrap();

        assert!(path.exists());
    }

    #[test]
    fn check_swap_file_deletable_refuses_a_directory() {
        let directory = TempDir::new();

        let error = backend()
            .check_swap_file_deletable(directory.path())
            .unwrap_err();

        assert!(
            matches!(error, PlatformError::NotRegularFile { .. }),
            "{error:?}"
        );
    }

    const HEADER: &str = "Filename\t\t\t\tType\t\tSize\t\tUsed\t\tPriority\n";

    #[test]
    fn parse_returns_empty_for_header_only() {
        let devices = parse_proc_swaps(HEADER.as_bytes());
        assert!(devices.is_empty());
    }

    #[test]
    fn parse_returns_empty_for_blank_content() {
        assert!(parse_proc_swaps(b"").is_empty());
    }

    #[test]
    fn parse_detects_partition_kind() {
        let content = format!("{HEADER}/dev/sda2\t\tpartition\t4194300\t102400\t-1\n");
        let devices = parse_proc_swaps(content.as_bytes());
        assert_eq!(devices.len(), 1);
        assert!(matches!(devices[0].kind, SwapKind::Partition));
        assert_eq!(devices[0].priority, -1);
    }

    #[test]
    fn parse_converts_kilobytes_to_bytes() {
        let content = format!("{HEADER}/swapfile\t\tfile\t2097152\t512000\t0\n");
        let devices = parse_proc_swaps(content.as_bytes());
        assert_eq!(devices[0].total, 2_097_152 * 1024);
        assert_eq!(devices[0].used, 512_000 * 1024);
    }

    #[test]
    fn parse_detects_zram_kind() {
        let content = format!("{HEADER}/dev/zram0\t\tpartition\t524284\t0\t100\n");
        let devices = parse_proc_swaps(content.as_bytes());
        assert_eq!(devices.len(), 1);
        assert!(matches!(devices[0].kind, SwapKind::Zram));
    }

    #[test]
    fn parse_detects_file_kind() {
        let content = format!("{HEADER}/swapfile\t\tfile\t1048572\t0\t0\n");
        let devices = parse_proc_swaps(content.as_bytes());
        assert!(matches!(devices[0].kind, SwapKind::File));
    }

    #[test]
    fn parse_skips_malformed_lines() {
        let content = format!("{HEADER}bad line here\n");
        assert!(parse_proc_swaps(content.as_bytes()).is_empty());
    }

    #[test]
    fn parse_handles_multiple_devices() {
        let content = format!(
            "{HEADER}\
             /dev/sda2\t\tpartition\t4194300\t102400\t-1\n\
             /swapfile\t\tfile\t2097152\t0\t0\n\
             /dev/zram0\t\tpartition\t524284\t200000\t100\n"
        );
        let devices = parse_proc_swaps(content.as_bytes());
        assert_eq!(devices.len(), 3);
    }

    #[rstest]
    #[case::total(format!("/swapfile file {} 0 -1", u64::MAX / 1024 + 1))]
    #[case::used(format!("/swapfile file 4 {} -1", u64::MAX / 1024 + 1))]
    fn parse_drops_a_line_whose_size_overflows_bytes(#[case] line: String) {
        assert!(parse_proc_swaps(format!("{HEADER}{line}\n").as_bytes()).is_empty());
    }

    #[test]
    fn parse_keeps_the_largest_size_that_fits_in_bytes() {
        let content = format!("{HEADER}/swapfile file {} 0 -1\n", u64::MAX / 1024);
        assert_eq!(
            parse_proc_swaps(content.as_bytes())[0].total,
            18_446_744_073_709_550_592
        );
    }

    fn parsed_path(line: &[u8]) -> PathBuf {
        let mut content = HEADER.as_bytes().to_vec();
        content.extend_from_slice(line);
        content.push(b'\n');
        let devices = parse_proc_swaps(&content);
        assert_eq!(devices.len(), 1, "line not parsed: {line:?}");
        devices[0].path.clone()
    }

    #[rstest]
    #[case::space(b"/swap\\040file file 1024 0 -1", "/swap file")]
    #[case::tab(b"/swap\\011file file 1024 0 -1", "/swap\tfile")]
    #[case::newline(b"/swap\\012file file 1024 0 -1", "/swap\nfile")]
    #[case::backslash(b"/swap\\134file file 1024 0 -1", "/swap\\file")]
    #[case::digits_beyond_octal(b"/swap\\089 file 1024 0 -1", "/swap\\089")]
    #[case::value_beyond_a_byte(b"/swap\\777 file 1024 0 -1", "/swap\\777")]
    #[case::truncated_escape(b"/swap\\04 file 1024 0 -1", "/swap\\04")]
    fn parse_decodes_the_octal_escapes_of_the_kernel(#[case] line: &[u8], #[case] expected: &str) {
        assert_eq!(parsed_path(line), PathBuf::from(expected));
    }

    #[test]
    fn parse_keeps_a_path_that_is_not_utf8_byte_for_byte() {
        use std::os::unix::ffi::OsStrExt;

        let path = parsed_path(b"/swap\xff\xfe file 1024 0 -1");

        assert_eq!(path.as_os_str().as_bytes(), b"/swap\xff\xfe");
    }

    #[test]
    fn parse_keeps_the_other_lines_around_a_path_that_is_not_utf8() {
        let mut content = HEADER.as_bytes().to_vec();
        content.extend_from_slice(b"/swap\xff file 1024 0 -1\n/dev/sda2 partition 2048 0 -2\n");

        let devices = parse_proc_swaps(&content);

        assert_eq!(devices.len(), 2);
        assert_eq!(devices[1].path, PathBuf::from("/dev/sda2"));
    }

    mod proptests {
        use super::*;
        use proptest::prelude::*;

        proptest! {
            #[test]
            fn arbitrary_bytes_never_panic(lines in prop::collection::vec(any::<u8>(), 0..512)) {
                let mut content = HEADER.as_bytes().to_vec();
                content.extend_from_slice(&lines);
                let _ = parse_proc_swaps(&content);
            }

            #[test]
            fn arbitrary_escapes_in_the_path_never_panic(
                path in prop::collection::vec(
                    prop_oneof![Just(b'\\'), b'0'..=b'9', any::<u8>()],
                    0..64,
                ),
            ) {
                let mut content = HEADER.as_bytes().to_vec();
                content.extend_from_slice(&path);
                content.extend_from_slice(b" file 1024 0 -1\n");
                let _ = parse_proc_swaps(&content);
            }

            #[test]
            fn any_size_in_kilobytes_never_panics(
                total_kb in any::<u64>(),
                used_kb in any::<u64>(),
            ) {
                let content = format!("{HEADER}/swapfile file {total_kb} {used_kb} -1\n");
                let devices = parse_proc_swaps(content.as_bytes());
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
                let devices = parse_proc_swaps(content.as_bytes());
                prop_assert_eq!(devices.len(), 1);
            }

            #[test]
            fn malformed_lines_never_panic(line in ".*") {
                let content = format!("{HEADER}{line}\n");
                let _ = parse_proc_swaps(content.as_bytes());
            }

            #[test]
            fn parsed_bytes_are_kb_times_1024(
                total_kb in 1_u64..10_000_000u64,
                used_kb in 0_u64..10_000_000u64,
            ) {
                let used_kb = used_kb.min(total_kb);
                let line = format!("/dev/sda2\t\tpartition\t{total_kb}\t{used_kb}\t-1\n");
                let content = format!("{HEADER}{line}");
                let devices = parse_proc_swaps(content.as_bytes());
                prop_assert_eq!(devices.len(), 1);
                prop_assert_eq!(devices[0].total, total_kb * 1024);
                prop_assert_eq!(devices[0].used,  used_kb  * 1024);
            }
        }
    }
}
