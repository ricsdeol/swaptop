//! The JSON Lines contract of `swaptop report` (ADR 0004). Field order is the struct order,
//! units are in the field names, and a value the platform does not give is `null`, never absent.

use serde::Serialize;

use super::ReportOptions;
use crate::app::memory_health::{PageRates, SwapActivity, ZswapActivity, ZswapRates};
use crate::app::verdict::VerdictKind;
use crate::app::{AppState, BootStatus, Verdict, classify_swap_setup};
use crate::platform::tuning::TunableId;
use crate::platform::{
    BootOrigin, CompressedSwap, MemoryPressure, ProcessRow, SwapDevice, SwapInfo, ZswapStatus,
};

/// Bumped when a field changes meaning or goes away; new fields keep the version.
pub const SCHEMA_VERSION: u32 = 1;

#[derive(Debug, Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ReportLine {
    Meta(Meta),
    Sample(Box<Sample>),
    Summary(super::summary::Summary),
    Error(ErrorLine),
}

#[derive(Debug, Serialize)]
pub struct Meta {
    pub schema_version: u32,
    pub swaptop_version: &'static str,
    /// `null` when the system clock is outside the years 1970 to 9999.
    pub started_at: Option<String>,
    pub kernel_release: Option<String>,
    pub is_root: bool,
    pub interval_seconds: u32,
    pub duration_seconds: Option<u32>,
    pub samples_planned: u32,
    pub top: u32,
    /// `null` when the settings could not be read; an `error` line then says why.
    pub tuning: Option<Vec<TuningSetting>>,
    /// How the active swap is arranged; `null` when no collection ran before the line.
    pub swap_setup: Option<&'static str>,
}

#[derive(Debug, Serialize)]
pub struct TuningSetting {
    pub name: &'static str,
    pub current: Option<String>,
    pub default: &'static str,
    /// The value the next boot applies, when some file or the kernel command line sets one.
    pub persisted_value: Option<String>,
    /// The `sysctl.d` file or `kernel cmdline` that sets `persisted_value`.
    pub persisted_in: Option<String>,
    /// zswap settings only persist on the kernel command line, so swaptop never writes them.
    pub read_only: bool,
    pub range: Option<ValueRangeLine>,
}

#[derive(Debug, Serialize)]
pub struct ValueRangeLine {
    pub min: i64,
    pub max: i64,
}

#[derive(Debug, Serialize)]
pub struct Sample {
    pub index: u32,
    pub elapsed_seconds: f64,
    pub memory: Option<MemoryLine>,
    pub verdict: Option<VerdictLine>,
    pub pressure: Option<PressureLine>,
    pub swap_activity: Option<SwapActivityLine>,
    pub biggest_swap_out: Option<ProcessGrowthRate>,
    pub devices: Vec<DeviceLine>,
    pub zswap: Option<ZswapLine>,
    pub processes: Vec<ProcessLine>,
}

#[derive(Debug, Serialize)]
pub struct MemoryLine {
    pub ram: UsageLine,
    /// RAM applications can get without swapping (`MemAvailable`).
    pub ram_available_bytes: Option<u64>,
    pub swap: UsageLine,
}

#[derive(Debug, Serialize, PartialEq)]
pub struct UsageLine {
    pub total_bytes: u64,
    pub used_bytes: u64,
    pub used_percent: f64,
}

#[derive(Debug, Serialize)]
pub struct VerdictLine {
    pub level: &'static str,
    pub kind: &'static str,
    /// Minutes until swap is full at the current swap-out rate; only for `exhausting`.
    pub minutes_until_swap_full: Option<u64>,
}

#[derive(Debug, Serialize)]
pub struct PressureLine {
    pub some_avg10_percent: f64,
    pub some_avg60_percent: f64,
    pub some_avg300_percent: f64,
    pub full_avg10_percent: f64,
    pub full_avg60_percent: f64,
    pub full_avg300_percent: f64,
}

#[derive(Debug, Serialize)]
pub struct SwapActivityLine {
    pub page_size_bytes: u64,
    pub last_interval: RatesLine,
    /// Over the newest interval of at least 10s (longer after a gap in the collections), or
    /// over the seconds observed so far when the run is younger.
    pub average_10s: RatesLine,
    /// Pages swapped back in during the last `read_back_window_seconds` (up to 60).
    pub pages_read_back: u64,
    pub read_back_window_seconds: u64,
}

#[derive(Debug, Serialize)]
pub struct RatesLine {
    pub swap_in_pages_per_sec: f64,
    pub swap_out_pages_per_sec: f64,
    pub swap_in_bytes_per_sec: f64,
    pub swap_out_bytes_per_sec: f64,
    pub major_faults_per_sec: f64,
}

