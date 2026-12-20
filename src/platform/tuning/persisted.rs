//! Where a setting is persisted across reboots, resolved the way `systemd-sysctl` does it.
//! Pure functions over file contents: reading the files is the backend's job.

use std::collections::{HashMap, HashSet};
use std::ffi::OsStr;
use std::path::{Path, PathBuf};

use super::{TunableId, TunableSource};

const SWAPTOP_CONF_HEADER: &str = "# Written by swaptop (Tuning tab, key s).\n";

/// A `sysctl.d` style file: its full path decides the directory priority and the name.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SysctlFile {
    pub path: PathBuf,
    pub content: String,
}

impl SysctlFile {
    fn name(&self) -> Option<&OsStr> {
        self.path.file_name()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PersistedOrigin {
    File(PathBuf),
    KernelCmdline,
}

/// The setting that wins at the next boot.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Persisted {
    pub origin: PersistedOrigin,
    pub value: String,
}

impl Persisted {
    pub fn origin_label(&self) -> String {
        match &self.origin {
            PersistedOrigin::File(path) => path.display().to_string(),
            PersistedOrigin::KernelCmdline => "kernel cmdline".to_string(),
        }
    }
}

/// `files` come in directory priority order. Precedence is documented in `docs/tuning.md`.
pub fn resolve_persisted(files: &[SysctlFile], cmdline: &str) -> HashMap<TunableId, Persisted> {
    let sysctl = SysctlAssignments::read(files);
    let kernel_parameters = cmdline_assignments(cmdline);
    TunableId::ALL
        .into_iter()
        .filter_map(|id| {
            let tunable = id.tunable();
            let persisted = match tunable.source {
                TunableSource::Sysctl => sysctl.lookup(tunable.name)?,
                TunableSource::Zswap => Persisted {
                    origin: PersistedOrigin::KernelCmdline,
                    value: kernel_parameters.get(tunable.name)?.clone(),
                },
            };
            Some((id, persisted))
        })
        .collect()
}

/// What the `sysctl.d` files assign, in the three forms `systemd-sysctl` knows.
#[derive(Default)]
struct SysctlAssignments {
    /// `None` is a `-key` line: the key is left out of glob matches and never set.
    explicit: HashMap<String, Option<Persisted>>,
    globs: Vec<(String, Persisted)>,
}

impl SysctlAssignments {
    fn read(files: &[SysctlFile]) -> Self {
        let mut seen_names = HashSet::new();
        let mut applied: Vec<&SysctlFile> = files
            .iter()
            .filter(|file| file.name().is_some_and(|name| seen_names.insert(name)))
            .collect();
        applied.sort_by(|left, right| left.name().cmp(&right.name()));

        let mut assignments = Self::default();
        for file in applied {
            let persisted_in_file = |value: String| Persisted {
                origin: PersistedOrigin::File(file.path.clone()),
                value,
            };
            for directive in file.content.lines().filter_map(parse_directive) {
                match directive {
                    Directive::Set { key, value } if is_glob(&key) => {
                        assignments.globs.retain(|(pattern, _)| *pattern != key);
                        assignments.globs.push((key, persisted_in_file(value)));
                    }
                    Directive::Set { key, value } => {
                        assignments
                            .explicit
                            .insert(key, Some(persisted_in_file(value)));
                    }
                    Directive::Exclude { key } => {
                        assignments.explicit.insert(key, None);
                    }
                }
            }
        }
        assignments
    }

