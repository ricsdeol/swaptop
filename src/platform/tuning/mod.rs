mod persisted;

use std::collections::HashMap;
use std::fmt;

#[cfg(test)]
pub use persisted::PersistedOrigin;
pub use persisted::{Persisted, SysctlFile, merge_assignment, overriding_file, resolve_persisted};

/// The memory settings swaptop knows, in the order the Tuning tab lists them.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TunableId {
    Swappiness,
    VfsCachePressure,
    WatermarkScaleFactor,
    PageCluster,
    MinFreeKbytes,
    ZswapEnabled,
    ZswapCompressor,
    ZswapMaxPoolPercent,
    ZswapShrinkerEnabled,
    ZswapAcceptThresholdPercent,
}

impl TunableId {
    pub const ALL: [TunableId; 10] = [
        Self::Swappiness,
        Self::VfsCachePressure,
        Self::WatermarkScaleFactor,
        Self::PageCluster,
        Self::MinFreeKbytes,
        Self::ZswapEnabled,
        Self::ZswapCompressor,
        Self::ZswapMaxPoolPercent,
        Self::ZswapShrinkerEnabled,
        Self::ZswapAcceptThresholdPercent,
    ];

    pub fn tunable(self) -> &'static Tunable {
        match self {
            Self::Swappiness => &TUNABLES[0],
            Self::VfsCachePressure => &TUNABLES[1],
            Self::WatermarkScaleFactor => &TUNABLES[2],
            Self::PageCluster => &TUNABLES[3],
            Self::MinFreeKbytes => &TUNABLES[4],
            Self::ZswapEnabled => &TUNABLES[5],
            Self::ZswapCompressor => &TUNABLES[6],
            Self::ZswapMaxPoolPercent => &TUNABLES[7],
            Self::ZswapShrinkerEnabled => &TUNABLES[8],
            Self::ZswapAcceptThresholdPercent => &TUNABLES[9],
        }
    }
}

/// Where the kernel exposes a setting, which also decides how it persists.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TunableSource {
    /// `/proc/sys`, persisted by `systemd-sysctl` from the `sysctl.d` files.
    Sysctl,
    /// `/sys/module/zswap/parameters`, persisted only by the kernel command line.
    Zswap,
}

/// Values swaptop accepts for a setting. Some bounds are the kernel's own, others are
/// sanity limits tighter than the kernel's, so a typo does not reach `/proc/sys`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ValueRange {
    pub min: i64,
    pub max: i64,
}

impl ValueRange {
    fn contains(self, value: i64) -> bool {
        (self.min..=self.max).contains(&value)
    }
}

impl fmt::Display for ValueRange {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "{} to {}", self.min, self.max)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Tunable {
    pub id: TunableId,
    /// The sysctl name (`vm.swappiness`) or the kernel parameter (`zswap.enabled`).
    pub name: &'static str,
    pub source: TunableSource,
    /// `None` for settings swaptop only shows.
    pub range: Option<ValueRange>,
    pub default: &'static str,
    summary: &'static str,
    note_with_zram: &'static str,
    note_without_zram: &'static str,
}

impl Tunable {
    /// What the setting does, then a line that depends on whether swap is on zram or behind
    /// zswap.
    pub fn explanation(&self, has_zram: bool, has_zswap: bool) -> (&'static str, &'static str) {
        let note = if has_zswap && !has_zram && self.id == TunableId::Swappiness {
            SWAPPINESS_NOTE_WITH_ZSWAP
        } else if has_zram {
            self.note_with_zram
        } else {
            self.note_without_zram
        };
        (self.summary, note)
    }

    /// The path below the root that holds the value: `vm/swappiness` under `/proc/sys`, the
    /// parameter name under the zswap parameters directory.
    pub fn relative_path(&self) -> String {
        match self.source {
            TunableSource::Sysctl => self.name.replace('.', "/"),
            TunableSource::Zswap => self
                .name
                .strip_prefix("zswap.")
                .unwrap_or(self.name)
                .to_string(),
        }
    }

    /// Whether `s` can persist the setting, which only `sysctl.d` files can.
    pub fn persists_in_sysctl_d(&self) -> bool {
        self.source == TunableSource::Sysctl
    }

    pub fn parse(&self, input: &str) -> Result<i64, TunableRejected> {
        let value = input
            .trim()
            .parse::<i64>()
            .map_err(|_| TunableRejected::NotANumber)?;
        self.check(value)
    }