#[derive(Debug, Serialize)]
pub struct ProcessGrowthRate {
    pub pid: u32,
    pub name: String,
    pub swap_growth_bytes_per_sec: f64,
}

#[derive(Debug, Serialize)]
pub struct DeviceLine {
    pub path: String,
    pub kind: String,
    pub active: bool,
    pub priority: i16,
    pub total_bytes: u64,
    pub used_bytes: u64,
    pub used_percent: f64,
    pub boot: BootLine,
    pub compressed: Option<CompressedLine>,
}

#[derive(Debug, Serialize)]
pub struct BootLine {
    /// `configured`, `lost` (active but nothing brings it back after a reboot), `untraced`
    /// (an active zram swaptop cannot trace), `not_listed` (inactive) or `unknown`.
    pub status: &'static str,
    /// `fstab`, `zram_generator` or `systemd_unit` when `status` is `configured`.
    pub origin: Option<&'static str>,
    /// The fstab line or the unit name.
    pub detail: Option<String>,
}

#[derive(Debug, Serialize)]
pub struct CompressedLine {
    pub algorithm: Option<String>,
    pub original_bytes: u64,
    pub ram_used_bytes: u64,
    pub disksize_bytes: Option<u64>,
    pub incompressible_bytes: Option<u64>,
    pub ratio: Option<f64>,
}

#[derive(Debug, Serialize)]
pub struct ZswapLine {
    pub enabled: bool,
    pub compressor: Option<String>,
    pub max_pool_percent: Option<u8>,
    pub pool_bytes: Option<u64>,
    pub stored_bytes: Option<u64>,
    pub shrinker_enabled: Option<bool>,
    pub accept_threshold_percent: Option<u8>,
    pub pool_limit_bytes: Option<u64>,
    pub pool_used_percent: Option<f64>,
    pub ratio: Option<f64>,
    pub saved_bytes: Option<u64>,
    /// `null` until two samples of the zswap counters exist.
    pub activity: Option<ZswapActivityLine>,
    /// `null` without root or without debugfs.
    pub debugfs: Option<ZswapDebugLine>,
}

#[derive(Debug, Serialize)]
pub struct ZswapActivityLine {
    pub last_interval: ZswapRatesLine,
    pub average_10s: ZswapRatesLine,
}

#[derive(Debug, Serialize)]
pub struct ZswapRatesLine {
    pub store_pages_per_sec: f64,
    pub load_pages_per_sec: f64,
    pub writeback_pages_per_sec: Option<f64>,
}

#[derive(Debug, Serialize)]
pub struct ZswapDebugLine {
    pub pool_limit_hit: Option<u64>,
    pub written_back_pages: Option<u64>,
    pub reject_compress_poor: Option<u64>,
    pub reject_alloc_fail: Option<u64>,
    pub reject_reclaim_fail: Option<u64>,
    pub stored_incompressible_pages: Option<u64>,
}

#[derive(Debug, Serialize)]
pub struct ProcessLine {
    pub pid: u32,
    pub name: String,
    /// `null` when the uid has no name on this system.
    pub user: Option<String>,
    pub swap_bytes: u64,
    pub rss_bytes: u64,
    /// Positive while the process's swap grows; `null` without two samples no more than 5s apart.
    pub swap_growth_bytes_per_sec: Option<f64>,
    pub cpu_percent: f64,
    pub oom_score: Option<u32>,
    pub exe_path: Option<String>,
}

#[derive(Debug, Serialize)]
pub struct ErrorLine {
    pub elapsed_seconds: f64,
    pub message: String,
}

pub fn meta_line(
    state: &AppState,
    options: &ReportOptions,
    kernel_release: Option<String>,
    started_at: Option<String>,
) -> ReportLine {
    ReportLine::Meta(Meta {
        schema_version: SCHEMA_VERSION,
        swaptop_version: env!("CARGO_PKG_VERSION"),
        started_at,
        kernel_release,
        is_root: state.is_root,
        interval_seconds: options.interval_seconds,
        duration_seconds: options.duration_seconds,
        samples_planned: options.sample_count(),
        top: options.top,
        tuning: state.tuning.snapshot().map(|snapshot| {
            TunableId::ALL
                .into_iter()
                .map(|id| {
                    let tunable = id.tunable();
                    let persisted = snapshot.persisted(id);
                    TuningSetting {
                        name: tunable.name,
                        current: snapshot.current(id).map(str::to_string),
                        default: tunable.default,
                        persisted_value: persisted.map(|persisted| persisted.value.clone()),
                        persisted_in: persisted.map(|persisted| persisted.origin_label()),
                        read_only: !tunable.persists_in_sysctl_d(),
                        range: tunable.range.map(|range| ValueRangeLine {
                            min: range.min,
                            max: range.max,
                        }),
                    }
                })
                .collect()
        }),
        swap_setup: state.current.is_some().then(|| swap_setup(state)),
    })
}

