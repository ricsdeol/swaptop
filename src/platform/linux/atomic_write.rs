//! Replacing a file so a reader, or a crash, sees the old content or the new one, never half.

use std::fs::{self, File, OpenOptions};
use std::io::{self, Write};
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

const PRIVATE_MODE: u32 = 0o600;

static NEXT_TEMPORARY_ID: AtomicU64 = AtomicU64::new(0);

/// Who owns the new file; `None` leaves it to the user swaptop runs as.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Owner {
    pub user_id: u32,
    pub group_id: u32,
}

/// Writes `content` to a temporary file in the directory of `target`, created exclusively under
/// a name of its own and never through a symlink, gives it `mode` (and `owner`), flushes it,
/// renames it over `target` and flushes the directory. A `target` that is a symlink is refused:
/// the rename would replace the link, not the file it points to. The temporary file is removed
/// when anything before the rename fails. If only the final flush of the directory fails the
/// content is in place already, and the error says so.
pub(super) fn replace(
    target: &Path,
    content: &[u8],
    mode: u32,
    owner: Option<Owner>,
) -> io::Result<()> {
    let directory = target
        .parent()
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "path has no directory"))?;
    let file_name = target
        .file_name()
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "path has no file name"))?
        .to_string_lossy();
    if fs::symlink_metadata(target).is_ok_and(|metadata| metadata.file_type().is_symlink()) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "the target is a symlink: refusing to replace it",
        ));
    }
    let temporary_id = NEXT_TEMPORARY_ID.fetch_add(1, Ordering::Relaxed);
    let temporary = directory.join(format!(
        ".{file_name}.swaptop-{}-{temporary_id}.tmp",
        std::process::id()
    ));

    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(PRIVATE_MODE)
        .custom_flags(nix::libc::O_NOFOLLOW)
        .open(&temporary)?;
    let guard = TemporaryFile {
        path: temporary,
        armed: true,
    };
    file.write_all(content)?;
    if let Some(owner) = owner {
        std::os::unix::fs::fchown(&file, Some(owner.user_id), Some(owner.group_id))?;
    }
    file.set_permissions(fs::Permissions::from_mode(mode))?;
    file.sync_all()?;
    drop(file);
    fs::rename(&guard.path, target)?;
    guard.disarm();
    File::open(directory)
        .and_then(|handle| handle.sync_all())
        .map_err(|error| {
            io::Error::new(
                error.kind(),
                format!("the file was written, but flushing its directory failed, so it may not survive a crash: {error}"),
            )
        })
}

struct TemporaryFile {
    path: PathBuf,
    armed: bool,
}

impl TemporaryFile {
    fn disarm(mut self) {
        self.armed = false;
    }
}

impl Drop for TemporaryFile {
    fn drop(&mut self) {
        if self.armed {
            let _ = fs::remove_file(&self.path);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::TempDir;
    use std::os::unix::fs::MetadataExt;

    fn names_in(directory: &TempDir) -> Vec<String> {
        let mut names: Vec<String> = fs::read_dir(directory.path())
            .unwrap()
            .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        names
    }

    #[test]
    fn replacing_swaps_the_content_and_sets_the_mode() {
        let directory = TempDir::new();
        let target = directory.join("file");
        fs::write(&target, "old").unwrap();

        replace(&target, b"new", 0o640, None).unwrap();

        assert_eq!(fs::read_to_string(&target).unwrap(), "new");
        assert_eq!(fs::metadata(&target).unwrap().mode() & 0o7777, 0o640);
        assert_eq!(names_in(&directory), ["file"]);
    }

    #[test]
    fn replacing_creates_a_file_that_was_not_there() {
        let directory = TempDir::new();
        let target = directory.join("file");

        replace(&target, b"new", 0o644, None).unwrap();

        assert_eq!(fs::read_to_string(&target).unwrap(), "new");
    }

    #[test]
    fn the_owner_of_the_current_user_is_accepted() {
        let directory = TempDir::new();
        let target = directory.join("file");
        let metadata = fs::metadata(directory.path()).unwrap();
        let owner = Owner {
            user_id: metadata.uid(),
            group_id: metadata.gid(),
        };

        replace(&target, b"new", 0o600, Some(owner)).unwrap();

        assert_eq!(fs::metadata(&target).unwrap().uid(), owner.user_id);
    }

    #[test]
    fn a_leftover_of_an_earlier_run_is_left_alone_and_does_not_block_the_write() {
        let directory = TempDir::new();
        let target = directory.join("file");
        fs::write(directory.join(".file.swaptop-tmp"), "crashed").unwrap();

        replace(&target, b"new", 0o644, None).unwrap();

        assert_eq!(names_in(&directory), [".file.swaptop-tmp", "file"]);
    }

    #[test]
    fn every_replacement_uses_a_temporary_name_of_its_own() {
        let directory = TempDir::new();
        let target = directory.join("file");

        replace(&target, b"one", 0o644, None).unwrap();
        replace(&target, b"two", 0o644, None).unwrap();

        assert_eq!(fs::read_to_string(&target).unwrap(), "two");
        assert_eq!(names_in(&directory), ["file"]);
    }

    #[test]
    fn a_symlinked_target_is_refused_and_untouched() {
        let directory = TempDir::new();
        let real = directory.join("real");
        fs::write(&real, "old").unwrap();
        let link = directory.join("link");
        std::os::unix::fs::symlink(&real, &link).unwrap();

        let result = replace(&link, b"new", 0o644, None);

        assert_eq!(result.unwrap_err().kind(), io::ErrorKind::InvalidInput);
        assert_eq!(fs::read_to_string(&real).unwrap(), "old");
        assert_eq!(names_in(&directory), ["link", "real"]);
    }

    #[test]
    fn a_failed_rename_removes_the_temporary_file() {
        let directory = TempDir::new();
        let target = directory.join("file");
        fs::create_dir(&target).unwrap();

        let result = replace(&target, b"new", 0o644, None);

        assert!(result.is_err());
        assert_eq!(names_in(&directory), ["file"]);
    }

    #[test]
    fn a_path_without_a_directory_or_a_file_name_is_refused() {
        assert!(replace(Path::new("/"), b"new", 0o644, None).is_err());
        assert!(replace(Path::new("/tmp/.."), b"new", 0o644, None).is_err());
    }
}
