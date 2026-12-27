use super::device::BOOT_SOURCE;
use super::*;
use crate::actions::Action;
use crate::app::memory_health::{PageRates, SwapActivity};
use crate::app::test_helpers::*;
use crate::app::verdict::{Verdict, VerdictKind};
use crate::app::{MemoryHealth, MemoryUsage};
use crate::platform::TunableId;
use crate::platform::{BootOrigin, BootOrigins};
use crate::platform::{
    CompressedSwap, MemoryPressure, PressureAverages, ProcessRow, SwapDevice, SwapInfo, SwapKind,
    ZswapCounters, ZswapStatus,
};
use rstest::rstest;

const GIB: u64 = 1024 * 1024 * 1024;
const MIB: u64 = 1024 * 1024;

/// The full zram of the issue: 5.6 GiB of pages in 1.5 GiB of RAM, 3.8x with zstd, a disksize
/// of 6 GiB, 167.4 MiB that did not compress, overflowing to the nvme, zswap off.
pub(crate) fn zram_state() -> AppState {
    let zram = SwapDevice {
        path: "/dev/zram0".into(),
        total: 6 * GIB,
        used: 6 * GIB,
        priority: 100,
        kind: SwapKind::Zram,
        active: true,
        compressed: Some(CompressedSwap {
            original: 5735 * MIB,
            ram_used: 1510 * MIB,
            disksize: Some(6 * GIB),
            algorithm: Some("zstd".to_string()),
            incompressible: Some(175_500_000),
        }),
    };
    let nvme = SwapDevice {
        path: "/dev/nvme0n1p1".into(),
        total: 32 * GIB,
        used: 20 * GIB,
        priority: -1,
        kind: SwapKind::Partition,
        active: true,
        compressed: None,
    };
    let mut state = AppState::new(make_caps(), false);
    let mut snapshot = make_snapshot();
    snapshot.devices = vec![zram, nvme];
    snapshot.zswap = Some(ZswapStatus {
        enabled: false,
        compressor: Some("lzo".to_string()),
        max_pool_percent: Some(20),
        pool: None,
        stored: None,
        ..ZswapStatus::default()
    });
    state.handle_action(Action::UpdateSnapshot(snapshot));
    state
}

fn section<'a>(explanation: &'a Explanation, heading: &str) -> &'a [String] {
    &explanation
        .sections
        .iter()
        .find(|section| section.heading == heading)
        .unwrap_or_else(|| panic!("no section {heading:?} in {explanation:#?}"))
        .paragraphs
}

fn zram_explanation() -> Explanation {
    explain(
        &zram_state(),
        &ExplainTarget::Device {
            path: "/dev/zram0".into(),
        },
    )
}

#[test]
fn the_full_zram_summary_and_verdict() {
    let explanation = zram_explanation();

    assert_eq!(explanation.title, "/dev/zram0");
    assert_eq!(
        explanation.summary,
        [
            "zram is a swap disk that lives in RAM and stores pages compressed. 5.6 GiB of pages use 1.5 GiB of RAM here (3.8x)."
        ]
    );
    assert_eq!(explanation.assessment.level, PressureLevel::Watch);
    assert_eq!(
        explanation.assessment.text,
        "It is full, so the kernel now swaps to /dev/nvme0n1p1, which is slower. A bigger zram or less memory use would keep swap off the disk."
    );
}

#[test]
fn the_full_zram_shows_the_arithmetic_behind_every_number() {
    assert_eq!(
        section(&zram_explanation(), HOW_IT_ADDS_UP),
        [
            "Used 6 GiB of 6 GiB in the table counts every swap slot zram has in use, at the uncompressed size of the pages. It is not what zram costs in RAM.",
            "5.6 GiB is what the processes sent to zram, before compression, not counting pages that hold one repeated value, which take no memory at all (that is why it can be a little under Used). 1.5 GiB (In RAM) is the memory those pages really take, allocator overhead included. 3.8x = 5.6 GiB \u{f7} 1.5 GiB, and the saving of 4.1 GiB = 5.6 GiB \u{2212} 1.5 GiB.",
            "Max size 6 GiB (disksize) limits the uncompressed size: zram is full at 6 GiB of pages, however little RAM they take (1.5 GiB here).",
            "Incompressible pages 167.4 MiB: pages that did not shrink at all and are stored as they are. They cost their full size in RAM and pull the ratio down.",
        ]
    );
}

