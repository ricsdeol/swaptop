use std::path::Path;

/// Entries of the directory named by `partial` that start with its last component.
/// A trailing `/` lists the whole directory; relative paths and unreadable
/// directories yield nothing, because the form always asks for an absolute path.
pub fn list_path_completions(partial: &str) -> Vec<String> {
    let path = Path::new(partial);
    if !path.is_absolute() {
        return Vec::new();
    }
    let (directory, prefix) = if partial.ends_with('/') {
        (path, "")
    } else {
        (
            path.parent().unwrap_or(Path::new("/")),
            path.file_name()
                .and_then(|name| name.to_str())
                .unwrap_or(""),
        )
    };
    let Ok(entries) = std::fs::read_dir(directory) else {
        return Vec::new();
    };
    let mut completions: Vec<String> = entries
        .filter_map(|entry| entry.ok())
        // Non-UTF-8 names are skipped: the path field is a String and could not hold them.
        .filter(|entry| {
            entry
                .file_name()
                .to_str()
                .is_some_and(|name| name.starts_with(prefix))
        })
        .map(|entry| {
            let entry_path = entry.path();
            let mut completion = entry_path.to_string_lossy().into_owned();
            if entry_path.is_dir() {
                completion.push('/');
            }
            completion
        })
        .collect();
    completions.sort();
    completions
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::TempDir;
    use rstest::rstest;

    fn touch(directory: &TempDir, name: &str) {
        std::fs::write(directory.join(name), b"").unwrap();
    }

    fn path_string(directory: &TempDir, name: &str) -> String {
        directory.join(name).to_string_lossy().into_owned()
    }

    #[test]
    fn completions_filter_by_prefix_and_sort() {
        let directory = TempDir::new();
        touch(&directory, "swap_b");
        touch(&directory, "swap_a");
        touch(&directory, "other");

        let completions = list_path_completions(&path_string(&directory, "swap"));

        assert_eq!(
            completions,
            vec![
                path_string(&directory, "swap_a"),
                path_string(&directory, "swap_b"),
            ]
        );
    }

    #[test]
    fn completions_mark_directories_with_trailing_slash() {
        let directory = TempDir::new();
        touch(&directory, "swapfile");
        std::fs::create_dir(directory.join("swapdir")).unwrap();

        let completions = list_path_completions(&path_string(&directory, "swap"));

        assert_eq!(
            completions,
            vec![
                format!("{}/", path_string(&directory, "swapdir")),
                path_string(&directory, "swapfile"),
            ]
        );
    }

    #[rstest]
    #[case::bare_name("swap")]
    #[case::current_directory("./")]
    #[case::relative_directory("src/")]
    fn completions_for_relative_path_is_empty(#[case] partial: &str) {
        assert!(list_path_completions(partial).is_empty());
    }

    #[test]
    fn completions_with_trailing_slash_lists_all_entries() {
        let directory = TempDir::new();
        touch(&directory, "beta");
        touch(&directory, "alpha");

        let partial = format!("{}/", directory.path().display());
        let completions = list_path_completions(&partial);

        assert_eq!(
            completions,
            vec![
                path_string(&directory, "alpha"),
                path_string(&directory, "beta"),
            ]
        );
    }

    #[test]
    fn completions_for_missing_directory_is_empty() {
        let directory = TempDir::new();
        let partial = format!("{}/", directory.join("missing").display());
        assert!(list_path_completions(&partial).is_empty());
    }

    #[test]
    fn completions_with_no_matching_prefix_is_empty() {
        let directory = TempDir::new();
        touch(&directory, "alpha");
        assert!(list_path_completions(&path_string(&directory, "zeta")).is_empty());
    }
}
