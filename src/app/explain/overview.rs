use super::{
    Assessment, CONFUSING_TERMS, Explanation, HOW_IT_ADDS_UP, RIGHT_NOW, SOURCES, Section,
    WHAT_IT_IS, WHAT_TO_DO, percent, waiting,
};
use crate::app::AppState;
use crate::app::overflow::find_overflow;
use crate::app::verdict::{
    EXHAUSTION_MINUTES, PSI_FULL_HIGH_PERCENT, PSI_SOME_HIGH_PERCENT, PSI_SOME_WATCH_PERCENT,
    PressureLevel, SWAP_IN_WATCH_PAGES_PER_SEC, VerdictKind, is_swapping_in, psi_level,
};
use crate::format::{format_bytes, format_signed_rate};
use crate::platform::{ProcessRow, SwapKind};

pub(super) fn explain_ram(state: &AppState) -> Explanation {
    let Some(usage) = &state.current else {
        return waiting("RAM");
    };
    let ram = &usage.ram;
    let mut summary = format!(
        "{} of {} in use ({:.0}%).",
        format_bytes(ram.used),
        format_bytes(ram.total),
        ram.percent
    );
    if let Some(available) = usage.available {
        summary.push_str(&format!(
            " {} are still available to apps without swapping.",
            format_bytes(available)
        ));
    }
    let assessment = match state.verdict.map(|verdict| verdict.level) {
        None | Some(PressureLevel::Ok) => Assessment::ok(
            "Nothing to worry about: memory is not under pressure, whatever the percentage says.",
        ),
        Some(level) => Assessment::new(
            level,
            "Memory is not calm (see Verdict): the bar shows how much RAM is taken, not that apps are waiting for more.",
        ),
    };
    let mut numbers = Vec::new();
    if let Some(available) = usage.available {
        numbers.push(format!(
            "Used {} = total {} \u{2212} available {}. Available is {}% of the total.",
            format_bytes(ram.used),
            format_bytes(ram.total),
            format_bytes(available),
            percent(available, ram.total)
        ));
    }
    numbers.push(format!(
        "The bar fills {:.0}% = used \u{f7} total.",
        ram.percent
    ));
    let now = match (state.verdict, usage.available) {
        (Some(verdict), Some(available)) => vec![format!(
            "{} ({}% of RAM) is available and the verdict is {}.",
            format_bytes(available),
            percent(available, ram.total),
            verdict.level.label()
        )],
        _ => vec![],
    };
    Explanation {
        title: "RAM".to_string(),
        summary: vec![summary],
        assessment,
        sections: vec![
            Section::new(
                WHAT_IT_IS,
                vec!["RAM is the memory apps and the kernel are using right now. The bar shows how much of the total is taken.".to_string()],
            ),
            Section::new(HOW_IT_ADDS_UP, numbers),
            Section::new(RIGHT_NOW, now),
            Section::new(
                CONFUSING_TERMS,
                vec![
                    "Free is not available. Free memory is RAM nobody uses, and it is small on purpose: the kernel fills spare RAM with cache of files it read. Available adds the cache the kernel can drop at once, so it is the number that says how much room apps have.".to_string(),
                    "Used leaves that droppable cache out, so a high percentage is real use, not caching. It is still not a problem alone: what matters is whether the kernel struggles to find memory (see Pressure).".to_string(),
                ],
            ),
            Section::new(
                WHAT_TO_DO,
                vec!["If available runs low and the verdict worsens, find what holds the memory in the Processes tab (press s until the sort column reads RSS) and close or restart it.".to_string()],
            ),
            Section::new(
                SOURCES,
                vec!["Total and available: MemTotal and MemAvailable in /proc/meminfo, read through the sysinfo library. Used, the percentage and the share available are computed by swaptop.".to_string()],
            ),
        ],
    }
}

