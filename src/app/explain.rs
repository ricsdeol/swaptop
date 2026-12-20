//! What the `i` popover says: a plain-language meaning of the selected element, whether its
//! current value is worrying, and where the number comes from. Pure: it reads the state and
//! reuses the thresholds of the verdict, it never keeps a copy of them.

use crate::app::overflow::{FULL_PERCENT, find_overflow, is_full};
use crate::app::verdict::{
    EXHAUSTION_MINUTES, PSI_FULL_HIGH_PERCENT, PSI_SOME_HIGH_PERCENT, PSI_SOME_WATCH_PERCENT,
    PressureLevel, SWAP_IN_WATCH_PAGES_PER_SEC, VerdictKind, is_swapping_in, psi_level,
};
use crate::app::{AppState, ExplainTarget, OverviewPanel};
use crate::platform::{ProcessRow, SwapDevice, SwapKind};

fn format_bytes(bytes: u64) -> String {
    #[expect(
        clippy::cast_precision_loss,
        reason = "the formatted size has three significant digits, far fewer than f64 holds"
    )]
    human_bytes::human_bytes(bytes as f64)
}

/// A swap rate below this, in either direction, counts as steady.
pub const NOTICEABLE_RATE_BYTES_PER_SEC: f64 = 1.0;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Assessment {
    pub level: PressureLevel,
    pub text: String,
}

impl Assessment {
    fn new(level: PressureLevel, text: impl Into<String>) -> Self {
        Self {
            level,
            text: text.into(),
        }
    }

