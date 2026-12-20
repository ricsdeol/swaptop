/// Free space demanded for a swap file of `needed` bytes: a 10% margin for filesystem
/// metadata. The wizard refuses with it before submitting and the backend with it while running.
pub fn required_space(needed: u64) -> u64 {
    needed.saturating_add(needed / 10)
}

/// What is at the path of a swap file about to be created.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExistingTarget {
    Missing,
    /// A regular file that already has a swap header: the wizard activates it instead.
    SwapFile,
    /// Something the creation will refuse to overwrite.
    Other,
}

/// What the backend learned about the place a swap file would go. Anything it could not read
/// stays `None`, and the wizard hints only at what is known.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TargetInspection {
    /// The path typed in the wizard when this was asked, so a late answer is told apart.
    pub path: String,
    /// False only when the backend looked and the directory is not there.
    pub directory_exists: bool,
    pub filesystem: Option<String>,
    pub free_bytes: Option<u64>,
    pub existing: ExistingTarget,
    /// Only for btrfs: whether the directory is `nodatacow`, which new files inherit and
    /// `swapon` demands.
    pub btrfs_nodatacow: Option<bool>,
}

impl TargetInspection {
    /// The answer when nothing was looked at: nothing is known, so nothing is reported missing.
    pub fn unknown(path: String) -> Self {
        Self {
            path,
            directory_exists: true,
            filesystem: None,
            free_bytes: None,
            existing: ExistingTarget::Missing,
            btrfs_nodatacow: None,
        }
    }

    pub fn is_btrfs(&self) -> bool {
        self.filesystem.as_deref() == Some("btrfs")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_margin_is_ten_percent() {
        assert_eq!(required_space(1000), 1100);
        assert_eq!(required_space(0), 0);
        assert_eq!(required_space(u64::MAX), u64::MAX);
    }

    #[test]
    fn only_btrfs_is_btrfs() {
        let mut inspection = TargetInspection::unknown("/swap".into());
        assert!(!inspection.is_btrfs());
        inspection.filesystem = Some("btrfs".into());
        assert!(inspection.is_btrfs());
        inspection.filesystem = Some("ext4".into());
        assert!(!inspection.is_btrfs());
    }
}