pub(super) fn explain_swap(state: &AppState) -> Explanation {
    let Some(usage) = &state.current else {
        return waiting("Swap used");
    };
    let swap = &usage.swap;
    if swap.total == 0 {
        return no_swap(state);
    }
    let summary = if swap.total == 0 {
        "No swap is configured.".to_string()
    } else {
        format!(
            "{} of {} in swap ({:.0}%). These are pages the kernel moved out of RAM.",
            format_bytes(swap.used),
            format_bytes(swap.total),
            swap.percent
        )
    };
    let assessment = match state.verdict.map(|verdict| verdict.level) {
        None | Some(PressureLevel::Ok) => Assessment::ok(
            "Not a problem: swap in use costs nothing until pages come back, and the verdict says memory is calm.",
        ),
        Some(PressureLevel::Watch) if swap.used > 0 => Assessment::new(
            PressureLevel::Watch,
            "Worth watching: pages are moving through swap, so idle apps may lag when you switch to them.",
        ),
        Some(PressureLevel::Watch) => Assessment::new(
            PressureLevel::Watch,
            "Worth watching: memory is under some pressure (see Verdict), and nothing is in swap yet.",
        ),
        Some(PressureLevel::High) => Assessment::new(
            PressureLevel::High,
            "A problem: memory is short or swap is about to fill (see Verdict).",
        ),
    };
    let zram_full = find_overflow(&state.devices)
        .is_some_and(|overflow| overflow.full.iter().any(|full| full.kind == SwapKind::Zram));
    let mut terms = vec![
        "A fuller bar is not a slower machine. What hurts is pages coming back from swap (Swap in): 48% parked in swap can be perfectly fine if nothing reads it.".to_string(),
    ];
    if zram_full {
        terms.push("zram full in the bar means the swap on zram is full, so new pages now go to the next device, usually a disk.".to_string());
    }
    terms.push("With zram, Used counts uncompressed pages, so the RAM it costs is smaller than the number here (see the Devices tab).".to_string());
    Explanation {
        title: "Swap used".to_string(),
        summary: vec![summary],
        assessment,
        sections: vec![
            Section::new(
                WHAT_IT_IS,
                vec!["Swap is space on disk, or compressed space in RAM, where the kernel parks memory pages that nothing needs right now, to free RAM for something else.".to_string()],
            ),
            Section::new(
                HOW_IT_ADDS_UP,
                vec![format!(
                    "The bar fills {:.0}% = used {} \u{f7} total {}, summed over every active swap device.",
                    swap.percent,
                    format_bytes(swap.used),
                    format_bytes(swap.total)
                )],
            ),
            Section::new(RIGHT_NOW, swap_now(state, swap)),
            Section::new(CONFUSING_TERMS, terms),
            Section::new(
                WHAT_TO_DO,
                vec!["Nothing, while the verdict is ok. To see what is swapped, sort the Processes tab by Swap; to see which device holds it, open the Devices tab.".to_string()],
            ),
            Section::new(
                SOURCES,
                vec![
                    "Total and used: SwapTotal and SwapFree in /proc/meminfo, read through the sysinfo library. The percentage is computed by swaptop.".to_string(),
                    "The devices behind it: /proc/swaps.".to_string(),
                ],
            ),
        ],
    }
}

fn no_swap(state: &AppState) -> Explanation {
    let assessment = match state.verdict.map(|verdict| verdict.level) {
        None | Some(PressureLevel::Ok) => Assessment::ok(
            "Nothing is swapped out. Memory pressure is judged without it (see Verdict).",
        ),
        Some(level) => Assessment::new(
            level,
            "Memory is under pressure and there is no swap to relieve it (see Verdict): tasks wait while the kernel reclaims memory.",
        ),
    };
    Explanation {
        title: "Swap used".to_string(),
        summary: vec!["No swap is configured.".to_string()],
        assessment,
        sections: vec![
            Section::new(
                WHAT_IT_IS,
                vec!["Swap is space on disk, or compressed space in RAM, where the kernel parks memory pages that nothing needs right now. This machine has none.".to_string()],
            ),
            Section::new(
                WHAT_TO_DO,
                vec!["A swap file can be created from the Devices tab (n, needs root), and zram is another option.".to_string()],
            ),
            Section::new(
                SOURCES,
                vec!["SwapTotal in /proc/meminfo, read through the sysinfo library, is 0.".to_string()],
            ),
        ],
    }
}

fn swap_now(state: &AppState, swap: &crate::platform::SwapInfo) -> Vec<String> {
    if swap.total == 0 {
        return vec![];
    }
    let mut now = vec![format!(
        "{} of {} are used and {} are free.",
        format_bytes(swap.used),
        format_bytes(swap.total),
        format_bytes(swap.total.saturating_sub(swap.used))
    )];
    if let Some(verdict) = state.verdict {
        now.push(format!("The verdict is {}.", verdict.level.label()));
    }
    now
}

