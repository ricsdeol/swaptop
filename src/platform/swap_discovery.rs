use std::collections::HashSet;
use std::path::{Path, PathBuf};

use super::parse_swap_header;
use crate::platform::{SwapDevice, SwapKind};

/// Matches `name` against `pattern` containing at most one `*` wildcard.
fn matches_pattern(name: &str, pattern: &str) -> bool {
    match pattern.find('*') {
        None => name == pattern,
        Some(wildcard_pos) => {
            let prefix = &pattern[..wildcard_pos];
            let suffix = &pattern[wildcard_pos + 1..];
            name.len() >= prefix.len() + suffix.len()
                && name.starts_with(prefix)
                && name.ends_with(suffix)
        }
    }
}

/// Check if `path` is a regular file with a valid swap magic header.
/// Returns `None` silently on any I/O or permission error.
pub(crate) fn probe_swap_file(path: &Path) -> Option<SwapDevice> {
    let metadata = std::fs::metadata(path).ok()?;
    if !metadata.is_file() {
        return None;
    }
    let size = metadata.len();
    if size < 4096 {
        return None;
    }
    let mut file = std::fs::File::open(path).ok()?;
    let mut header = [0u8; 4096];
    std::io::Read::read_exact(&mut file, &mut header).ok()?;
    parse_swap_header(&header, size)?;
    Some(SwapDevice {
        path: path.to_path_buf(),
        total: size,
        used: 0,
        priority: 0,
        kind: SwapKind::File,
        active: false,
    })
}

