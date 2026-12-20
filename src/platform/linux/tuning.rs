use std::fs;
use std::io::{self, Write};
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};

use crate::platform::tuning::{
    SysctlFile, TunableChange, TunableId, TunableReading, TunableSource, TuningSnapshot,
    merge_assignment, overriding_file, resolve_persisted,
};
use crate::platform::{PlatformError, Result};

/// `systemd-sysctl` search order: the first directory wins when a file name repeats.
const SYSCTL_DIRECTORIES: [&str; 5] = [
    "/etc/sysctl.d",
    "/run/sysctl.d",
    "/usr/local/lib/sysctl.d",
    "/usr/lib/sysctl.d",
    "/lib/sysctl.d",
];

/// Every location tuning touches, so tests can point all of them into a temp directory.
#[derive(Debug, Clone)]
pub struct TuningPaths {
    proc_sys: PathBuf,
    zswap_parameters: PathBuf,
    sysctl_directories: Vec<PathBuf>,
    sysctl_conf: PathBuf,
    cmdline: PathBuf,
    swaptop_conf: PathBuf,
}

impl TuningPaths {
    pub fn system() -> Self {
        Self {
            proc_sys: "/proc/sys".into(),
            zswap_parameters: "/sys/module/zswap/parameters".into(),
            sysctl_directories: SYSCTL_DIRECTORIES.map(PathBuf::from).to_vec(),
            sysctl_conf: "/etc/sysctl.conf".into(),
            cmdline: "/proc/cmdline".into(),
            swaptop_conf: "/etc/sysctl.d/90-swaptop.conf".into(),
        }
    }

    fn value_path(&self, id: TunableId) -> PathBuf {
        let tunable = id.tunable();
        let root = match tunable.source {
            TunableSource::Sysctl => &self.proc_sys,
            TunableSource::Zswap => &self.zswap_parameters,
        };
        root.join(tunable.relative_path())
    }
}

pub fn read(paths: &TuningPaths) -> TuningSnapshot {
    let files: Vec<SysctlFile> = paths
        .sysctl_directories
        .iter()
        .flat_map(|directory| sysctl_files_in(directory))
        .collect();
    let legacy = fs::read_to_string(&paths.sysctl_conf)
        .ok()
        .map(|content| SysctlFile {
            path: paths.sysctl_conf.clone(),
            content,
        });
    let cmdline = fs::read_to_string(&paths.cmdline).unwrap_or_default();
    let mut persisted = resolve_persisted(&files, legacy.as_ref(), &cmdline);

    TuningSnapshot::new(
        TunableId::ALL
            .into_iter()
            .map(|id| {
                let current = fs::read_to_string(paths.value_path(id))
                    .ok()
                    .map(|content| content.trim().to_string())
                    .filter(|content| !content.is_empty());
                let reading = TunableReading {
                    current,
                    persisted: persisted.remove(&id),
                };
                (id, reading)
            })
            .collect(),
    )
}

/// The `.conf` files of one directory. An unreadable one counts as empty: it still masks
/// the file of the same name in a lower-priority directory, as a `/dev/null` symlink does.
fn sysctl_files_in(directory: &Path) -> Vec<SysctlFile> {
    let Ok(entries) = fs::read_dir(directory) else {
        return Vec::new();
    };
    entries
        .filter_map(|entry| entry.ok())
        .map(|entry| entry.path())
        .filter(|path| {
            path.extension()
                .is_some_and(|extension| extension == "conf")
        })
        .map(|path| SysctlFile {
            content: fs::read_to_string(&path).unwrap_or_default(),
            path,
        })
        .collect()
}

/// Applies the value to the running kernel after checking it against the setting's range.
pub fn write(paths: &TuningPaths, change: TunableChange) -> Result<()> {
    let tunable = change.id.tunable();
    tunable.parse(&change.value.to_string())?;
    let write_value = || -> io::Result<()> {
        // No `create`: a setting the kernel lacks must fail, not appear as a regular file.
        let mut file = fs::OpenOptions::new()
            .write(true)
            .truncate(true)
            .open(paths.value_path(change.id))?;
        file.write_all(format!("{}\n", change.value).as_bytes())
    };
    write_value().map_err(|source| PlatformError::TunableWrite {
        name: tunable.name,
        source,
    })
}