pub fn swap_setup(state: &AppState) -> &'static str {
    classify_swap_setup(&state.devices, state.zswap.as_ref()).id()
}

pub fn error_line(message: &str, elapsed_seconds: f64) -> ReportLine {
    ReportLine::Error(ErrorLine {
        elapsed_seconds: round(elapsed_seconds, 3),
        message: message.to_string(),
    })
}

pub fn sample_line(state: &AppState, index: u32, elapsed_seconds: f64, top: u32) -> ReportLine {
    ReportLine::Sample(Box::new(Sample {
        index,
        elapsed_seconds: round(elapsed_seconds, 3),
        memory: state.current.as_ref().map(|usage| MemoryLine {
            ram: usage_line(&usage.ram),
            ram_available_bytes: usage.available,
            swap: usage_line(&usage.swap),
        }),
        verdict: state.verdict.map(verdict_line),
        pressure: state.health.pressure.map(pressure_line),
        swap_activity: state.health.activity.as_ref().map(swap_activity_line),
        biggest_swap_out: state
            .biggest_swap_out()
            .map(|(process, rate)| ProcessGrowthRate {
                pid: process.pid,
                name: process.name.clone(),
                swap_growth_bytes_per_sec: round(rate, 2),
            }),
        devices: state
            .devices
            .iter()
            .map(|device| device_line(state, device))
            .collect(),
        zswap: state
            .zswap
            .as_ref()
            .map(|zswap| zswap_line(zswap, state.health.zswap.as_ref())),
        processes: top_processes(state, top),
    }))
}

pub fn usage_line(usage: &SwapInfo) -> UsageLine {
    UsageLine {
        total_bytes: usage.total,
        used_bytes: usage.used,
        used_percent: round(f64::from(usage.percent), 2),
    }
}

pub fn verdict_line(verdict: Verdict) -> VerdictLine {
    let minutes_until_swap_full = match verdict.kind {
        VerdictKind::Exhausting { minutes } => Some(minutes),
        _ => None,
    };
    VerdictLine {
        level: verdict.level.label(),
        kind: verdict_kind_label(verdict.kind),
        minutes_until_swap_full,
    }
}

/// The names `swaptop --help` documents for each kind.
pub fn verdict_kind_label(kind: VerdictKind) -> &'static str {
    match kind {
        VerdictKind::NoSwapInUse => "no_swap_in_use",
        VerdictKind::Measuring { .. } => "measuring",
        VerdictKind::ActivityUnavailable { .. } => "activity_unavailable",
        VerdictKind::IdleSwap { .. } => "idle_swap",
        VerdictKind::SwapActive => "swap_active",
        VerdictKind::MemoryStalling => "memory_stalling",
        VerdictKind::MemoryShort { .. } => "memory_short",
        VerdictKind::Exhausting { .. } => "exhausting",
    }
}

fn pressure_line(pressure: MemoryPressure) -> PressureLine {
    PressureLine {
        some_avg10_percent: pressure.some.avg10,
        some_avg60_percent: pressure.some.avg60,
        some_avg300_percent: pressure.some.avg300,
        full_avg10_percent: pressure.full.avg10,
        full_avg60_percent: pressure.full.avg60,
        full_avg300_percent: pressure.full.avg300,
    }
}

fn swap_activity_line(activity: &SwapActivity) -> SwapActivityLine {
    SwapActivityLine {
        page_size_bytes: activity.page_size,
        last_interval: rates_line(&activity.latest, activity.page_size),
        average_10s: rates_line(&activity.average, activity.page_size),
        pages_read_back: activity.pages_read_back,
        read_back_window_seconds: activity.observed_secs,
    }
}

fn rates_line(rates: &PageRates, page_size: u64) -> RatesLine {
    #[expect(
        clippy::cast_precision_loss,
        reason = "page sizes are a few KiB, far below f64 precision"
    )]
    let page_bytes = page_size as f64;
    RatesLine {
        swap_in_pages_per_sec: round(rates.swap_in, 2),
        swap_out_pages_per_sec: round(rates.swap_out, 2),
        swap_in_bytes_per_sec: round(rates.swap_in * page_bytes, 2),
        swap_out_bytes_per_sec: round(rates.swap_out * page_bytes, 2),
        major_faults_per_sec: round(rates.major_faults, 2),
    }
}

fn device_line(state: &AppState, device: &SwapDevice) -> DeviceLine {
    DeviceLine {
        path: device.path.to_string_lossy().into_owned(),
        kind: device.kind.to_string(),
        active: device.active,
        priority: device.priority,
        total_bytes: device.total,
        used_bytes: device.used,
        used_percent: percent_of(device.used, device.total),
        boot: boot_line(state.boot_status(device)),
        compressed: device.compressed.as_ref().map(compressed_line),
    }
}

