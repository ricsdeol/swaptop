//! How the swap is arranged and what to change about it: a table of rules over the collected
//! state. Every prescription carries its evidence, cost and source, and none is applied here.

use crate::app::explain::percent;
use crate::app::verdict::{PressureLevel, is_swapping_in, psi_level};
use crate::app::{AppState, find_overflow, suggest_size};
use crate::format::format_bytes;
use crate::platform::tuning::{TunableChange, TunableId};
use crate::platform::{SwapDevice, SwapKind, ZswapStatus};

const GIB: u64 = 1024 * 1024 * 1024;

/// No swap counts as short of memory below this share of RAM available, in percent.
pub const LOW_AVAILABLE_PERCENT: u64 = 10;
/// `vm.swappiness` under this is low when swap lives in RAM.
pub const LOW_SWAPPINESS: i64 = 60;
pub const ZRAM_ONLY_SWAPPINESS: i64 = 180;
pub const IN_MEMORY_SWAPPINESS: i64 = 100;
/// `vm.swappiness` above this is high when the only swap is a disk.
pub const HIGH_SWAPPINESS: i64 = 100;
pub const DISK_ONLY_SWAPPINESS: i64 = 60;
pub const ZRAM_PAGE_CLUSTER: i64 = 0;
/// The zram size offered is RAM divided by this.
pub const ZRAM_RAM_DIVISOR: u64 = 2;
pub const ZSWAP_ON_CMDLINE: &str = "zswap.enabled=1 zswap.compressor=zstd";
pub const ZSWAP_OFF_CMDLINE: &str = "zswap.enabled=0";
/// Turns off every device of zram-generator, vendor configurations included.
pub const ZRAM_OFF_CMDLINE: &str = "systemd.zram=0";

const ZSTD_CAVEAT: &str = "If zstd is built as a module the kernel may fall back to its default compressor at boot: \
    check /sys/module/zswap/parameters/compressor after the reboot.";
const ZSWAP_SOURCE: &str = "kernel admin-guide/mm/zswap.rst";
const VM_SOURCE: &str = "kernel admin-guide/sysctl/vm.rst";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SwapSetup {
    NoSwap,
    DiskOnly,
    ZswapDisk,
    ZramOnly,
    ZramDisk,
    ZramZswap,
}