/// Saves the value in the swaptop `sysctl.d` file, keeping what is already there. Fails with
/// `SavedButOverridden` when the write worked but another file wins at boot.
pub fn persist(paths: &TuningPaths, change: TunableChange) -> Result<()> {
    let tunable = change.id.tunable();
    tunable.parse(&change.value.to_string())?;
    let save_error = |source| PlatformError::SaveSettings {
        path: paths.swaptop_conf.clone(),
        source,
    };

    let existing = match fs::read_to_string(&paths.swaptop_conf) {
        Ok(content) => content,
        Err(error) if error.kind() == io::ErrorKind::NotFound => String::new(),
        Err(error) => return Err(save_error(error)),
    };
    let merged = merge_assignment(&existing, tunable.name, change.value);
    write_atomically(&paths.swaptop_conf, &merged).map_err(save_error)?;

    let snapshot = read(paths);
    match overriding_file(
        snapshot.persisted(change.id),
        &paths.swaptop_conf,
        change.value,
    ) {
        Some(overriding) => Err(PlatformError::SavedButOverridden {
            saved: paths.swaptop_conf.clone(),
            overriding: overriding.to_path_buf(),
        }),
        None => Ok(()),
    }
}

/// A temp file in the same directory, flushed to disk and renamed over the target, so a
/// crash leaves either the old file or the new one, never half of it.
fn write_atomically(path: &Path, content: &str) -> io::Result<()> {
    let directory = path
        .parent()
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "path has no directory"))?;
    fs::create_dir_all(directory)?;
    let file_name = path.file_name().unwrap_or_default().to_string_lossy();
    let temp_path = directory.join(format!(".{file_name}.swaptop-tmp"));

    let result = write_and_rename(&temp_path, path, content);
    if result.is_err() {
        let _ = fs::remove_file(&temp_path);
    }
    result?;
    fs::File::open(directory)?.sync_all()
}

