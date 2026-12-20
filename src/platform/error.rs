use std::io;
use std::path::PathBuf;

use human_bytes::human_bytes;

use super::fstab::FstabRefusal;
use super::tuning::TunableRejected;

pub type Result<T> = std::result::Result<T, PlatformError>;

/// Failures of the platform layer. The bridge turns them into text only where the UI shows
/// a message (`OpStatus::Error`, `StepStatus::Error`, `Action::SetError`).
#[derive(Debug, thiserror::Error)]
pub enum PlatformError {
    #[error(transparent)]
    Io(#[from] io::Error),
    #[error("cannot query system information: {0}")]
    SystemInfo(#[from] sysinfo::Error),
    #[error("{0}")]
    Unsupported(&'static str),
    #[error("swapon failed: {0}")]
    Swapon(#[source] io::Error),
    #[error("swapoff failed: {0}")]
    Swapoff(#[source] io::Error),
    #[error(transparent)]
    SignalRefused(#[from] SignalRefused),
    #[error("kill failed: {0}")]
    Kill(#[source] io::Error),
    #[error("cannot inspect {}: {source}", path.display())]
    Inspect { path: PathBuf, source: io::Error },
    #[error("refusing to delete {}: not a regular file", path.display())]
    NotRegularFile { path: PathBuf },
    #[error("cannot check free space: {0}")]
    FreeSpace(#[source] io::Error),
    #[error(
        "not enough space: need {} (incl. 10% margin), have {}",
        human_bytes(*required as f64),
        human_bytes(*available as f64)
    )]
    InsufficientSpace { required: u64, available: u64 },
    #[error("target is a symlink — refusing to follow it")]
    TargetIsSymlink,
    #[error("file exists and is not a swap file — refusing to overwrite")]
    TargetNotSwap,
    #[error("cannot inspect target: {0}")]
    InspectTarget(#[source] io::Error),
    #[error("cannot create file: {0}")]
    CreateFile(#[source] io::Error),
    #[error("{allocator} failed: {source}")]
    Allocate {
        allocator: &'static str,
        source: io::Error,
    },
    #[error("chmod failed: {0}")]
    Chmod(#[source] io::Error),
    #[error("mkswap failed: mkswap not found in /usr/sbin, /sbin, /usr/bin or /bin")]
    MkswapNotFound,
    #[error("mkswap failed: {0}")]
    Mkswap(#[source] CommandError),
    #[error("cancelled: swaptop is shutting down")]
    Cancelled,
    #[error(transparent)]
    Fstab(#[from] FstabRefusal),
    #[error("cannot update {}: {source}", path.display())]
    FstabIo { path: PathBuf, source: io::Error },
    #[error("{} is a symlink: refusing to replace it", path.display())]
    FstabIsSymlink { path: PathBuf },
    #[error(transparent)]
    TunableRejected(#[from] TunableRejected),
    #[error("cannot write {name}: {source}")]
    TunableWrite {
        name: &'static str,
        source: io::Error,
    },
    #[error("cannot save {}: {source}", path.display())]
    SaveSettings { path: PathBuf, source: io::Error },
    #[error(
        "saved to {}, but {} sets it later and wins at boot",
        saved.display(),
        overriding.display()
    )]
    SavedButOverridden { saved: PathBuf, overriding: PathBuf },
}

/// An external program that could not run or exited with a failure status.
#[derive(Debug, thiserror::Error)]
pub enum CommandError {
    #[error("{0}")]
    Spawn(#[from] io::Error),
    #[error("{stderr}")]
    Exited { stderr: String },
}

/// Why a pid is never signalled: `kill` treats 0 and negative values as process groups.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum SignalRefused {
    #[error("refusing to signal pid {0}: out of range")]
    OutOfRange(u32),
    #[error("refusing to signal pid 0: it is a process group")]
    ProcessGroup,
    #[error("refusing to signal pid 1 (init)")]
    Init,
    #[error("refusing to signal swaptop itself")]
    Swaptop,
}

#[cfg(test)]
mod tests {
    use super::*;
    use rstest::rstest;

    #[rstest]
    #[case::swapon(
        PlatformError::Swapon(io::Error::from_raw_os_error(1)),
        "swapon failed: Operation not permitted (os error 1)"
    )]
    #[case::insufficient_space(
        PlatformError::InsufficientSpace { required: 1_153_433, available: 0 },
        "not enough space: need 1.1 MiB (incl. 10% margin), have 0 B"
    )]
    #[case::mkswap_exited(
        PlatformError::Mkswap(CommandError::Exited { stderr: "bad size".to_string() }),
        "mkswap failed: bad size"
    )]
    #[case::not_regular_file(
        PlatformError::NotRegularFile { path: PathBuf::from("/dev/sda2") },
        "refusing to delete /dev/sda2: not a regular file"
    )]
    #[case::tunable_write(
        PlatformError::TunableWrite { name: "vm.swappiness", source: io::Error::from_raw_os_error(13) },
        "cannot write vm.swappiness: Permission denied (os error 13)"
    )]
    #[case::save_settings(
        PlatformError::SaveSettings { path: PathBuf::from("/etc/sysctl.d/90-swaptop.conf"), source: io::Error::from_raw_os_error(30) },
        "cannot save /etc/sysctl.d/90-swaptop.conf: Read-only file system (os error 30)"
    )]
    #[case::saved_but_overridden(
        PlatformError::SavedButOverridden {
            saved: PathBuf::from("/etc/sysctl.d/90-swaptop.conf"),
            overriding: PathBuf::from("/etc/sysctl.d/99-zram.conf"),
        },
        "saved to /etc/sysctl.d/90-swaptop.conf, but /etc/sysctl.d/99-zram.conf sets it later and wins at boot"
    )]
    #[case::fstab_io(
        PlatformError::FstabIo { path: PathBuf::from("/etc/fstab"), source: io::Error::from_raw_os_error(30) },
        "cannot update /etc/fstab: Read-only file system (os error 30)"
    )]
    #[case::fstab_is_symlink(
        PlatformError::FstabIsSymlink { path: PathBuf::from("/etc/fstab") },
        "/etc/fstab is a symlink: refusing to replace it"
    )]
    #[case::signal_refused(
        PlatformError::from(SignalRefused::Init),
        "refusing to signal pid 1 (init)"
    )]
    fn message_shown_to_the_user(#[case] error: PlatformError, #[case] expected: &str) {
        assert_eq!(error.to_string(), expected);
    }
}
