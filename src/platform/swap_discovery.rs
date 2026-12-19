use std::collections::HashSet;
use std::fs::File;
use std::io::{self, Read};
use std::path::{Path, PathBuf};

use crate::platform::{SwapDevice, SwapKind};

/// Bytes `mkswap` writes before the magic; the magic ends the first 4 KiB page.
const SWAP_HEADER_LEN: usize = 4096;
const SWAP_MAGIC_RANGE: std::ops::Range<usize> = 4086..SWAP_HEADER_LEN;
const SWAP_MAGICS: [&[u8; 10]; 2] = [b"SWAPSPACE2", b"SWAP-SPACE"];

/// Whether `header` carries the swap signature at the end of its first page.
pub(crate) fn is_swap_header(header: &[u8]) -> bool {
    header
        .get(SWAP_MAGIC_RANGE)
        .is_some_and(|magic| SWAP_MAGICS.iter().any(|known| magic == known.as_slice()))
}

/// Reads the first page of `file` from its current position. A file shorter than one
/// page cannot be a swap area, so it yields `Ok(false)` instead of an error.
pub(crate) fn has_swap_magic(file: &mut File) -> io::Result<bool> {
    let mut header = [0u8; SWAP_HEADER_LEN];
    match file.read_exact(&mut header) {
        Ok(()) => Ok(is_swap_header(&header)),
        Err(error) if error.kind() == io::ErrorKind::UnexpectedEof => Ok(false),
        Err(error) => Err(error),
    }
}