#[test]
fn the_full_zram_says_why_it_matters_now_and_what_to_do() {
    let explanation = zram_explanation();

    assert_eq!(
        section(&explanation, RIGHT_NOW),
        [
            "zram is 100% full (6 GiB of 6 GiB), so new swap goes to /dev/nvme0n1p1. A page there costs a real disk read and write instead of a decompression in RAM.",
            "Pages already in zram stay there and stay fast.",
        ]
    );
    assert_eq!(
        section(&explanation, WHAT_TO_DO),
        [
            "Make zram bigger: with systemd's zram-generator that is zram-size in /etc/systemd/zram-generator.conf. At 3.8x, each extra GiB of zram costs about 269.6 MiB of RAM once it is full.",
            "Or use less memory: the Processes tab, sorted by Swap, shows what is parked in swap.",
        ]
    );
}

#[test]
fn the_full_zram_undoes_the_confusing_terms() {
    assert_eq!(
        section(&zram_explanation(), CONFUSING_TERMS),
        [
            "Priority 100: the kernel fills higher priorities first, so zram is used before a disk with a lower one.",
            "zstd is the compressor of this zram device, not the zswap one.",
            "zswap (off, compressor lzo, pool of at most 20% of RAM) is a different mechanism from zram: a compressed cache in front of disk swap. It is off here, so its compressor and pool limit have no effect.",
            "Boot \"-\": the boot configuration has not been read yet.",
        ]
    );
}

#[test]
fn the_full_zram_names_the_file_and_field_of_every_number() {
    assert_eq!(
        section(&zram_explanation(), SOURCES),
        [
            "5.6 GiB: field 1 (orig_data_size) of /sys/block/zram0/mm_stat. 1.5 GiB: field 3 (mem_used_total) of the same file. The ratio and the saving are computed by swaptop from these two.",
            "Incompressible pages: field 8 (huge_pages) of mm_stat, times the page size.",
            "Max size: /sys/block/zram0/disksize. Compressor: /sys/block/zram0/comp_algorithm. Used, total and priority: /proc/swaps.",
            "zswap: /sys/module/zswap/parameters/enabled, compressor and max_pool_percent.",
            BOOT_SOURCE,
        ]
    );
}

#[test]
fn the_sections_come_in_the_order_the_reader_needs_them() {
    let headings: Vec<_> = zram_explanation()
        .sections
        .iter()
        .map(|section| section.heading)
        .collect();

    assert_eq!(
        headings,
        [
            WHAT_IT_IS,
            HOW_IT_ADDS_UP,
            RIGHT_NOW,
            CONFUSING_TERMS,
            WHAT_TO_DO,
            SOURCES
        ]
    );
}

#[test]
fn the_rows_put_the_summary_and_the_verdict_before_the_detail() {
    let rows = zram_explanation().rows(TEXT_WIDTH);

    assert!(matches!(&rows[0], ExplainRow::Text(text) if text.starts_with("zram is a swap disk")));
    let first_heading = rows
        .iter()
        .position(|row| matches!(row, ExplainRow::Heading(_)))
        .unwrap();
    let first_verdict = rows
        .iter()
        .position(|row| matches!(row, ExplainRow::Verdict { lead: true, .. }))
        .unwrap();
    assert!(first_verdict < first_heading);
    assert!(rows.iter().all(|row| match row {
        ExplainRow::Text(text) | ExplainRow::Source(text) => text.chars().count() <= TEXT_WIDTH,
        ExplainRow::Verdict { text, .. } => text.chars().count() <= TEXT_WIDTH - 2,
        _ => true,
    }));
}

#[test]
fn only_the_sources_are_drawn_as_reference_text() {
    let rows = zram_explanation().rows(TEXT_WIDTH);

    let sources = rows
        .iter()
        .filter(|row| matches!(row, ExplainRow::Source(_)))
        .count();
    assert!(sources >= 4, "{rows:#?}");
}

#[test]
fn a_zram_zswap_that_is_on_is_said_to_leave_the_figures_alone() {
    let mut state = zram_state();
    state.zswap = Some(ZswapStatus {
        enabled: true,
        compressor: Some("zstd".to_string()),
        max_pool_percent: Some(20),
        pool: Some(MIB),
        stored: Some(2 * MIB),
        ..ZswapStatus::default()
    });

    let explanation = explain(
        &state,
        &ExplainTarget::Device {
            path: "/dev/zram0".into(),
        },
    );

    assert_eq!(
        section(&explanation, CONFUSING_TERMS)[2],
        "zswap is on, compressor zstd, pool of at most 20% of RAM. It is a different mechanism from zram: a compressed cache in front of disk swap. With zram active the two are normally not combined, because zswap would compress pages a second time."
    );
}

