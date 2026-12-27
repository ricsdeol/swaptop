use std::path::PathBuf;
use std::time::Instant;

#[derive(Debug, Clone)]
pub struct SwapInfo {
    pub total: u64,   // bytes
    pub used: u64,    // bytes
    pub percent: f32, // 0.0–100.0
}

impl SwapInfo {
    /// Canonical constructor — derives `percent` from `total` and `used`.
    pub fn new(total: u64, used: u64) -> Self {
        let percent = if total > 0 {
            used as f32 / total as f32 * 100.0
        } else {
            0.0
        };
        Self {
            total,
            used,
            percent,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SwapDevice {
    pub path: PathBuf,
    pub total: u64,
    pub used: u64,
    pub priority: i16,
    pub kind: SwapKind,
    pub active: bool,
    /// Set for zram devices whose `mm_stat` could be read.
    pub compressed: Option<CompressedSwap>,
}

impl SwapDevice {
    /// A device found by probing its header: not in `/proc/swaps`, so unused and unprioritised.
    #[cfg_attr(
        not(target_os = "linux"),
        expect(dead_code, reason = "only the Linux backend probes inactive devices")
    )]
    pub fn inactive(path: PathBuf, total: u64, kind: SwapKind) -> Self {
        Self {
            path,
            total,
            used: 0,
            priority: 0,
            kind,
            active: false,
            compressed: None,
        }
    }
}

/// What a compressed swap device holds and what that costs in RAM, from sysfs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CompressedSwap {
    /// Uncompressed size of the pages it stores.
    pub original: u64,
    /// RAM the device occupies, allocator overhead included.
    pub ram_used: u64,
    pub disksize: Option<u64>,
    pub algorithm: Option<String>,
    /// Pages that did not compress, as bytes.
    pub incompressible: Option<u64>,
}

impl CompressedSwap {
    pub fn ratio(&self) -> Option<f64> {
        #[expect(
            clippy::cast_precision_loss,
            reason = "the ratio is shown with one decimal"
        )]
        (self.ram_used > 0).then(|| self.original as f64 / self.ram_used as f64)
    }

    pub fn saved(&self) -> u64 {
        self.original.saturating_sub(self.ram_used)
    }
}

/// Page counters of zswap from `/proc/vmstat`, since boot.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ZswapCounters {
    /// `zswpout`: pages stored in the pool.
    pub stored_pages: u64,
    /// `zswpin`: pages read back from the pool.
    pub loaded_pages: u64,
    /// `zswpwb`: pages the pool wrote back to the swap device. Kernel 6.8+.
    pub written_back_pages: Option<u64>,
}

/// `/sys/kernel/debug/zswap`, readable by root only.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ZswapDebugStats {
    pub pool_limit_hit: Option<u64>,
    pub written_back_pages: Option<u64>,
    pub reject_compress_poor: Option<u64>,
    pub reject_alloc_fail: Option<u64>,
    pub reject_reclaim_fail: Option<u64>,
    pub stored_incompressible_pages: Option<u64>,
}

impl ZswapDebugStats {
    /// The sum of the `reject_*` counters the kernel gave, `None` when it gave none.
    pub fn rejected_pages(&self) -> Option<u64> {
        [
            self.reject_compress_poor,
            self.reject_alloc_fail,
            self.reject_reclaim_fail,
        ]
        .into_iter()
        .flatten()
        .reduce(u64::saturating_add)
    }
}

/// The zswap module's settings and what its pool holds. Missing values stay `None`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ZswapStatus {
    pub enabled: bool,
    pub compressor: Option<String>,
    pub max_pool_percent: Option<u8>,
    /// RAM the pool occupies.
    pub pool: Option<u64>,
    /// Uncompressed size of the pages the pool holds.
    pub stored: Option<u64>,
    pub shrinker_enabled: Option<bool>,
    pub accept_threshold_percent: Option<u8>,
    /// `max_pool_percent` of `MemTotal`.
    pub pool_limit: Option<u64>,
    pub counters: Option<ZswapCounters>,
    pub debugfs: Option<ZswapDebugStats>,
}

