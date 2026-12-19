use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

static NEXT_DIRECTORY_ID: AtomicU64 = AtomicU64::new(0);

/// Directory under the system temp dir, unique per process and call, removed on drop
/// even when an assertion in the test panics.
pub struct TempDir {
    path: PathBuf,
}

impl TempDir {
    pub fn new() -> Self {
        let directory_id = NEXT_DIRECTORY_ID.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "swaptop-test-{}-{directory_id}",
            std::process::id()
        ));
        std::fs::create_dir_all(&path).expect("test temp dir must be creatable");
        Self { path }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn join(&self, name: &str) -> PathBuf {
        self.path.join(name)
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.path);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn directories_are_unique_and_removed_on_drop() {
        let first = TempDir::new();
        let second = TempDir::new();
        assert_ne!(first.path(), second.path());
        assert!(first.path().is_dir());

        let removed_path = first.path().to_path_buf();
        drop(first);
        assert!(!removed_path.exists());
    }

    #[test]
    fn join_places_entries_inside_the_directory() {
        let directory = TempDir::new();
        assert_eq!(directory.join("swapfile").parent(), Some(directory.path()));
    }
}
