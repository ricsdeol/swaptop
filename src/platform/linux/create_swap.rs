use std::fs::{self, File, OpenOptions};
use std::io::{self, Write};
use std::os::fd::AsRawFd;
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::process::Command as StdCommand;

use nix::errno::Errno;
use tokio_util::sync::CancellationToken;

use super::swap_syscalls;
use crate::platform::error::CommandError;
use crate::platform::swap_discovery::has_swap_magic;
use crate::platform::{
    CreateSwapPlan, CreateSwapProgress, CreateSwapRequest, PlatformError, Result, StepId,
    StepStatus, required_space,
};

const SWAPFILE_MODE: u32 = 0o600;
const ZERO_FILL_CHUNK_BYTES: usize = 1024 * 1024;
const MKSWAP_CANDIDATES: &[&str] = &[
    "/usr/sbin/mkswap",
    "/sbin/mkswap",
    "/usr/bin/mkswap",
    "/bin/mkswap",
];

/// The filesystem under the swap file; its type alone decides how the file is allocated.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Filesystem {
    Named(String),
    Unknown,
}

impl Filesystem {
    /// Decides between preallocating and writing zeros.
    pub fn allocator(&self) -> Allocator {
        // btrfs needs zero fill and a user-set `chattr +C`: docs/adr/0001-btrfs-swap-files-are-zero-filled.md
        match self {
            Self::Named(name)
                if matches!(name.as_str(), "ext2" | "ext3" | "ext4" | "xfs" | "f2fs") =>
            {
                Allocator::Fallocate
            }
            _ => Allocator::ZeroFill,
        }
    }
}

/// Parse `/proc/mounts` content and return the filesystem covering `target`.
///
/// Picks the longest mount-point prefix that is a parent of `target`.
pub fn detect_filesystem(mounts_content: &str, target: &std::path::Path) -> Filesystem {
    let target_str = target.to_string_lossy();
    let mut best: Option<(usize, String)> = None;
    for line in mounts_content.lines() {
        let mut parts = line.split_whitespace();
        let (Some(_device), Some(mount_point), Some(fs_type)) =
            (parts.next(), parts.next(), parts.next())
        else {
            continue;
        };
        if target_str.starts_with(mount_point)
            && (target_str.len() == mount_point.len()
                || target_str.as_bytes().get(mount_point.len()) == Some(&b'/')
                || mount_point == "/")
        {
            let len = mount_point.len();
            if best
                .as_ref()
                .map(|(best_len, _)| len > *best_len)
                .unwrap_or(true)
            {
                best = Some((len, fs_type.to_string()));
            }
        }
    }
    best.map_or(Filesystem::Unknown, |(_, fs_type)| {
        Filesystem::Named(fs_type)
    })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Allocator {
    Fallocate,
    ZeroFill,
}

impl Allocator {
    pub fn label(self) -> &'static str {
        match self {
            Self::Fallocate => "fallocate",
            Self::ZeroFill => "zero fill",
        }
    }
}

/// The two operations that touch the running system, so tests never run them for real.
trait SwapCommands {
    fn mkswap(&self, path: &Path) -> Result<()>;
    fn swapon(&self, path: &Path, priority: i16) -> Result<()>;
}

struct SystemCommands;

impl SwapCommands for SystemCommands {
    fn mkswap(&self, path: &Path) -> Result<()> {
        let program = resolve_mkswap(MKSWAP_CANDIDATES).ok_or(PlatformError::MkswapNotFound)?;
        // env_clear: the binary runs as root and must not be influenced by the caller's environment.
        run_command(StdCommand::new(program).env_clear().arg("--").arg(path))
            .map_err(PlatformError::Mkswap)
    }

    fn swapon(&self, path: &Path, priority: i16) -> Result<()> {
        swap_syscalls::swapon(path, swap_syscalls::swapon_flags(Some(priority)))
            .map_err(PlatformError::Swapon)
    }
}

fn resolve_mkswap(candidates: &[&str]) -> Option<PathBuf> {
    candidates
        .iter()
        .map(PathBuf::from)
        .find(|candidate| candidate.is_file())
}

/// Run all create-swap steps. Reports progress through `report`.
pub fn run_create_swap_steps(
    request: CreateSwapRequest,
    cancel: &CancellationToken,
    report: &mut dyn FnMut(CreateSwapProgress),
) {
    run_steps(&SystemCommands, request, cancel, report);
}

/// Reports `step` as running, or as cancelled when shutdown asked to stop before it starts.
fn begin_step(
    report: &mut dyn FnMut(CreateSwapProgress),
    cancel: &CancellationToken,
    step: StepId,
) -> bool {
    if cancel.is_cancelled() {
        report_failure(report, step, PlatformError::Cancelled);
        false
    } else {
        report_step(report, step, StepStatus::Running);
        true
    }
}

fn report_step(report: &mut dyn FnMut(CreateSwapProgress), step: StepId, status: StepStatus) {
    report(CreateSwapProgress::StepUpdate { step, status });
}

/// The wizard shows only text, so the typed error becomes the step's message here.
fn report_failure(report: &mut dyn FnMut(CreateSwapProgress), step: StepId, error: PlatformError) {
    report_step(report, step, StepStatus::Error(error.to_string()));
}

