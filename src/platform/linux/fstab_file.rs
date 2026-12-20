//! Changes to the real fstab file. The edit itself is `platform::fstab`; this is the part
//! that touches the disk, and it never leaves a half-written `/etc/fstab` behind.

use std::fs::{self, File, OpenOptions};
use std::io::{self, Write};
use std::os::unix::fs::{MetadataExt, OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

use crate::platform::fstab::{self, DeviceKey, FstabRefusal, Resolver};
use crate::platform::{PlatformError, Result};

const BACKUP_SUFFIX: &str = ".swaptop.bak";
const PRIVATE_MODE: u32 = 0o600;
const PERMISSION_BITS: u32 = 0o7777;

pub(super) struct FstabFile {
    path: PathBuf,
    backup_done: AtomicBool,
}

impl FstabFile {
    pub(super) fn new(path: PathBuf) -> Self {
        Self {
            path,
            backup_done: AtomicBool::new(false),
        }
    }

    pub(super) fn path(&self) -> &Path {
        &self.path
    }

    pub(super) fn backup_path(&self) -> PathBuf {
        let mut name = self.path.clone().into_os_string();
        name.push(BACKUP_SUFFIX);
        PathBuf::from(name)
    }

    pub(super) fn add(
        &self,
        device: &DeviceKey,
        priority: Option<i16>,
        resolve: Resolver<'_>,
    ) -> Result<()> {
        self.edit(|content| fstab::with_swap_entry(content, device, priority, resolve))
    }

    pub(super) fn remove(&self, device: &DeviceKey, resolve: Resolver<'_>) -> Result<()> {
        self.edit(|content| fstab::without_swap_entry(content, device, resolve))
    }

    /// Reads the file as it is now, so a diff the user confirmed minutes ago is checked
    /// against the current content, not the one it was drawn from.
    fn edit(
        &self,
        change: impl FnOnce(&[u8]) -> std::result::Result<Vec<u8>, FstabRefusal>,
    ) -> Result<()> {
        let io_error = |source| PlatformError::FstabIo {
            path: self.path.clone(),
            source,
        };
        let metadata = fs::symlink_metadata(&self.path).map_err(io_error)?;
        if metadata.file_type().is_symlink() {
            return Err(PlatformError::FstabIsSymlink {
                path: self.path.clone(),
            });
        }
        let content = fs::read(&self.path).map_err(io_error)?;
        let edited = change(&content)?;
        if !self.backup_done.load(Ordering::Acquire) {
            write_atomically(&self.backup_path(), &content, &metadata).map_err(|source| {
                PlatformError::FstabIo {
                    path: self.backup_path(),
                    source,
                }
            })?;
            self.backup_done.store(true, Ordering::Release);
        }
        write_atomically(&self.path, &edited, &metadata).map_err(io_error)
    }
}

/// Writes to a temporary file next to `target` and renames it over, so a reader sees the
/// old content or the new one. Owner and permission bits are copied from `original`.
fn write_atomically(target: &Path, content: &[u8], original: &fs::Metadata) -> io::Result<()> {
    let directory = target.parent().unwrap_or(Path::new("/"));
    let file_name = target
        .file_name()
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "path has no file name"))?;
    let mut temporary_name = std::ffi::OsString::from(".");
    temporary_name.push(file_name);
    temporary_name.push(format!(".swaptop-{}.tmp", std::process::id()));
    let temporary_path = directory.join(temporary_name);

    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(PRIVATE_MODE)
        .custom_flags(nix::libc::O_NOFOLLOW)
        .open(&temporary_path)?;
    let temporary = TemporaryFile::new(temporary_path);
    file.write_all(content)?;
    std::os::unix::fs::fchown(&file, Some(original.uid()), Some(original.gid()))?;
    file.set_permissions(fs::Permissions::from_mode(
        original.mode() & PERMISSION_BITS,
    ))?;
    file.sync_all()?;
    drop(file);
    fs::rename(&temporary.path, target)?;
    temporary.disarm();
    File::open(directory)?.sync_all()
}

/// Removes the temporary file unless the rename took it.
struct TemporaryFile {
    path: PathBuf,
    armed: AtomicBool,
}

impl TemporaryFile {
    fn new(path: PathBuf) -> Self {
        Self {
            path,
            armed: AtomicBool::new(true),
        }
    }

    fn disarm(&self) {
        self.armed.store(false, Ordering::Release);
    }
}