pub(crate) fn discover_inactive_swap_files(
    active_paths: &HashSet<PathBuf>,
    scan_dirs: &[(&str, &[&str])],
) -> Vec<SwapDevice> {
    let mut devices = Vec::new();
    for &(dir, patterns) in scan_dirs {
        let entries = match std::fs::read_dir(dir) {
            Ok(entries) => entries,
            Err(_) => continue,
        };
        for entry in entries.filter_map(|entry| entry.ok()) {
            let path = entry.path();
            if active_paths.contains(&path) {
                continue;
            }
            let name = match path.file_name().and_then(|name| name.to_str()) {
                Some(name) => name,
                None => continue,
            };
            if patterns
                .iter()
                .any(|pattern| matches_pattern(name, pattern))
                && let Some(device) = probe_swap_file(&path)
            {
                devices.push(device);
            }
        }
    }
    devices
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;
    use std::path::PathBuf;

    #[test]
    fn matches_exact_name() {
        assert!(matches_pattern("swapfile", "swapfile"));
    }

    #[test]
    fn prefix_wildcard_matches() {
        assert!(matches_pattern("swapfile", "swap*"));
        assert!(matches_pattern("swapfile1", "swap*"));
        assert!(matches_pattern("swap", "swap*"));
        assert!(matches_pattern("swap.img", "swap*"));
    }

    #[test]
    fn suffix_wildcard_matches() {
        assert!(matches_pattern("data.swap", "*.swap"));
        assert!(matches_pattern("big.swap", "*.swap"));
        assert!(matches_pattern("myfile.img", "*.img"));
    }

    #[test]
    fn prefix_and_suffix_wildcard_matches() {
        assert!(matches_pattern("swapfile1.bak", "swap*.bak"));
    }

    #[test]
    fn rejects_non_matching_names() {
        assert!(!matches_pattern("readme.txt", "swap*"));
        assert!(!matches_pattern("data.txt", "*.swap"));
        assert!(!matches_pattern("swapfile", "swapfile2"));
    }

    #[test]
    fn empty_name_matches_lone_star() {
        assert!(matches_pattern("", "*"));
    }

    #[test]
    fn empty_name_rejects_non_star_pattern() {
        assert!(!matches_pattern("", "swap*"));
    }

    #[test]
    fn pattern_without_star_requires_exact_match() {
        assert!(matches_pattern("swap.img", "swap.img"));
        assert!(!matches_pattern("swap.img2", "swap.img"));
    }

    #[test]
    fn probe_returns_none_for_nonexistent() {
        let result = probe_swap_file(Path::new("/tmp/nonexistent_swap_probe_test_xyz"));
        assert!(result.is_none());
    }

    #[test]
    fn probe_returns_none_for_small_file() {
        use std::io::Write;
        let dir = std::env::temp_dir();
        let path = dir.join("swaptop_discovery_test_small");
        let mut file = std::fs::File::create(&path).unwrap();
        file.write_all(&[0u8; 512]).unwrap();
        drop(file);
        assert!(probe_swap_file(&path).is_none());
        std::fs::remove_file(&path).unwrap();
    }

    #[test]
    fn probe_returns_none_for_non_swap() {
        use std::io::Write;
        let dir = std::env::temp_dir();
        let path = dir.join("swaptop_discovery_test_non_swap");
        let mut file = std::fs::File::create(&path).unwrap();
        file.write_all(&[0u8; 4096]).unwrap();
        drop(file);

        let result = probe_swap_file(&path);
        assert!(result.is_none());

        std::fs::remove_file(&path).unwrap();
    }

    #[test]
    fn probe_returns_device_for_swap_magic() {
        use std::io::Write;
        let dir = std::env::temp_dir();
        let path = dir.join("swaptop_discovery_test_swap_magic");
        let mut header = vec![0u8; 4096];
        header[4086..4096].copy_from_slice(b"SWAPSPACE2");
        let mut file = std::fs::File::create(&path).unwrap();
        file.write_all(&header).unwrap();
        drop(file);

        let result = probe_swap_file(&path);
        assert!(result.is_some());
        let device = result.unwrap();
        assert_eq!(device.path, path);
        assert!(!device.active);
        assert!(matches!(device.kind, SwapKind::File));
        assert_eq!(device.total, 4096);

        std::fs::remove_file(&path).unwrap();
    }

    #[test]
    fn discover_finds_swap_file_matching_pattern() {
        use std::io::Write;
        let dir = std::env::temp_dir().join("swaptop_discover_test");
        std::fs::create_dir_all(&dir).unwrap();

        let path = dir.join("swapfile1");
        let mut header = vec![0u8; 4096];
        header[4086..4096].copy_from_slice(b"SWAPSPACE2");
        let mut file = std::fs::File::create(&path).unwrap();
        file.write_all(&header).unwrap();
        drop(file);

        let active = HashSet::new();
        let scan_dirs: &[(&str, &[&str])] = &[(dir.to_str().unwrap(), &["swap*"])];
        let found = discover_inactive_swap_files(&active, scan_dirs);

        assert!(found.iter().any(|device| device.path == path));

        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn discover_skips_active_paths() {
        use std::io::Write;
        let dir = std::env::temp_dir().join("swaptop_discover_skip_test");
        std::fs::create_dir_all(&dir).unwrap();

        let path = dir.join("swapfile");
        let mut header = vec![0u8; 4096];
        header[4086..4096].copy_from_slice(b"SWAPSPACE2");
        let mut file = std::fs::File::create(&path).unwrap();
        file.write_all(&header).unwrap();
        drop(file);

        let active: HashSet<PathBuf> = [path.clone()].into_iter().collect();
        let scan_dirs: &[(&str, &[&str])] = &[(dir.to_str().unwrap(), &["swap*"])];
        let found = discover_inactive_swap_files(&active, scan_dirs);

        assert!(!found.iter().any(|device| device.path == path));

        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn discover_ignores_non_matching_files() {
        use std::io::Write;
        let dir = std::env::temp_dir().join("swaptop_discover_nomatch_test");
        std::fs::create_dir_all(&dir).unwrap();

        let path = dir.join("readme.txt");
        let mut header = vec![0u8; 4096];
        header[4086..4096].copy_from_slice(b"SWAPSPACE2");
        let mut file = std::fs::File::create(&path).unwrap();
        file.write_all(&header).unwrap();
        drop(file);

        let active = HashSet::new();
        let scan_dirs: &[(&str, &[&str])] = &[(dir.to_str().unwrap(), &["swap*"])];
        let found = discover_inactive_swap_files(&active, scan_dirs);

        assert!(found.is_empty());

        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn discover_ignores_nonexistent_dir() {
        let active = HashSet::new();
        let scan_dirs: &[(&str, &[&str])] = &[("/tmp/swaptop_nonexistent_dir_xyz", &["swap*"])];
        let found = discover_inactive_swap_files(&active, scan_dirs);
        assert!(found.is_empty());
    }
}