/// Runs `work` between the step's running report and its done or error report. `None` means
/// the run must stop: the step failed, or shutdown asked to cancel before it started.
fn run_step<T>(
    report: &mut dyn FnMut(CreateSwapProgress),
    cancel: &CancellationToken,
    step: StepId,
    work: impl FnOnce() -> Result<T>,
) -> Option<T> {
    if !begin_step(report, cancel, step) {
        return None;
    }
    match work() {
        Ok(value) => {
            report_step(report, step, StepStatus::Done);
            Some(value)
        }
        Err(error) => {
            report_failure(report, step, error);
            None
        }
    }
}

fn run_steps(
    commands: &impl SwapCommands,
    request: CreateSwapRequest,
    cancel: &CancellationToken,
    report: &mut dyn FnMut(CreateSwapProgress),
) {
    let CreateSwapRequest {
        path,
        size_bytes,
        priority,
        plan,
    } = request;
    let priority = priority.get();
    let activate_after = match plan {
        CreateSwapPlan::ActivateOnly => {
            activate(commands, &path, priority, cancel, report);
            return;
        }
        CreateSwapPlan::Full { activate_after } => activate_after,
    };

    // The target goes first: an existing swap file needs no free space to be activated.
    if !check_target(&path, cancel, report) {
        return;
    }
    let Some(allocator) = check_space_and_pick_allocator(&path, size_bytes, cancel, report) else {
        return;
    };
    if build_swap_file(commands, &path, size_bytes, allocator, cancel, report).is_none() {
        return;
    }

    if activate_after {
        activate(commands, &path, priority, cancel, report);
    } else {
        report_step(report, StepId::Swapon, StepStatus::Done);
    }
}

/// Whether the creation goes on: it does not when the target is unusable or already a swap
/// file, which is offered for activation instead.
fn check_target(
    path: &Path,
    cancel: &CancellationToken,
    report: &mut dyn FnMut(CreateSwapProgress),
) -> bool {
    let Some(check) = run_step(report, cancel, StepId::TargetFile, || {
        check_target_file(path)
    }) else {
        return false;
    };
    match check {
        TargetFileCheck::DoesNotExist => true,
        TargetFileCheck::AlreadySwap { size } => {
            report(CreateSwapProgress::ConfirmActivateOnly {
                path: path.to_path_buf(),
                size_bytes: size,
            });
            false
        }
    }
}

/// The allocator suited to the filesystem under `path`, once the disk has room for the file.
fn check_space_and_pick_allocator(
    path: &Path,
    size_bytes: u64,
    cancel: &CancellationToken,
    report: &mut dyn FnMut(CreateSwapProgress),
) -> Option<Allocator> {
    let parent = path.parent().unwrap_or(Path::new("/"));
    run_step(report, cancel, StepId::DiskSpace, || {
        check_disk_space(parent, size_bytes)
    })?;
    run_step(report, cancel, StepId::Filesystem, || {
        let filesystem = match fs::read_to_string("/proc/mounts") {
            Ok(content) => detect_filesystem(&content, path),
            Err(_) => Filesystem::Unknown,
        };
        Ok(filesystem.allocator())
    })
}

/// Creates, allocates, protects and formats the file. A failure or a cancel after the file
/// exists removes it again, through the guard.
fn build_swap_file(
    commands: &impl SwapCommands,
    path: &Path,
    size_bytes: u64,
    allocator: Allocator,
    cancel: &CancellationToken,
    report: &mut dyn FnMut(CreateSwapProgress),
) -> Option<()> {
    // Exclusive, 0600 and no symlink at creation; allocation goes through the same fd.
    let (swap_file, mut created_file) = run_step(report, cancel, StepId::Allocate, || {
        let swap_file = create_private_file(path).map_err(PlatformError::CreateFile)?;
        let created_file = CreatedFileGuard::new(path.to_path_buf());
        allocate_file(&swap_file, size_bytes, allocator, cancel).map_err(|source| {
            if cancel.is_cancelled() {
                PlatformError::Cancelled
            } else {
                PlatformError::Allocate {
                    allocator: allocator.label(),
                    source,
                }
            }
        })?;
        Ok((swap_file, created_file))
    })?;

    // Enforced on the fd, regardless of the process umask.
    run_step(report, cancel, StepId::Permissions, || {
        swap_file
            .set_permissions(fs::Permissions::from_mode(SWAPFILE_MODE))
            .map_err(PlatformError::Chmod)
    })?;

    // mkswap reaches the inode through our open fd, so a name swapped for a symlink after
    // creation cannot redirect it.
    run_step(report, cancel, StepId::Mkswap, || {
        commands.mkswap(&open_fd_path(&swap_file))
    })?;
    drop(swap_file);
    created_file.disarm();
    Some(())
}

fn activate(
    commands: &impl SwapCommands,
    path: &Path,
    priority: i16,
    cancel: &CancellationToken,
    report: &mut dyn FnMut(CreateSwapProgress),
) {
    if !begin_step(report, cancel, StepId::Swapon) {
        return;
    }
    match commands.swapon(path, priority) {
        Ok(()) => report_step(report, StepId::Swapon, StepStatus::Done),
        Err(error) => report_failure(report, StepId::Swapon, error),
    }
}

/// Removes the file created by this run unless disarmed, so a failed step does not
/// leave a partial file that blocks the next attempt.
struct CreatedFileGuard {
    path: PathBuf,
    armed: bool,
}

impl CreatedFileGuard {
    fn new(path: PathBuf) -> Self {
        Self { path, armed: true }
    }

    fn disarm(&mut self) {
        self.armed = false;
    }
}

impl Drop for CreatedFileGuard {
    fn drop(&mut self) {
        if self.armed {
            let _ = fs::remove_file(&self.path);
        }
    }
}