#[test]
fn a_disk_behind_zswap_says_what_comes_before_it() {
    let mut state = zram_state();
    state.zswap = Some(ZswapStatus {
        enabled: true,
        counters: Some(ZswapCounters {
            stored_pages: 100,
            loaded_pages: 10,
            written_back_pages: Some(7),
        }),
        ..ZswapStatus::default()
    });

    let explanation = explain(
        &state,
        &ExplainTarget::Device {
            path: "/dev/nvme0n1p1".into(),
        },
    );

    assert_eq!(
        section(&explanation, WHAT_IT_IS)[1],
        "zswap is on and sits in front of this device: a page swapped out goes to a compressed pool in RAM first, and reaches the disk when the pool refuses it or writes it back."
    );
    assert!(section(&explanation, RIGHT_NOW).contains(
        &"zswap has written 7 pages back from its pool to swap since boot, counting every swap device."
            .to_string()
    ));
    assert_eq!(
        section(&explanation, CONFUSING_TERMS)[0],
        "Used here is swap space reserved on this device, not bytes written to it: with zswap, pages still in the pool in RAM count too, because the kernel reserves their place without writing them."
    );
    assert!(
        section(&explanation, WHAT_TO_DO)
            .iter()
            .any(|paragraph| paragraph.contains("zswap.max_pool_percent"))
    );
}

#[test]
fn a_zram_with_room_has_nothing_to_fix() {
    let mut state = zram_state();
    state.devices[0].used = 2 * GIB;
    state.devices.truncate(1);

    let explanation = explain(
        &state,
        &ExplainTarget::Device {
            path: "/dev/zram0".into(),
        },
    );

    assert_eq!(explanation.assessment.level, PressureLevel::Ok);
    assert_eq!(
        explanation.assessment.text,
        "Plenty of room, and compression saves 4.1 GiB of RAM."
    );
    assert_eq!(
        section(&explanation, RIGHT_NOW),
        ["zram is 33% full, with room for 4 GiB more of uncompressed pages."]
    );
    assert!(
        section(&explanation, WHAT_TO_DO)[0].starts_with("Nothing is needed while it has room.")
    );
}

#[test]
fn the_disk_that_takes_the_overflow_is_explained_with_its_numbers() {
    let explanation = explain(
        &zram_state(),
        &ExplainTarget::Device {
            path: "/dev/nvme0n1p1".into(),
        },
    );

    assert_eq!(
        explanation.summary,
        ["A swap partition on disk: 20 GiB of 32 GiB used, priority -1."]
    );
    assert_eq!(explanation.assessment.level, PressureLevel::Watch);
    assert_eq!(
        explanation.assessment.text,
        "It takes the overflow of /dev/zram0, so some pages now sit on disk, which is slower."
    );
    assert_eq!(
        section(&explanation, HOW_IT_ADDS_UP)[0],
        "Used 20 GiB of 32 GiB = 62%. Free 12 GiB = 32 GiB \u{2212} 20 GiB."
    );
    assert_eq!(
        section(&explanation, CONFUSING_TERMS)[0],
        "Used here is disk space, not RAM: swapping out to this device frees RAM, it does not take any."
    );
    assert_eq!(
        section(&explanation, SOURCES),
        [
            "Size, used, priority and type: /proc/swaps, the line for /dev/nvme0n1p1. The percentage and the free space are computed by swaptop from them.",
            BOOT_SOURCE,
        ]
    );
}