impl ZswapStatus {
    pub fn pool_used_percent(&self) -> Option<f64> {
        let limit = self.pool_limit.filter(|limit| *limit > 0)?;
        #[expect(
            clippy::cast_precision_loss,
            reason = "a percentage with two decimals does not need the low bits"
        )]
        self.pool.map(|pool| pool as f64 / limit as f64 * 100.0)
    }

    pub fn ratio(&self) -> Option<f64> {
        let pool = self.pool.filter(|pool| *pool > 0)?;
        #[expect(
            clippy::cast_precision_loss,
            reason = "the ratio is shown with one decimal"
        )]
        self.stored.map(|stored| stored as f64 / pool as f64)
    }

    pub fn saved(&self) -> Option<u64> {
        Some(self.stored?.saturating_sub(self.pool?))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SwapKind {
    Partition,
    File,
    Zram,
}

impl std::fmt::Display for SwapKind {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            SwapKind::Partition => write!(formatter, "partition"),
            SwapKind::File => write!(formatter, "file"),
            SwapKind::Zram => write!(formatter, "zram"),
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct ProcessRow {
    pub pid: u32,
    pub name: String,
    pub exe_path: Option<String>,
    pub user: String,
    pub rss: u64,
    pub swap: u64,
    pub cpu_percent: f32,
    pub threads: u32,
    pub status: char,
    /// Cgroup path from `/proc/<pid>/cgroup`; read only while the cgroup grouping is active.
    pub cgroup: Option<String>,
    pub oom_score: Option<u32>,
    /// Clock ticks after boot at which the process started; `0` when unknown. Together with
    /// the pid it identifies the process, since pids get reused.
    pub start_time: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Capabilities {
    pub can_swap_on: bool,
    pub has_per_process: bool,
}

/// Page size assumed when the platform cannot report one.
pub const DEFAULT_PAGE_SIZE_BYTES: u64 = 4096;

/// Stall time as a percentage of wall time, averaged over 10, 60 and 300 seconds.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PressureAverages {
    pub avg10: f64,
    pub avg60: f64,
    pub avg300: f64,
}

/// Pressure stall information for memory: `some` is the share of time at least one task
/// stalled, `full` the share of time all non-idle tasks stalled at once.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MemoryPressure {
    pub some: PressureAverages,
    pub full: PressureAverages,
}

/// Cumulative page counters since boot, as `/proc/vmstat` reports them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct VmCounters {
    pub swap_in: u64,
    pub swap_out: u64,
    pub major_faults: u64,
}

/// Kernel memory figures that are not part of the RAM and swap totals. Each `Option` is `None`
/// when the kernel does not expose it (PSI needs 4.20+ and `CONFIG_PSI`, and `psi=0` turns it off).
#[derive(Debug, Clone, PartialEq)]
pub struct KernelMemoryStats {
    /// RAM that can be handed to applications without swapping (`MemAvailable`), in bytes.
    pub available: Option<u64>,
    pub pressure: Option<MemoryPressure>,
    pub counters: Option<VmCounters>,
    pub page_size: u64,
}

impl Default for KernelMemoryStats {
    fn default() -> Self {
        Self {
            available: None,
            pressure: None,
            counters: None,
            page_size: DEFAULT_PAGE_SIZE_BYTES,
        }
    }
}

/// Full snapshot collected every tick.
#[derive(Debug, Clone)]
pub struct MemSnapshot {
    pub timestamp: Instant,
    pub ram: SwapInfo,
    pub swap: SwapInfo,
    pub kernel: KernelMemoryStats,
    pub devices: Vec<SwapDevice>,
    pub processes: Vec<ProcessRow>,
    pub zswap: Option<ZswapStatus>,
}

/// Status of each create-swap step. Cannot be `Copy` due to `Error(String)` payload.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StepStatus {
    Pending,
    Running,
    Done,
    Error(String),
}

/// The steps of a swap-file creation, in the order the backend runs them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StepId {
    TargetFile,
    DiskSpace,
    Filesystem,
    Allocate,
    Permissions,
    Mkswap,
    Swapon,
    /// Runs only when the wizard was asked to add the file to the boot configuration.
    Fstab,
}