/// Matches `name` against `pattern` containing at most one `*` wildcard.
fn matches_pattern(name: &str, pattern: &str) -> bool {
    match pattern.find('*') {
        None => name == pattern,
        Some(wildcard_position) => {
            let prefix = &pattern[..wildcard_position];
            let suffix = &pattern[wildcard_position + 1..];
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
    let mut file = File::open(path).ok()?;
    if !has_swap_magic(&mut file).ok()? {
        return None;
    }
    Some(SwapDevice {
        path: path.to_path_buf(),
        total: metadata.len(),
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
            // Patterns are ASCII, so the lossy name matches the same; the device keeps `path`.
            let name = entry.file_name().to_string_lossy().into_owned();
            if patterns
                .iter()
                .any(|pattern| matches_pattern(&name, pattern))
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
    use crate::test_support::TempDir;
    use rstest::rstest;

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

    fn swap_header() -> Vec<u8> {
        let mut header = vec![0u8; 4096];
        header[4086..4096].copy_from_slice(b"SWAPSPACE2");
        header
    }

    fn scan_dirs_of(directory: &TempDir) -> Vec<(String, Vec<&'static str>)> {
        vec![(
            directory.path().to_string_lossy().into_owned(),
            vec!["swap*"],
        )]
    }

    fn discover(active: &HashSet<PathBuf>, directory: &TempDir) -> Vec<SwapDevice> {
        let owned = scan_dirs_of(directory);
        let scan_dirs: Vec<(&str, &[&str])> = owned
            .iter()
            .map(|(dir, patterns)| (dir.as_str(), patterns.as_slice()))
            .collect();
        discover_inactive_swap_files(active, &scan_dirs)
    }

    fn page_with_magic(magic: &[u8]) -> Vec<u8> {
        let mut header = vec![0u8; 4096];
        header[4086..4096].copy_from_slice(magic);
        header
    }

    #[rstest]
    #[case::swapspace2(b"SWAPSPACE2", true)]
    #[case::legacy_swap_space(b"SWAP-SPACE", true)]
    #[case::zeros(&[0u8; 10], false)]
    #[case::lowercase(b"swapspace2", false)]
    fn is_swap_header_accepts_only_the_two_magics(#[case] magic: &[u8], #[case] expected: bool) {
        assert_eq!(is_swap_header(&page_with_magic(magic)), expected);
    }

    #[test]
    fn is_swap_header_rejects_a_buffer_shorter_than_one_page() {
        let mut short = page_with_magic(b"SWAPSPACE2");
        short.remove(0);
        assert!(!is_swap_header(&short));
    }

    #[test]
    fn has_swap_magic_is_true_for_a_swap_page() {
        let directory = TempDir::new();
        let path = directory.join("swapfile");
        std::fs::write(&path, page_with_magic(b"SWAPSPACE2")).unwrap();
        assert!(has_swap_magic(&mut File::open(&path).unwrap()).unwrap());
    }

    #[test]
    fn has_swap_magic_is_false_for_a_file_shorter_than_one_page() {
        let directory = TempDir::new();
        let path = directory.join("tiny");
        std::fs::write(&path, b"SWAPSPACE2").unwrap();
        assert!(!has_swap_magic(&mut File::open(&path).unwrap()).unwrap());
    }

    #[test]
    fn has_swap_magic_reports_read_errors() {
        let directory = TempDir::new();
        let error = has_swap_magic(&mut File::open(directory.path()).unwrap()).unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::IsADirectory);
    }

    mod proptests {
        use super::*;
        use proptest::prelude::*;

        fn non_magic() -> impl Strategy<Value = Vec<u8>> {
            prop::collection::vec(any::<u8>(), 10).prop_filter("not a swap magic", |bytes| {
                bytes.as_slice() != b"SWAPSPACE2" && bytes.as_slice() != b"SWAP-SPACE"
            })
        }

        proptest! {
            #[test]
            fn is_swap_header_never_panics(bytes in prop::collection::vec(any::<u8>(), 0..8192)) {
                let _ = is_swap_header(&bytes);
            }

            #[test]
            fn is_swap_header_rejects_any_buffer_shorter_than_one_page(
                bytes in prop::collection::vec(any::<u8>(), 0..4096),
            ) {
                prop_assert!(!is_swap_header(&bytes));
            }

            #[test]
            fn is_swap_header_accepts_either_magic_whatever_surrounds_it(
                mut bytes in prop::collection::vec(any::<u8>(), 4096..8192),
                legacy in any::<bool>(),
            ) {
                let magic: &[u8] = if legacy { b"SWAP-SPACE" } else { b"SWAPSPACE2" };
                bytes[4086..4096].copy_from_slice(magic);
                prop_assert!(is_swap_header(&bytes));
            }

            #[test]
            fn is_swap_header_rejects_any_other_ten_bytes(
                mut bytes in prop::collection::vec(any::<u8>(), 4096..8192),
                magic in non_magic(),
            ) {
                bytes[4086..4096].copy_from_slice(&magic);
                prop_assert!(!is_swap_header(&bytes));
            }
        }
    }

    #[test]
    fn probe_returns_none_for_nonexistent() {
        let directory = TempDir::new();
        assert!(probe_swap_file(&directory.join("missing")).is_none());
    }

    #[test]
    fn probe_returns_none_for_small_file() {
        let directory = TempDir::new();
        let path = directory.join("small");
        std::fs::write(&path, [0u8; 512]).unwrap();
        assert!(probe_swap_file(&path).is_none());
    }

    #[test]
    fn probe_returns_none_for_non_swap() {
        let directory = TempDir::new();
        let path = directory.join("non_swap");
        std::fs::write(&path, [0u8; 4096]).unwrap();
        assert!(probe_swap_file(&path).is_none());
    }

    #[test]
    fn probe_returns_device_for_swap_magic() {
        let directory = TempDir::new();
        let path = directory.join("swap_magic");
        std::fs::write(&path, swap_header()).unwrap();

        let device = probe_swap_file(&path).expect("swap magic must be detected");

        assert_eq!(device.path, path);
        assert!(!device.active);
        assert!(matches!(device.kind, SwapKind::File));
        assert_eq!(device.total, 4096);
    }

    #[test]
    fn discover_finds_swap_file_matching_pattern() {
        let directory = TempDir::new();
        let path = directory.join("swapfile1");
        std::fs::write(&path, swap_header()).unwrap();

        let found = discover(&HashSet::new(), &directory);

        assert!(found.iter().any(|device| device.path == path));
    }

    #[test]
    fn discover_finds_a_swap_file_whose_name_is_not_utf8_and_keeps_its_path() {
        use std::ffi::OsStr;
        use std::os::unix::ffi::OsStrExt;

        let directory = TempDir::new();
        let path = directory.path().join(OsStr::from_bytes(b"swap\xff"));
        std::fs::write(&path, swap_header()).unwrap();

        let found: Vec<PathBuf> = discover(&HashSet::new(), &directory)
            .into_iter()
            .map(|device| device.path)
            .collect();

        assert_eq!(found, vec![path]);
    }

    #[test]
    fn discover_skips_active_paths() {
        let directory = TempDir::new();
        let path = directory.join("swapfile");
        std::fs::write(&path, swap_header()).unwrap();
        let active: HashSet<PathBuf> = [path.clone()].into_iter().collect();

        let found = discover(&active, &directory);

        assert!(!found.iter().any(|device| device.path == path));
    }

    #[test]
    fn discover_ignores_non_matching_files() {
        let directory = TempDir::new();
        std::fs::write(directory.join("readme.txt"), swap_header()).unwrap();

        let found = discover(&HashSet::new(), &directory);

        assert!(found.is_empty());
    }

    #[test]
    fn discover_ignores_nonexistent_dir() {
        let directory = TempDir::new();
        let missing = directory.join("missing");
        let scan_dirs: &[(&str, &[&str])] = &[(missing.to_str().unwrap(), &["swap*"])];

        let found = discover_inactive_swap_files(&HashSet::new(), scan_dirs);

        assert!(found.is_empty());
    }
}
