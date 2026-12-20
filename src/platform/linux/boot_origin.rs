//! What brings each swap device up at boot: an fstab line, zram-generator or a systemd unit.
//! Everything here only reads.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use crate::platform::fstab::{self, DeviceKey, FsSpec};
use crate::platform::{BootOrigin, BootOrigins, SwapDevice, SwapKind};

const DISK_LINKS: &str = "/dev/disk";

/// Where the device a spec names is now, if it is anywhere. The `by-*` names are symlinks
/// that udev keeps, so following them is how `UUID=` and its kin are resolved.
pub(super) fn resolve_spec(spec: &FsSpec) -> Option<PathBuf> {
    match spec {
        FsSpec::Path(path) => std::fs::canonicalize(path).ok(),
        FsSpec::Uuid(value) => resolve_disk_link("by-uuid", value),
        FsSpec::Label(value) => resolve_disk_link("by-label", value),
        FsSpec::PartUuid(value) => resolve_disk_link("by-partuuid", value),
        FsSpec::PartLabel(value) => resolve_disk_link("by-partlabel", value),
        FsSpec::Other(_) => None,
    }
}

fn resolve_disk_link(directory: &str, value: &str) -> Option<PathBuf> {
    if value.is_empty() || value.contains('/') || value == "." || value == ".." {
        return None;
    }
    let base = Path::new(DISK_LINKS).join(directory);
    std::fs::canonicalize(base.join(value))
        .or_else(|_| std::fs::canonicalize(base.join(value.to_lowercase())))
        .ok()
}

pub(super) fn device_key(path: &Path) -> DeviceKey {
    DeviceKey {
        path: path.to_path_buf(),
        canonical: std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf()),
    }
}

/// Where systemd keeps its units and the zram generator its configuration. Generated units
/// under `/run/systemd/generator` are left out on purpose: they are fstab and zram-generator
/// output, which are looked at directly.
pub(super) struct SystemdLayout {
    unit_dirs: Vec<PathBuf>,
    zram_config_dirs: Vec<PathBuf>,
    zram_generator_binaries: Vec<PathBuf>,
}

