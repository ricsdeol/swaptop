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

/// `files` come in directory priority order (`/etc` first). A name found in more than one
/// directory is read only from the first, files then apply sorted by name regardless of
/// directory, and `legacy` (`/etc/sysctl.conf`) applies last. The last assignment wins.
pub fn resolve_persisted(
    files: &[SysctlFile],
    legacy: Option<&SysctlFile>,
    cmdline: &str,
) -> HashMap<TunableId, Persisted> {
    let sysctl = sysctl_assignments(files, legacy);
    let kernel_parameters = cmdline_assignments(cmdline);
    TunableId::ALL
        .into_iter()
        .filter_map(|id| {
            let tunable = id.tunable();
            let persisted = match tunable.source {
                TunableSource::Sysctl => sysctl.get(tunable.name)?.clone(),
                TunableSource::Zswap => Persisted {
                    origin: PersistedOrigin::KernelCmdline,
                    value: kernel_parameters.get(tunable.name)?.clone(),
                },
            };
            Some((id, persisted))
        })
        .collect()
}

fn sysctl_assignments(
    files: &[SysctlFile],
    legacy: Option<&SysctlFile>,
) -> HashMap<String, Persisted> {
    let mut seen_names = HashSet::new();
    let mut applied: Vec<&SysctlFile> = files
        .iter()
        .filter(|file| file.name().is_some_and(|name| seen_names.insert(name)))
        .collect();
    applied.sort_by(|left, right| left.name().cmp(&right.name()));
    applied.extend(legacy);

    let mut resolved = HashMap::new();
    for file in applied {
        for (key, value) in file.content.lines().filter_map(parse_assignment) {
            resolved.insert(
                key,
                Persisted {
                    origin: PersistedOrigin::File(file.path.clone()),
                    value,
                },
            );
        }
    }
    resolved
}

/// The last occurrence of a `name=value` token wins, as with the kernel's own parsing.
fn cmdline_assignments(cmdline: &str) -> HashMap<String, String> {
    cmdline
        .split_whitespace()
        .filter_map(|token| token.split_once('='))
        .map(|(key, value)| (key.to_string(), value.to_string()))
        .collect()
}

/// `key = value` with the key in dotted form. Comments (`#`, `;`), blank lines and lines
/// without `=` give nothing. A leading `-` (ignore write errors) is dropped from the key,
/// and `vm/swappiness` is the same key as `vm.swappiness`.
fn parse_assignment(line: &str) -> Option<(String, String)> {
    let line = line.trim();
    if line.starts_with('#') || line.starts_with(';') {
        return None;
    }
    let (key, value) = line.split_once('=')?;
    let key = key.trim().strip_prefix('-').unwrap_or(key.trim()).trim();
    (!key.is_empty()).then(|| (key.replace('/', "."), value.trim().to_string()))
}

/// `existing` with `name` set to `value`: the first assignment of the key is replaced in
/// place, repeated ones are dropped, and every other line is kept, so saving one setting
/// never erases the ones saved earlier.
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

    fn swappiness_source(
        files: &[SysctlFile],
        legacy: Option<&SysctlFile>,
    ) -> Option<(String, String)> {
        resolve_persisted(files, legacy, "")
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
        assert_eq!(swappiness_source(&files, None), None);
    }

    #[test]
    fn a_single_file_defines_the_value() {
        let files = [file("/etc/sysctl.d/99-zram.conf", "vm.swappiness = 180\n")];
        assert_eq!(
            swappiness_source(&files, None),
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
            swappiness_source(&files, None),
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
            swappiness_source(&files, None),
            source("/etc/sysctl.d/99-local.conf", "10")
        );
    }

    #[test]
    fn an_empty_file_masks_the_same_name_in_a_lower_directory() {
        let files = [
            file("/etc/sysctl.d/99-local.conf", ""),
            file("/usr/lib/sysctl.d/99-local.conf", "vm.swappiness = 30\n"),
        ];
        assert_eq!(swappiness_source(&files, None), None);
    }

    #[test]
    fn the_legacy_sysctl_conf_applies_after_every_sysctl_d_file() {
        let files = [file("/etc/sysctl.d/99-zram.conf", "vm.swappiness = 180\n")];
        let legacy = file("/etc/sysctl.conf", "vm.swappiness = 5\n");
        assert_eq!(
            swappiness_source(&files, Some(&legacy)),
            source("/etc/sysctl.conf", "5")
        );
    }

    #[test]
    fn the_last_assignment_inside_a_file_wins() {
        let files = [file(
            "/etc/sysctl.d/99-local.conf",
            "vm.swappiness = 10\nvm.swappiness = 20\n",
        )];
        assert_eq!(
            swappiness_source(&files, None),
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
            swappiness_source(&files, None),
            source("/etc/sysctl.d/99-zram.conf", "180")
        );
    }

    #[test]
    fn comments_slash_keys_and_ignore_prefix_are_understood() {
        let files = [file(
            "/etc/sysctl.d/99-local.conf",
            "# vm.swappiness = 1\n; vm.swappiness = 2\n-vm/swappiness=70\nvm.page-cluster = 0\n",
        )];
        let resolved = resolve_persisted(&files, None, "");

        assert_eq!(resolved[&TunableId::Swappiness].value, "70");
        assert_eq!(resolved[&TunableId::PageCluster].value, "0");
    }

    #[test]
    fn zswap_comes_from_the_kernel_command_line_and_the_last_token_wins() {
        let cmdline =
            "BOOT_IMAGE=/vmlinuz quiet zswap.enabled=0 zswap.enabled=1 zswap.compressor=zstd\n";
        let resolved = resolve_persisted(&[], None, cmdline);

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
        assert!(resolve_persisted(&files, None, "").is_empty());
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