fn explain_device_in(devices: Vec<SwapDevice>, path: &str) -> Explanation {
    let mut state = AppState::new(make_caps(), false);
    let mut snapshot = make_snapshot();
    snapshot.devices = devices;
    state.handle_action(Action::UpdateSnapshot(snapshot));
    explain(&state, &ExplainTarget::Device { path: path.into() })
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

#[test]
fn a_lone_full_device_has_nowhere_to_spill() {
    let explanation = explain_device_in(
        vec![device("/swapfile", SwapKind::File, 95, -2)],
        "/swapfile",
    );

    assert_eq!(explanation.assessment.level, PressureLevel::High);
    assert!(explanation.assessment.text.contains("at least 95% full"));
    assert!(
        section(&explanation, CONFUSING_TERMS)[1].starts_with("A swap file is an ordinary file")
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
        explanation.summary,
        ["A swap partition on disk: 500 B of 1000 B used, priority -2."]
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
    assert_eq!(
        explanation.summary,
        ["A swap file that is not active: the kernel is not swapping to it."]
    );
    assert!(section(&explanation, SOURCES)[0].contains("swap signature"));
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
        explanation.summary[0].contains(noun),
        "{:?}",
        explanation.summary
    );
}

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

pub(crate) fn activity(swap_in: f64, swap_out: f64) -> SwapActivity {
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
    assert!(section(&explanation, SOURCES)[0].starts_with("/proc/pressure/memory"));
}

#[test]
fn pressure_panel_gives_the_numbers_and_tells_some_from_full() {
    let state = state_with(Some(pressure(2.5, 0.5)), None, None);

    let explanation = panel(&state, OverviewPanel::Pressure);

    assert_eq!(
        explanation.summary,
        [
            "In the last 10 seconds, at least one task waited for memory 2.5% of the time (some), and every task did at once 0.5% of the time (full)."
        ]
    );
    assert_eq!(
        section(&explanation, HOW_IT_ADDS_UP)[0],
        "Each line is a percentage of time. 10s: some 2.5%, full 0.5%. Over 60 seconds: some 1.0%, full 1.0%. Over 5 minutes: some 2.0%, full 2.0%."
    );
    assert_eq!(section(&explanation, CONFUSING_TERMS).len(), 2);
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
    assert!(section(&explanation, SOURCES)[0].contains("pswpin"));
}

#[test]
fn activity_panel_explains_why_a_box_can_read_zero_while_the_verdict_says_active() {
    let state = state_with(None, Some(activity(300.0, 0.0)), None);

    let explanation = panel(&state, OverviewPanel::Activity);

    assert_eq!(
        section(&explanation, HOW_IT_ADDS_UP)[0],
        "Each rate = (the counter now \u{2212} the counter one second ago) \u{f7} the seconds between them. A page is usually 4 KiB, so 300 pg/s of swap-in is about 1.2 MiB per second."
    );
    assert!(section(&explanation, CONFUSING_TERMS)[1].starts_with("The box can show 0"));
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
fn the_ram_panel_does_the_subtraction_and_tells_free_from_available() {
    let state = state_with(
        None,
        None,
        verdict(PressureLevel::Ok, VerdictKind::NoSwapInUse),
    );

    let explanation = panel(&state, OverviewPanel::Ram);

    assert_eq!(
        explanation.summary,
        ["12 GiB of 16 GiB in use (75%). 4 GiB are still available to apps without swapping."]
    );
    assert_eq!(
        section(&explanation, HOW_IT_ADDS_UP),
        [
            "Used 12 GiB = total 16 GiB \u{2212} available 4 GiB. Available is 25% of the total.",
            "The bar fills 75% = used \u{f7} total.",
        ]
    );
    assert!(section(&explanation, CONFUSING_TERMS)[0].starts_with("Free is not available."));
    assert!(section(&explanation, SOURCES)[0].contains("MemAvailable"));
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

    assert_eq!(explanation.summary, ["No swap is configured."]);
}

#[test]
fn the_swap_panel_explains_why_a_fuller_bar_is_not_a_slower_machine() {
    let state = state_with(
        None,
        None,
        verdict(PressureLevel::Ok, VerdictKind::NoSwapInUse),
    );

    let explanation = panel(&state, OverviewPanel::Swap);

    assert_eq!(
        section(&explanation, HOW_IT_ADDS_UP),
        [
            "The bar fills 25% = used 1 GiB \u{f7} total 4 GiB, summed over every active swap device."
        ]
    );
    assert!(section(&explanation, CONFUSING_TERMS)[0].contains("48% parked in swap"));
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
fn the_verdict_panel_keeps_the_level_and_gives_the_thresholds_of_verdict_rs(
    #[case] kind: VerdictKind,
    #[case] level: PressureLevel,
) {
    let state = state_with(None, None, verdict(level, kind));

    let explanation = panel(&state, OverviewPanel::Verdict);

    assert_eq!(explanation.assessment.level, level);
    assert!(!explanation.assessment.text.is_empty());
    assert_eq!(
        section(&explanation, HOW_IT_ADDS_UP)[0],
        "It turns to watch at swap-in of 10 pg/s or PSI some of 5%, and to high at PSI some of 20%, PSI full of 5%, or swap filling within 10 min."
    );
}

#[test]
fn the_verdict_panel_defines_psi() {
    let state = state_with(
        None,
        None,
        verdict(PressureLevel::Ok, VerdictKind::NoSwapInUse),
    );

    let explanation = panel(&state, OverviewPanel::Verdict);

    assert_eq!(
        explanation.summary,
        [
            "A one-line summary of how memory is doing, from three signals: memory pressure, pages read back from swap and how fast swap fills.",
            "Memory pressure (PSI) is the share of time tasks stood still waiting for memory. It is not how much memory is in use.",
        ]
    );
}

#[test]
fn the_verdict_panel_quotes_the_values_of_the_moment() {
    let state = state_with(
        Some(pressure(1.5, 0.0)),
        Some(activity(12.0, 0.0)),
        verdict(PressureLevel::Watch, VerdictKind::SwapActive),
    );

    let explanation = panel(&state, OverviewPanel::Verdict);

    assert_eq!(
        section(&explanation, RIGHT_NOW),
        [
            "PSI some is 1.5% (watch from 5%, high from 20%) and full is 0.0% (high from 5%).",
            "Swap-in averages 12 pg/s over the last 10 seconds (watch from 10 pg/s).",
        ]
    );
}

fn state_with_a_swap_out(level: PressureLevel) -> AppState {
    let mut state = state_with(
        Some(pressure(1.5, 0.0)),
        Some(activity(12.0, 0.0)),
        verdict(level, VerdictKind::SwapActive),
    );
    let first = make_snapshot();
    let mut second = make_snapshot();
    second.timestamp = first.timestamp + std::time::Duration::from_secs(1);
    let mut first = first;
    first.processes = vec![make_process(4242, "insync", 100 * MIB)];
    second.processes = vec![make_process(4242, "insync", 112 * MIB)];
    state.handle_action(Action::UpdateSnapshot(first));
    state.handle_action(Action::UpdateSnapshot(second));
    state.verdict = verdict(level, VerdictKind::SwapActive);
    state
}

#[test]
fn the_verdict_panel_names_the_biggest_swap_out_and_where_to_look() {
    let state = state_with_a_swap_out(PressureLevel::Watch);

    let explanation = panel(&state, OverviewPanel::Verdict);

    assert_eq!(
        section(&explanation, RIGHT_NOW).last().unwrap(),
        "insync (pid 4242) is the process whose swap grows fastest: +12 MiB/s now, with 112 MiB of it in swap."
    );
    assert!(
        section(&explanation, WHAT_TO_DO)[0].ends_with(
            "insync is the one filling swap fastest: press 2, find it in the Processes tab and press i on it to see how fast its swap grows."
        ),
        "{:?}",
        section(&explanation, WHAT_TO_DO)
    );
}

#[test]
fn the_verdict_panel_says_where_the_swap_out_rate_comes_from_with_or_without_a_process() {
    for state in [
        state_with_a_swap_out(PressureLevel::High),
        state_with(
            None,
            None,
            verdict(PressureLevel::Watch, VerdictKind::SwapActive),
        ),
    ] {
        let explanation = panel(&state, OverviewPanel::Verdict);

        let sources = section(&explanation, SOURCES).join(" ");
        assert!(
            sources.contains("VmSwap in /proc/<pid>/status"),
            "{sources}"
        );
        assert!(sources.contains("only while the verdict is watch or high"));
    }
}

#[test]
fn the_verdict_panel_names_no_process_while_memory_is_calm() {
    let state = state_with_a_swap_out(PressureLevel::Ok);

    let explanation = panel(&state, OverviewPanel::Verdict);

    assert!(
        section(&explanation, RIGHT_NOW)
            .iter()
            .all(|line| !line.contains("insync"))
    );
    assert!(!section(&explanation, WHAT_TO_DO)[0].contains("insync"));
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
    let assessment = process::process_assessment(&process(swap, None), rate, verdict_level);

    assert_eq!(assessment.level, expected, "{}", assessment.text);
}

#[rstest]
#[case::growing(Some(2048.0), "Its swap is growing by 2 KiB/s.")]
#[case::shrinking(
    Some(-2048.0),
    "Its swap is shrinking by 2 KiB/s: pages are coming back to RAM."
)]
#[case::steady(Some(0.5), "Its swap is steady.")]
#[case::unknown(
    None,
    "Its swap rate needs two recent samples, so it shows a dash for now."
)]
fn the_swap_trend_is_put_in_words(#[case] rate: Option<f64>, #[case] expected: &str) {
    assert_eq!(process::swap_trend(rate), expected);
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

    let highest_note = process::oom_note(&state, highest).unwrap();
    let other_note = process::oom_note(&state, other).unwrap();

    assert!(highest_note.starts_with("OOM score 800:"));
    assert!(highest_note.ends_with("It has the highest score of the listed processes."));
    assert!(!other_note.contains("highest"), "{other_note}");
}