impl SwapSetup {
    pub fn id(self) -> &'static str {
        match self {
            Self::NoSwap => "no_swap",
            Self::DiskOnly => "disk_only",
            Self::ZswapDisk => "zswap_disk",
            Self::ZramOnly => "zram_only",
            Self::ZramDisk => "zram_disk",
            Self::ZramZswap => "zram_zswap",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::NoSwap => "no swap",
            Self::DiskOnly => "disk only",
            Self::ZswapDisk => "zswap + disk",
            Self::ZramOnly => "zram only",
            Self::ZramDisk => "zram + disk",
            Self::ZramZswap => "zram + zswap",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum RuleId {
    ZramFullOverDisk,
    ZramWithZswap,
    DiskWithoutZswap,
    NoSwapUnderPressure,
    LowSwappinessInMemorySwap,
    PageClusterWithZram,
    HighSwappinessDiskOnly,
}

impl RuleId {
    pub fn id(self) -> &'static str {
        match self {
            Self::ZramFullOverDisk => "zram_full_over_disk",
            Self::ZramWithZswap => "zram_with_zswap",
            Self::DiskWithoutZswap => "disk_without_zswap",
            Self::NoSwapUnderPressure => "no_swap_under_pressure",
            Self::LowSwappinessInMemorySwap => "low_swappiness_in_memory_swap",
            Self::PageClusterWithZram => "page_cluster_with_zram",
            Self::HighSwappinessDiskOnly => "high_swappiness_disk_only",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Advice {
    pub rule: RuleId,
    pub headline: String,
    pub evidence: String,
    pub prescription: String,
    pub cost: String,
    pub source: &'static str,
    pub suggestion: Option<TunableChange>,
}

pub fn classify_swap_setup(devices: &[SwapDevice], zswap: Option<&ZswapStatus>) -> SwapSetup {
    let zram = active_zram(devices).is_some();
    let disk = active_disk(devices).is_some();
    let zswap = zswap.is_some_and(|zswap| zswap.enabled);
    match (zram, disk, zswap) {
        (true, _, true) => SwapSetup::ZramZswap,
        (true, true, false) => SwapSetup::ZramDisk,
        (true, false, false) => SwapSetup::ZramOnly,
        (false, true, true) => SwapSetup::ZswapDisk,
        (false, true, false) => SwapSetup::DiskOnly,
        (false, false, _) => SwapSetup::NoSwap,
    }
}

fn active_zram(devices: &[SwapDevice]) -> Option<&SwapDevice> {
    devices
        .iter()
        .find(|device| device.active && device.kind == SwapKind::Zram)
}

fn active_disk(devices: &[SwapDevice]) -> Option<&SwapDevice> {
    devices
        .iter()
        .find(|device| device.active && device.kind != SwapKind::Zram)
}

/// Every rule that applies now, in the order of `RuleId`. Empty before the first snapshot.
pub fn advise(state: &AppState) -> Vec<Advice> {
    if state.current.is_none() {
        return Vec::new();
    }
    let setup = classify_swap_setup(&state.devices, state.zswap.as_ref());
    [
        zram_full_over_disk(state, setup),
        zram_with_zswap(state, setup),
        disk_without_zswap(state, setup),
        no_swap_under_pressure(state, setup),
        low_swappiness_in_memory_swap(state, setup),
        page_cluster_with_zram(state),
        high_swappiness_disk_only(state, setup),
    ]
    .into_iter()
    .flatten()
    .collect()
}

/// The advice that would change `id`, when a rule has a value for it.
pub fn suggestion_for(state: &AppState, id: TunableId) -> Option<Advice> {
    advise(state)
        .into_iter()
        .find(|advice| advice.suggestion.is_some_and(|change| change.id == id))
}

/// `cost`, plus what hibernation asks of the disk swap.
fn with_hibernation_note(state: &AppState, cost: String) -> String {
    let hibernation = state
        .tuning
        .snapshot()
        .is_some_and(|snapshot| snapshot.hibernation);
    match &state.current {
        Some(current) if hibernation && active_disk(&state.devices).is_some() => format!(
            "{cost} resume= is set (hibernation): keep the disk swap, it has to fit the RAM ({}).",
            format_bytes(current.ram.total)
        ),
        _ => cost,
    }
}

/// `zswap.enabled` is set too: zswap may be on only at runtime.
fn replace_zram_with_zswap() -> String {
    format!(
        "kernel command line: {ZSWAP_ON_CMDLINE} {ZRAM_OFF_CMDLINE}, then reboot; \
         {ZRAM_OFF_CMDLINE} turns off every zram-generator device, a zram set up another way \
         has to be removed there"
    )
}

fn zram_full_over_disk(state: &AppState, setup: SwapSetup) -> Option<Advice> {
    if setup != SwapSetup::ZramDisk || !is_swapping_in(state.health.activity.as_ref()) {
        return None;
    }
    let overflow = find_overflow(&state.devices)?;
    let zram = overflow
        .full
        .iter()
        .find(|device| device.kind == SwapKind::Zram)?;
    let disk = overflow
        .next
        .iter()
        .find(|device| device.kind != SwapKind::Zram && device.used > 0)?;
    let swap_in = state.health.activity.as_ref()?.average.swap_in;

    let disksize = zram
        .compressed
        .as_ref()
        .and_then(|compressed| compressed.disksize)
        .unwrap_or(zram.total);
    let grow = disksize < state.current.as_ref()?.ram.total / ZRAM_RAM_DIVISOR;
    let grow_line = format!("in zram-generator.conf: zram-size = ram / {ZRAM_RAM_DIVISOR}");
    let zswap_line = replace_zram_with_zswap();
    let zswap_cost =
        format!("CPU time, and pages pushed out of the pool still reach the disk. {ZSTD_CAVEAT}");
    let (headline, prescription, cost) = match (state.zswap.is_some(), grow) {
        (true, true) => (
            "Replace the full zram with zswap (zstd)".to_string(),
            format!("{zswap_line}; or {grow_line}"),
            zswap_cost,
        ),
        (true, false) => (
            "Replace the full zram with zswap (zstd)".to_string(),
            zswap_line,
            zswap_cost,
        ),
        (false, true) => (
            format!("Grow zram to ram / {ZRAM_RAM_DIVISOR}"),
            grow_line,
            "A bigger zram takes more RAM once it fills.".to_string(),
        ),
        (false, false) => return None,
    };

    Some(Advice {
        rule: RuleId::ZramFullOverDisk,
        headline,
        evidence: format!(
            "{} {}% full, {} holds {}, swap-in {swap_in:.0} pages/s",
            zram.path.display(),
            percent(zram.used, zram.total),
            disk.path.display(),
            format_bytes(disk.used)
        ),
        prescription,
        cost: with_hibernation_note(state, cost),
        source: "kernel admin-guide/mm/zswap.rst, zram-generator.conf(5)",
        suggestion: None,
    })
}

fn zram_with_zswap(state: &AppState, setup: SwapSetup) -> Option<Advice> {
    if setup != SwapSetup::ZramZswap {
        return None;
    }
    let zram = active_zram(&state.devices)?;
    let (headline, prescription, cost) = if active_disk(&state.devices).is_some() {
        (
            "Remove zram, keep zswap".to_string(),
            replace_zram_with_zswap(),
            format!("Pages pushed out of the zswap pool go to the disk. {ZSTD_CAVEAT}"),
        )
    } else {
        (
            format!("Turn zswap off ({ZSWAP_OFF_CMDLINE})"),
            format!("kernel command line: {ZSWAP_OFF_CMDLINE}"),
            "Without the pool in front, pages go straight to zram, which compresses them once."
                .to_string(),
        )
    };
    Some(Advice {
        rule: RuleId::ZramWithZswap,
        headline,
        evidence: format!("zswap enabled with {} active", zram.path.display()),
        prescription,
        cost: with_hibernation_note(state, cost),
        source: ZSWAP_SOURCE,
        suggestion: None,
    })
}

fn disk_without_zswap(state: &AppState, setup: SwapSetup) -> Option<Advice> {
    if setup != SwapSetup::DiskOnly || state.zswap.is_none() {
        return None;
    }
    let disk = active_disk(&state.devices)?;
    Some(Advice {
        rule: RuleId::DiskWithoutZswap,
        headline: "Turn zswap on (zstd)".to_string(),
        evidence: format!(
            "zswap off, {} holds {} of {}",
            disk.path.display(),
            format_bytes(disk.used),
            format_bytes(disk.total)
        ),
        prescription: format!("kernel command line: {ZSWAP_ON_CMDLINE}"),
        cost: with_hibernation_note(
            state,
            format!("CPU time to compress and decompress. {ZSTD_CAVEAT}"),
        ),
        source: ZSWAP_SOURCE,
        suggestion: None,
    })
}

fn no_swap_under_pressure(state: &AppState, setup: SwapSetup) -> Option<Advice> {
    if setup != SwapSetup::NoSwap {
        return None;
    }
    let current = state.current.as_ref()?;
    let ram = current.ram.total;
    let evidence = match (state.health.pressure, current.available) {
        (Some(pressure), _)
            if psi_level(pressure.some.avg10, pressure.full.avg10) == PressureLevel::High =>
        {
            format!(
                "memory PSI some {:.1}%, full {:.1}% (avg10)",
                pressure.some.avg10, pressure.full.avg10
            )
        }
        (_, Some(available))
            if u128::from(available) * 100
                < u128::from(ram) * u128::from(LOW_AVAILABLE_PERCENT) =>
        {
            format!(
                "{} of {} RAM available",
                format_bytes(available),
                format_bytes(ram)
            )
        }
        _ => return None,
    };

    // Without a known free space the suggestion is at least 1 GiB, never zero.
    let hibernation = state
        .tuning
        .snapshot()
        .is_some_and(|snapshot| snapshot.hibernation);
    let suggested = suggest_size(ram, false, None).bytes;
    let needed = if hibernation {
        suggested.max(ram.next_multiple_of(GIB))
    } else {
        suggested
    };
    let size = format_bytes(needed);
    let mut prescription = format!("Devices tab, key n (root): create a swap file of {size}");
    if needed > suggested {
        prescription.push_str(" (type this size, the wizard suggests less)");
    }
    let mut cost = "Disk space, and a disk is much slower than RAM.".to_string();
    if state.zswap.as_ref().is_some_and(|zswap| !zswap.enabled) {
        prescription = format!("{prescription}; kernel command line: {ZSWAP_ON_CMDLINE}");
        cost = format!("{cost} {ZSTD_CAVEAT}");
    }
    if hibernation {
        cost = format!(
            "{cost} resume= is set (hibernation): the swap has to fit the RAM ({}).",
            format_bytes(ram)
        );
    }
    Some(Advice {
        rule: RuleId::NoSwapUnderPressure,
        headline: format!("Create a swap file of {size}"),
        evidence,
        prescription,
        cost,
        source: "swaptop wizard size suggestion, kernel admin-guide/mm/zswap.rst",
        suggestion: None,
    })
}

fn sysctl_value(state: &AppState, id: TunableId) -> Option<i64> {
    state.tuning.snapshot()?.current(id)?.parse().ok()
}

fn sysctl_advice(
    rule: RuleId,
    verb: &str,
    id: TunableId,
    value: i64,
    evidence: String,
    cost: &str,
    source: &'static str,
) -> Advice {
    let name = id.tunable().name;
    Advice {
        rule,
        headline: format!("{verb} {name} to {value}"),
        evidence,
        prescription: format!("{name} = {value} (Tuning tab: Enter applies, s saves)"),
        cost: cost.to_string(),
        source,
        suggestion: Some(TunableChange { id, value }),
    }
}

fn low_swappiness_in_memory_swap(state: &AppState, setup: SwapSetup) -> Option<Advice> {
    let in_memory = active_zram(&state.devices).is_some()
        || state.zswap.as_ref().is_some_and(|zswap| zswap.enabled);
    let current = sysctl_value(state, TunableId::Swappiness)?;
    // Raising it while a full zram overflows would push more pages to the disk.
    let overflowing = setup == SwapSetup::ZramDisk
        && find_overflow(&state.devices)
            .is_some_and(|overflow| overflow.full.iter().any(|full| full.kind == SwapKind::Zram));
    if setup == SwapSetup::NoSwap || !in_memory || overflowing || current >= LOW_SWAPPINESS {
        return None;
    }
    let value = if setup == SwapSetup::ZramOnly {
        ZRAM_ONLY_SWAPPINESS
    } else {
        IN_MEMORY_SWAPPINESS
    };
    Some(sysctl_advice(
        RuleId::LowSwappinessInMemorySwap,
        "Raise",
        TunableId::Swappiness,
        value,
        format!("vm.swappiness is {current} with {}", setup.label()),
        "More anonymous memory is swapped so that more page cache stays.",
        "kernel admin-guide/sysctl/vm.rst; 180 is the Pop!_OS zram default (pop-default-settings)",
    ))
}

fn page_cluster_with_zram(state: &AppState) -> Option<Advice> {
    active_zram(&state.devices)?;
    let current = sysctl_value(state, TunableId::PageCluster)?;
    if current <= ZRAM_PAGE_CLUSTER {
        return None;
    }
    Some(sysctl_advice(
        RuleId::PageClusterWithZram,
        "Set",
        TunableId::PageCluster,
        ZRAM_PAGE_CLUSTER,
        format!("vm.page-cluster is {current} with zram active"),
        "Swap on disk benefits from readahead, which this turns off too.",
        "kernel admin-guide/sysctl/vm.rst, Pop!_OS zram default (pop-default-settings)",
    ))
}

fn high_swappiness_disk_only(state: &AppState, setup: SwapSetup) -> Option<Advice> {
    let current = sysctl_value(state, TunableId::Swappiness)?;
    if setup != SwapSetup::DiskOnly || current <= HIGH_SWAPPINESS {
        return None;
    }
    Some(sysctl_advice(
        RuleId::HighSwappinessDiskOnly,
        "Lower",
        TunableId::Swappiness,
        DISK_ONLY_SWAPPINESS,
        format!("vm.swappiness is {current} with swap on disk only"),
        "Less swapping means less page cache under memory pressure.",
        VM_SOURCE,
    ))
}

#[cfg(test)]
mod tests;