    pub fn check(&self, value: i64) -> Result<i64, TunableRejected> {
        let range = self
            .range
            .ok_or(TunableRejected::ReadOnly { name: self.name })?;
        if range.contains(value) {
            Ok(value)
        } else {
            Err(TunableRejected::OutOfRange {
                name: self.name,
                range,
            })
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum TunableRejected {
    #[error("{name} is read-only here: set it on the kernel command line")]
    ReadOnly { name: &'static str },
    #[error("enter a whole number")]
    NotANumber,
    #[error("{name} accepts {range}")]
    OutOfRange {
        name: &'static str,
        range: ValueRange,
    },
}

const SWAPPINESS_NOTE_WITH_ZSWAP: &str = "zswap compresses pages in RAM while they fit in its pool; the kernel docs say values beyond 100 can be considered for in-memory swap.";

const TUNABLES: [Tunable; 10] = [
    Tunable {
        id: TunableId::Swappiness,
        name: "vm.swappiness",
        source: TunableSource::Sysctl,
        range: Some(ValueRange { min: 0, max: 200 }),
        default: "60",
        summary: "How willing the kernel is to swap app memory out instead of dropping file cache. Higher swaps idle apps sooner and keeps more cache, lower keeps apps in RAM longer.",
        note_with_zram: "You use zram, which is swap in RAM: the kernel docs say values beyond 100 can be considered for in-memory swap.",
        note_without_zram: "Swap on disk is random IO, costlier than file paging, so values near or below the default are common. The best value depends on the workload.",
    },
    Tunable {
        id: TunableId::VfsCachePressure,
        name: "vm.vfs_cache_pressure",
        source: TunableSource::Sysctl,
        range: Some(ValueRange {
            min: 0,
            max: 10_000,
        }),
        default: "100",
        summary: "How eagerly the kernel reclaims directory and inode caches, relative to the page cache. 100 is a fair rate, lower keeps those caches longer, higher drops them sooner. At 0 they are never reclaimed, which can run the system out of memory.",
        note_with_zram: "",
        note_without_zram: "",
    },
    Tunable {
        id: TunableId::WatermarkScaleFactor,
        name: "vm.watermark_scale_factor",
        source: TunableSource::Sysctl,
        range: Some(ValueRange { min: 1, max: 3000 }),
        default: "10",
        summary: "How much free memory kswapd keeps and how early it wakes up, in units of 0.01% of RAM (10 is 0.1%, the maximum 3000 is 30%). A high rate of direct reclaim stalls suggests raising it.",
        note_with_zram: "Swapping into zram is fast, so a higher value lets kswapd reclaim ahead of allocation bursts. The Arch Wiki zram page lists 125.",
        note_without_zram: "The default is a safe start. Raise it only if allocstall counters in /proc/vmstat keep growing.",
    },
    Tunable {
        id: TunableId::PageCluster,
        name: "vm.page-cluster",
        source: TunableSource::Sysctl,
        range: Some(ValueRange { min: 0, max: 31 }),
        default: "3",
        summary: "Swap readahead as a power of two: 0 reads 1 page per swap-in, 3 reads 8. Lower means quicker first faults, higher brings in more neighbouring swapped-out pages at once.",
        note_with_zram: "zram has no seek cost, so readahead mostly wastes work. The Arch Wiki zram page uses 0.",
        note_without_zram: "On a disk, a few pages of readahead amortise the IO, so the default of 3 is a reasonable start.",
    },
    Tunable {
        id: TunableId::MinFreeKbytes,
        name: "vm.min_free_kbytes",
        source: TunableSource::Sysctl,
        range: Some(ValueRange {
            min: 1024,
            max: 1_048_576,
        }),
        default: "auto",
        summary: "Memory the kernel keeps free for emergency allocations; it sets the minimum watermark. The kernel computes it from RAM until someone writes it. Below 1024 KB the system can deadlock under load, and too high a value triggers an OOM at once.",
        note_with_zram: "",
        note_without_zram: "",
    },
    Tunable {
        id: TunableId::ZswapEnabled,
        name: "zswap.enabled",
        source: TunableSource::Zswap,
        range: None,
        default: "config",
        summary: "zswap is a compressed RAM cache in front of the swap device: pages are compressed into a pool before they reach it. It persists only on the kernel command line (zswap.enabled=1), so swaptop shows it read-only.",
        note_with_zram: "With zram active, zswap would compress pages a second time, so the two are normally not combined.",
        note_without_zram: "With swap on disk, zswap trades CPU time for less swap IO.",
    },
    Tunable {
        id: TunableId::ZswapCompressor,
        name: "zswap.compressor",
        source: TunableSource::Zswap,
        range: None,
        default: "config",
        summary: "Algorithm zswap uses to compress pages, such as lzo, lz4 or zstd. The default comes from CONFIG_ZSWAP_COMPRESSOR_DEFAULT; zswap.compressor= on the kernel command line overrides it.",
        note_with_zram: "zram has its own compressor (see /sys/block/zram0/comp_algorithm); this one only applies to zswap.",
        note_without_zram: "Only used while zswap is enabled.",
    },
    Tunable {
        id: TunableId::ZswapMaxPoolPercent,
        name: "zswap.max_pool_percent",
        source: TunableSource::Zswap,
        range: None,
        default: "20",
        summary: "Maximum share of RAM the zswap compressed pool may use. Past that limit, zswap writes pages out to the swap device.",
        note_with_zram: "",
        note_without_zram: "",
    },
    Tunable {
        id: TunableId::ZswapShrinkerEnabled,
        name: "zswap.shrinker_enabled",
        source: TunableSource::Zswap,
        range: None,
        default: "config",
        summary: "Whether zswap writes cold pages from the pool to the swap device when memory is needed, before the pool is full. The default comes from CONFIG_ZSWAP_SHRINKER_DEFAULT_ON.",
        note_with_zram: "",
        note_without_zram: "",
    },
    Tunable {
        id: TunableId::ZswapAcceptThresholdPercent,
        name: "zswap.accept_threshold_percent",
        source: TunableSource::Zswap,
        range: None,
        default: "90",
        summary: "After the pool hits its limit, zswap refuses new pages until the pool shrinks to this share of the limit.",
        note_with_zram: "",
        note_without_zram: "",
    },
];

/// One setting as last read: its live value and where it is persisted, if anywhere.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TunableReading {
    /// `None` when the kernel does not expose it (no zswap, or an older kernel).
    pub current: Option<String>,
    pub persisted: Option<Persisted>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TuningSnapshot {
    readings: HashMap<TunableId, TunableReading>,
    /// Whether the kernel command line has `resume=`, so the machine can hibernate to swap.
    pub hibernation: bool,
}

impl TuningSnapshot {
    pub fn new(readings: HashMap<TunableId, TunableReading>) -> Self {
        Self {
            readings,
            hibernation: false,
        }
    }

    pub fn reading(&self, id: TunableId) -> Option<&TunableReading> {
        self.readings.get(&id)
    }

    pub fn current(&self, id: TunableId) -> Option<&str> {
        self.reading(id)?.current.as_deref()
    }

    /// Shows a value as already applied, until the reload that follows a write replaces it.
    pub fn set_current(&mut self, id: TunableId, value: i64) {
        self.readings.entry(id).or_default().current = Some(value.to_string());
    }

    pub fn persisted(&self, id: TunableId) -> Option<&Persisted> {
        self.reading(id)?.persisted.as_ref()
    }
}

/// A new value for one setting, already checked against its range.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TunableChange {
    pub id: TunableId,
    pub value: i64,
}

#[cfg(test)]
mod tests {
    use super::*;
    use rstest::rstest;

    #[test]
    fn every_id_maps_to_its_own_table_entry() {
        for id in TunableId::ALL {
            assert_eq!(id.tunable().id, id);
        }
        assert_eq!(TunableId::ALL.len(), TUNABLES.len());
    }

    #[rstest]
    #[case::swappiness_floor(TunableId::Swappiness, "0", Ok(0))]
    #[case::swappiness_ceiling(TunableId::Swappiness, "200", Ok(200))]
    #[case::swappiness_above(TunableId::Swappiness, "201", Err("vm.swappiness accepts 0 to 200"))]
    #[case::swappiness_below(TunableId::Swappiness, "-1", Err("vm.swappiness accepts 0 to 200"))]
    #[case::trims_spaces(TunableId::Swappiness, "  60\n", Ok(60))]
    #[case::vfs_below(
        TunableId::VfsCachePressure,
        "-1",
        Err("vm.vfs_cache_pressure accepts 0 to 10000")
    )]
    #[case::vfs_floor(TunableId::VfsCachePressure, "0", Ok(0))]
    #[case::vfs_ceiling(TunableId::VfsCachePressure, "10000", Ok(10_000))]
    #[case::vfs_above(
        TunableId::VfsCachePressure,
        "10001",
        Err("vm.vfs_cache_pressure accepts 0 to 10000")
    )]
    #[case::watermark_below_floor(
        TunableId::WatermarkScaleFactor,
        "0",
        Err("vm.watermark_scale_factor accepts 1 to 3000")
    )]
    #[case::watermark_floor(TunableId::WatermarkScaleFactor, "1", Ok(1))]
    #[case::watermark_ceiling(TunableId::WatermarkScaleFactor, "3000", Ok(3000))]
    #[case::watermark_above(
        TunableId::WatermarkScaleFactor,
        "3001",
        Err("vm.watermark_scale_factor accepts 1 to 3000")
    )]
    #[case::page_cluster_below(
        TunableId::PageCluster,
        "-1",
        Err("vm.page-cluster accepts 0 to 31")
    )]
    #[case::page_cluster_floor(TunableId::PageCluster, "0", Ok(0))]
    #[case::page_cluster_ceiling(TunableId::PageCluster, "31", Ok(31))]
    #[case::page_cluster_above(
        TunableId::PageCluster,
        "32",
        Err("vm.page-cluster accepts 0 to 31")
    )]
    #[case::min_free_below_floor(
        TunableId::MinFreeKbytes,
        "1023",
        Err("vm.min_free_kbytes accepts 1024 to 1048576")
    )]
    #[case::min_free_floor(TunableId::MinFreeKbytes, "1024", Ok(1024))]
    #[case::min_free_ceiling(TunableId::MinFreeKbytes, "1048576", Ok(1_048_576))]
    #[case::min_free_above(
        TunableId::MinFreeKbytes,
        "1048577",
        Err("vm.min_free_kbytes accepts 1024 to 1048576")
    )]
    #[case::empty(TunableId::Swappiness, "", Err("enter a whole number"))]
    #[case::garbage(TunableId::Swappiness, "sixty", Err("enter a whole number"))]
    #[case::decimal(TunableId::Swappiness, "60.5", Err("enter a whole number"))]
    #[case::beyond_i64(
        TunableId::Swappiness,
        "99999999999999999999",
        Err("enter a whole number")
    )]
    #[case::zswap_is_read_only(
        TunableId::ZswapEnabled,
        "1",
        Err("zswap.enabled is read-only here: set it on the kernel command line")
    )]
    fn parse_checks_the_range(
        #[case] id: TunableId,
        #[case] input: &str,
        #[case] expected: Result<i64, &str>,
    ) {
        let result = id.tunable().parse(input).map_err(|error| error.to_string());
        assert_eq!(result, expected.map_err(str::to_string));
    }

    #[rstest]
    #[case::swappiness(TunableId::Swappiness, "vm/swappiness")]
    #[case::page_cluster(TunableId::PageCluster, "vm/page-cluster")]
    #[case::zswap_enabled(TunableId::ZswapEnabled, "enabled")]
    #[case::zswap_pool(TunableId::ZswapMaxPoolPercent, "max_pool_percent")]
    fn relative_path_is_below_the_source_root(#[case] id: TunableId, #[case] expected: &str) {
        assert_eq!(id.tunable().relative_path(), expected);
    }

    #[test]
    fn explanation_changes_with_zram_where_it_matters() {
        let swappiness = TunableId::Swappiness.tunable();
        let (summary, with_zram) = swappiness.explanation(true, false);
        let (same_summary, without_zram) = swappiness.explanation(false, false);

        assert_eq!(summary, same_summary);
        assert_ne!(with_zram, without_zram);
        assert!(with_zram.contains("zram"));
    }

    #[test]
    fn the_swappiness_note_knows_about_zswap() {
        let (_, note) = TunableId::Swappiness.tunable().explanation(false, true);

        assert!(note.contains("zswap"), "{note}");
        assert!(note.contains("beyond 100"), "{note}");
        assert!(!note.contains("Swap on disk is random IO"), "{note}");
    }

    #[test]
    fn only_sysctls_persist_in_sysctl_d() {
        assert!(TunableId::Swappiness.tunable().persists_in_sysctl_d());
        assert!(!TunableId::ZswapCompressor.tunable().persists_in_sysctl_d());
    }
}