/// `/proc/self` would name the child; the pid pins the path to swaptop's own fd table.
fn open_fd_path(file: &File) -> PathBuf {
    PathBuf::from(format!(
        "/proc/{}/fd/{}",
        std::process::id(),
        file.as_raw_fd()
    ))
}

fn create_private_file(path: &Path) -> io::Result<File> {
    OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(SWAPFILE_MODE)
        .custom_flags(nix::libc::O_NOFOLLOW)
        .open(path)
}

fn allocate_file(
    file: &File,
    size_bytes: u64,
    allocator: Allocator,
    cancel: &CancellationToken,
) -> io::Result<()> {
    match allocator {
        Allocator::Fallocate => match preallocate(file, size_bytes) {
            Ok(()) => {}
            Err(errno) if is_preallocation_unsupported(errno) => {
                zero_fill(file, size_bytes, cancel)?;
            }
            Err(errno) => return Err(errno.into()),
        },
        Allocator::ZeroFill => zero_fill(file, size_bytes, cancel)?,
    }
    file.sync_all()
}

fn preallocate(file: &File, size_bytes: u64) -> std::result::Result<(), Errno> {
    let length = i64::try_from(size_bytes).map_err(|_| Errno::EFBIG)?;
    nix::fcntl::posix_fallocate(file, 0, length)
}

fn is_preallocation_unsupported(errno: Errno) -> bool {
    matches!(errno, Errno::EOPNOTSUPP | Errno::EINVAL)
}

/// Checks `cancel` before every block: zero-filling gigabytes is the one step that takes long.
fn zero_fill(file: &File, size_bytes: u64, cancel: &CancellationToken) -> io::Result<()> {
    let mut writer = file;
    let zeros = vec![0u8; ZERO_FILL_CHUNK_BYTES];
    let mut remaining = size_bytes;
    while remaining > 0 {
        if cancel.is_cancelled() {
            return Err(io::Error::new(io::ErrorKind::Interrupted, "cancelled"));
        }
        let chunk_length =
            usize::try_from(remaining).map_or(zeros.len(), |left| left.min(zeros.len()));
        writer.write_all(&zeros[..chunk_length])?;
        remaining -= chunk_length as u64;
    }
    Ok(())
}

#[derive(Debug, PartialEq, Eq)]
pub(super) enum TargetFileCheck {
    DoesNotExist,
    AlreadySwap { size: u64 },
}

pub(super) fn check_target_file(path: &Path) -> Result<TargetFileCheck> {
    let metadata = match fs::symlink_metadata(path) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            return Ok(TargetFileCheck::DoesNotExist);
        }
        Err(error) => return Err(PlatformError::InspectTarget(error)),
    };
    if metadata.file_type().is_symlink() {
        return Err(PlatformError::TargetIsSymlink);
    }
    if !metadata.is_file() {
        return Err(PlatformError::TargetNotSwap);
    }
    let mut file = OpenOptions::new()
        .read(true)
        .custom_flags(nix::libc::O_NOFOLLOW)
        .open(path)
        .map_err(PlatformError::InspectTarget)?;
    if has_swap_magic(&mut file).map_err(PlatformError::InspectTarget)? {
        Ok(TargetFileCheck::AlreadySwap {
            size: metadata.len(),
        })
    } else {
        Err(PlatformError::TargetNotSwap)
    }
}

/// Bytes a non-root user could still write under `directory`: the figure both the refusal and
/// the wizard's hint go by.
pub(super) fn available_bytes(directory: &Path) -> io::Result<u64> {
    let stat = nix::sys::statvfs::statvfs(directory).map_err(io::Error::from)?;
    Ok(stat.blocks_available().saturating_mul(stat.fragment_size()))
}

fn check_disk_space(parent: &Path, needed: u64) -> Result<()> {
    let available = available_bytes(parent).map_err(PlatformError::FreeSpace)?;
    let required = required_space(needed);
    if available >= required {
        Ok(())
    } else {
        Err(PlatformError::InsufficientSpace {
            required,
            available,
        })
    }
}