#[test]
fn a_process_alone_or_without_a_score_gets_no_ranking() {
    let state = state_with_processes(vec![process(0, Some(800))]);
    let note = process::oom_note(&state, &state.processes()[0]).unwrap();
    assert!(!note.contains("highest"), "{note}");

    assert_eq!(process::oom_note(&state, &process(0, None)), None);
}

#[test]
fn explaining_a_process_walks_through_every_column() {
    let state = state_with_processes(vec![process(2048, Some(10))]);

    let explanation = explain(&state, &ExplainTarget::Process { pid: 42 });

    assert_eq!(explanation.title, "firefox (PID 42)");
    assert_eq!(
        explanation.summary,
        [
            "2 KiB of this process sits in swap and 1 GiB is in RAM.",
            "Its swap rate needs two recent samples, so it shows a dash for now.",
        ]
    );
    assert_eq!(
        section(&explanation, HOW_IT_ADDS_UP)[0],
        "Swap 2 KiB + RSS 1 GiB = 1 GiB of memory the process is using in all; 0% of it sits in swap."
    );
    assert!(
        section(&explanation, CONFUSING_TERMS)[2]
            .starts_with("OOM score 10 comes from how much memory")
    );
    assert_eq!(
        section(&explanation, SOURCES)[0],
        "Swap and RSS: the VmSwap and VmRSS lines of /proc/<pid>/status. OOM score: /proc/<pid>/oom_score."
    );
}