pub(super) fn explain_verdict(state: &AppState) -> Explanation {
    let Some(verdict) = state.verdict else {
        return waiting("Verdict");
    };
    let (text, mut advice) = match verdict.kind {
        VerdictKind::NoSwapInUse => (
            "No swap in use, so nothing has to come back. Memory is enough for now.".to_string(),
            "Nothing.".to_string(),
        ),
        VerdictKind::Measuring { .. } => (
            "Still measuring: swap activity needs a few seconds of samples.".to_string(),
            "Wait a few seconds.".to_string(),
        ),
        VerdictKind::ActivityUnavailable { .. } => (
            "This system does not report the swap counters, so only pressure and swap use can be judged.".to_string(),
            "Nothing: it is a limit of the platform.".to_string(),
        ),
        VerdictKind::IdleSwap { .. } => (
            "Swap holds pages and they stay there. This is the common, healthy case.".to_string(),
            "Nothing.".to_string(),
        ),
        VerdictKind::SwapActive => (
            "Pages are coming back from swap, so idle apps may lag when you switch to them.".to_string(),
            "Look at the Swap activity box and at the Processes tab, sorted by Swap \u{394}, to see who is being swapped.".to_string(),
        ),
        VerdictKind::MemoryStalling => (
            "Memory is tight: tasks wait for it, and no swap is in use to relieve it.".to_string(),
            "Close something heavy, or add RAM or swap.".to_string(),
        ),
        VerdictKind::MemoryShort { .. } => (
            "Tasks are waiting on memory a lot.".to_string(),
            "Close something heavy, or add RAM or swap.".to_string(),
        ),
        VerdictKind::Exhausting { minutes } => (
            format!("At this rate swap fills in about {minutes} min. Sort the Processes tab by Swap \u{394} to find what fills it."),
            "Find what fills swap, or make swap bigger.".to_string(),
        ),
    };
    let mut now = Vec::new();
    if let Some(pressure) = &state.health.pressure {
        now.push(format!(
            "PSI some is {:.1}% (watch from {PSI_SOME_WATCH_PERCENT}%, high from {PSI_SOME_HIGH_PERCENT}%) and full is {:.1}% (high from {PSI_FULL_HIGH_PERCENT}%).",
            pressure.some.avg10, pressure.full.avg10
        ));
    }
    if let Some(activity) = &state.health.activity {
        now.push(format!(
            "Swap-in averages {:.0} pg/s over the last 10 seconds (watch from {SWAP_IN_WATCH_PAGES_PER_SEC} pg/s).",
            activity.average.swap_in
        ));
    }
    if let VerdictKind::IdleSwap {
        pages_read_back,
        observed_secs,
        ..
    } = verdict.kind
    {
        now.push(format!(
            "{pages_read_back} pages were read back from swap in the last {observed_secs} seconds."
        ));
    }
    if let Some((process, rate)) = state.biggest_swap_out() {
        now.push(biggest_swap_out_now(process, rate));
        advice.push_str(&format!(
            " {} is the one filling swap fastest: press 2, find it in the Processes tab and press i on it to see how fast its swap grows.",
            process.name
        ));
    }
    Explanation {
        title: "Verdict".to_string(),
        summary: vec![
            "A one-line summary of how memory is doing, from three signals: memory pressure, pages read back from swap and how fast swap fills.".to_string(),
            "Memory pressure (PSI) is the share of time tasks stood still waiting for memory. It is not how much memory is in use.".to_string(),
        ],
        assessment: Assessment::new(verdict.level, text),
        sections: vec![
            Section::new(
                WHAT_IT_IS,
                vec!["This is the line at the top of the Overview, and its level is the badge in the tab bar on every tab. The first rule that matches wins, worst first: swap about to fill, then pressure, then swap-in, then calm.".to_string()],
            ),
            Section::new(
                HOW_IT_ADDS_UP,
                vec![
                    format!(
                        "It turns to watch at swap-in of {SWAP_IN_WATCH_PAGES_PER_SEC} pg/s or PSI some of {PSI_SOME_WATCH_PERCENT}%, and to high at PSI some of {PSI_SOME_HIGH_PERCENT}%, PSI full of {PSI_FULL_HIGH_PERCENT}%, or swap filling within {EXHAUSTION_MINUTES} min."
                    ),
                    "Minutes to fill = free swap \u{f7} the swap-out rate, both averaged over 10 seconds.".to_string(),
                ],
            ),
            Section::new(RIGHT_NOW, now),
            Section::new(
                CONFUSING_TERMS,
                vec![
                    "Swap used alone never worsens the verdict: gigabytes can sit untouched for hours. What counts is pages coming back and tasks waiting.".to_string(),
                    "The boxes below show the last second; the verdict reads a 10 second average, so a box can show 0 while the verdict still says swap is active.".to_string(),
                ],
            ),
            Section::new(WHAT_TO_DO, vec![advice]),
            Section::new(
                SOURCES,
                vec![
                    "PSI: /proc/pressure/memory. Swap-in and swap-out: pswpin and pswpout in /proc/vmstat. Swap totals: /proc/meminfo. The thresholds are constants in the source, in src/app/verdict.rs.".to_string(),
                    "The biggest swap-out: VmSwap in /proc/<pid>/status of each process. Its rate is how much that grew between the last two readings, about a second apart. Outside the Processes tab swaptop reads the processes only while the verdict is watch or high, so a calm machine pays nothing.".to_string(),
                ],
            ),
        ],
    }
}