    /// An explicit key beats every glob, and among globs the last one defined wins.
    fn lookup(&self, name: &str) -> Option<Persisted> {
        if let Some(explicit) = self.explicit.get(name) {
            return explicit.clone();
        }
        self.globs
            .iter()
            .rev()
            .find(|(pattern, _)| glob_matches(pattern, name))
            .map(|(_, persisted)| persisted.clone())
    }
}

/// The last occurrence of a `name=value` token wins, as with the kernel's own parsing.
fn cmdline_assignments(cmdline: &str) -> HashMap<String, String> {
    cmdline
        .split_whitespace()
        .filter_map(|token| token.split_once('='))
        .map(|(key, value)| (key.to_string(), value.to_string()))
        .collect()
}

enum Directive {
    Set { key: String, value: String },
    Exclude { key: String },
}

/// `key = value` or `-key` (exclusion), with the key in dotted form.
fn parse_directive(line: &str) -> Option<Directive> {
    let line = line.trim();
    if line.starts_with('#') || line.starts_with(';') {
        return None;
    }
    let dotted = |key: &str| key.trim().replace('/', ".");
    match line.split_once('=') {
        Some((key, value)) => {
            let key = key.trim();
            let key = dotted(key.strip_prefix('-').unwrap_or(key));
            (!key.is_empty()).then(|| Directive::Set {
                key,
                value: value.trim().to_string(),
            })
        }
        None => {
            let key = dotted(line.strip_prefix('-')?);
            (!key.is_empty()).then_some(Directive::Exclude { key })
        }
    }
}

fn parse_assignment(line: &str) -> Option<(String, String)> {
    match parse_directive(line)? {
        Directive::Set { key, value } => Some((key, value)),
        Directive::Exclude { .. } => None,
    }
}

fn is_glob(key: &str) -> bool {
    key.contains(['*', '?'])
}

/// glob(7) with `*` and `?` over the path form of the key, where `*` stops at a separator.
/// Bracket classes are not supported.
fn glob_matches(pattern: &str, name: &str) -> bool {
    fn matches(pattern: &[char], name: &[char]) -> bool {
        match pattern.split_first() {
            None => name.is_empty(),
            Some(('*', rest)) => {
                let component_end = name.iter().position(|&c| c == '/').unwrap_or(name.len());
                (0..=component_end).any(|skipped| matches(rest, &name[skipped..]))
            }
            Some(('?', rest)) => name
                .split_first()
                .is_some_and(|(&first, tail)| first != '/' && matches(rest, tail)),
            Some((literal, rest)) => name
                .split_first()
                .is_some_and(|(first, tail)| first == literal && matches(rest, tail)),
        }
    }
    let path_form = |key: &str| key.replace('.', "/").chars().collect::<Vec<char>>();
    matches(&path_form(pattern), &path_form(name))
}

/// Replaces the key in place (dropping repeats) and keeps every other line.
pub fn merge_assignment(existing: &str, name: &str, value: i64) -> String {
    let assignment = format!("{name} = {value}");
    let mut lines: Vec<String> = Vec::new();
    let mut written = false;
    for line in existing.lines() {
        let is_target = parse_assignment(line).is_some_and(|(key, _)| key == name);
        if !is_target {
            lines.push(line.to_string());
        } else if !written {
            lines.push(assignment.clone());
            written = true;
        }
    }
    if !written {
        lines.push(assignment);
    }
    let body = lines.join("\n");
    if existing.trim().is_empty() {
        format!("{SWAPTOP_CONF_HEADER}{body}\n")
    } else {
        format!("{body}\n")
    }
}

/// The file that beats `swaptop_conf` at boot for a value just saved there, if there is one.
/// A file that sets the same value does not count as overriding.
pub fn overriding_file<'a>(
    persisted: Option<&'a Persisted>,
    swaptop_conf: &Path,
    saved_value: i64,
) -> Option<&'a Path> {
    let persisted = persisted?;
    match &persisted.origin {
        PersistedOrigin::File(path)
            if path != swaptop_conf && persisted.value != saved_value.to_string() =>
        {
            Some(path)
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file(path: &str, content: &str) -> SysctlFile {
        SysctlFile {
            path: PathBuf::from(path),
            content: content.to_string(),
        }
    }

    fn swappiness_source(files: &[SysctlFile]) -> Option<(String, String)> {
        resolve_persisted(files, "")
            .remove(&TunableId::Swappiness)
            .map(|persisted| (persisted.origin_label(), persisted.value))
    }

    fn source(path: &str, value: &str) -> Option<(String, String)> {
        Some((path.to_string(), value.to_string()))
    }

    #[test]
    fn nothing_persisted_gives_nothing() {
        let files = [file(
            "/etc/sysctl.d/50-other.conf",
            "net.ipv4.ip_forward = 1\n",
        )];
        assert_eq!(swappiness_source(&files), None);
    }

    #[test]
    fn a_single_file_defines_the_value() {
        let files = [file("/etc/sysctl.d/99-zram.conf", "vm.swappiness = 180\n")];
        assert_eq!(
            swappiness_source(&files),
            source("/etc/sysctl.d/99-zram.conf", "180")
        );
    }

    #[test]
    fn files_apply_in_name_order_across_directories() {
        let files = [
            file("/etc/sysctl.d/10-first.conf", "vm.swappiness = 10\n"),
            file("/usr/lib/sysctl.d/50-default.conf", "vm.swappiness = 50\n"),
            file("/run/sysctl.d/30-runtime.conf", "vm.swappiness = 30\n"),
        ];
        assert_eq!(
            swappiness_source(&files),
            source("/usr/lib/sysctl.d/50-default.conf", "50")
        );
    }

    #[test]
    fn the_same_name_in_a_higher_priority_directory_masks_the_lower_one() {
        let files = [
            file("/etc/sysctl.d/99-local.conf", "vm.swappiness = 10\n"),
            file("/run/sysctl.d/99-local.conf", "vm.swappiness = 20\n"),
            file("/usr/lib/sysctl.d/99-local.conf", "vm.swappiness = 30\n"),
        ];
        assert_eq!(
            swappiness_source(&files),
            source("/etc/sysctl.d/99-local.conf", "10")
        );
    }

    #[test]
    fn an_empty_file_masks_the_same_name_in_a_lower_directory() {
        let files = [
            file("/etc/sysctl.d/99-local.conf", ""),
            file("/usr/lib/sysctl.d/99-local.conf", "vm.swappiness = 30\n"),
        ];
        assert_eq!(swappiness_source(&files), None);
    }

    #[test]
    fn the_last_assignment_inside_a_file_wins() {
        let files = [file(
            "/etc/sysctl.d/99-local.conf",
            "vm.swappiness = 10\nvm.swappiness = 20\n",
        )];
        assert_eq!(
            swappiness_source(&files),
            source("/etc/sysctl.d/99-local.conf", "20")
        );
    }

    #[test]
    fn the_swaptop_file_loses_to_a_later_name() {
        let files = [
            file("/etc/sysctl.d/90-swaptop.conf", "vm.swappiness = 10\n"),
            file("/etc/sysctl.d/99-zram.conf", "vm.swappiness = 180\n"),
        ];
        assert_eq!(
            swappiness_source(&files),
            source("/etc/sysctl.d/99-zram.conf", "180")
        );
    }

    #[test]
    fn comments_slash_keys_and_ignore_prefix_are_understood() {
        let files = [file(
            "/etc/sysctl.d/99-local.conf",
            "# vm.swappiness = 1\n; vm.swappiness = 2\n-vm/swappiness=70\nvm.page-cluster = 0\n",
        )];
        let resolved = resolve_persisted(&files, "");

        assert_eq!(resolved[&TunableId::Swappiness].value, "70");
        assert_eq!(resolved[&TunableId::PageCluster].value, "0");
    }

    #[test]
    fn zswap_comes_from_the_kernel_command_line_and_the_last_token_wins() {
        let cmdline =
            "BOOT_IMAGE=/vmlinuz quiet zswap.enabled=0 zswap.enabled=1 zswap.compressor=zstd\n";
        let resolved = resolve_persisted(&[], cmdline);

        assert_eq!(resolved[&TunableId::ZswapEnabled].value, "1");
        assert_eq!(
            resolved[&TunableId::ZswapEnabled].origin,
            PersistedOrigin::KernelCmdline
        );
        assert_eq!(resolved[&TunableId::ZswapCompressor].value, "zstd");
        assert!(!resolved.contains_key(&TunableId::ZswapMaxPoolPercent));
    }

    #[test]
    fn a_sysctl_d_line_does_not_persist_a_zswap_parameter() {
        let files = [file("/etc/sysctl.d/99-local.conf", "zswap.enabled = 1\n")];
        assert!(resolve_persisted(&files, "").is_empty());
    }

    #[test]
    fn origin_label_names_the_file_or_the_command_line() {
        let from_file = Persisted {
            origin: PersistedOrigin::File("/etc/sysctl.conf".into()),
            value: "1".into(),
        };
        let from_cmdline = Persisted {
            origin: PersistedOrigin::KernelCmdline,
            value: "1".into(),
        };
        assert_eq!(from_file.origin_label(), "/etc/sysctl.conf");
        assert_eq!(from_cmdline.origin_label(), "kernel cmdline");
    }

    #[test]
    fn a_glob_sets_every_matching_key() {
        let files = [file("/etc/sysctl.d/50-all.conf", "vm.* = 10\n")];
        let resolved = resolve_persisted(&files, "");

        assert_eq!(resolved[&TunableId::Swappiness].value, "10");
        assert_eq!(resolved[&TunableId::PageCluster].value, "10");
        assert!(!resolved.contains_key(&TunableId::ZswapEnabled));
    }

    #[test]
    fn an_explicit_key_beats_a_glob_whatever_the_order() {
        let files = [
            file("/etc/sysctl.d/10-explicit.conf", "vm.swappiness = 1\n"),
            file("/etc/sysctl.d/90-glob.conf", "vm.* = 10\n"),
        ];
        assert_eq!(
            swappiness_source(&files),
            source("/etc/sysctl.d/10-explicit.conf", "1")
        );
    }

    #[test]
    fn a_dash_line_excludes_the_key_from_globs() {
        let files = [file(
            "/etc/sysctl.d/50-all.conf",
            "vm.* = 10\n-vm.swappiness\n",
        )];
        let resolved = resolve_persisted(&files, "");

        assert!(!resolved.contains_key(&TunableId::Swappiness));
        assert_eq!(resolved[&TunableId::PageCluster].value, "10");
    }

    #[test]
    fn the_last_matching_glob_wins() {
        let files = [file(
            "/etc/sysctl.d/50-all.conf",
            "vm.* = 10\nvm.swap* = 20\nvm.page* = 30\n",
        )];
        assert_eq!(
            swappiness_source(&files),
            source("/etc/sysctl.d/50-all.conf", "20")
        );
    }

    #[rstest::rstest]
    #[case::star("vm.*", "vm.swappiness", true)]
    #[case::star_inside("vm.page*", "vm.page-cluster", true)]
    #[case::question_mark("vm.swappines?", "vm.swappiness", true)]
    #[case::other_prefix("net.*", "vm.swappiness", false)]
    #[case::star_stops_at_a_separator("*", "vm.swappiness", false)]
    #[case::slash_form("vm/*", "vm.swappiness", true)]
    #[case::too_short("vm.swappines?", "vm.swappines", false)]
    fn glob_matching_follows_glob_7_on_the_path_form(
        #[case] pattern: &str,
        #[case] name: &str,
        #[case] expected: bool,
    ) {
        assert_eq!(glob_matches(pattern, name), expected);
    }

    #[test]
    fn merging_into_an_empty_file_writes_the_header_and_the_assignment() {
        assert_eq!(
            merge_assignment("", "vm.swappiness", 10),
            "# Written by swaptop (Tuning tab, key s).\nvm.swappiness = 10\n"
        );
    }

    #[test]
    fn merging_replaces_in_place_and_keeps_other_lines() {
        let existing = "# mine\nvm.page-cluster = 0\nvm.swappiness=60\n\nvm.swappiness = 70\n";
        assert_eq!(
            merge_assignment(existing, "vm.swappiness", 10),
            "# mine\nvm.page-cluster = 0\nvm.swappiness = 10\n\n"
        );
    }

    #[test]
    fn merging_appends_a_key_the_file_does_not_have() {
        assert_eq!(
            merge_assignment("vm.page-cluster = 0\n", "vm.swappiness", 10),
            "vm.page-cluster = 0\nvm.swappiness = 10\n"
        );
    }

    #[test]
    fn overriding_file_names_a_different_file_with_a_different_value() {
        let swaptop = Path::new("/etc/sysctl.d/90-swaptop.conf");
        let from = |path: &str, value: &str| Persisted {
            origin: PersistedOrigin::File(path.into()),
            value: value.into(),
        };
        let other = from("/etc/sysctl.d/99-zram.conf", "180");
        let same_value = from("/etc/sysctl.d/99-zram.conf", "10");
        let ours = from("/etc/sysctl.d/90-swaptop.conf", "10");

        assert_eq!(
            overriding_file(Some(&other), swaptop, 10),
            Some(Path::new("/etc/sysctl.d/99-zram.conf"))
        );
        assert_eq!(overriding_file(Some(&same_value), swaptop, 10), None);
        assert_eq!(overriding_file(Some(&ours), swaptop, 10), None);
        assert_eq!(overriding_file(None, swaptop, 10), None);
    }
}