fn tuning_state(is_root: bool) -> AppState {
    let mut state = AppState::new(make_caps(), is_root);
    state.handle_action(Action::TuningLoaded(make_tuning_snapshot()));
    state
}

#[test]
fn a_default_that_the_kernel_computes_is_not_compared() {
    let mut state = tuning_state(true);
    state.handle_action(Action::TuningLoaded(make_tuning_snapshot_with(
        TunableId::MinFreeKbytes,
        "67584",
    )));

    let explanation = explain(&state, &ExplainTarget::Tunable(TunableId::MinFreeKbytes));

    assert_eq!(explanation.assessment.level, PressureLevel::Ok);
    assert!(
        explanation
            .assessment
            .text
            .contains("so there is no fixed value to compare it with"),
        "{}",
        explanation.assessment.text
    );
}

#[test]
fn a_tunable_waits_for_its_first_reading() {
    let state = AppState::new(make_caps(), true);

    let explanation = explain(&state, &ExplainTarget::Tunable(TunableId::Swappiness));

    assert_eq!(explanation.assessment.text, WAITING);
    assert_eq!(explanation.title, "vm.swappiness");
}

#[test]
fn a_tunable_at_its_default_is_not_a_concern() {
    let explanation = explain(
        &tuning_state(true),
        &ExplainTarget::Tunable(TunableId::Swappiness),
    );

    assert_eq!(explanation.title, "vm.swappiness");
    assert_eq!(explanation.assessment.level, PressureLevel::Ok);
    assert_eq!(
        explanation.assessment.text,
        "At the kernel default (60). There is no right value in general: it depends on the workload."
    );
    assert_eq!(
        section(&explanation, HOW_IT_ADDS_UP),
        [
            "Current 60. Default 60. swaptop accepts 0 to 200.",
            "Persisted -: nothing sets it at boot, so a reboot goes back to the kernel default.",
        ]
    );
    assert_eq!(
        section(&explanation, SOURCES)[0],
        "Current: /proc/sys/vm/swappiness."
    );
}

#[test]
fn a_tunable_whose_boot_value_differs_is_flagged() {
    let mut state = tuning_state(true);
    state.handle_action(Action::TuningLoaded(make_tuning_snapshot_with(
        TunableId::PageCluster,
        "3",
    )));

    let explanation = explain(&state, &ExplainTarget::Tunable(TunableId::PageCluster));

    assert_eq!(explanation.assessment.level, PressureLevel::Watch);
    assert_eq!(
        explanation.assessment.text,
        "The live value is 3 but /etc/sysctl.d/99-zram.conf sets 0 for the next boot: after a reboot it becomes 0."
    );
}

#[test]
fn a_zswap_setting_is_read_only_and_points_to_the_kernel_command_line() {
    let explanation = explain(
        &tuning_state(true),
        &ExplainTarget::Tunable(TunableId::ZswapEnabled),
    );

    assert_eq!(
        section(&explanation, WHAT_TO_DO),
        [
            "Add zswap.enabled=<value> to the kernel command line in the bootloader configuration and reboot."
        ]
    );
    assert_eq!(
        section(&explanation, SOURCES),
        [
            "Current: /sys/module/zswap/parameters/enabled.",
            "Persisted: the kernel command line in /proc/cmdline.",
        ]
    );
}

#[rstest]
#[case::root(
    true,
    "Enter changes it, s saves the live value for boot, u restores what it was when swaptop started."
)]
#[case::not_root(
    false,
    "Run swaptop as root (sudo swaptop) to change it. Enter then changes it, s saves it for boot and u restores the old values."
)]
fn the_advice_for_a_sysctl_depends_on_root(#[case] is_root: bool, #[case] expected: &str) {
    let explanation = explain(
        &tuning_state(is_root),
        &ExplainTarget::Tunable(TunableId::Swappiness),
    );

    assert_eq!(section(&explanation, WHAT_TO_DO), [expected]);
}

#[test]
fn the_tuning_note_follows_whether_swap_is_on_zram() {
    let mut state = tuning_state(true);
    let without = explain(&state, &ExplainTarget::Tunable(TunableId::Swappiness));
    assert!(section(&without, WHAT_IT_IS)[0].starts_with("Swap on disk is random IO"));

    let mut snapshot = make_snapshot();
    snapshot.devices = vec![SwapDevice {
        kind: SwapKind::Zram,
        ..device("/dev/zram0", SwapKind::Zram, 10, 100)
    }];
    state.handle_action(Action::UpdateSnapshot(snapshot));
    let with = explain(&state, &ExplainTarget::Tunable(TunableId::Swappiness));
    assert!(section(&with, WHAT_IT_IS)[0].starts_with("You use zram"));
}