impl SystemdLayout {
    pub(super) fn system() -> Self {
        let paths = |list: &[&str]| list.iter().map(PathBuf::from).collect();
        Self {
            // The load path of systemd.unit(5), highest precedence first (`/lib` is the
            // usr-merge alias of `/usr/lib`).
            unit_dirs: paths(&[
                "/etc/systemd/system",
                "/run/systemd/system",
                "/usr/local/lib/systemd/system",
                "/usr/lib/systemd/system",
                "/lib/systemd/system",
            ]),
            // zram-generator.conf(5) lists the four; the local administrator's /etc overrides
            // what packages install under /usr/lib.
            zram_config_dirs: paths(&[
                "/etc/systemd",
                "/run/systemd",
                "/usr/local/lib/systemd",
                "/usr/lib/systemd",
            ]),
            zram_generator_binaries: paths(&[
                "/usr/lib/systemd/system-generators/zram-generator",
                "/lib/systemd/system-generators/zram-generator",
                "/usr/local/lib/systemd/system-generators/zram-generator",
            ]),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct SwapUnit {
    pub name: String,
    pub what: PathBuf,
}

/// The parts of the boot configuration that are costly to read, so they are cached.
#[derive(Debug, Default)]
pub(super) struct UnitSources {
    units: Vec<SwapUnit>,
    zram_devices: HashSet<String>,
}

pub(super) fn read_unit_sources(layout: &SystemdLayout) -> UnitSources {
    UnitSources {
        units: read_swap_units(layout),
        zram_devices: read_zram_devices(layout),
    }
}

fn read_swap_units(layout: &SystemdLayout) -> Vec<SwapUnit> {
    let mut units: Vec<SwapUnit> = Vec::new();
    // systemd.unit(5): the first directory with a unit of that name wins, and that includes
    // a mask (an empty file or a symlink to /dev/null), which hides the ones further down.
    let mut seen_names: HashSet<String> = HashSet::new();
    for directory in &layout.unit_dirs {
        let Ok(entries) = std::fs::read_dir(directory) else {
            continue;
        };
        for entry in entries.filter_map(|entry| entry.ok()) {
            let name = entry.file_name().to_string_lossy().into_owned();
            if !name.ends_with(".swap") || name.starts_with('.') || !seen_names.insert(name.clone())
            {
                continue;
            }
            let Some(what) = std::fs::read_to_string(entry.path())
                .ok()
                .and_then(|content| parse_swap_unit_what(&content))
            else {
                continue;
            };
            if is_enabled(layout, &name) {
                units.push(SwapUnit { name, what });
            }
        }
    }
    units
}

/// Enabling a unit links it into a `*.wants` or `*.requires` directory.
fn is_enabled(layout: &SystemdLayout, unit_name: &str) -> bool {
    layout.unit_dirs.iter().any(|directory| {
        std::fs::read_dir(directory).is_ok_and(|entries| {
            entries.filter_map(|entry| entry.ok()).any(|entry| {
                let name = entry.file_name();
                let name = name.to_string_lossy();
                (name.ends_with(".wants") || name.ends_with(".requires"))
                    && entry.path().join(unit_name).symlink_metadata().is_ok()
            })
        })
    })
}

/// The `What=` of the `[Swap]` section.
pub(super) fn parse_swap_unit_what(content: &str) -> Option<PathBuf> {
    let mut in_swap_section = false;
    for line in content.lines().map(str::trim) {
        if line.starts_with('[') {
            in_swap_section = line == "[Swap]";
        } else if in_swap_section && let Some(value) = line.strip_prefix("What=") {
            let value = value.trim();
            return (!value.is_empty()).then(|| PathBuf::from(value));
        }
    }
    None
}

/// Devices the generator makes: one per `[zramN]` section. Only when the generator is installed.
fn read_zram_devices(layout: &SystemdLayout) -> HashSet<String> {
    if !layout
        .zram_generator_binaries
        .iter()
        .any(|binary| binary.is_file())
    {
        return HashSet::new();
    }
    let mut devices = HashSet::new();
    // The main file is the first found, highest precedence first. Drop-ins are told apart by
    // file name, and a name in a higher directory hides the same name below it, so an
    // administrator's symlink to /dev/null (read as empty) turns a vendor drop-in off.
    let main_file = layout
        .zram_config_dirs
        .iter()
        .map(|directory| directory.join("zram-generator.conf"))
        .find_map(|path| std::fs::read_to_string(path).ok());
    devices.extend(
        main_file
            .iter()
            .flat_map(|content| parse_zram_sections(content)),
    );
    let mut seen_names: HashSet<std::ffi::OsString> = HashSet::new();
    for directory in &layout.zram_config_dirs {
        let Ok(entries) = std::fs::read_dir(directory.join("zram-generator.conf.d")) else {
            continue;
        };
        for entry in entries.filter_map(|entry| entry.ok()) {
            let is_conf = entry
                .path()
                .extension()
                .is_some_and(|extension| extension == "conf");
            if !is_conf || !seen_names.insert(entry.file_name()) {
                continue;
            }
            if let Ok(content) = std::fs::read_to_string(entry.path()) {
                devices.extend(parse_zram_sections(&content));
            }
        }
    }
    devices
}

/// The `zramN` names of the `[zramN]` section headers.
pub(super) fn parse_zram_sections(content: &str) -> Vec<String> {
    content
        .lines()
        .map(str::trim)
        .filter_map(|line| line.strip_prefix('[')?.strip_suffix(']'))
        .filter(|name| {
            name.strip_prefix("zram").is_some_and(|digits| {
                !digits.is_empty() && digits.chars().all(|character| character.is_ascii_digit())
            })
        })
        .map(str::to_string)
        .collect()
}

/// The origin of each device: fstab first, then zram-generator, then an enabled unit.
pub(super) fn origins(
    devices: &[SwapDevice],
    fstab_content: &[u8],
    sources: &UnitSources,
) -> BootOrigins {
    let fstab_entries = fstab::parse(fstab_content);
    devices
        .iter()
        .filter_map(|device| {
            let key = device_key(&device.path);
            let origin = fstab::entries_for(&fstab_entries, &key, &resolve_spec)
                .into_iter()
                .find(|entry| entry.starts_at_boot())
                .map(|entry| BootOrigin::Fstab {
                    line: entry.text.clone(),
                })
                .or_else(|| zram_origin(device, sources))
                .or_else(|| unit_origin(&key, sources))?;
            Some((device.path.clone(), origin))
        })
        .collect()
}

fn zram_origin(device: &SwapDevice, sources: &UnitSources) -> Option<BootOrigin> {
    let name = device.path.file_name()?.to_str()?;
    (device.kind == SwapKind::Zram && sources.zram_devices.contains(name))
        .then_some(BootOrigin::ZramGenerator)
}

fn unit_origin(key: &DeviceKey, sources: &UnitSources) -> Option<BootOrigin> {
    sources
        .units
        .iter()
        .find(|unit| {
            unit.what == key.path
                || std::fs::canonicalize(&unit.what).is_ok_and(|target| target == key.canonical)
        })
        .map(|unit| BootOrigin::SystemdUnit {
            unit: unit.name.clone(),
        })
}

/// Keeps the unit and generator scan between collections: those files change rarely.
pub(super) struct UnitSourcesCache {
    refresh_interval: Duration,
    last_read: Option<Instant>,
    sources: UnitSources,
}

impl UnitSourcesCache {
    pub(super) fn new(refresh_interval: Duration) -> Self {
        Self {
            refresh_interval,
            last_read: None,
            sources: UnitSources::default(),
        }
    }

    pub(super) fn sources(
        &mut self,
        now: Instant,
        read: impl FnOnce() -> UnitSources,
    ) -> &UnitSources {
        let is_fresh = self.last_read.is_some_and(|last_read| {
            now.saturating_duration_since(last_read) < self.refresh_interval
        });
        if !is_fresh {
            self.sources = read();
            self.last_read = Some(now);
        }
        &self.sources
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::TempDir;
    use std::cell::Cell;

    fn device(path: &str, kind: SwapKind) -> SwapDevice {
        SwapDevice {
            path: path.into(),
            total: 1,
            used: 0,
            priority: 0,
            kind,
            active: true,
            compressed: None,
        }
    }

    fn sources(units: &[(&str, &str)], zram: &[&str]) -> UnitSources {
        UnitSources {
            units: units
                .iter()
                .map(|(name, what)| SwapUnit {
                    name: (*name).to_string(),
                    what: PathBuf::from(what),
                })
                .collect(),
            zram_devices: zram.iter().map(ToString::to_string).collect(),
        }
    }

    #[test]
    fn the_what_of_the_swap_section_is_the_device() {
        let unit = "\
[Unit]
Description=Swap on /dev/zram0
What=/not/this

[Swap]
What=/dev/disk/by-uuid/31a3c266
Priority=5
";
        assert_eq!(
            parse_swap_unit_what(unit),
            Some(PathBuf::from("/dev/disk/by-uuid/31a3c266"))
        );
    }

    #[test]
    fn a_unit_without_what_names_nothing() {
        assert_eq!(parse_swap_unit_what("[Swap]\nPriority=1\n"), None);
        assert_eq!(parse_swap_unit_what("[Swap]\nWhat=\n"), None);
    }

    #[test]
    fn zram_generator_sections_name_the_devices() {
        let config = "\
# comment
[zram0]
zram-size = 6144

[zram1]
[other]
[zram]
[zramx]
";
        assert_eq!(parse_zram_sections(config), ["zram0", "zram1"]);
    }

    #[test]
    fn fstab_wins_over_zram_generator_and_units() {
        let devices = [device("/swap1", SwapKind::File)];
        let found = origins(
            &devices,
            b"/swap1 none swap sw 0 0\n",
            &sources(&[("swap1.swap", "/swap1")], &[]),
        );

        assert_eq!(
            found[&PathBuf::from("/swap1")],
            BootOrigin::Fstab {
                line: "/swap1 none swap sw 0 0".into()
            }
        );
    }

    #[test]
    fn a_zram_device_of_the_generator_is_its_own_origin() {
        let devices = [device("/dev/zram0", SwapKind::Zram)];

        let found = origins(&devices, b"", &sources(&[], &["zram0"]));

        assert_eq!(
            found[&PathBuf::from("/dev/zram0")],
            BootOrigin::ZramGenerator
        );
    }

    #[test]
    fn a_zram_device_the_generator_does_not_list_has_no_origin() {
        let devices = [device("/dev/zram1", SwapKind::Zram)];

        assert!(origins(&devices, b"", &sources(&[], &["zram0"])).is_empty());
    }

    #[test]
    fn a_unit_naming_the_device_is_its_origin() {
        let devices = [device("/swap1", SwapKind::File)];

        let found = origins(&devices, b"", &sources(&[("swap1.swap", "/swap1")], &[]));

        assert_eq!(
            found[&PathBuf::from("/swap1")],
            BootOrigin::SystemdUnit {
                unit: "swap1.swap".into()
            }
        );
    }

    #[test]
    fn a_device_nothing_brings_up_has_no_origin() {
        let devices = [device("/swap1", SwapKind::File)];

        let found = origins(
            &devices,
            b"/other none swap sw 0 0\n",
            &UnitSources::default(),
        );

        assert!(found.is_empty());
    }

    fn write(path: &Path, content: &str) {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, content).unwrap();
    }

    fn layout_in(root: &TempDir) -> SystemdLayout {
        SystemdLayout {
            unit_dirs: vec![
                root.join("etc/system"),
                root.join("local/system"),
                root.join("lib/system"),
            ],
            zram_config_dirs: vec![root.join("etc"), root.join("local"), root.join("lib")],
            zram_generator_binaries: vec![root.join("generator")],
        }
    }

    #[test]
    fn only_an_enabled_swap_unit_counts() {
        let root = TempDir::new();
        write(&root.join("etc/system/on.swap"), "[Swap]\nWhat=/on\n");
        write(&root.join("etc/system/off.swap"), "[Swap]\nWhat=/off\n");
        std::fs::create_dir_all(root.join("etc/system/swap.target.wants")).unwrap();
        std::os::unix::fs::symlink(
            root.join("etc/system/on.swap"),
            root.join("etc/system/swap.target.wants/on.swap"),
        )
        .unwrap();

        let found = read_swap_units(&layout_in(&root));

        assert_eq!(
            found,
            [SwapUnit {
                name: "on.swap".into(),
                what: "/on".into()
            }]
        );
    }

    #[test]
    fn the_first_directory_masks_a_unit_of_the_same_name() {
        let root = TempDir::new();
        write(&root.join("etc/system/a.swap"), "[Swap]\nWhat=/from-etc\n");
        write(&root.join("lib/system/a.swap"), "[Swap]\nWhat=/from-lib\n");
        std::fs::create_dir_all(root.join("etc/system/swap.target.wants")).unwrap();
        std::os::unix::fs::symlink(
            root.join("etc/system/a.swap"),
            root.join("etc/system/swap.target.wants/a.swap"),
        )
        .unwrap();

        let found = read_swap_units(&layout_in(&root));

        assert_eq!(found.len(), 1);
        assert_eq!(found[0].what, PathBuf::from("/from-etc"));
    }

    #[test]
    fn zram_devices_need_the_generator_binary() {
        let root = TempDir::new();
        write(&root.join("etc/zram-generator.conf"), "[zram0]\n");
        let layout = layout_in(&root);

        assert!(read_zram_devices(&layout).is_empty());

        write(&root.join("generator"), "");
        assert_eq!(
            read_zram_devices(&layout),
            ["zram0".to_string()].into_iter().collect()
        );
    }

    #[test]
    fn the_first_main_config_wins_and_drop_ins_add_devices() {
        let root = TempDir::new();
        write(&root.join("generator"), "");
        write(&root.join("etc/zram-generator.conf"), "[zram0]\n");
        write(&root.join("lib/zram-generator.conf"), "[zram7]\n");
        write(
            &root.join("lib/zram-generator.conf.d/extra.conf"),
            "[zram1]\n",
        );

        let devices = read_zram_devices(&layout_in(&root));

        let mut names: Vec<_> = devices.into_iter().collect();
        names.sort();
        assert_eq!(names, ["zram0", "zram1"]);
    }

    #[test]
    fn the_cache_reads_again_only_after_its_interval() {
        let mut cache = UnitSourcesCache::new(Duration::from_secs(15));
        let reads = Cell::new(0);
        let start = Instant::now();
        let read = || {
            reads.set(reads.get() + 1);
            UnitSources::default()
        };

        cache.sources(start, read);
        cache.sources(start + Duration::from_secs(14), read);
        assert_eq!(reads.get(), 1);
        cache.sources(start + Duration::from_secs(15), read);
        assert_eq!(reads.get(), 2);
    }

    #[test]
    fn spec_values_that_climb_out_of_the_link_directory_resolve_to_nothing() {
        assert_eq!(resolve_disk_link("by-uuid", "../../etc/passwd"), None);
        assert_eq!(resolve_disk_link("by-uuid", ""), None);
        assert_eq!(resolve_spec(&FsSpec::Other("ID=x".into())), None);
    }

    fn enable(root: &TempDir, directory: &str, unit: &str) {
        let wants = root.join(&format!("{directory}/swap.target.wants"));
        std::fs::create_dir_all(&wants).unwrap();
        std::os::unix::fs::symlink(root.join(&format!("{directory}/{unit}")), wants.join(unit))
            .unwrap();
    }

    #[test]
    fn a_unit_under_usr_local_lib_counts() {
        let root = TempDir::new();
        write(&root.join("local/system/l.swap"), "[Swap]\nWhat=/local\n");
        enable(&root, "local/system", "l.swap");

        let found = read_swap_units(&layout_in(&root));

        assert_eq!(found.len(), 1);
        assert_eq!(found[0].what, PathBuf::from("/local"));
    }

    #[test]
    fn usr_local_lib_wins_over_usr_lib_for_the_same_name() {
        let root = TempDir::new();
        write(&root.join("local/system/a.swap"), "[Swap]\nWhat=/local\n");
        write(&root.join("lib/system/a.swap"), "[Swap]\nWhat=/lib\n");
        enable(&root, "lib/system", "a.swap");

        let found = read_swap_units(&layout_in(&root));

        assert_eq!(found.len(), 1);
        assert_eq!(found[0].what, PathBuf::from("/local"));
    }

    #[test]
    fn an_empty_unit_masks_the_one_below_it() {
        let root = TempDir::new();
        write(&root.join("etc/system/a.swap"), "");
        write(&root.join("lib/system/a.swap"), "[Swap]\nWhat=/vendor\n");
        enable(&root, "lib/system", "a.swap");

        assert!(read_swap_units(&layout_in(&root)).is_empty());
    }

    #[test]
    fn a_symlink_to_dev_null_masks_the_unit_below_it() {
        let root = TempDir::new();
        std::fs::create_dir_all(root.join("etc/system")).unwrap();
        std::os::unix::fs::symlink("/dev/null", root.join("etc/system/a.swap")).unwrap();
        write(&root.join("lib/system/a.swap"), "[Swap]\nWhat=/vendor\n");
        enable(&root, "lib/system", "a.swap");

        assert!(read_swap_units(&layout_in(&root)).is_empty());
    }

    #[test]
    fn a_zram_drop_in_masked_with_dev_null_adds_no_device() {
        let root = TempDir::new();
        write(&root.join("generator"), "");
        write(
            &root.join("lib/zram-generator.conf.d/90-vendor.conf"),
            "[zram3]\n",
        );
        write(
            &root.join("lib/zram-generator.conf.d/50-keep.conf"),
            "[zram4]\n",
        );
        std::fs::create_dir_all(root.join("etc/zram-generator.conf.d")).unwrap();
        std::os::unix::fs::symlink(
            "/dev/null",
            root.join("etc/zram-generator.conf.d/90-vendor.conf"),
        )
        .unwrap();

        let devices = read_zram_devices(&layout_in(&root));

        assert_eq!(devices, ["zram4".to_string()].into_iter().collect());
    }

    #[test]
    fn a_zram_config_under_usr_local_lib_counts() {
        let root = TempDir::new();
        write(&root.join("generator"), "");
        write(&root.join("local/zram-generator.conf"), "[zram0]\n");

        assert_eq!(
            read_zram_devices(&layout_in(&root)),
            ["zram0".to_string()].into_iter().collect()
        );
    }

    #[test]
    fn a_noauto_line_is_not_a_boot_origin_but_a_plain_one_beside_it_is() {
        let devices = [
            device("/swap1", SwapKind::File),
            device("/swap2", SwapKind::File),
        ];

        let found = origins(
            &devices,
            b"/swap1 none swap noauto,sw 0 0\n/swap2 none swap sw 0 0\n",
            &UnitSources::default(),
        );

        assert!(!found.contains_key(&PathBuf::from("/swap1")));
        assert!(found.contains_key(&PathBuf::from("/swap2")));
    }
}