fn run_command(command: &mut StdCommand) -> std::result::Result<(), CommandError> {
    let output = command.output()?;
    if output.status.success() {
        Ok(())
    } else {
        let stderr = String::from_utf8_lossy(&output.stderr);
        Err(CommandError::Exited {
            stderr: stderr.trim().to_string(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::platform::SwapPriority;
    use crate::test_support::TempDir;
    use rstest::rstest;
    use std::cell::RefCell;

    fn named(name: &str) -> Filesystem {
        Filesystem::Named(name.to_string())
    }

    #[test]
    fn detect_filesystem_is_unknown_without_a_covering_mount() {
        assert_eq!(
            detect_filesystem("", Path::new("/swapfile")),
            Filesystem::Unknown
        );
    }

    #[test]
    fn detect_filesystem_matches_root_mount() {
        let mounts = "\
/dev/sda1 / ext4 rw 0 0
proc /proc proc rw 0 0
tmpfs /tmp tmpfs rw 0 0
";
        let filesystem = detect_filesystem(mounts, std::path::Path::new("/swapfile"));
        assert_eq!(filesystem, named("ext4"));
    }

    #[test]
    fn detect_filesystem_prefers_longest_match() {
        let mounts = "\
/dev/sda1 / ext4 rw 0 0
tmpfs /home/user/ramdisk tmpfs rw 0 0
";
        let filesystem =
            detect_filesystem(mounts, std::path::Path::new("/home/user/ramdisk/swapfile"));
        assert_eq!(filesystem, named("tmpfs"));
    }

    #[test]
    fn detect_filesystem_ignores_unrelated_mount_point() {
        let mounts = "/dev/sda1 / ext4 rw 0 0\ntmpfs /tmp tmpfs rw 0 0\n";
        let filesystem = detect_filesystem(mounts, std::path::Path::new("/var/swapfile"));
        assert_eq!(filesystem, named("ext4"));
    }

    #[test]
    fn detect_filesystem_does_not_match_a_sibling_sharing_the_mount_prefix() {
        let mounts = "/dev/sda1 / ext4 rw 0 0\ntmpfs /tmp tmpfs rw 0 0\n";
        let filesystem = detect_filesystem(mounts, Path::new("/tmpfoo/swapfile"));
        assert_eq!(filesystem, named("ext4"));
    }

    mod detect_filesystem_properties {
        use super::*;
        use proptest::prelude::*;

        fn mount_line() -> impl Strategy<Value = (String, String)> {
            ("(/[a-z]{1,4}){0,3}", "[a-z0-9]{1,8}").prop_map(|(mount_point, fs_type)| {
                let mount_point = if mount_point.is_empty() {
                    "/".to_string()
                } else {
                    mount_point
                };
                (mount_point, fs_type)
            })
        }

        proptest! {
            #[test]
            fn result_is_always_a_filesystem_listed_in_the_mounts(
                mounts in prop::collection::vec(mount_line(), 0..6),
                target in "(/[a-z]{1,4}){1,4}",
            ) {
                let content: String = mounts
                    .iter()
                    .map(|(mount_point, fs_type)| format!("dev {mount_point} {fs_type} rw 0 0\n"))
                    .collect();
                if let Filesystem::Named(fs_type) = detect_filesystem(&content, Path::new(&target)) {
                    prop_assert!(mounts.iter().any(|(_, listed)| *listed == fs_type));
                }
            }

            #[test]
            fn a_mount_never_covers_a_sibling_that_only_extends_its_name(
                mount_point in "/[a-z]{1,6}",
                suffix in "[a-z]{1,6}",
            ) {
                let content = format!("tmpfs {mount_point} tmpfs rw 0 0\n");
                let sibling = format!("{mount_point}{suffix}/swapfile");
                prop_assert_eq!(detect_filesystem(&content, Path::new(&sibling)), Filesystem::Unknown);
            }

            #[test]
            fn never_panics_on_arbitrary_mounts(content in ".*", target in ".*") {
                let _ = detect_filesystem(&content, Path::new(&target));
            }
        }
    }

    #[rstest]
    #[case::ext4("ext4", Allocator::Fallocate)]
    #[case::xfs("xfs", Allocator::Fallocate)]
    #[case::tmpfs("tmpfs", Allocator::ZeroFill)]
    #[case::ramfs("ramfs", Allocator::ZeroFill)]
    #[case::unlisted("whatever", Allocator::ZeroFill)]
    // fallocate on btrfs creates prealloc extents that swapon rejects.
    #[case::btrfs("btrfs", Allocator::ZeroFill)]
    fn allocator_follows_the_filesystem_name(#[case] fs_type: &str, #[case] expected: Allocator) {
        assert_eq!(named(fs_type).allocator(), expected);
    }

    #[test]
    fn unknown_filesystem_is_zero_filled() {
        assert_eq!(Filesystem::Unknown.allocator(), Allocator::ZeroFill);
    }

    const MIB: u64 = 1024 * 1024;

    fn swap_header_bytes() -> Vec<u8> {
        let mut header = vec![0u8; 4096];
        header[4086..4096].copy_from_slice(b"SWAPSPACE2");
        header
    }

    /// The failures a fake command reports; `PlatformError` is not `Clone`, so each call
    /// builds its own.
    #[derive(Clone, Copy)]
    enum FakeFailure {
        None,
        MkswapExits(&'static str),
        SwaponErrno(i32),
    }

    struct FakeCommands {
        failure: FakeFailure,
        mkswap_calls: RefCell<Vec<PathBuf>>,
        swapon_calls: RefCell<Vec<(PathBuf, i16)>>,
    }

    impl FakeCommands {
        fn succeeding() -> Self {
            Self {
                failure: FakeFailure::None,
                mkswap_calls: RefCell::default(),
                swapon_calls: RefCell::default(),
            }
        }

        fn failing_mkswap(stderr: &'static str) -> Self {
            Self {
                failure: FakeFailure::MkswapExits(stderr),
                ..Self::succeeding()
            }
        }

        fn failing_swapon(errno: i32) -> Self {
            Self {
                failure: FakeFailure::SwaponErrno(errno),
                ..Self::succeeding()
            }
        }
    }

    impl SwapCommands for FakeCommands {
        fn mkswap(&self, device: &Path) -> Result<()> {
            let formatted = fs::read_link(device).unwrap_or_else(|_| device.to_path_buf());
            self.mkswap_calls.borrow_mut().push(formatted);
            match self.failure {
                FakeFailure::MkswapExits(stderr) => {
                    Err(PlatformError::Mkswap(CommandError::Exited {
                        stderr: stderr.to_string(),
                    }))
                }
                _ => Ok(()),
            }
        }

        fn swapon(&self, path: &Path, priority: i16) -> Result<()> {
            self.swapon_calls
                .borrow_mut()
                .push((path.to_path_buf(), priority));
            match self.failure {
                FakeFailure::SwaponErrno(errno) => {
                    Err(PlatformError::Swapon(io::Error::from_raw_os_error(errno)))
                }
                _ => Ok(()),
            }
        }
    }

    struct StepRun {
        events: Vec<CreateSwapProgress>,
    }

    impl StepRun {
        fn last_status(&self, wanted: StepId) -> Option<StepStatus> {
            self.events.iter().rev().find_map(|event| match event {
                CreateSwapProgress::StepUpdate { step, status } if *step == wanted => {
                    Some(status.clone())
                }
                _ => None,
            })
        }

        fn confirm_activate_only(&self) -> Option<(PathBuf, u64)> {
            self.events.iter().find_map(|event| match event {
                CreateSwapProgress::ConfirmActivateOnly { path, size_bytes } => {
                    Some((path.clone(), *size_bytes))
                }
                _ => None,
            })
        }
    }

    fn run_with(
        commands: &FakeCommands,
        path: &Path,
        size_bytes: u64,
        priority: i32,
        plan: CreateSwapPlan,
    ) -> StepRun {
        let mut events = Vec::new();
        let request = CreateSwapRequest {
            path: path.to_path_buf(),
            size_bytes,
            priority: SwapPriority::try_from(priority).unwrap(),
            plan,
        };
        run_steps(
            commands,
            request,
            &CancellationToken::new(),
            &mut |progress| events.push(progress),
        );
        StepRun { events }
    }

    const CREATE_ONLY: CreateSwapPlan = CreateSwapPlan::Full {
        activate_after: false,
    };
    const CREATE_AND_ACTIVATE: CreateSwapPlan = CreateSwapPlan::Full {
        activate_after: true,
    };

    #[rstest]
    #[case::one_mib(MIB, 1_153_433)]
    #[case::max_saturates(u64::MAX, u64::MAX)]
    fn required_space_adds_a_ten_percent_margin(#[case] needed: u64, #[case] expected: u64) {
        assert_eq!(required_space(needed), expected);
    }

    #[test]
    fn check_disk_space_refuses_a_size_no_filesystem_can_hold() {
        let directory = TempDir::new();
        assert!(matches!(
            check_disk_space(directory.path(), u64::MAX),
            Err(PlatformError::InsufficientSpace {
                required: u64::MAX,
                ..
            })
        ));
    }

    #[test]
    fn check_disk_space_reports_a_missing_directory_as_free_space_failure() {
        let directory = TempDir::new();
        assert!(matches!(
            check_disk_space(&directory.join("missing"), 1),
            Err(PlatformError::FreeSpace(_))
        ));
    }

    #[test]
    fn check_target_file_reports_missing_file() {
        let directory = TempDir::new();
        assert_eq!(
            check_target_file(&directory.join("swapfile")).unwrap(),
            TargetFileCheck::DoesNotExist
        );
    }

    #[test]
    fn check_target_file_refuses_regular_file_without_swap_magic() {
        let directory = TempDir::new();
        let path = directory.join("data");
        fs::write(&path, vec![0u8; 8192]).unwrap();
        assert!(matches!(
            check_target_file(&path),
            Err(PlatformError::TargetNotSwap)
        ));
    }

    #[test]
    fn check_target_file_refuses_file_shorter_than_swap_header() {
        let directory = TempDir::new();
        let path = directory.join("tiny");
        fs::write(&path, b"abc").unwrap();
        assert!(matches!(
            check_target_file(&path),
            Err(PlatformError::TargetNotSwap)
        ));
    }

    #[test]
    fn check_target_file_refuses_directory() {
        let directory = TempDir::new();
        assert!(matches!(
            check_target_file(directory.path()),
            Err(PlatformError::TargetNotSwap)
        ));
    }

    #[test]
    fn check_target_file_recognizes_swap_magic_and_reports_size() {
        let directory = TempDir::new();
        let path = directory.join("swapfile");
        fs::write(&path, swap_header_bytes()).unwrap();
        assert_eq!(
            check_target_file(&path).unwrap(),
            TargetFileCheck::AlreadySwap { size: 4096 }
        );
    }

    #[test]
    fn check_target_file_refuses_symlink_to_valid_swap_file() {
        let directory = TempDir::new();
        let real = directory.join("real");
        let link = directory.join("link");
        fs::write(&real, swap_header_bytes()).unwrap();
        std::os::unix::fs::symlink(&real, &link).unwrap();
        assert!(matches!(
            check_target_file(&link),
            Err(PlatformError::TargetIsSymlink)
        ));
    }

    #[test]
    fn check_target_file_refuses_dangling_symlink() {
        let directory = TempDir::new();
        let link = directory.join("link");
        std::os::unix::fs::symlink(directory.join("nowhere"), &link).unwrap();
        assert!(matches!(
            check_target_file(&link),
            Err(PlatformError::TargetIsSymlink)
        ));
    }

    #[test]
    fn create_private_file_creates_file_with_mode_0600() {
        let directory = TempDir::new();
        let path = directory.join("swapfile");
        create_private_file(&path).unwrap();
        let mode = fs::metadata(&path).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600);
    }

    #[test]
    fn create_private_file_refuses_existing_file_and_keeps_its_content() {
        let directory = TempDir::new();
        let path = directory.join("swapfile");
        fs::write(&path, b"precious").unwrap();

        let error = create_private_file(&path).unwrap_err();

        assert_eq!(error.kind(), io::ErrorKind::AlreadyExists);
        assert_eq!(fs::read(&path).unwrap(), b"precious");
    }

    #[test]
    fn create_private_file_does_not_follow_symlink() {
        let directory = TempDir::new();
        let victim = directory.join("victim");
        let link = directory.join("link");
        fs::write(&victim, b"precious").unwrap();
        std::os::unix::fs::symlink(&victim, &link).unwrap();

        assert!(create_private_file(&link).is_err());
        assert_eq!(fs::read(&victim).unwrap(), b"precious");
    }

    #[rstest]
    #[case::fallocate(Allocator::Fallocate)]
    #[case::zero_fill(Allocator::ZeroFill)]
    fn allocate_file_produces_exact_size(#[case] allocator: Allocator) {
        let directory = TempDir::new();
        let path = directory.join("swapfile");
        let file = create_private_file(&path).unwrap();
        let size_bytes = 3 * MIB + 17;

        allocate_file(&file, size_bytes, allocator, &CancellationToken::new()).unwrap();

        assert_eq!(fs::metadata(&path).unwrap().len(), 3 * MIB + 17);
    }

    #[test]
    fn zero_fill_writes_only_zero_bytes() {
        let directory = TempDir::new();
        let path = directory.join("swapfile");
        let file = create_private_file(&path).unwrap();

        zero_fill(&file, MIB + 5, &CancellationToken::new()).unwrap();

        let content = fs::read(&path).unwrap();
        assert_eq!(content.len(), 1_048_581);
        assert!(content.iter().all(|byte| *byte == 0));
    }

    #[test]
    fn zero_fill_stops_once_cancelled() {
        let directory = TempDir::new();
        let path = directory.join("swapfile");
        let file = create_private_file(&path).unwrap();
        let cancel = CancellationToken::new();
        cancel.cancel();

        let error = zero_fill(&file, 4 * MIB, &cancel).unwrap_err();

        assert_eq!(error.kind(), io::ErrorKind::Interrupted);
        assert_eq!(fs::metadata(&path).unwrap().len(), 0);
    }

    #[rstest]
    #[case::not_supported(Errno::EOPNOTSUPP, true)]
    #[case::invalid(Errno::EINVAL, true)]
    #[case::no_space(Errno::ENOSPC, false)]
    #[case::too_big(Errno::EFBIG, false)]
    #[case::io(Errno::EIO, false)]
    fn preallocation_falls_back_only_when_unsupported(
        #[case] errno: Errno,
        #[case] expected: bool,
    ) {
        assert_eq!(is_preallocation_unsupported(errno), expected);
    }

    #[test]
    fn guard_removes_file_when_dropped_armed() {
        let directory = TempDir::new();
        let path = directory.join("partial");
        fs::write(&path, b"partial").unwrap();
        drop(CreatedFileGuard::new(path.clone()));
        assert!(!path.exists());
    }

    #[test]
    fn guard_keeps_file_when_disarmed() {
        let directory = TempDir::new();
        let path = directory.join("done");
        fs::write(&path, b"done").unwrap();
        let mut guard = CreatedFileGuard::new(path.clone());
        guard.disarm();
        drop(guard);
        assert!(path.exists());
    }

    #[test]
    fn resolve_mkswap_returns_first_existing_candidate() {
        let directory = TempDir::new();
        let present = directory.join("mkswap");
        fs::write(&present, b"").unwrap();
        let missing = directory.join("absent");

        let resolved = resolve_mkswap(&[missing.to_str().unwrap(), present.to_str().unwrap()]);

        assert_eq!(resolved, Some(present));
    }

    #[test]
    fn resolve_mkswap_returns_none_when_no_candidate_exists() {
        let directory = TempDir::new();
        let missing = directory.join("absent");
        assert_eq!(resolve_mkswap(&[missing.to_str().unwrap()]), None);
    }

    #[test]
    fn disk_space_errors_when_parent_dir_missing() {
        let directory = TempDir::new();
        let path = directory.join("missing_parent/swapfile");
        let commands = FakeCommands::succeeding();

        let run = run_with(&commands, &path, MIB, -1, CREATE_ONLY);

        assert_eq!(run.last_status(StepId::TargetFile), Some(StepStatus::Done));
        assert!(matches!(
            run.last_status(StepId::DiskSpace),
            Some(StepStatus::Error(_))
        ));
        assert_eq!(run.last_status(StepId::Filesystem), None);
        assert!(commands.mkswap_calls.borrow().is_empty());
    }

    #[test]
    fn target_check_refuses_to_overwrite_regular_non_swap_file() {
        let directory = TempDir::new();
        let path = directory.join("swapfile");
        fs::write(&path, b"precious").unwrap();
        let commands = FakeCommands::succeeding();

        let run = run_with(&commands, &path, MIB, -1, CREATE_AND_ACTIVATE);

        assert!(matches!(
            run.last_status(StepId::TargetFile),
            Some(StepStatus::Error(_))
        ));
        assert_eq!(fs::read(&path).unwrap(), b"precious");
        assert!(commands.mkswap_calls.borrow().is_empty());
        assert!(commands.swapon_calls.borrow().is_empty());
    }

    #[test]
    fn target_check_refuses_symlink_and_leaves_target_untouched() {
        let directory = TempDir::new();
        let victim = directory.join("victim");
        let link = directory.join("swapfile");
        fs::write(&victim, b"precious").unwrap();
        std::os::unix::fs::symlink(&victim, &link).unwrap();
        let commands = FakeCommands::succeeding();

        let run = run_with(&commands, &link, MIB, -1, CREATE_ONLY);

        assert!(
            matches!(run.last_status(StepId::TargetFile), Some(StepStatus::Error(message)) if message.contains("symlink"))
        );
        assert_eq!(fs::read(&victim).unwrap(), b"precious");
        assert!(commands.mkswap_calls.borrow().is_empty());
    }

    #[test]
    fn existing_swap_file_emits_confirm_activate_only() {
        let directory = TempDir::new();
        let path = directory.join("swapfile");
        fs::write(&path, swap_header_bytes()).unwrap();
        let commands = FakeCommands::succeeding();

        let run = run_with(&commands, &path, MIB, -1, CREATE_AND_ACTIVATE);

        assert_eq!(run.last_status(StepId::TargetFile), Some(StepStatus::Done));
        assert_eq!(run.confirm_activate_only(), Some((path.clone(), 4096)));
        assert_eq!(run.last_status(StepId::Filesystem), None);
        assert!(path.exists());
        assert!(commands.swapon_calls.borrow().is_empty());
    }

    #[test]
    fn existing_swap_file_on_a_full_disk_still_offers_activation() {
        let directory = TempDir::new();
        let path = directory.join("swapfile");
        fs::write(&path, swap_header_bytes()).unwrap();
        let commands = FakeCommands::succeeding();

        let run = run_with(&commands, &path, u64::MAX, -1, CREATE_AND_ACTIVATE);

        assert_eq!(run.confirm_activate_only(), Some((path, 4096)));
        assert_eq!(run.last_status(StepId::DiskSpace), None);
    }

    #[test]
    fn creates_private_file_of_requested_size_and_marks_every_step_done() {
        let directory = TempDir::new();
        let path = directory.join("swapfile");
        let commands = FakeCommands::succeeding();

        let run = run_with(&commands, &path, 2 * MIB, 5, CREATE_ONLY);

        for step in StepId::ALL
            .into_iter()
            .filter(|step| *step != StepId::Fstab)
        {
            assert_eq!(
                run.last_status(step),
                Some(StepStatus::Done),
                "step {step:?}"
            );
        }
        assert_eq!(run.last_status(StepId::Fstab), None);
        let metadata = fs::metadata(&path).unwrap();
        assert_eq!(metadata.len(), 2 * MIB);
        assert_eq!(metadata.permissions().mode() & 0o777, 0o600);
        assert_eq!(*commands.mkswap_calls.borrow(), vec![path]);
        assert!(commands.swapon_calls.borrow().is_empty());
    }

    /// Runs the real mkswap, but first moves the created file away and leaves a symlink to
    /// `victim` under its name, the swap an attacker would race in after the file is closed.
    struct SymlinkSwappingCommands {
        target: PathBuf,
        moved_to: PathBuf,
        victim: PathBuf,
    }

    impl SwapCommands for SymlinkSwappingCommands {
        fn mkswap(&self, device: &Path) -> Result<()> {
            fs::rename(&self.target, &self.moved_to)?;
            std::os::unix::fs::symlink(&self.victim, &self.target)?;
            SystemCommands.mkswap(device)
        }

        fn swapon(&self, _path: &Path, _priority: i16) -> Result<()> {
            Ok(())
        }
    }

    fn has_magic_at(path: &Path) -> bool {
        has_swap_magic(&mut File::open(path).unwrap()).unwrap()
    }

    #[test]
    fn mkswap_formats_the_created_file_even_if_its_name_now_points_elsewhere() {
        let directory = TempDir::new();
        let victim = directory.join("victim");
        fs::write(&victim, vec![b'x'; 2 * 1024 * 1024]).unwrap();
        let commands = SymlinkSwappingCommands {
            target: directory.join("swapfile"),
            moved_to: directory.join("created"),
            victim: victim.clone(),
        };
        let request = CreateSwapRequest {
            path: commands.target.clone(),
            size_bytes: MIB,
            priority: SwapPriority::try_from(-1).unwrap(),
            plan: CREATE_ONLY,
        };
        let mut events = Vec::new();

        run_steps(
            &commands,
            request,
            &CancellationToken::new(),
            &mut |progress| events.push(progress),
        );

        assert_eq!(
            StepRun { events }.last_status(StepId::Mkswap),
            Some(StepStatus::Done)
        );
        assert!(has_magic_at(&directory.join("created")));
        assert!(fs::read(&victim).unwrap().iter().all(|byte| *byte == b'x'));
    }

    #[test]
    fn real_mkswap_writes_the_swap_signature_into_the_new_file() {
        let directory = TempDir::new();
        let path = directory.join("swapfile");
        let request = CreateSwapRequest {
            path: path.clone(),
            size_bytes: MIB,
            priority: SwapPriority::try_from(-1).unwrap(),
            plan: CREATE_ONLY,
        };
        let mut events = Vec::new();

        run_steps(
            &SystemCommands,
            request,
            &CancellationToken::new(),
            &mut |progress| events.push(progress),
        );

        assert_eq!(
            StepRun { events }.last_status(StepId::Mkswap),
            Some(StepStatus::Done)
        );
        assert!(has_magic_at(&path));
    }

    /// Cancels as soon as `trigger` is reported done, the way the bridge would mid-run.
    fn run_cancelling_after(
        commands: &FakeCommands,
        path: &Path,
        plan: CreateSwapPlan,
        trigger: StepId,
    ) -> StepRun {
        let cancel = CancellationToken::new();
        let mut events = Vec::new();
        let request = CreateSwapRequest {
            path: path.to_path_buf(),
            size_bytes: MIB,
            priority: SwapPriority::try_from(-1).unwrap(),
            plan,
        };
        run_steps(commands, request, &cancel, &mut |progress| {
            if matches!(
                &progress,
                CreateSwapProgress::StepUpdate { step, status: StepStatus::Done } if *step == trigger
            ) {
                cancel.cancel();
            }
            events.push(progress);
        });
        StepRun { events }
    }

    const CANCELLED: &str = "cancelled: swaptop is shutting down";

    #[test]
    fn cancel_before_mkswap_removes_the_file_and_runs_no_further_step() {
        let directory = TempDir::new();
        let path = directory.join("swapfile");
        let commands = FakeCommands::succeeding();

        let run = run_cancelling_after(&commands, &path, CREATE_AND_ACTIVATE, StepId::Permissions);

        assert_eq!(
            run.last_status(StepId::Mkswap),
            Some(StepStatus::Error(CANCELLED.to_string()))
        );
        assert_eq!(run.last_status(StepId::Swapon), None);
        assert!(!path.exists());
        assert!(commands.mkswap_calls.borrow().is_empty());
        assert!(commands.swapon_calls.borrow().is_empty());
    }

    #[test]
    fn cancel_before_the_disk_space_check_creates_nothing() {
        let directory = TempDir::new();
        let path = directory.join("swapfile");
        let commands = FakeCommands::succeeding();

        let run = run_cancelling_after(&commands, &path, CREATE_ONLY, StepId::TargetFile);

        assert_eq!(
            run.last_status(StepId::DiskSpace),
            Some(StepStatus::Error(CANCELLED.to_string()))
        );
        assert_eq!(run.last_status(StepId::Allocate), None);
        assert!(!path.exists());
    }

    #[test]
    fn cancel_after_mkswap_keeps_the_valid_swap_file_and_skips_swapon() {
        let directory = TempDir::new();
        let path = directory.join("swapfile");
        let commands = FakeCommands::succeeding();

        let run = run_cancelling_after(&commands, &path, CREATE_AND_ACTIVATE, StepId::Mkswap);

        assert_eq!(
            run.last_status(StepId::Swapon),
            Some(StepStatus::Error(CANCELLED.to_string()))
        );
        assert!(path.exists());
        assert!(commands.swapon_calls.borrow().is_empty());
    }

    #[test]
    fn activates_with_requested_priority_after_creation() {
        let directory = TempDir::new();
        let path = directory.join("swapfile");
        let commands = FakeCommands::succeeding();

        let run = run_with(&commands, &path, MIB, 7, CREATE_AND_ACTIVATE);

        assert_eq!(run.last_status(StepId::Swapon), Some(StepStatus::Done));
        assert_eq!(*commands.swapon_calls.borrow(), vec![(path, 7)]);
    }

    #[test]
    fn mkswap_failure_removes_the_file_created_by_this_run() {
        let directory = TempDir::new();
        let path = directory.join("swapfile");
        let commands = FakeCommands::failing_mkswap("boom");

        let run = run_with(&commands, &path, MIB, -1, CREATE_AND_ACTIVATE);

        assert_eq!(
            run.last_status(StepId::Mkswap),
            Some(StepStatus::Error("mkswap failed: boom".to_string()))
        );
        assert!(!path.exists());
        assert!(commands.swapon_calls.borrow().is_empty());
    }

    #[test]
    fn allocation_failure_removes_the_file_before_reporting_the_error() {
        let directory = TempDir::new();
        let path = directory.join("swapfile");
        let commands = FakeCommands::succeeding();
        let mut file_existed_when_error_was_reported = None;

        let outcome = build_swap_file(
            &commands,
            &path,
            u64::MAX,
            Allocator::Fallocate,
            &CancellationToken::new(),
            &mut |progress| {
                if let CreateSwapProgress::StepUpdate {
                    step: StepId::Allocate,
                    status: StepStatus::Error(_),
                } = progress
                {
                    file_existed_when_error_was_reported = Some(path.exists());
                }
            },
        );

        assert_eq!(outcome, None);
        assert_eq!(file_existed_when_error_was_reported, Some(false));
        assert!(commands.mkswap_calls.borrow().is_empty());
    }

    #[test]
    fn swapon_failure_keeps_the_valid_swap_file() {
        let directory = TempDir::new();
        let path = directory.join("swapfile");
        let commands = FakeCommands::failing_swapon(nix::libc::EPERM);

        let run = run_with(&commands, &path, MIB, -1, CREATE_AND_ACTIVATE);

        assert_eq!(
            run.last_status(StepId::Swapon),
            Some(StepStatus::Error(
                "swapon failed: Operation not permitted (os error 1)".to_string()
            ))
        );
        assert!(path.exists());
    }

    #[test]
    fn activate_only_skips_creation_and_runs_swapon() {
        let directory = TempDir::new();
        let path = directory.join("swapfile");
        fs::write(&path, swap_header_bytes()).unwrap();
        let commands = FakeCommands::succeeding();

        let run = run_with(&commands, &path, MIB, 3, CreateSwapPlan::ActivateOnly);

        assert_eq!(run.last_status(StepId::Swapon), Some(StepStatus::Done));
        assert_eq!(run.last_status(StepId::DiskSpace), None);
        assert!(commands.mkswap_calls.borrow().is_empty());
        assert_eq!(*commands.swapon_calls.borrow(), vec![(path, 3)]);
    }
}