#[test]
fn every_target_has_an_explanation_with_every_section_filled_or_skipped() {
    let mut state = zram_state();
    state.handle_action(Action::TuningLoaded(make_tuning_snapshot()));
    let targets = [
        ExplainTarget::Device {
            path: "/dev/zram0".into(),
        },
        ExplainTarget::Panel(OverviewPanel::Ram),
        ExplainTarget::Panel(OverviewPanel::Swap),
        ExplainTarget::Panel(OverviewPanel::Verdict),
        ExplainTarget::Panel(OverviewPanel::Pressure),
        ExplainTarget::Panel(OverviewPanel::Activity),
        ExplainTarget::Tunable(TunableId::ZswapCompressor),
    ];
    for target in targets {
        let rows = explain(&state, &target).rows(TEXT_WIDTH);
        assert!(rows.len() >= 3, "{target:?}");
        assert_eq!(row_count(&state, &target), rows.len(), "{target:?}");
    }
}

#[test]
fn a_full_disk_below_a_zram_with_room_is_not_the_end_of_the_line() {
    let mut state = zram_state();
    state.devices[0].used = GIB;
    state.devices[1].used = 31 * GIB;

    let explanation = explain(
        &state,
        &ExplainTarget::Device {
            path: "/dev/nvme0n1p1".into(),
        },
    );

    assert_eq!(explanation.assessment.level, PressureLevel::Ok);
    assert_eq!(
        explanation.assessment.text,
        "It is at least 95% full, but /dev/zram0 still has room, so swapping goes on there."
    );
}

#[test]
fn a_full_zram_names_the_disk_that_still_has_room_even_without_an_overflow_tier() {
    let mut state = zram_state();
    state.devices[1].priority = 100;

    let explanation = explain(
        &state,
        &ExplainTarget::Device {
            path: "/dev/zram0".into(),
        },
    );

    assert!(
        section(&explanation, RIGHT_NOW)[0].contains("so new swap goes to /dev/nvme0n1p1."),
        "{:?}",
        section(&explanation, RIGHT_NOW)
    );
}

#[test]
fn the_current_numbers_are_given_for_every_panel_and_setting() {
    let state = state_with(
        Some(pressure(2.5, 0.5)),
        Some(activity(4.0, 2.0)),
        verdict(PressureLevel::Ok, VerdictKind::NoSwapInUse),
    );

    assert_eq!(
        section(&panel(&state, OverviewPanel::Swap), RIGHT_NOW),
        [
            "1 GiB of 4 GiB are used and 3 GiB are free.",
            "The verdict is ok."
        ]
    );
    assert_eq!(
        section(&panel(&state, OverviewPanel::Pressure), RIGHT_NOW),
        ["some is 2.5% (watch from 5%, high from 20%) and full is 0.5% (high from 5%)."]
    );
    assert_eq!(
        section(&panel(&state, OverviewPanel::Activity), RIGHT_NOW),
        ["Swap-in averages 4 pg/s against the watch level of 10 pg/s. Swap-out averages 2 pg/s."]
    );
    assert_eq!(
        section(
            &explain(
                &tuning_state(true),
                &ExplainTarget::Tunable(TunableId::PageCluster)
            ),
            RIGHT_NOW
        ),
        ["Live 0, default 3, saved for boot 0 (/etc/sysctl.d/99-zram.conf)."]
    );
}

#[test]
fn an_idle_swap_verdict_quotes_the_pages_read_back() {
    let state = state_with(
        None,
        None,
        verdict(
            PressureLevel::Ok,
            VerdictKind::IdleSwap {
                swap_used: GIB,
                pages_read_back: 17,
                observed_secs: 4,
            },
        ),
    );

    let explanation = panel(&state, OverviewPanel::Verdict);

    assert!(
        section(&explanation, RIGHT_NOW)
            .contains(&"17 pages were read back from swap in the last 4 seconds.".to_string())
    );
    assert!(section(&explanation, WHAT_IT_IS)[0].starts_with("This is the line at the top"));
}

fn boot_term_of(origin: Option<BootOrigin>, device: SwapDevice) -> (PressureLevel, String) {
    let mut state = AppState::new(make_caps(), false);
    let mut snapshot = make_snapshot();
    let path = device.path.clone();
    snapshot.devices = vec![device];
    state.handle_action(Action::UpdateSnapshot(snapshot));
    let origins: BootOrigins = origin
        .into_iter()
        .map(|origin| (path.clone(), origin))
        .collect();
    state.handle_action(Action::UpdateBootOrigins(Some(origins)));
    let explanation = explain(&state, &ExplainTarget::Device { path });
    let terms = section(&explanation, CONFUSING_TERMS);
    (
        explanation.assessment.level,
        terms.last().cloned().unwrap_or_default(),
    )
}