fn biggest_swap_out_now(process: &ProcessRow, rate: f64) -> String {
    format!(
        "{} (pid {}) is the process whose swap grows fastest: {} now, with {} of it in swap.",
        process.name,
        process.pid,
        format_signed_rate(rate),
        format_bytes(process.swap)
    )
}

pub(super) fn explain_pressure(state: &AppState) -> Explanation {
    let Some(pressure) = &state.health.pressure else {
        return Explanation {
            title: "Pressure (PSI)".to_string(),
            summary: vec!["PSI measures how long tasks wait for memory.".to_string()],
            assessment: Assessment::ok(
                "Not available here: PSI needs kernel 4.20+ with CONFIG_PSI. The verdict falls back on the swap counters.",
            ),
            sections: vec![Section::new(
                SOURCES,
                vec!["/proc/pressure/memory does not exist on this system.".to_string()],
            )],
        };
    };
    let (some, full) = (pressure.some.avg10, pressure.full.avg10);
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
        summary: vec![format!(
            "In the last 10 seconds, at least one task waited for memory {some:.1}% of the time (some), and every task did at once {full:.1}% of the time (full)."
        )],
        assessment,
        sections: vec![
            Section::new(
                WHAT_IT_IS,
                vec!["PSI (pressure stall information) is the kernel telling how much time tasks lost waiting for memory: to reclaim it, to read it back from swap or to wait for a page to be freed. It measures the damage, not the usage.".to_string()],
            ),
            Section::new(
                HOW_IT_ADDS_UP,
                vec![
                    format!(
                        "Each line is a percentage of time. 10s: some {some:.1}%, full {full:.1}%. Over 60 seconds: some {:.1}%, full {:.1}%. Over 5 minutes: some {:.1}%, full {:.1}%.",
                        pressure.some.avg60, pressure.full.avg60, pressure.some.avg300, pressure.full.avg300
                    ),
                    "The verdict and the colours use the 10 second figure.".to_string(),
                ],
            ),
            Section::new(
                RIGHT_NOW,
                vec![format!(
                    "some is {some:.1}% (watch from {PSI_SOME_WATCH_PERCENT}%, high from {PSI_SOME_HIGH_PERCENT}%) and full is {full:.1}% (high from {PSI_FULL_HIGH_PERCENT}%)."
                )],
            ),
            Section::new(
                CONFUSING_TERMS,
                vec![
                    "some (the some task row): at least one task was stalled. It can be one background job while everything else ran fine, so it is the early signal.".to_string(),
                    "full (the all tasks row): every non-idle task was stalled at once, so the machine did no useful work. It is the serious one.".to_string(),
                ],
            ),
            Section::new(
                WHAT_TO_DO,
                vec!["If it stays high, free memory: close heavy apps (Processes tab, sorted by RSS or Swap), or add RAM or swap.".to_string()],
            ),
            Section::new(
                SOURCES,
                vec!["/proc/pressure/memory: the avg10, avg60 and avg300 values of the some and full lines.".to_string()],
            ),
        ],
    }
}

