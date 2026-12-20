//! What the wizard shows next to the path: the filesystem, the free space, what is already
//! at the path and whether a btrfs directory can hold a swap file.

use std::path::Path;

use super::create_swap::{Filesystem, TargetFileCheck, check_target_file, detect_filesystem};
use super::swap_syscalls::directory_is_nodatacow;
use crate::platform::{ExistingTarget, PlatformError, TargetInspection};

/// Reads only. A path that is not absolute, or whose directory is missing, yields what
/// little can be known; the wizard's own validation reports those.
pub(super) fn inspect(path_text: &str, mounts: &str) -> TargetInspection {
    let path = Path::new(path_text);
    let mut inspection = TargetInspection::unknown(path_text.to_string());
    let Some(directory) = path.parent().filter(|_| path.is_absolute()) else {
        return inspection;
    };
    inspection.directory_exists = directory.is_dir();
    if !inspection.directory_exists {
        return inspection;
    }
    inspection.free_bytes = free_bytes(directory);
    if let Filesystem::Named(name) = detect_filesystem(mounts, path) {
        if name == "btrfs" {
            inspection.btrfs_nodatacow = directory_is_nodatacow(directory).ok();
        }
        inspection.filesystem = Some(name);
    }
    inspection.existing = match check_target_file(path) {
        Ok(TargetFileCheck::DoesNotExist) => ExistingTarget::Missing,
        Ok(TargetFileCheck::AlreadySwap { .. }) => ExistingTarget::SwapFile,
        Err(PlatformError::TargetNotSwap | PlatformError::TargetIsSymlink) => ExistingTarget::Other,
        Err(_) => ExistingTarget::Missing,
    };
    inspection
}

fn free_bytes(directory: &Path) -> Option<u64> {
    let stat = nix::sys::statvfs::statvfs(directory).ok()?;
    Some(stat.blocks_available().saturating_mul(stat.fragment_size()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::TempDir;

    fn text(path: &Path) -> &str {
        path.to_str().unwrap()
    }

    #[test]
    fn a_relative_path_tells_nothing() {
        let inspection = inspect("swapfile", "");

        assert_eq!(inspection, TargetInspection::unknown("swapfile".into()));
    }

    #[test]
    fn a_missing_directory_is_reported_as_such() {
        let directory = TempDir::new();
        let path = directory.join("missing/swapfile");

        let inspection = inspect(text(&path), "");

        assert!(!inspection.directory_exists);
        assert_eq!(inspection.free_bytes, None);
    }

    #[test]
    fn a_free_directory_reports_space_and_the_filesystem_of_its_mount() {
        let directory = TempDir::new();
        let path = directory.join("swapfile");
        let mounts = format!("tmpfs {} tmpfs rw 0 0\n", directory.path().display());

        let inspection = inspect(text(&path), &mounts);

        assert!(inspection.directory_exists);
        assert!(inspection.free_bytes.is_some_and(|bytes| bytes > 0));
        assert_eq!(inspection.filesystem.as_deref(), Some("tmpfs"));
        assert_eq!(inspection.existing, ExistingTarget::Missing);
        assert_eq!(inspection.btrfs_nodatacow, None);
    }

    #[test]
    fn a_swap_header_marks_the_file_as_swap() {
        let directory = TempDir::new();
        let path = directory.join("swapfile");
        let mut header = vec![0u8; 4096];
        header[4086..4096].copy_from_slice(b"SWAPSPACE2");
        std::fs::write(&path, header).unwrap();

        assert_eq!(inspect(text(&path), "").existing, ExistingTarget::SwapFile);
    }

    #[test]
    fn a_file_that_is_not_swap_is_marked_other() {
        let directory = TempDir::new();
        let path = directory.join("notes.txt");
        std::fs::write(&path, "hello").unwrap();

        assert_eq!(inspect(text(&path), "").existing, ExistingTarget::Other);
    }

    #[test]
    fn the_answer_carries_the_path_it_was_asked_for() {
        let directory = TempDir::new();
        let path = directory.join("swapfile");

        assert_eq!(inspect(text(&path), "").path, text(&path));
    }
}