fn boot_line(status: BootStatus<'_>) -> BootLine {
    let (status, origin, detail) = match status {
        BootStatus::Unknown => ("unknown", None, None),
        BootStatus::Lost => ("lost", None, None),
        BootStatus::Untraced => ("untraced", None, None),
        BootStatus::NotListed => ("not_listed", None, None),
        BootStatus::From(BootOrigin::Fstab { line }) => {
            ("configured", Some("fstab"), Some(line.clone()))
        }
        BootStatus::From(BootOrigin::ZramGenerator) => ("configured", Some("zram_generator"), None),
        BootStatus::From(BootOrigin::SystemdUnit { unit }) => {
            ("configured", Some("systemd_unit"), Some(unit.clone()))
        }
    };
    BootLine {
        status,
        origin,
        detail,
    }
}

fn compressed_line(compressed: &CompressedSwap) -> CompressedLine {
    CompressedLine {
        algorithm: compressed.algorithm.clone(),
        original_bytes: compressed.original,
        ram_used_bytes: compressed.ram_used,
        disksize_bytes: compressed.disksize,
        incompressible_bytes: compressed.incompressible,
        ratio: compressed.ratio().map(|ratio| round(ratio, 2)),
    }
}

fn zswap_line(zswap: &ZswapStatus, activity: Option<&ZswapActivity>) -> ZswapLine {
    ZswapLine {
        enabled: zswap.enabled,
        compressor: zswap.compressor.clone(),
        max_pool_percent: zswap.max_pool_percent,
        pool_bytes: zswap.pool,
        stored_bytes: zswap.stored,
        shrinker_enabled: zswap.shrinker_enabled,
        accept_threshold_percent: zswap.accept_threshold_percent,
        pool_limit_bytes: zswap.pool_limit,
        pool_used_percent: zswap.pool_used_percent().map(|percent| round(percent, 2)),
        ratio: zswap.ratio().map(|ratio| round(ratio, 2)),
        saved_bytes: zswap.saved(),
        activity: activity.map(|activity| ZswapActivityLine {
            last_interval: zswap_rates_line(activity.latest),
            average_10s: zswap_rates_line(activity.average),
        }),
        debugfs: zswap.debugfs.map(|debugfs| ZswapDebugLine {
            pool_limit_hit: debugfs.pool_limit_hit,
            written_back_pages: debugfs.written_back_pages,
            reject_compress_poor: debugfs.reject_compress_poor,
            reject_alloc_fail: debugfs.reject_alloc_fail,
            reject_reclaim_fail: debugfs.reject_reclaim_fail,
            stored_incompressible_pages: debugfs.stored_incompressible_pages,
        }),
    }
}

fn zswap_rates_line(rates: ZswapRates) -> ZswapRatesLine {
    ZswapRatesLine {
        store_pages_per_sec: round(rates.store, 2),
        load_pages_per_sec: round(rates.load, 2),
        writeback_pages_per_sec: rates.writeback.map(|rate| round(rate, 2)),
    }
}

/// The `top` processes with the most swap, ties by pid.
fn top_processes(state: &AppState, top: u32) -> Vec<ProcessLine> {
    let mut processes: Vec<&ProcessRow> = state.processes().iter().collect();
    processes.sort_by(|left, right| right.swap.cmp(&left.swap).then(left.pid.cmp(&right.pid)));
    processes
        .into_iter()
        .take(usize::try_from(top).unwrap_or(usize::MAX))
        .map(|process| ProcessLine {
            pid: process.pid,
            name: process.name.clone(),
            user: super::summary::known_user(&process.user),
            swap_bytes: process.swap,
            rss_bytes: process.rss,
            swap_growth_bytes_per_sec: state
                .process_swap_rate(process.pid)
                .map(|rate| round(rate, 2)),
            cpu_percent: round(f64::from(process.cpu_percent), 1),
            oom_score: process.oom_score,
            exe_path: process.exe_path.clone(),
        })
        .collect()
}

pub fn percent_of(part: u64, whole: u64) -> f64 {
    if whole == 0 {
        return 0.0;
    }
    #[expect(
        clippy::cast_precision_loss,
        reason = "a percentage with two decimals does not need the low bits"
    )]
    let ratio = part as f64 / whole as f64;
    round(ratio * 100.0, 2)
}

/// Rounds to `decimals` places, so the JSON carries `12.5` and not `12.499999046325684`.
pub fn round(value: f64, decimals: i32) -> f64 {
    let scale = 10_f64.powi(decimals);
    (value * scale).round() / scale
}