impl Drop for TemporaryFile {
    fn drop(&mut self) {
        if self.armed.load(Ordering::Acquire) {
            let _ = fs::remove_file(&self.path);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::platform::fstab::FsSpec;
    use crate::test_support::TempDir;

    const ORIGINAL: &str = "# comment\n/dev/sda1 / ext4 defaults 0 1\n";

    fn nothing_resolves(_: &FsSpec) -> Option<PathBuf> {
        None
    }

    fn device(path: &str) -> DeviceKey {
        DeviceKey {
            path: path.into(),
            canonical: path.into(),
        }
    }

    fn fstab_in(directory: &TempDir) -> FstabFile {
        let path = directory.join("fstab");
        fs::write(&path, ORIGINAL).unwrap();
        FstabFile::new(path)
    }

    fn read(path: &Path) -> String {
        fs::read_to_string(path).unwrap()
    }

    fn names_in(directory: &TempDir) -> Vec<String> {
        let mut names: Vec<String> = fs::read_dir(directory.path())
            .unwrap()
            .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        names
    }

    #[test]
    fn adding_appends_the_line_and_backs_up_the_original() {
        let directory = TempDir::new();
        let file = fstab_in(&directory);

        file.add(&device("/swap1"), Some(0), &nothing_resolves)
            .unwrap();

        assert_eq!(
            read(file.path()),
            format!("{ORIGINAL}/swap1  none  swap  defaults,pri=0  0  0\n")
        );
        assert_eq!(read(&file.backup_path()), ORIGINAL);
        assert_eq!(names_in(&directory), ["fstab", "fstab.swaptop.bak"]);
    }

    #[test]
    fn the_backup_is_made_once_per_session() {
        let directory = TempDir::new();
        let file = fstab_in(&directory);

        file.add(&device("/swap1"), None, &nothing_resolves)
            .unwrap();
        file.add(&device("/swap2"), None, &nothing_resolves)
            .unwrap();

        assert_eq!(read(&file.backup_path()), ORIGINAL);
    }

    #[test]
    fn a_new_session_overwrites_the_backup_with_the_file_it_found() {
        let directory = TempDir::new();
        let first = fstab_in(&directory);
        first
            .add(&device("/swap1"), None, &nothing_resolves)
            .unwrap();
        let after_first = read(first.path());

        let second = FstabFile::new(first.path().to_path_buf());
        second
            .add(&device("/swap2"), None, &nothing_resolves)
            .unwrap();

        assert_eq!(read(&second.backup_path()), after_first);
    }

    #[test]
    fn removing_cuts_the_line_and_keeps_the_rest() {
        let directory = TempDir::new();
        let file = fstab_in(&directory);
        file.add(&device("/swap1"), None, &nothing_resolves)
            .unwrap();

        file.remove(&device("/swap1"), &nothing_resolves).unwrap();

        assert_eq!(read(file.path()), ORIGINAL);
    }

    #[test]
    fn a_refusal_leaves_the_file_and_the_directory_untouched() {
        let directory = TempDir::new();
        let file = fstab_in(&directory);

        let result = file.remove(&device("/swap1"), &nothing_resolves);

        assert!(matches!(
            result,
            Err(PlatformError::Fstab(FstabRefusal::NotPersisted))
        ));
        assert_eq!(read(file.path()), ORIGINAL);
        assert_eq!(names_in(&directory), ["fstab"]);
    }

    #[test]
    fn the_edit_keeps_the_permission_bits() {
        let directory = TempDir::new();
        let file = fstab_in(&directory);
        fs::set_permissions(file.path(), fs::Permissions::from_mode(0o640)).unwrap();

        file.add(&device("/swap1"), None, &nothing_resolves)
            .unwrap();

        let mode = |path: &Path| fs::metadata(path).unwrap().mode() & PERMISSION_BITS;
        assert_eq!(mode(file.path()), 0o640);
        assert_eq!(mode(&file.backup_path()), 0o640);
    }

    #[test]
    fn a_symlinked_fstab_is_refused() {
        let directory = TempDir::new();
        let real = directory.join("real");
        fs::write(&real, ORIGINAL).unwrap();
        let link = directory.join("fstab");
        std::os::unix::fs::symlink(&real, &link).unwrap();
        let file = FstabFile::new(link);

        let result = file.add(&device("/swap1"), None, &nothing_resolves);

        assert!(matches!(result, Err(PlatformError::FstabIsSymlink { .. })));
        assert_eq!(read(&real), ORIGINAL);
    }

    #[test]
    fn a_missing_fstab_is_an_error_not_a_new_file() {
        let directory = TempDir::new();
        let file = FstabFile::new(directory.join("fstab"));

        let result = file.add(&device("/swap1"), None, &nothing_resolves);

        assert!(matches!(result, Err(PlatformError::FstabIo { .. })));
        assert!(names_in(&directory).is_empty());
    }

    #[test]
    fn a_failed_write_leaves_no_temporary_file() {
        let directory = TempDir::new();
        let file = fstab_in(&directory);
        let temporary = directory.join(&format!(".fstab.swaptop-{}.tmp", std::process::id()));
        fs::write(&temporary, "in the way").unwrap();

        let result = file.add(&device("/swap1"), None, &nothing_resolves);

        assert!(matches!(result, Err(PlatformError::FstabIo { .. })));
        assert_eq!(read(file.path()), ORIGINAL);
        assert_eq!(read(&temporary), "in the way");
    }
}