fn write_and_rename(temp_path: &Path, path: &Path, content: &str) -> io::Result<()> {
    let _ = fs::remove_file(temp_path);
    let mut temp_file = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o644)
        .open(temp_path)?;
    temp_file.write_all(content.as_bytes())?;
    temp_file.sync_all()?;
    fs::rename(temp_path, path)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::TempDir;

    struct Sandbox {
        root: TempDir,
        paths: TuningPaths,
    }

    impl Sandbox {
        fn new() -> Self {
            let root = TempDir::new();
            let paths = TuningPaths {
                proc_sys: root.join("proc_sys"),
                zswap_parameters: root.join("zswap"),
                sysctl_directories: vec![root.join("etc/sysctl.d"), root.join("usr/lib/sysctl.d")],
                sysctl_conf: root.join("etc/sysctl.conf"),
                cmdline: root.join("cmdline"),
                swaptop_conf: root.join("etc/sysctl.d/90-swaptop.conf"),
            };
            let sandbox = Self { root, paths };
            sandbox.put("proc_sys/vm/swappiness", "60\n");
            sandbox.put("proc_sys/vm/page-cluster", "3\n");
            sandbox.put("etc/sysctl.d/.keep", "");
            sandbox
        }

        fn put(&self, relative: &str, content: &str) {
            let path = self.root.join(relative);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, content).unwrap();
        }

        fn text(&self, relative: &str) -> String {
            fs::read_to_string(self.root.join(relative)).unwrap()
        }
    }

    fn change(id: TunableId, value: i64) -> TunableChange {
        TunableChange { id, value }
    }

    #[test]
    fn read_returns_trimmed_values_and_dashes_for_what_the_kernel_lacks() {
        let sandbox = Sandbox::new();

        let snapshot = read(&sandbox.paths);

        assert_eq!(snapshot.current(TunableId::Swappiness), Some("60"));
        assert_eq!(snapshot.current(TunableId::PageCluster), Some("3"));
        assert_eq!(snapshot.current(TunableId::MinFreeKbytes), None);
        assert_eq!(snapshot.current(TunableId::ZswapEnabled), None);
    }

    #[test]
    fn read_reports_where_each_value_is_persisted() {
        let sandbox = Sandbox::new();
        sandbox.put("zswap/enabled", "N\n");
        sandbox.put("etc/sysctl.d/99-zram.conf", "vm.swappiness = 180\n");
        sandbox.put("usr/lib/sysctl.d/10-vendor.conf", "vm.page-cluster = 1\n");
        sandbox.put("cmdline", "quiet zswap.enabled=1\n");

        let snapshot = read(&sandbox.paths);

        let swappiness = snapshot.persisted(TunableId::Swappiness).unwrap();
        assert_eq!(
            swappiness.origin_label(),
            sandbox
                .root
                .join("etc/sysctl.d/99-zram.conf")
                .display()
                .to_string()
        );
        assert_eq!(swappiness.value, "180");
        assert_eq!(
            snapshot.persisted(TunableId::PageCluster).unwrap().value,
            "1"
        );
        assert_eq!(
            snapshot
                .persisted(TunableId::ZswapEnabled)
                .unwrap()
                .origin_label(),
            "kernel cmdline"
        );
        assert_eq!(snapshot.current(TunableId::ZswapEnabled), Some("N"));
    }

    #[test]
    fn write_applies_the_value_to_the_running_kernel_file() {
        let sandbox = Sandbox::new();

        write(&sandbox.paths, change(TunableId::Swappiness, 10)).unwrap();

        assert_eq!(sandbox.text("proc_sys/vm/swappiness"), "10\n");
    }

    #[test]
    fn write_refuses_out_of_range_values_without_touching_the_file() {
        let sandbox = Sandbox::new();

        let error = write(&sandbox.paths, change(TunableId::Swappiness, 201)).unwrap_err();

        assert_eq!(error.to_string(), "vm.swappiness accepts 0 to 200");
        assert_eq!(sandbox.text("proc_sys/vm/swappiness"), "60\n");
    }

    #[test]
    fn write_refuses_zswap_parameters() {
        let sandbox = Sandbox::new();
        sandbox.put("zswap/enabled", "N\n");

        assert!(write(&sandbox.paths, change(TunableId::ZswapEnabled, 1)).is_err());
        assert_eq!(sandbox.text("zswap/enabled"), "N\n");
    }

    #[test]
    fn write_names_the_setting_the_kernel_does_not_have() {
        let sandbox = Sandbox::new();

        let error = write(&sandbox.paths, change(TunableId::MinFreeKbytes, 2048)).unwrap_err();

        assert!(
            error
                .to_string()
                .starts_with("cannot write vm.min_free_kbytes:"),
            "{error}"
        );
    }

    #[test]
    fn persist_creates_the_file_and_keeps_earlier_settings() {
        let sandbox = Sandbox::new();

        persist(&sandbox.paths, change(TunableId::Swappiness, 10)).unwrap();
        persist(&sandbox.paths, change(TunableId::PageCluster, 0)).unwrap();
        persist(&sandbox.paths, change(TunableId::Swappiness, 20)).unwrap();

        assert_eq!(
            sandbox.text("etc/sysctl.d/90-swaptop.conf"),
            "# Written by swaptop (Tuning tab, key s).\nvm.swappiness = 20\nvm.page-cluster = 0\n"
        );
    }

    #[test]
    fn persist_leaves_no_temp_file_and_no_other_file_behind() {
        let sandbox = Sandbox::new();

        persist(&sandbox.paths, change(TunableId::Swappiness, 10)).unwrap();

        let mut names: Vec<String> = fs::read_dir(sandbox.root.join("etc/sysctl.d"))
            .unwrap()
            .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        assert_eq!(names, [".keep", "90-swaptop.conf"]);
        assert_eq!(sandbox.text("proc_sys/vm/swappiness"), "60\n");
    }

    #[test]
    fn persist_creates_the_directory_when_it_is_missing() {
        let sandbox = Sandbox::new();
        fs::remove_dir_all(sandbox.root.join("etc")).unwrap();

        persist(&sandbox.paths, change(TunableId::Swappiness, 10)).unwrap();

        assert!(sandbox.root.join("etc/sysctl.d/90-swaptop.conf").is_file());
    }

    #[test]
    fn persist_warns_when_a_later_file_overrides_the_saved_value() {
        let sandbox = Sandbox::new();
        sandbox.put("etc/sysctl.d/99-zram.conf", "vm.swappiness = 180\n");

        let error = persist(&sandbox.paths, change(TunableId::Swappiness, 10)).unwrap_err();

        assert!(
            matches!(error, PlatformError::SavedButOverridden { .. }),
            "{error}"
        );
        assert!(
            sandbox
                .text("etc/sysctl.d/90-swaptop.conf")
                .contains("vm.swappiness = 10")
        );
    }

    #[test]
    fn persist_refuses_zswap_and_out_of_range_values_without_writing() {
        let sandbox = Sandbox::new();

        assert!(persist(&sandbox.paths, change(TunableId::ZswapEnabled, 1)).is_err());
        assert!(persist(&sandbox.paths, change(TunableId::Swappiness, -5)).is_err());

        assert!(!sandbox.root.join("etc/sysctl.d/90-swaptop.conf").exists());
    }

    #[test]
    fn a_failed_atomic_write_removes_its_temp_file() {
        let sandbox = Sandbox::new();
        let target_directory = sandbox.root.join("etc/sysctl.d/target");
        fs::create_dir_all(target_directory.join("inside")).unwrap();

        assert!(write_atomically(&target_directory, "x").is_err());

        assert!(
            !sandbox
                .root
                .join("etc/sysctl.d/.target.swaptop-tmp")
                .exists()
        );
    }

    #[test]
    fn the_saved_file_is_world_readable_like_other_sysctl_d_files() {
        use std::os::unix::fs::PermissionsExt;
        let sandbox = Sandbox::new();

        persist(&sandbox.paths, change(TunableId::Swappiness, 10)).unwrap();

        let mode = fs::metadata(sandbox.root.join("etc/sysctl.d/90-swaptop.conf"))
            .unwrap()
            .permissions()
            .mode();
        assert_eq!(mode & 0o777, 0o644);
    }
}