impl StepId {
    pub const ALL: [StepId; 8] = [
        Self::TargetFile,
        Self::DiskSpace,
        Self::Filesystem,
        Self::Allocate,
        Self::Permissions,
        Self::Mkswap,
        Self::Swapon,
        Self::Fstab,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::DiskSpace => "Check disk space",
            Self::TargetFile => "Check target file",
            Self::Filesystem => "Detect filesystem",
            Self::Allocate => "Create & allocate file",
            Self::Permissions => "Set permissions (0600)",
            Self::Mkswap => "mkswap",
            Self::Swapon => "swapon",
            Self::Fstab => "Add to /etc/fstab",
        }
    }
}

/// Priority a user may request for a new swap area: -1 lets the kernel choose.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SwapPriority(i16);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PriorityOutOfRange;

impl SwapPriority {
    pub const MIN: i32 = -1;
    pub const MAX: i32 = 32767;

    pub fn get(self) -> i16 {
        self.0
    }
}

impl TryFrom<i32> for SwapPriority {
    type Error = PriorityOutOfRange;

    fn try_from(value: i32) -> Result<Self, Self::Error> {
        if (Self::MIN..=Self::MAX).contains(&value) {
            i16::try_from(value)
                .map(Self)
                .map_err(|_| PriorityOutOfRange)
        } else {
            Err(PriorityOutOfRange)
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CreateSwapPlan {
    Full {
        activate_after: bool,
    },
    /// The target already holds a swap header: only `swapon` runs.
    ActivateOnly,
}

/// A swap-file creation validated by the reducer; the backend runs it as is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CreateSwapRequest {
    pub path: PathBuf,
    pub size_bytes: u64,
    pub priority: SwapPriority,
    pub plan: CreateSwapPlan,
}

/// Progress events emitted by the platform backend during create-swap.
#[derive(Debug, Clone)]
pub enum CreateSwapProgress {
    StepUpdate {
        step: StepId,
        status: StepStatus,
    },
    ConfirmActivateOnly {
        path: PathBuf,
        size_bytes: u64,
    },
    /// Sent by the bridge when the job thread returns, panic included, so a job that dies
    /// without reporting a final status cannot leave the wizard stuck in progress.
    JobEnded,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn swap_usage_percent_is_zero_when_total_is_zero() {
        let swap_usage = SwapInfo::new(0, 0);
        assert_eq!(swap_usage.percent, 0.0);
    }

    #[test]
    fn swap_usage_percent_at_fifty_percent() {
        let swap_usage = SwapInfo::new(2_000_000, 1_000_000);
        assert!(
            (swap_usage.percent - 50.0).abs() < 0.01,
            "got {}",
            swap_usage.percent
        );
    }

    #[test]
    fn swap_usage_handles_used_exceeding_total() {
        // When used exceeds total, percent can exceed 100
        let swap_usage = SwapInfo::new(100, 200);
        assert_eq!(swap_usage.percent, 200.0);
    }

    #[test]
    fn swap_usage_full_usage_gives_hundred_percent() {
        let swap_usage = SwapInfo::new(4 * 1024 * 1024 * 1024, 4 * 1024 * 1024 * 1024);
        assert!(
            (swap_usage.percent - 100.0).abs() < 0.01,
            "got {}",
            swap_usage.percent
        );
    }

    #[rstest::rstest]
    #[case::kernel_default(-1, Some(-1))]
    #[case::highest(32767, Some(32767))]
    #[case::zero(0, Some(0))]
    #[case::above_highest(32768, None)]
    #[case::below_kernel_default(-2, None)]
    fn swap_priority_accepts_only_minus_one_to_32767(
        #[case] value: i32,
        #[case] expected: Option<i16>,
    ) {
        assert_eq!(
            SwapPriority::try_from(value).ok().map(SwapPriority::get),
            expected
        );
    }

    #[test]
    fn step_ids_run_in_creation_order_with_their_labels() {
        let labels: Vec<&str> = StepId::ALL.iter().map(|step| step.label()).collect();
        assert_eq!(
            labels,
            vec![
                "Check target file",
                "Check disk space",
                "Detect filesystem",
                "Create & allocate file",
                "Set permissions (0600)",
                "mkswap",
                "swapon",
                "Add to /etc/fstab",
            ]
        );
    }
}