#[test]
fn the_boot_column_is_explained_for_every_state() {
    let swapfile = || device("/swapfile", SwapKind::File, 10, -2);
    let zram = || device("/dev/zram0", SwapKind::Zram, 10, 100);
    let inactive = SwapDevice {
        active: false,
        ..swapfile()
    };
    let fstab = BootOrigin::Fstab {
        line: "/swapfile none swap sw 0 0".to_string(),
    };

    assert_eq!(
        boot_term_of(Some(fstab), swapfile()),
        (
            PressureLevel::Ok,
            "Boot \"fstab \u{2713}\": /etc/fstab has a line for it (/swapfile none swap sw 0 0), so the system activates it at every boot. b removes the line (needs root).".to_string()
        )
    );
    assert_eq!(
        boot_term_of(Some(BootOrigin::ZramGenerator), zram()).1,
        "Boot \"zram-gen\": systemd's zram-generator creates this device at every boot from its own configuration, not from /etc/fstab. swaptop does not edit it."
    );
    assert_eq!(
        boot_term_of(
            Some(BootOrigin::SystemdUnit {
                unit: "swapfile.swap".to_string()
            }),
            swapfile()
        )
        .1,
        "Boot \"systemd\": the unit swapfile.swap activates it at boot. swaptop only edits /etc/fstab, so it leaves the unit alone."
    );
    assert_eq!(
        boot_term_of(None, zram()).1,
        "Boot \"?\": swaptop does not know how this zram comes up at boot. It is not in /etc/fstab, zram-generator or a systemd swap unit, and distros have their own ways to create zram, so swaptop does not call it lost."
    );
    assert_eq!(
        boot_term_of(None, inactive).1,
        "Boot \"-\": it is not active and nothing lists it, so nothing is expected to start it at boot."
    );
}

#[test]
fn an_active_swap_nothing_lists_is_flagged_as_lost() {
    let (level, term) = boot_term_of(None, device("/swapfile", SwapKind::File, 10, -2));

    assert_eq!(level, PressureLevel::Watch);
    assert_eq!(
        term,
        "Boot \"\u{2717} lost\": it is active now, but /etc/fstab, zram-generator and the systemd swap units do not list it, so after a reboot it will not be there. b adds a line to /etc/fstab (needs root)."
    );
}

#[test]
fn a_full_zram_that_spills_into_another_zram_stays_fast() {
    let mut state = zram_state();
    state.devices[1] = SwapDevice {
        path: "/dev/zram1".into(),
        kind: SwapKind::Zram,
        ..state.devices[1].clone()
    };

    let explanation = explain(
        &state,
        &ExplainTarget::Device {
            path: "/dev/zram0".into(),
        },
    );

    assert!(
        section(&explanation, RIGHT_NOW)[0].ends_with(
            "so new swap goes to /dev/zram1. That is compressed swap in RAM too, so pages there stay fast."
        ),
        "{:?}",
        section(&explanation, RIGHT_NOW)
    );
}

#[rstest]
#[case::calm(PressureLevel::Ok, "Nothing is swapped out.")]
#[case::watch(PressureLevel::Watch, "Memory is under pressure and there is no swap")]
#[case::high(PressureLevel::High, "Memory is under pressure and there is no swap")]
fn the_swap_panel_without_swap_still_follows_the_verdict(
    #[case] level: PressureLevel,
    #[case] expected_start: &str,
) {
    let mut state = state_with(None, None, verdict(level, VerdictKind::MemoryStalling));
    state.current = Some(MemoryUsage {
        ram: SwapInfo::new(GIB, 0),
        swap: SwapInfo::new(0, 0),
        available: None,
    });

    let explanation = panel(&state, OverviewPanel::Swap);

    assert_eq!(explanation.assessment.level, level);
    assert!(explanation.assessment.text.starts_with(expected_start));
}

#[test]
fn a_full_disk_names_only_the_best_device_that_still_has_room() {
    let explanation = explain_device_in(
        vec![
            device("/dev/zram0", SwapKind::Zram, 10, 100),
            device("/dev/nvme0n1p1", SwapKind::Partition, 99, -1),
            device("/swapfile", SwapKind::File, 5, -2),
        ],
        "/dev/nvme0n1p1",
    );

    assert_eq!(
        explanation.assessment.text,
        "It is at least 95% full, but /dev/zram0 still has room, so swapping goes on there."
    );
}