    fn ok(text: impl Into<String>) -> Self {
        Self::new(PressureLevel::Ok, text)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Explanation {
    pub title: String,
    pub meaning: Vec<String>,
    pub assessment: Assessment,
    pub source: String,
}

const WAITING: &str = "Waiting for the first reading.";

pub fn explain(state: &AppState, target: &ExplainTarget) -> Explanation {
    match target {
        ExplainTarget::Process { pid } => explain_process(state, *pid),
        ExplainTarget::Device { path } => state
            .devices
            .iter()
            .find(|device| &device.path == path)
            .map_or_else(
                || {
                    gone(
                        path.display().to_string(),
                        "device",
                        "the list of swap devices",
                    )
                },
                |device| explain_device(state, device),
            ),
        ExplainTarget::Panel(panel) => explain_panel(state, *panel),
    }
}

fn gone(title: String, noun: &str, listing: &str) -> Explanation {
    Explanation {
        title,
        meaning: vec![format!("This {noun} is no longer in {listing}.")],
        assessment: Assessment::ok("Nothing to worry about."),
        source: "-".to_string(),
    }
}

fn explain_process(state: &AppState, pid: u32) -> Explanation {
    let Some(process) = state.processes().iter().find(|process| process.pid == pid) else {
        return gone(format!("PID {pid}"), "process", "the process table");
    };
    let rate = state.process_swap_rate(pid);
    let verdict_level = state
        .verdict
        .map_or(PressureLevel::Ok, |verdict| verdict.level);

    let mut meaning = vec![swap_and_rss(process), swap_trend(rate)];
    meaning.extend(oom_note(state, process));
    Explanation {
        title: format!("{} (PID {pid})", process.name),
        meaning,
        assessment: process_assessment(process, rate, verdict_level),
        source: "/proc/<pid>/status (VmSwap, VmRSS) and /proc/<pid>/oom_score. The rate compares \
                 the last two samples of VmSwap."
            .to_string(),
    }
}

fn swap_and_rss(process: &ProcessRow) -> String {
    if process.swap == 0 {
        format!(
            "Nothing of this process is in swap. {} of it is in RAM.",
            format_bytes(process.rss)
        )
    } else {
        format!(
            "{} of this process sits in swap and {} is in RAM.",
            format_bytes(process.swap),
            format_bytes(process.rss)
        )
    }
}

fn swap_trend(rate: Option<f64>) -> String {
    match rate {
        None => "Its swap rate needs two samples, so it shows a dash for now.".to_string(),
        Some(rate) if rate >= NOTICEABLE_RATE_BYTES_PER_SEC => {
            format!(
                "Its swap is growing by {}/s.",
                human_bytes::human_bytes(rate)
            )
        }
        Some(rate) if rate <= -NOTICEABLE_RATE_BYTES_PER_SEC => {
            format!(
                "Its swap is shrinking by {}/s: pages are coming back to RAM.",
                human_bytes::human_bytes(rate.abs())
            )
        }
        Some(_) => "Its swap is steady.".to_string(),
    }
}

/// Said only when the process has the highest score among those listed: a fixed score
/// threshold would be a guess, being the first the kernel would pick is a fact.
fn oom_note(state: &AppState, process: &ProcessRow) -> Option<String> {
    let score = process.oom_score?;
    let mut text = format!(
        "OOM score {score} of 1000: the higher it is, the sooner the kernel's out-of-memory killer picks it."
    );
    let highest = score > 0
        && state
            .processes()
            .iter()
            .filter(|other| other.pid != process.pid)
            .all(|other| {
                other
                    .oom_score
                    .is_none_or(|other_score| other_score < score)
            });
    if highest && state.processes().len() > 1 {
        text.push_str(" It has the highest score of the listed processes.");
    }
    Some(text)
}

fn process_assessment(
    process: &ProcessRow,
    rate: Option<f64>,
    verdict_level: PressureLevel,
) -> Assessment {
    let growing = rate.is_some_and(|rate| rate >= NOTICEABLE_RATE_BYTES_PER_SEC);
    if growing && verdict_level != PressureLevel::Ok {
        Assessment::new(
            verdict_level,
            "Its swap is growing while memory is under pressure: this is one of the processes \
             being pushed out.",
        )
    } else if growing {
        Assessment::ok(
            "Its swap is growing, but memory is calm: the kernel is parking pages it does not \
             need.",
        )
    } else if process.swap > 0 {
        Assessment::ok(
            "Not a problem: pages that sit idle in swap cost nothing until they are used.",
        )
    } else {
        Assessment::ok("Nothing to worry about.")
    }
}

fn explain_device(state: &AppState, device: &SwapDevice) -> Explanation {
    let title = device.path.display().to_string();
    let compressed = device.kind == SwapKind::Zram;
    let overflow = find_overflow(&state.devices);

    let mut meaning = Vec::new();
    meaning.push(match (&device.compressed, device.kind) {
        (Some(compressed), _) => {
            let ratio = compressed
                .ratio()
                .map_or(String::new(), |ratio| format!(" ({ratio:.1}x)"));
            format!(
                "Compressed swap in RAM. {} of pages use {} of RAM here{ratio}.",
                format_bytes(compressed.original),
                format_bytes(compressed.ram_used),
            )
        }
        (None, SwapKind::Zram) => {
            "Compressed swap in RAM. Its figures could not be read.".to_string()
        }
        (None, kind) => format!(
            "A swap {} on disk: {} of {} used, priority {}.",
            kind.to_string().to_lowercase(),
            format_bytes(device.used),
            format_bytes(device.total),
            device.priority
        ),
    });
    if !device.active {
        meaning.push("It is not active: the kernel is not swapping to it.".to_string());
    }

    let assessment = if !device.active {
        Assessment::ok("Nothing to worry about: it is off.")
    } else if let Some(overflow) = overflow
        .as_ref()
        .filter(|overflow| overflow.is_full(device))
    {
        let destinations = path_list(&overflow.next);
        let tail = if compressed {
            " A bigger zram or less memory use would keep swap off the disk."
        } else {
            ""
        };
        let slower = if overflow.next.iter().any(|next| next.kind != SwapKind::Zram) {
            ", which is slower"
        } else {
            ""
        };
        Assessment::new(
            PressureLevel::Watch,
            format!("It is full, so the kernel now swaps to {destinations}{slower}.{tail}"),
        )
    } else if let Some(overflow) = overflow
        .as_ref()
        .filter(|overflow| overflow.takes_overflow(device) && !compressed)
    {
        Assessment::new(
            PressureLevel::Watch,
            format!(
                "It takes the overflow of {}, so some pages now sit on disk, which is slower.",
                path_list(&overflow.full)
            ),
        )
    } else if is_full(device) {
        Assessment::new(
            PressureLevel::High,
            format!(
                "It is over {FULL_PERCENT}% full and there is no other swap to spill into: new pages \
                 cannot be swapped out."
            ),
        )
    } else if let Some(saved) = device
        .compressed
        .as_ref()
        .map(|compressed| compressed.saved())
    {
        Assessment::ok(format!(
            "Plenty of room, and compression saves {} of RAM.",
            format_bytes(saved)
        ))
    } else {
        Assessment::ok("Plenty of room.")
    };

    Explanation {
        title,
        meaning,
        assessment,
        source: device_source(device),
    }
}

fn device_source(device: &SwapDevice) -> String {
    if !device.active {
        return "A probe of the swap header of the file or partition.".to_string();
    }
    match (device.kind, device.path.file_name()) {
        (SwapKind::Zram, Some(name)) => format!(
            "/sys/block/{}/mm_stat (RAM used, ratio) and /proc/swaps (size, usage, priority).",
            name.to_string_lossy()
        ),
        _ => "/proc/swaps (size, usage, priority).".to_string(),
    }
}

fn path_list(devices: &[&SwapDevice]) -> String {
    devices
        .iter()
        .map(|device| device.path.display().to_string())
        .collect::<Vec<_>>()
        .join(", ")
}

fn explain_panel(state: &AppState, panel: OverviewPanel) -> Explanation {
    match panel {
        OverviewPanel::Ram => explain_ram(state),
        OverviewPanel::Swap => explain_swap(state),
        OverviewPanel::Verdict => explain_verdict(state),
        OverviewPanel::Pressure => explain_pressure(state),
        OverviewPanel::Activity => explain_activity(state),
    }
}

fn waiting(title: &str, source: &str) -> Explanation {
    Explanation {
        title: title.to_string(),
        meaning: vec![],
        assessment: Assessment::ok(WAITING),
        source: source.to_string(),
    }
}

fn explain_ram(state: &AppState) -> Explanation {
    const SOURCE: &str = "MemTotal and MemAvailable from /proc/meminfo (through sysinfo).";
    let Some(usage) = &state.current else {
        return waiting("RAM", SOURCE);
    };
    let mut first = format!(
        "{} of {} in use ({:.0}%).",
        format_bytes(usage.ram.used),
        format_bytes(usage.ram.total),
        usage.ram.percent
    );
    if let Some(available) = usage.available {
        first.push_str(&format!(
            " {} are still available to apps without swapping.",
            format_bytes(available)
        ));
    }
    let meaning = vec![
        first,
        "High use alone is normal: Linux keeps spare RAM full of cache and drops it when apps need it.".to_string(),
    ];
    let assessment = match state.verdict.map(|verdict| verdict.level) {
        None | Some(PressureLevel::Ok) => Assessment::ok(
            "Nothing to worry about: memory is not under pressure, whatever the percentage says.",
        ),
        Some(level) => Assessment::new(
            level,
            "Memory is not calm (see Verdict), so this RAM is being missed.",
        ),
    };
    Explanation {
        title: "RAM".to_string(),
        meaning,
        assessment,
        source: SOURCE.to_string(),
    }
}

fn explain_swap(state: &AppState) -> Explanation {
    const SOURCE: &str = "Swap total and used from /proc/meminfo (through sysinfo). The devices behind it come from /proc/swaps.";
    let Some(usage) = &state.current else {
        return waiting("Swap used", SOURCE);
    };
    let first = if usage.swap.total == 0 {
        "No swap is configured.".to_string()
    } else {
        format!(
            "{} of {} in swap ({:.0}%). These are pages the kernel moved out of RAM.",
            format_bytes(usage.swap.used),
            format_bytes(usage.swap.total),
            usage.swap.percent
        )
    };
    let assessment = match state.verdict.map(|verdict| verdict.level) {
        None | Some(PressureLevel::Ok) => Assessment::ok(
            "Not a problem: swap in use costs nothing until pages come back, and the verdict says memory is calm.",
        ),
        Some(PressureLevel::Watch) => Assessment::new(
            PressureLevel::Watch,
            "Worth watching: pages are moving through swap, so idle apps may lag when you switch to them.",
        ),
        Some(PressureLevel::High) => Assessment::new(
            PressureLevel::High,
            "A problem: memory is short or swap is about to fill (see Verdict).",
        ),
    };
    Explanation {
        title: "Swap used".to_string(),
        meaning: vec![first],
        assessment,
        source: SOURCE.to_string(),
    }
}

fn explain_verdict(state: &AppState) -> Explanation {
    const SOURCE: &str =
        "/proc/pressure/memory (PSI), /proc/vmstat (swap-in and swap-out) and the swap totals.";
    let Some(verdict) = state.verdict else {
        return waiting("Verdict", SOURCE);
    };
    let meaning = vec![
        "A one-line summary of how memory is doing, from three signals: memory pressure, pages read back from swap and how fast swap fills.".to_string(),
        format!(
            "It turns to watch at swap-in of {SWAP_IN_WATCH_PAGES_PER_SEC} pg/s or PSI some of {PSI_SOME_WATCH_PERCENT}%, and to high at PSI some of {PSI_SOME_HIGH_PERCENT}%, PSI full of {PSI_FULL_HIGH_PERCENT}%, or swap filling within {EXHAUSTION_MINUTES} min."
        ),
    ];
    let (level, text) = match verdict.kind {
        VerdictKind::NoSwapInUse => (verdict.level, "No swap in use, so nothing has to come back. Memory is enough for now.".to_string()),
        VerdictKind::Measuring { .. } => (verdict.level, "Still measuring: swap activity needs a few seconds of samples.".to_string()),
        VerdictKind::ActivityUnavailable { .. } => (verdict.level, "This system does not report the swap counters, so only pressure and swap use can be judged.".to_string()),
        VerdictKind::IdleSwap { .. } => (verdict.level, "Swap holds pages and they stay there. This is the common, healthy case.".to_string()),
        VerdictKind::SwapActive => (verdict.level, "Pages are coming back from swap, so idle apps may lag when you switch to them.".to_string()),
        VerdictKind::MemoryStalling => (verdict.level, "Memory is tight: tasks wait for it, and no swap is in use to relieve it.".to_string()),
        VerdictKind::MemoryShort { .. } => (verdict.level, "Tasks wait on memory a lot. Close something heavy, or add RAM or swap.".to_string()),
        VerdictKind::Exhausting { minutes } => (verdict.level, format!("At this rate swap fills in about {minutes} min. Sort the Processes tab by Swap \u{394} to find what fills it.")),
    };
    Explanation {
        title: "Verdict".to_string(),
        meaning,
        assessment: Assessment::new(level, text),
        source: SOURCE.to_string(),
    }
}

fn explain_pressure(state: &AppState) -> Explanation {
    const SOURCE: &str =
        "/proc/pressure/memory: avg10, avg60 and avg300 of the some and full lines.";
    let Some(pressure) = &state.health.pressure else {
        return Explanation {
            title: "Pressure (PSI)".to_string(),
            meaning: vec!["PSI measures how long tasks wait for memory.".to_string()],
            assessment: Assessment::ok(
                "Not available here: PSI needs kernel 4.20+ with CONFIG_PSI. The verdict falls back on the swap counters.",
            ),
            source: SOURCE.to_string(),
        };
    };
    let (some, full) = (pressure.some.avg10, pressure.full.avg10);
    let meaning = vec![
        format!(
            "In the last 10 seconds, at least one task waited for memory {some:.1}% of the time (some), and every task did at once {full:.1}% of the time (full)."
        ),
        format!(
            "Over 60 seconds: some {:.1}%, full {:.1}%. Over 5 minutes: some {:.1}%, full {:.1}%.",
            pressure.some.avg60, pressure.full.avg60, pressure.some.avg300, pressure.full.avg300
        ),
    ];
    let assessment = match psi_level(some, full) {
        PressureLevel::Ok => Assessment::ok(format!(
            "Nothing to worry about: some is under {PSI_SOME_WATCH_PERCENT}% and full is under {PSI_FULL_HIGH_PERCENT}%."
        )),
        PressureLevel::Watch => Assessment::new(
            PressureLevel::Watch,
            format!(
                "Some pressure: apps may stall briefly. It starts at some {PSI_SOME_WATCH_PERCENT}%."
            ),
        ),
        PressureLevel::High => Assessment::new(
            PressureLevel::High,
            format!(
                "Memory is short: tasks are stalling. It starts at some {PSI_SOME_HIGH_PERCENT}% or full {PSI_FULL_HIGH_PERCENT}%."
            ),
        ),
    };
    Explanation {
        title: "Pressure (PSI)".to_string(),
        meaning,
        assessment,
        source: SOURCE.to_string(),
    }
}

fn explain_activity(state: &AppState) -> Explanation {
    const SOURCE: &str = "/proc/vmstat: pswpin, pswpout and pgmajfault, as rates between samples.";
    let Some(activity) = state.health.activity.as_ref() else {
        return Explanation {
            title: "Swap activity".to_string(),
            meaning: vec!["How many pages move to and from swap each second.".to_string()],
            assessment: Assessment::ok(
                "No rate yet: it needs two samples, or this system does not report the swap counters.",
            ),
            source: SOURCE.to_string(),
        };
    };
    let latest = activity.latest;
    let meaning = vec![
        format!(
            "Last second: {:.0} pages read back from swap (in), {:.0} written to it (out), {:.0} major faults. A page is usually 4 KiB.",
            latest.swap_in, latest.swap_out, latest.major_faults
        ),
        format!(
            "Over the last 10 seconds, in averages {:.0} pg/s and out {:.0} pg/s.",
            activity.average.swap_in, activity.average.swap_out
        ),
    ];
    let exhausting = state.verdict.and_then(|verdict| match verdict.kind {
        VerdictKind::Exhausting { minutes } => Some(minutes),
        _ => None,
    });
    let assessment = if let Some(minutes) = exhausting {
        Assessment::new(
            PressureLevel::High,
            format!("At the current swap-out rate swap fills in about {minutes} min."),
        )
    } else if is_swapping_in(Some(activity)) {
        Assessment::new(
            PressureLevel::Watch,
            format!(
                "Pages are being read back at {:.0} pg/s on average. From {SWAP_IN_WATCH_PAGES_PER_SEC} pg/s up, apps are waiting on swap.",
                activity.average.swap_in
            ),
        )
    } else {
        Assessment::ok("Quiet: little or nothing is coming back from swap.")
    };
    Explanation {
        title: "Swap activity".to_string(),
        meaning,
        assessment,
        source: SOURCE.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::actions::Action;
    use crate::app::memory_health::{PageRates, SwapActivity};
    use crate::app::test_helpers::*;
    use crate::app::{MemoryHealth, MemoryUsage, Verdict};
    use crate::platform::{CompressedSwap, MemoryPressure, PressureAverages, SwapInfo};
    use rstest::rstest;

    const GIB: u64 = 1024 * 1024 * 1024;

    fn pressure(some_avg10: f64, full_avg10: f64) -> MemoryPressure {
        let averages = |avg10| PressureAverages {
            avg10,
            avg60: 1.0,
            avg300: 2.0,
        };
        MemoryPressure {
            some: averages(some_avg10),
            full: averages(full_avg10),
        }
    }

    fn activity(swap_in: f64, swap_out: f64) -> SwapActivity {
        let rates = PageRates {
            swap_in,
            swap_out,
            major_faults: 3.0,
        };
        SwapActivity {
            latest: rates,
            average: rates,
            pages_read_back: 0,
            observed_secs: 60,
            page_size: 4096,
        }
    }

    fn state_with(
        pressure: Option<MemoryPressure>,
        activity: Option<SwapActivity>,
        verdict: Option<Verdict>,
    ) -> AppState {
        let mut state = AppState::new(make_caps(), false);
        state.health = MemoryHealth::reporting(pressure, activity);
        state.verdict = verdict;
        state.current = Some(MemoryUsage {
            ram: SwapInfo::new(16 * GIB, 12 * GIB),
            swap: SwapInfo::new(4 * GIB, GIB),
            available: Some(4 * GIB),
        });
        state
    }

    fn verdict(level: PressureLevel, kind: VerdictKind) -> Option<Verdict> {
        Some(Verdict { level, kind })
    }

    fn panel(state: &AppState, panel: OverviewPanel) -> Explanation {
        explain(state, &ExplainTarget::Panel(panel))
    }

    #[rstest]
    #[case::calm(4.9, 0.0, PressureLevel::Ok)]
    #[case::some_watch(5.0, 0.0, PressureLevel::Watch)]
    #[case::some_just_below_high(19.9, 4.9, PressureLevel::Watch)]
    #[case::some_high(20.0, 0.0, PressureLevel::High)]
    #[case::full_high(0.0, 5.0, PressureLevel::High)]
    fn pressure_panel_judges_with_the_verdict_thresholds(
        #[case] some: f64,
        #[case] full: f64,
        #[case] expected: PressureLevel,
    ) {
        let state = state_with(Some(pressure(some, full)), None, None);

        let explanation = panel(&state, OverviewPanel::Pressure);

        assert_eq!(explanation.assessment.level, expected);
        assert!(explanation.source.starts_with("/proc/pressure/memory"));
    }

    #[test]
    fn pressure_panel_says_so_when_psi_is_missing() {
        let state = state_with(None, None, None);

        let explanation = panel(&state, OverviewPanel::Pressure);

        assert_eq!(explanation.assessment.level, PressureLevel::Ok);
        assert!(explanation.assessment.text.contains("CONFIG_PSI"));
    }

    #[rstest]
    #[case::below_the_watch_rate(9.9, PressureLevel::Ok)]
    #[case::at_the_watch_rate(10.0, PressureLevel::Watch)]
    fn activity_panel_watches_swap_in_from_the_verdict_rate(
        #[case] swap_in: f64,
        #[case] expected: PressureLevel,
    ) {
        let state = state_with(None, Some(activity(swap_in, 0.0)), None);

        let explanation = panel(&state, OverviewPanel::Activity);

        assert_eq!(explanation.assessment.level, expected);
        assert!(explanation.source.contains("pswpin"));
    }

    #[test]
    fn activity_panel_is_high_when_swap_is_about_to_fill() {
        let state = state_with(
            None,
            Some(activity(0.0, 500.0)),
            verdict(PressureLevel::High, VerdictKind::Exhausting { minutes: 4 }),
        );

        let explanation = panel(&state, OverviewPanel::Activity);

        assert_eq!(explanation.assessment.level, PressureLevel::High);
        assert!(explanation.assessment.text.contains("about 4 min"));
    }

    #[test]
    fn activity_panel_waits_for_a_rate() {
        let state = state_with(None, None, None);

        let explanation = panel(&state, OverviewPanel::Activity);

        assert_eq!(explanation.assessment.level, PressureLevel::Ok);
        assert!(explanation.assessment.text.starts_with("No rate yet"));
    }

    #[rstest]
    #[case::ok(PressureLevel::Ok)]
    #[case::watch(PressureLevel::Watch)]
    #[case::high(PressureLevel::High)]
    fn the_gauges_follow_the_level_of_the_verdict(#[case] level: PressureLevel) {
        let state = state_with(None, None, verdict(level, VerdictKind::SwapActive));

        for gauge in [OverviewPanel::Ram, OverviewPanel::Swap] {
            assert_eq!(panel(&state, gauge).assessment.level, level, "{gauge:?}");
        }
    }

    #[test]
    fn the_ram_panel_gives_the_numbers_and_the_source() {
        let state = state_with(
            None,
            None,
            verdict(PressureLevel::Ok, VerdictKind::NoSwapInUse),
        );

        let explanation = panel(&state, OverviewPanel::Ram);

        assert_eq!(
            explanation.meaning[0],
            "12 GiB of 16 GiB in use (75%). 4 GiB are still available to apps without swapping."
        );
        assert!(explanation.source.contains("MemAvailable"));
    }

    #[test]
    fn the_swap_panel_says_when_there_is_no_swap() {
        let mut state = state_with(None, None, None);
        state.current = Some(MemoryUsage {
            ram: SwapInfo::new(GIB, 0),
            swap: SwapInfo::new(0, 0),
            available: None,
        });

        let explanation = panel(&state, OverviewPanel::Swap);

        assert_eq!(explanation.meaning, ["No swap is configured."]);
    }

    #[rstest]
    #[case::no_swap(VerdictKind::NoSwapInUse, PressureLevel::Ok)]
    #[case::idle(
        VerdictKind::IdleSwap { swap_used: GIB, pages_read_back: 0, observed_secs: 60 },
        PressureLevel::Ok
    )]
    #[case::active(VerdictKind::SwapActive, PressureLevel::Watch)]
    #[case::stalling(VerdictKind::MemoryStalling, PressureLevel::Watch)]
    #[case::short(VerdictKind::MemoryShort { swap_in_use: true }, PressureLevel::High)]
    #[case::exhausting(VerdictKind::Exhausting { minutes: 3 }, PressureLevel::High)]
    fn the_verdict_panel_keeps_the_level_and_explains_each_kind(
        #[case] kind: VerdictKind,
        #[case] level: PressureLevel,
    ) {
        let state = state_with(None, None, verdict(level, kind));

        let explanation = panel(&state, OverviewPanel::Verdict);

        assert_eq!(explanation.assessment.level, level);
        assert!(!explanation.assessment.text.is_empty());
        assert!(
            explanation.meaning[1].contains("10 pg/s")
                && explanation.meaning[1].contains("5%")
                && explanation.meaning[1].contains("20%")
                && explanation.meaning[1].contains("10 min"),
            "the thresholds come from verdict.rs: {:?}",
            explanation.meaning
        );
    }

    #[rstest]
    #[case::ram(OverviewPanel::Ram)]
    #[case::swap(OverviewPanel::Swap)]
    #[case::verdict(OverviewPanel::Verdict)]
    fn panels_wait_for_the_first_reading(#[case] which: OverviewPanel) {
        let state = AppState::new(make_caps(), false);

        let explanation = panel(&state, which);

        assert_eq!(explanation.assessment.text, WAITING);
    }

    fn process(swap: u64, oom_score: Option<u32>) -> ProcessRow {
        ProcessRow {
            oom_score,
            rss: GIB,
            ..make_process(42, "firefox", swap)
        }
    }

    #[rstest]
    #[case::growing_under_high(2048, Some(1.0), PressureLevel::High, PressureLevel::High)]
    #[case::growing_under_watch(2048, Some(5.0), PressureLevel::Watch, PressureLevel::Watch)]
    #[case::growing_when_calm(2048, Some(5.0), PressureLevel::Ok, PressureLevel::Ok)]
    #[case::below_the_noticeable_rate(2048, Some(0.99), PressureLevel::High, PressureLevel::Ok)]
    #[case::shrinking(2048, Some(-50.0), PressureLevel::High, PressureLevel::Ok)]
    #[case::steady(2048, Some(0.0), PressureLevel::Watch, PressureLevel::Ok)]
    #[case::no_rate_yet(2048, None, PressureLevel::High, PressureLevel::Ok)]
    #[case::nothing_swapped(0, Some(9.0), PressureLevel::Ok, PressureLevel::Ok)]
    fn a_process_is_worrying_only_when_its_swap_grows_under_pressure(
        #[case] swap: u64,
        #[case] rate: Option<f64>,
        #[case] verdict_level: PressureLevel,
        #[case] expected: PressureLevel,
    ) {
        let assessment = process_assessment(&process(swap, None), rate, verdict_level);

        assert_eq!(assessment.level, expected, "{}", assessment.text);
    }

    #[rstest]
    #[case::growing(Some(2048.0), "Its swap is growing by 2 KiB/s.")]
    #[case::shrinking(Some(-2048.0), "Its swap is shrinking by 2 KiB/s: pages are coming back to RAM.")]
    #[case::steady(Some(0.5), "Its swap is steady.")]
    #[case::unknown(None, "Its swap rate needs two samples, so it shows a dash for now.")]
    fn the_swap_trend_is_put_in_words(#[case] rate: Option<f64>, #[case] expected: &str) {
        assert_eq!(swap_trend(rate), expected);
    }

    fn state_with_processes(rows: Vec<ProcessRow>) -> AppState {
        let mut state = AppState::new(make_caps(), false);
        let mut snapshot = make_snapshot();
        snapshot.processes = rows;
        state.handle_action(Action::UpdateSnapshot(snapshot));
        state
    }

    #[test]
    fn the_oom_score_is_flagged_only_on_the_highest_of_the_listed_processes() {
        let state = state_with_processes(vec![
            process(0, Some(800)),
            ProcessRow {
                pid: 7,
                oom_score: Some(300),
                ..process(0, None)
            },
        ]);
        let rows = state.processes();
        let highest = rows.iter().find(|row| row.pid == 42).unwrap();
        let other = rows.iter().find(|row| row.pid == 7).unwrap();

        let highest_note = oom_note(&state, highest).unwrap();
        let other_note = oom_note(&state, other).unwrap();

        assert!(highest_note.starts_with("OOM score 800 of 1000"));
        assert!(highest_note.ends_with("It has the highest score of the listed processes."));
        assert!(!other_note.contains("highest"), "{other_note}");
    }

    #[test]
    fn a_process_alone_or_without_a_score_gets_no_ranking() {
        let state = state_with_processes(vec![process(0, Some(800))]);
        let note = oom_note(&state, &state.processes()[0]).unwrap();
        assert!(!note.contains("highest"), "{note}");

        assert_eq!(oom_note(&state, &process(0, None)), None);
    }

    #[test]
    fn explaining_a_process_names_it_and_its_sources() {
        let state = state_with_processes(vec![process(2048, Some(10))]);

        let explanation = explain(&state, &ExplainTarget::Process { pid: 42 });

        assert_eq!(explanation.title, "firefox (PID 42)");
        assert_eq!(
            explanation.meaning[0],
            "2 KiB of this process sits in swap and 1 GiB is in RAM."
        );
        assert!(explanation.source.contains("VmSwap") && explanation.source.contains("oom_score"));
    }

    #[rstest]
    #[case::process(ExplainTarget::Process { pid: 999 }, "PID 999", "process")]
    #[case::device(ExplainTarget::Device { path: "/dev/gone".into() }, "/dev/gone", "device")]
    fn a_target_that_disappeared_is_reported_not_panicked_on(
        #[case] target: ExplainTarget,
        #[case] title: &str,
        #[case] noun: &str,
    ) {
        let state = AppState::new(make_caps(), false);

        let explanation = explain(&state, &target);

        assert_eq!(explanation.title, title);
        assert!(
            explanation.meaning[0].contains(noun),
            "{:?}",
            explanation.meaning
        );
    }

    fn device(path: &str, kind: SwapKind, used_percent: u64, priority: i16) -> SwapDevice {
        SwapDevice {
            path: path.into(),
            total: 1000,
            used: used_percent * 10,
            priority,
            kind,
            active: true,
            compressed: None,
        }
    }

    fn zram(used_percent: u64) -> SwapDevice {
        SwapDevice {
            compressed: Some(CompressedSwap {
                original: 6 * GIB,
                ram_used: 2 * GIB,
                disksize: None,
                algorithm: Some("zstd".to_string()),
                incompressible: None,
            }),
            ..device("/dev/zram0", SwapKind::Zram, used_percent, 100)
        }
    }

    fn explain_device_in(devices: Vec<SwapDevice>, path: &str) -> Explanation {
        let mut state = AppState::new(make_caps(), false);
        let mut snapshot = make_snapshot();
        snapshot.devices = devices;
        state.handle_action(Action::UpdateSnapshot(snapshot));
        explain(&state, &ExplainTarget::Device { path: path.into() })
    }

    #[test]
    fn a_full_zram_says_where_new_swap_goes_and_that_it_is_slower() {
        let explanation = explain_device_in(
            vec![
                zram(100),
                device("/dev/nvme0n1p1", SwapKind::Partition, 38, -1),
            ],
            "/dev/zram0",
        );

        assert_eq!(explanation.assessment.level, PressureLevel::Watch);
        assert_eq!(
            explanation.assessment.text,
            "It is full, so the kernel now swaps to /dev/nvme0n1p1, which is slower. A bigger \
             zram or less memory use would keep swap off the disk."
        );
        assert_eq!(
            explanation.meaning[0],
            "Compressed swap in RAM. 6 GiB of pages use 2 GiB of RAM here (3.0x)."
        );
        assert_eq!(
            explanation.source,
            "/sys/block/zram0/mm_stat (RAM used, ratio) and /proc/swaps (size, usage, priority)."
        );
    }

    #[test]
    fn the_disk_that_takes_the_overflow_is_worth_a_look() {
        let explanation = explain_device_in(
            vec![
                zram(100),
                device("/dev/nvme0n1p1", SwapKind::Partition, 38, -1),
            ],
            "/dev/nvme0n1p1",
        );

        assert_eq!(explanation.assessment.level, PressureLevel::Watch);
        assert!(
            explanation
                .assessment
                .text
                .starts_with("It takes the overflow of /dev/zram0")
        );
        assert_eq!(explanation.source, "/proc/swaps (size, usage, priority).");
    }

    #[test]
    fn a_lone_full_device_has_nowhere_to_spill() {
        let explanation = explain_device_in(
            vec![device("/swapfile", SwapKind::File, 95, -2)],
            "/swapfile",
        );

        assert_eq!(explanation.assessment.level, PressureLevel::High);
        assert!(explanation.assessment.text.contains("over 95% full"));
    }

    #[test]
    fn a_zram_with_room_reports_what_compression_saves() {
        let explanation = explain_device_in(vec![zram(40)], "/dev/zram0");

        assert_eq!(explanation.assessment.level, PressureLevel::Ok);
        assert_eq!(
            explanation.assessment.text,
            "Plenty of room, and compression saves 4 GiB of RAM."
        );
    }

    #[test]
    fn a_disk_swap_with_room_is_fine() {
        let explanation = explain_device_in(
            vec![device("/dev/sda2", SwapKind::Partition, 50, -2)],
            "/dev/sda2",
        );

        assert_eq!(explanation.assessment.level, PressureLevel::Ok);
        assert_eq!(
            explanation.meaning[0],
            "A swap partition on disk: 500 B of 1000 B used, priority -2."
        );
    }

    #[test]
    fn an_inactive_device_is_off_and_found_by_its_header() {
        let inactive = SwapDevice {
            active: false,
            ..device("/swapfile", SwapKind::File, 0, 0)
        };

        let explanation = explain_device_in(vec![inactive], "/swapfile");

        assert_eq!(explanation.assessment.level, PressureLevel::Ok);
        assert!(explanation.meaning[1].contains("not active"));
        assert!(explanation.source.contains("swap header"));
    }
}