pub(super) fn explain_activity(state: &AppState) -> Explanation {
    let Some(activity) = state.health.activity.as_ref() else {
        return Explanation {
            title: "Swap activity".to_string(),
            summary: vec!["How many pages move to and from swap each second.".to_string()],
            assessment: Assessment::ok(
                "No rate yet: it needs two samples, or this system does not report the swap counters.",
            ),
            sections: vec![Section::new(
                SOURCES,
                vec!["pswpin, pswpout and pgmajfault in /proc/vmstat, when present.".to_string()],
            )],
        };
    };
    let latest = activity.latest;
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
    let mut explanation = Explanation {
        title: "Swap activity".to_string(),
        summary: vec![format!(
            "Last second: {:.0} pages read back from swap (in), {:.0} written to it (out), {:.0} major faults.",
            latest.swap_in, latest.swap_out, latest.major_faults
        )],
        assessment,
        sections: vec![
            Section::new(
                WHAT_IT_IS,
                vec!["How many pages of memory move between RAM and swap each second. in is the costly direction: an app is waiting for a page that was swapped out. out is the kernel making room.".to_string()],
            ),
            Section::new(
                HOW_IT_ADDS_UP,
                vec![
                    format!(
                        "Each rate = (the counter now \u{2212} the counter one second ago) \u{f7} the seconds between them. A page is usually {} KiB, so {:.0} pg/s of swap-in is about {} per second.",
                        activity.page_size / 1024,
                        latest.swap_in,
                        page_bytes_per_second(latest.swap_in, activity.page_size)
                    ),
                    format!(
                        "The verdict reads the 10 second average instead: in {:.0} pg/s, out {:.0} pg/s.",
                        activity.average.swap_in, activity.average.swap_out
                    ),
                ],
            ),
            Section::new(
                RIGHT_NOW,
                vec![format!(
                    "Swap-in averages {:.0} pg/s against the watch level of {SWAP_IN_WATCH_PAGES_PER_SEC} pg/s. Swap-out averages {:.0} pg/s.",
                    activity.average.swap_in, activity.average.swap_out
                )],
            ),
            Section::new(
                CONFUSING_TERMS,
                vec![
                    "pg/s is pages per second; faults/s counts major faults, the page faults that had to read from disk or swap.".to_string(),
                    "The box can show 0 while the verdict says swap is active: the box is the last second and the verdict is a 10 second average.".to_string(),
                ],
            ),
            Section::new(
                WHAT_TO_DO,
                vec!["If in stays high, find what is being swapped: the Processes tab, sorted by Swap \u{394}.".to_string()],
            ),
            Section::new(
                SOURCES,
                vec!["pswpin, pswpout and pgmajfault in /proc/vmstat. The page size comes from the system.".to_string()],
            ),
        ],
    };
    if state.zswap.as_ref().is_some_and(|zswap| zswap.enabled) {
        add_zswap_traffic(&mut explanation, state);
    }
    explanation
}

/// `pswpin` and `pswpout` count swap device IO only, so the pool's traffic is told apart.
fn add_zswap_traffic(explanation: &mut Explanation, state: &AppState) {
    let pool = state.health.zswap.map_or(String::new(), |activity| {
        format!(
            " In the last second it stored {:.0} pg/s and gave back {:.0} pg/s.",
            activity.latest.store, activity.latest.load
        )
    });
    for section in &mut explanation.sections {
        if section.heading == CONFUSING_TERMS {
            section.paragraphs.push(format!(
                "zswap is on, so in and out here count swap device IO only: pages served by its pool in RAM are not in them, and the verdict ignores that pool traffic because those pages are cheap.{pool}"
            ));
        } else if section.heading == SOURCES {
            section.paragraphs.push(
                "Pool traffic, in pages per second (pg/s): zswpin and zswpout in /proc/vmstat."
                    .to_string(),
            );
        }
    }
}

fn page_bytes_per_second(pages: f64, page_size: u64) -> String {
    #[expect(
        clippy::cast_precision_loss,
        reason = "a page size is a few KiB, far below the precision of f64"
    )]
    let bytes = pages.max(0.0) * page_size as f64;
    human_bytes::human_bytes(bytes)
}
