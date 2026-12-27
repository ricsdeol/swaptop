use crate::platform::{ZswapCounters, ZswapStatus};
use std::io::{self, Write};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use rstest::rstest;
use serde_json::{Value, json};

use super::*;
use crate::app::test_helpers::{
    make_caps, make_device, make_process, make_snapshot, make_tuning_snapshot,
    make_tuning_snapshot_with,
};
use crate::app::verdict::{PressureLevel, VerdictKind};
use crate::app::{AppState, Verdict};
use crate::platform::tuning::TunableId;
use crate::platform::{BootOrigin, CompressedSwap, MemSnapshot, SwapInfo, SwapKind};

const GIB: u64 = 1024 * 1024 * 1024;

fn options(interval_seconds: u32, duration_seconds: Option<u32>, top: u32) -> ReportOptions {
    ReportOptions {
        interval_seconds,
        duration_seconds,
        top,
    }
}

fn session_with(options: ReportOptions) -> (ReportSession, Instant) {
    let started = Instant::now();
    let session = ReportSession::new(
        AppState::new(make_caps(), false),
        options,
        Some("6.8.0-test".to_string()),
        started,
        UNIX_EPOCH + Duration::from_secs(1_797_689_585),
    );
    (session, started)
}

fn to_json(line: &ReportLine) -> Value {
    serde_json::to_value(line).unwrap()
}

fn types(lines: &[ReportLine]) -> Vec<String> {
    lines
        .iter()
        .map(|line| to_json(line)["type"].as_str().unwrap().to_string())
        .collect()
}

/// One collection as the bridge reports it: the snapshot, then the end of the collection.
fn collect(session: &mut ReportSession, snapshot: MemSnapshot, at: Instant) -> Vec<ReportLine> {
    let mut lines = session.handle(Action::UpdateSnapshot(snapshot), at).lines;
    lines.extend(session.handle(Action::CollectFinished, at).lines);
    lines
}

fn seconds(count: f64) -> Duration {
    Duration::from_secs_f64(count)
}

#[rstest]
#[case::single_sample(options(1, None, 10), 1)]
#[case::every_second(options(1, Some(5), 10), 5)]
#[case::rounded_down(options(5, Some(12), 10), 2)]
#[case::duration_equal_to_interval(options(10, Some(10), 10), 1)]
fn sample_count_is_duration_over_interval(#[case] options: ReportOptions, #[case] expected: u32) {
    assert_eq!(options.sample_count(), expected);
}

#[test]
fn start_loads_the_tuning_then_every_tick_collects_processes_without_cgroups() {
    let (mut session, _) = session_with(ReportOptions::default());

    assert_eq!(session.start(), Some(PlatformCommand::LoadTuning));
    assert_eq!(
        session.tick(),
        Some(PlatformCommand::Collect {
            include_processes: true,
            include_cgroups: false,
        })
    );
}

#[test]
fn meta_comes_first_once_the_tuning_and_the_first_snapshot_are_in() {
    let (mut session, started) = session_with(options(5, Some(60), 3));

    let tuning_only = session.handle(Action::TuningLoaded(make_tuning_snapshot()), started);
    assert!(tuning_only.lines.is_empty());
    let step = session.handle(Action::UpdateSnapshot(make_snapshot()), started);

    assert_eq!(step.lines.len(), 1);
    let meta = to_json(&step.lines[0]);
    assert_eq!(meta["type"], "meta");
    assert_eq!(meta["schema_version"], 1);
    assert_eq!(meta["swaptop_version"], env!("CARGO_PKG_VERSION"));
    assert_eq!(meta["started_at"], "2026-12-19T14:13:05Z");
    assert_eq!(meta["kernel_release"], "6.8.0-test");
    assert_eq!(meta["is_root"], false);
    assert_eq!(meta["interval_seconds"], 5);
    assert_eq!(meta["duration_seconds"], 60);
    assert_eq!(meta["samples_planned"], 12);
    assert_eq!(meta["top"], 3);
    assert_eq!(meta["swap_setup"], "no_swap");
    assert_eq!(meta["tuning"].as_array().unwrap().len(), 10);
    for (index, name, current, default) in [
        (8, "zswap.shrinker_enabled", "Y", "config"),
        (9, "zswap.accept_threshold_percent", "90", "90"),
    ] {
        assert_eq!(
            meta["tuning"][index],
            json!({
                "name": name,
                "current": current,
                "default": default,
                "persisted_value": null,
                "persisted_in": null,
                "read_only": true,
                "range": null,
            })
        );
    }
    assert_eq!(
        meta["tuning"][0],
        json!({
            "name": "vm.swappiness",
            "current": "60",
            "default": "60",
            "persisted_value": null,
            "persisted_in": null,
            "read_only": false,
            "range": {"min": 0, "max": 200},
        })
    );
    assert_eq!(
        meta["tuning"][2],
        json!({
            "name": "vm.watermark_scale_factor",
            "current": "125",
            "default": "10",
            "persisted_value": "125",
            "persisted_in": "/etc/sysctl.d/99-zram.conf",
            "read_only": false,
            "range": {"min": 1, "max": 3000},
        })
    );
    assert_eq!(
        meta["tuning"][5],
        json!({
            "name": "zswap.enabled",
            "current": "N",
            "default": "config",
            "persisted_value": "1",
            "persisted_in": "kernel cmdline",
            "read_only": true,
            "range": null,
        })
    );
}

#[test]
fn an_error_before_the_tuning_prints_meta_without_tuning_then_the_error() {
    let (mut session, started) = session_with(ReportOptions::default());

    let step = session.handle(
        Action::SetError("tuning is not supported here".to_string()),
        started + seconds(0.25),
    );

    assert_eq!(types(&step.lines), ["meta", "error"]);
    assert_eq!(to_json(&step.lines[0])["tuning"], Value::Null);
    assert_eq!(
        to_json(&step.lines[1]),
        json!({
            "type": "error",
            "elapsed_seconds": 0.25,
            "message": "tuning is not supported here",
        })
    );
}

#[test]
fn meta_is_printed_once() {
    let (mut session, started) = session_with(ReportOptions::default());
    session.handle(Action::TuningLoaded(make_tuning_snapshot()), started);
    session.handle(Action::UpdateSnapshot(make_snapshot()), started);

    let step = session.handle(Action::SetError("boom".to_string()), started);

    assert_eq!(types(&step.lines), ["error"]);
}

#[test]
fn no_sample_before_the_warm_up() {
    let (mut session, started) = session_with(ReportOptions::default());
    session.handle(Action::TuningLoaded(make_tuning_snapshot()), started);

    let lines = collect(
        &mut session,
        make_snapshot(),
        started + WARM_UP - seconds(0.1),
    );

    assert_eq!(types(&lines), ["meta"]);
}

#[test]
fn the_sample_waits_for_the_end_of_the_collection() {
    let (mut session, started) = session_with(ReportOptions::default());
    session.handle(Action::TuningLoaded(make_tuning_snapshot()), started);

    let step = session.handle(Action::UpdateSnapshot(make_snapshot()), started + WARM_UP);

    assert_eq!(types(&step.lines), ["meta"]);
    assert!(!step.finished);
}

#[test]
fn a_single_sample_comes_after_the_warm_up_and_finishes_the_run() {
    let (mut session, started) = session_with(ReportOptions::default());
    session.handle(Action::TuningLoaded(make_tuning_snapshot()), started);
    collect(&mut session, make_snapshot(), started + seconds(1.0));

    let mut lines = session
        .handle(
            Action::UpdateSnapshot(make_snapshot()),
            started + WARM_UP + seconds(0.05),
        )
        .lines;
    let step = session.handle(Action::CollectFinished, started + WARM_UP + seconds(0.05));
    lines.extend(step.lines);

    assert_eq!(types(&lines), ["sample"]);
    assert_eq!(to_json(&lines[0])["index"], 0);
    assert_eq!(to_json(&lines[0])["elapsed_seconds"], 5.05);
    assert!(step.finished);
}

#[test]
fn a_sample_before_the_tuning_arrives_prints_meta_first() {
    let (mut session, started) = session_with(ReportOptions::default());

    let lines = collect(&mut session, make_snapshot(), started + WARM_UP);

    assert_eq!(types(&lines), ["meta", "sample"]);
}

#[test]
fn samples_follow_the_interval_and_stop_at_the_planned_count() {
    let (mut session, started) = session_with(options(2, Some(5), 10));
    session.handle(Action::TuningLoaded(make_tuning_snapshot()), started);

    let mut printed = Vec::new();
    let mut finished_at = None;
    for second in 0..10_u32 {
        let at = started + seconds(f64::from(second) + 0.05);
        session.handle(Action::UpdateSnapshot(make_snapshot()), at);
        let step = session.handle(Action::CollectFinished, at);
        for line in &step.lines {
            printed.push((second, to_json(line)["index"].clone()));
        }
        if step.finished && finished_at.is_none() {
            finished_at = Some(second);
        }
    }

    assert_eq!(printed, [(5, json!(0)), (7, json!(1))]);
    assert_eq!(finished_at, Some(7));
}

#[test]
fn finish_prints_the_summary_and_marks_an_early_end_as_interrupted() {
    let (mut session, started) = session_with(options(1, Some(10), 10));
    session.handle(Action::TuningLoaded(make_tuning_snapshot()), started);
    collect(&mut session, make_snapshot(), started + WARM_UP);

    let lines = session.finish(started + seconds(6.5));

    assert_eq!(types(&lines), ["summary"]);
    let summary = to_json(&lines[0]);
    assert_eq!(summary["samples"], 1);
    assert_eq!(summary["collections"], 1);
    assert_eq!(summary["elapsed_seconds"], 6.5);
    assert_eq!(summary["interrupted"], true);
}

fn zswap_snapshot(at: Instant, stored_pages: u64, written_back: u64) -> MemSnapshot {
    MemSnapshot {
        timestamp: at,
        zswap: Some(ZswapStatus {
            enabled: true,
            compressor: Some("zstd".to_string()),
            max_pool_percent: Some(20),
            pool: Some(GIB),
            stored: Some(3 * GIB),
            shrinker_enabled: Some(true),
            accept_threshold_percent: Some(90),
            pool_limit: Some(8 * GIB),
            counters: Some(ZswapCounters {
                stored_pages,
                loaded_pages: 0,
                written_back_pages: Some(written_back),
            }),
            debugfs: None,
        }),
        ..make_snapshot()
    }
}

#[test]
fn zswap_fields_reach_the_sample_and_the_summary() {
    let (mut session, started) = session_with(options(1, None, 0));
    session.handle(Action::TuningLoaded(make_tuning_snapshot()), started);
    collect(&mut session, zswap_snapshot(started, 0, 5), started);
    let at = started + WARM_UP;

    let mut lines = collect(&mut session, zswap_snapshot(at, 500, 35), at);
    lines.extend(session.finish(at));

    let sample = to_json(&lines[lines.len() - 2]);
    assert_eq!(
        sample["zswap"],
        json!({
            "enabled": true,
            "compressor": "zstd",
            "max_pool_percent": 20,
            "pool_bytes": GIB,
            "stored_bytes": 3 * GIB,
            "shrinker_enabled": true,
            "accept_threshold_percent": 90,
            "pool_limit_bytes": 8 * GIB,
            "pool_used_percent": 12.5,
            "ratio": 3.0,
            "saved_bytes": 2 * GIB,
            "activity": {
                "last_interval": {
                    "store_pages_per_sec": 100.0,
                    "load_pages_per_sec": 0.0,
                    "writeback_pages_per_sec": 6.0,
                },
                "average_10s": {
                    "store_pages_per_sec": 100.0,
                    "load_pages_per_sec": 0.0,
                    "writeback_pages_per_sec": 6.0,
                },
            },
            "debugfs": null,
        })
    );
    assert_eq!(
        to_json(&lines[lines.len() - 1])["zswap"],
        json!({
            "max_pool_bytes": GIB,
            "max_pool_used_percent": 12.5,
            "written_back_pages": 30,
        })
    );
}

#[test]
fn a_writeback_counter_that_went_backwards_restarts_the_summary_baseline() {
    let (mut session, started) = session_with(options(1, Some(10), 0));
    for (second, written_back) in [(0.0, 50), (1.0, 3), (2.0, 10)] {
        let at = started + seconds(second);
        collect(&mut session, zswap_snapshot(at, 0, written_back), at);
    }

    let lines = session.finish(started + seconds(2.0));

    assert_eq!(
        to_json(&lines[lines.len() - 1])["zswap"]["written_back_pages"],
        7
    );
}

#[test]
fn finish_after_every_sample_is_not_interrupted() {
    let (mut session, started) = session_with(ReportOptions::default());
    session.handle(Action::TuningLoaded(make_tuning_snapshot()), started);
    collect(&mut session, make_snapshot(), started + WARM_UP);

    let summary = to_json(&session.finish(started + WARM_UP)[0]);

    assert_eq!(summary["interrupted"], false);
}

#[test]
fn finish_before_anything_prints_meta_and_an_empty_summary() {
    let (mut session, started) = session_with(ReportOptions::default());

    let lines = session.finish(started);

    assert_eq!(types(&lines), ["meta", "summary"]);
    assert_eq!(to_json(&lines[0])["swap_setup"], Value::Null);
    assert_eq!(
        to_json(&lines[1]),
        json!({
            "type": "summary",
            "samples": 0,
            "collections": 0,
            "elapsed_seconds": 0.0,
            "interrupted": true,
            "ram": null,
            "swap": null,
            "worst_verdict": null,
            "max_pressure": null,
            "max_swap_in_pages_per_sec": null,
            "max_swap_out_pages_per_sec": null,
            "top_swap_growth": [],
            "zswap": null,
            "advice": [],
        })
    );
}

/// A zram that holds 5.6 GiB in 1.5 GiB of RAM in front of a disk partition, and three
/// processes, the smallest swap last.
fn zram_machine_snapshot() -> MemSnapshot {
    let zram = crate::platform::SwapDevice {
        path: "/dev/zram0".into(),
        total: 6 * GIB,
        used: 6 * GIB - GIB / 4,
        priority: 100,
        kind: SwapKind::Zram,
        active: true,
        compressed: Some(CompressedSwap {
            original: 5 * GIB + GIB * 6 / 10,
            ram_used: GIB + GIB / 2,
            disksize: Some(6 * GIB),
            algorithm: Some("zstd".to_string()),
            incompressible: None,
        }),
    };
    let mut disk = make_device("/dev/nvme0n1p1");
    disk.used = 0;
    let mut firefox = make_process(300, "firefox", 512 * 1024 * 1024);
    firefox.rss = GIB;
    firefox.cpu_percent = 12.345;
    firefox.oom_score = Some(800);
    firefox.exe_path = Some("/usr/lib/firefox/firefox".to_string());
    MemSnapshot {
        devices: vec![zram, disk],
        processes: vec![
            make_process(7, "sshd", 0),
            firefox,
            make_process(42, "postgres", 128 * 1024 * 1024),
        ],
        ..make_snapshot()
    }
}

#[test]
fn a_sample_reports_memory_verdict_devices_and_the_top_processes() {
    let (mut session, started) = session_with(options(1, None, 2));
    session.handle(Action::TuningLoaded(make_tuning_snapshot()), started);
    session.handle(
        Action::UpdateBootOrigins(Some(
            [
                (
                    "/dev/nvme0n1p1".into(),
                    BootOrigin::Fstab {
                        line: "UUID=abc none swap sw 0 0".to_string(),
                    },
                ),
                ("/dev/zram0".into(), BootOrigin::ZramGenerator),
            ]
            .into(),
        )),
        started,
    );

    let lines = collect(&mut session, zram_machine_snapshot(), started + WARM_UP);

    assert_eq!(
        to_json(&lines[1]),
        json!({
            "type": "sample",
            "index": 0,
            "elapsed_seconds": 5.0,
            "memory": {
                "ram": {"total_bytes": 16 * GIB, "used_bytes": 8 * GIB, "used_percent": 50.0},
                "ram_available_bytes": null,
                "swap": {"total_bytes": 4 * GIB, "used_bytes": GIB, "used_percent": 25.0},
            },
            "verdict": {"level": "ok", "kind": "activity_unavailable", "minutes_until_swap_full": null},
            "pressure": null,
            "swap_activity": null,
            "biggest_swap_out": null,
            "devices": [
                {
                    "path": "/dev/zram0",
                    "kind": "zram",
                    "active": true,
                    "priority": 100,
                    "total_bytes": 6 * GIB,
                    "used_bytes": 6 * GIB - GIB / 4,
                    "used_percent": 95.83,
                    "boot": {"status": "configured", "origin": "zram_generator", "detail": null},
                    "compressed": {
                        "algorithm": "zstd",
                        "original_bytes": 5 * GIB + GIB * 6 / 10,
                        "ram_used_bytes": GIB + GIB / 2,
                        "disksize_bytes": 6 * GIB,
                        "incompressible_bytes": null,
                        "ratio": 3.73,
                    },
                },
                {
                    "path": "/dev/nvme0n1p1",
                    "kind": "partition",
                    "active": true,
                    "priority": -1,
                    "total_bytes": 4 * GIB,
                    "used_bytes": 0,
                    "used_percent": 0.0,
                    "boot": {"status": "configured", "origin": "fstab", "detail": "UUID=abc none swap sw 0 0"},
                    "compressed": null,
                },
            ],
            "zswap": null,
            "processes": [
                {
                    "pid": 300,
                    "name": "firefox",
                    "user": "user",
                    "swap_bytes": 512 * 1024 * 1024,
                    "rss_bytes": GIB,
                    "swap_growth_bytes_per_sec": null,
                    "cpu_percent": 12.3,
                    "oom_score": 800,
                    "exe_path": "/usr/lib/firefox/firefox",
                },
                {
                    "pid": 42,
                    "name": "postgres",
                    "user": "user",
                    "swap_bytes": 128 * 1024 * 1024,
                    "rss_bytes": 0,
                    "swap_growth_bytes_per_sec": null,
                    "cpu_percent": 0.0,
                    "oom_score": null,
                    "exe_path": null,
                },
            ],
        })
    );
}

#[test]
fn top_zero_lists_no_processes() {
    let (mut session, started) = session_with(options(1, None, 0));

    let lines = collect(&mut session, zram_machine_snapshot(), started + WARM_UP);

    assert_eq!(to_json(&lines[1])["processes"], json!([]));
}

#[rstest]
#[case::lost(None, true, SwapKind::Partition, json!({"status": "lost", "origin": null, "detail": null}))]
#[case::untraced(None, true, SwapKind::Zram, json!({"status": "untraced", "origin": null, "detail": null}))]
#[case::not_listed(None, false, SwapKind::File, json!({"status": "not_listed", "origin": null, "detail": null}))]
#[case::systemd_unit(
    Some(BootOrigin::SystemdUnit { unit: "swapfile.swap".to_string() }),
    true,
    SwapKind::File,
    json!({"status": "configured", "origin": "systemd_unit", "detail": "swapfile.swap"})
)]
fn device_boot_status_names(
    #[case] origin: Option<BootOrigin>,
    #[case] active: bool,
    #[case] kind: SwapKind,
    #[case] expected: Value,
) {
    let (mut session, started) = session_with(ReportOptions::default());
    let origins = origin
        .map(|origin| ("/swap".into(), origin))
        .into_iter()
        .collect();
    session.handle(Action::UpdateBootOrigins(Some(origins)), started);
    let mut device = make_device("/swap");
    device.active = active;
    device.kind = kind;
    let snapshot = MemSnapshot {
        devices: vec![device],
        ..make_snapshot()
    };

    let lines = collect(&mut session, snapshot, started + WARM_UP);

    assert_eq!(to_json(&lines[1])["devices"][0]["boot"], expected);
}

#[test]
fn boot_status_is_unknown_before_the_boot_configuration_is_read() {
    let (mut session, started) = session_with(ReportOptions::default());
    let snapshot = MemSnapshot {
        devices: vec![make_device("/swap")],
        ..make_snapshot()
    };

    let lines = collect(&mut session, snapshot, started + WARM_UP);

    assert_eq!(
        to_json(&lines[1])["devices"][0]["boot"],
        json!({"status": "unknown", "origin": null, "detail": null})
    );
}

#[rstest]
#[case::no_swap(VerdictKind::NoSwapInUse, "no_swap_in_use", None)]
#[case::measuring(VerdictKind::Measuring { swap_used: 1 }, "measuring", None)]
#[case::unavailable(VerdictKind::ActivityUnavailable { swap_used: 1 }, "activity_unavailable", None)]
#[case::idle(VerdictKind::IdleSwap { swap_used: 1, pages_read_back: 0, observed_secs: 60 }, "idle_swap", None)]
#[case::active(VerdictKind::SwapActive, "swap_active", None)]
#[case::stalling(VerdictKind::MemoryStalling, "memory_stalling", None)]
#[case::short(VerdictKind::MemoryShort { swap_in_use: true }, "memory_short", None)]
#[case::exhausting(VerdictKind::Exhausting { minutes: 7 }, "exhausting", Some(7))]
fn verdict_kinds_have_stable_names(
    #[case] kind: VerdictKind,
    #[case] expected_kind: &str,
    #[case] expected_minutes: Option<u64>,
) {
    let line = lines::verdict_line(Verdict {
        level: PressureLevel::High,
        kind,
    });

    assert_eq!(line.level, "high");
    assert_eq!(line.kind, expected_kind);
    assert_eq!(line.minutes_until_swap_full, expected_minutes);
}

#[rstest]
#[case::half(1, 2, 50.0)]
#[case::two_decimals(1, 3, 33.33)]
#[case::empty_whole(5, 0, 0.0)]
fn percent_of_rounds_to_two_decimals(#[case] part: u64, #[case] whole: u64, #[case] expected: f64) {
    assert!((lines::percent_of(part, whole) - expected).abs() < f64::EPSILON);
}

#[test]
fn usage_line_rounds_the_kernel_percentage() {
    let line = lines::usage_line(&SwapInfo::new(3, 1));

    assert_eq!(line.used_percent, 33.33);
}

fn snapshot_with(ram_used: u64, processes: Vec<crate::platform::ProcessRow>) -> MemSnapshot {
    MemSnapshot {
        ram: SwapInfo::new(16 * GIB, ram_used),
        processes,
        ..make_snapshot()
    }
}

#[test]
fn summary_aggregates_every_collection_and_the_processes_whose_swap_grew() {
    let (mut session, started) = session_with(options(1, Some(3), 2));
    let mut restarted_postgres = make_process(42, "postgres", 0);
    restarted_postgres.start_time = 99;
    let collections = [
        snapshot_with(
            4 * GIB,
            vec![
                make_process(42, "postgres", 100),
                make_process(7, "sshd", 50),
                make_process(9, "cron", 10),
            ],
        ),
        snapshot_with(
            12 * GIB,
            vec![
                make_process(42, "postgres", 400),
                make_process(7, "sshd", 20),
                make_process(9, "cron", 310),
            ],
        ),
        snapshot_with(
            8 * GIB,
            vec![
                make_process(42, "postgres", 900),
                make_process(9, "cron", 410),
                restarted_postgres,
            ],
        ),
    ];
    for (second, snapshot) in collections.into_iter().enumerate() {
        let at = started + seconds(f64::from(u32::try_from(second).unwrap()));
        collect(&mut session, snapshot, at);
    }

    let summary = to_json(session.finish(started + seconds(2.5)).last().unwrap());

    assert_eq!(summary["collections"], 3);
    assert_eq!(
        summary["ram"],
        json!({
            "total_bytes": 16 * GIB,
            "min_used_bytes": 4 * GIB,
            "max_used_bytes": 12 * GIB,
            "avg_used_bytes": 8 * GIB,
            "max_used_percent": 75.0,
        })
    );
    assert_eq!(summary["swap"]["max_used_bytes"], GIB);
    assert_eq!(
        summary["worst_verdict"],
        json!({"level": "ok", "kind": "activity_unavailable", "minutes_until_swap_full": null, "elapsed_seconds": 0.0})
    );
    assert_eq!(
        summary["top_swap_growth"],
        json!([
            {"pid": 42, "name": "postgres", "user": "user", "first_swap_bytes": 100, "last_swap_bytes": 900, "growth_bytes": 800},
            {"pid": 9, "name": "cron", "user": "user", "first_swap_bytes": 10, "last_swap_bytes": 410, "growth_bytes": 400},
        ])
    );
}

#[test]
fn summary_keeps_the_worst_verdict_and_when_it_was_first_seen() {
    let mut builder = summary::SummaryBuilder::default();
    let mut state = AppState::new(make_caps(), false);
    let verdict = |level, kind| Verdict { level, kind };

    state.verdict = Some(verdict(PressureLevel::Ok, VerdictKind::NoSwapInUse));
    builder.observe(&state, 1.0);
    state.verdict = Some(verdict(
        PressureLevel::High,
        VerdictKind::Exhausting { minutes: 4 },
    ));
    builder.observe(&state, 2.0);
    state.verdict = Some(verdict(
        PressureLevel::High,
        VerdictKind::MemoryShort { swap_in_use: true },
    ));
    builder.observe(&state, 3.0);
    state.verdict = Some(verdict(PressureLevel::Watch, VerdictKind::SwapActive));
    builder.observe(&state, 4.0);

    let summary = to_json(&builder.line(0, 4.0, false, 10));
    assert_eq!(
        summary["worst_verdict"],
        json!({"level": "high", "kind": "exhausting", "minutes_until_swap_full": 4, "elapsed_seconds": 2.0})
    );
}

/// A writer whose reader is gone, or that fails for another reason.
struct FailingWriter(io::ErrorKind);

impl Write for FailingWriter {
    fn write(&mut self, _bytes: &[u8]) -> io::Result<usize> {
        Err(io::Error::from(self.0))
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

#[test]
fn write_lines_prints_one_json_object_per_line() {
    let (mut session, started) = session_with(ReportOptions::default());
    let lines = session
        .handle(Action::SetError("boom".to_string()), started)
        .lines;
    let mut output = Vec::new();

    assert_eq!(write_lines(&mut output, &lines).unwrap(), Output::Open);

    let text = String::from_utf8(output).unwrap();
    let printed: Vec<&str> = text.lines().collect();
    assert_eq!(printed.len(), 2);
    assert!(printed[0].starts_with(r#"{"type":"meta","schema_version":1,"#));
    assert_eq!(
        printed[1],
        r#"{"type":"error","elapsed_seconds":0.0,"message":"boom"}"#
    );
    assert!(text.ends_with('\n'));
}

#[test]
fn write_lines_treats_a_closed_reader_as_the_end() {
    let (mut session, started) = session_with(ReportOptions::default());
    let lines = session.finish(started);

    let output = write_lines(&mut FailingWriter(io::ErrorKind::BrokenPipe), &lines);

    assert_eq!(output.unwrap(), Output::Closed);
}

#[test]
fn write_lines_reports_other_write_failures() {
    let (mut session, started) = session_with(ReportOptions::default());
    let lines = session.finish(started);

    let output = write_lines(&mut FailingWriter(io::ErrorKind::PermissionDenied), &lines);

    assert_eq!(output.unwrap_err().kind(), io::ErrorKind::PermissionDenied);
}

#[test]
fn started_at_uses_the_wall_clock_given_to_the_session() {
    let started_at = SystemTime::UNIX_EPOCH;
    let mut session = ReportSession::new(
        AppState::new(make_caps(), true),
        ReportOptions::default(),
        None,
        Instant::now(),
        started_at,
    );

    let meta = to_json(&session.finish(Instant::now())[0]);

    assert_eq!(meta["started_at"], "1970-01-01T00:00:00Z");
    assert_eq!(meta["kernel_release"], Value::Null);
    assert_eq!(meta["is_root"], true);
}

#[test]
fn a_real_verdict_replaces_measuring_of_the_same_level() {
    let mut builder = summary::SummaryBuilder::default();
    let mut state = AppState::new(make_caps(), false);
    state.verdict = Some(Verdict {
        level: PressureLevel::Ok,
        kind: VerdictKind::Measuring { swap_used: 1 },
    });
    builder.observe(&state, 0.05);
    state.verdict = Some(Verdict {
        level: PressureLevel::Ok,
        kind: VerdictKind::IdleSwap {
            swap_used: 1,
            pages_read_back: 0,
            observed_secs: 2,
        },
    });
    builder.observe(&state, 2.05);
    state.verdict = Some(Verdict {
        level: PressureLevel::Ok,
        kind: VerdictKind::NoSwapInUse,
    });
    builder.observe(&state, 3.05);

    let summary = to_json(&builder.line(1, 3.05, false, 10));
    assert_eq!(
        summary["worst_verdict"],
        json!({"level": "ok", "kind": "idle_swap", "minutes_until_swap_full": null, "elapsed_seconds": 2.05})
    );
}

#[test]
fn a_failed_collection_gives_no_sample_and_the_next_good_one_does() {
    let (mut session, started) = session_with(ReportOptions::default());
    session.handle(Action::TuningLoaded(make_tuning_snapshot()), started);
    collect(&mut session, make_snapshot(), started + seconds(4.05));

    let failed_at = started + WARM_UP + seconds(0.05);
    let mut lines = session
        .handle(
            Action::SetError("cannot read /proc/swaps".to_string()),
            failed_at,
        )
        .lines;
    lines.extend(session.handle(Action::CollectFinished, failed_at).lines);
    let retried = collect(&mut session, make_snapshot(), started + seconds(6.05));

    assert_eq!(types(&lines), ["error"]);
    assert_eq!(types(&retried), ["sample"]);
    assert_eq!(to_json(&retried[0])["index"], 0);
}

#[test]
fn an_unresolved_user_is_null() {
    let (mut session, started) = session_with(options(1, Some(5), 1));
    let mut nameless = make_process(77, "daemon", 1024);
    nameless.user = String::new();
    let grown = MemSnapshot {
        processes: vec![{
            let mut later = nameless.clone();
            later.swap = 4096;
            later
        }],
        ..make_snapshot()
    };
    collect(
        &mut session,
        MemSnapshot {
            processes: vec![nameless],
            ..make_snapshot()
        },
        started,
    );

    let lines = collect(&mut session, grown, started + WARM_UP);
    let summary = to_json(session.finish(started + WARM_UP).last().unwrap());

    assert_eq!(to_json(&lines[1])["processes"][0]["user"], Value::Null);
    assert_eq!(summary["top_swap_growth"][0]["user"], Value::Null);
}

#[test]
fn max_used_percent_reads_each_collection_against_its_own_total() {
    let mut builder = summary::SummaryBuilder::default();
    let mut state = AppState::new(make_caps(), false);
    let observe =
        |builder: &mut summary::SummaryBuilder, state: &mut AppState, total: u64, used: u64| {
            state.handle_action(Action::UpdateSnapshot(MemSnapshot {
                swap: SwapInfo::new(total, used),
                ..make_snapshot()
            }));
            builder.observe(state, 0.0);
        };

    observe(&mut builder, &mut state, 4 * GIB, 3 * GIB);
    observe(&mut builder, &mut state, 8 * GIB, 4 * GIB);

    let summary = to_json(&builder.line(0, 1.0, false, 10));
    assert_eq!(summary["swap"]["max_used_bytes"], 4 * GIB);
    assert_eq!(summary["swap"]["max_used_percent"], 75.0);
}

#[test]
fn a_pid_reused_under_an_unknown_start_time_starts_its_growth_again() {
    let (mut session, started) = session_with(options(1, Some(5), 10));
    collect(
        &mut session,
        snapshot_with(GIB, vec![make_process(50, "old-job", 100)]),
        started,
    );
    collect(
        &mut session,
        snapshot_with(GIB, vec![make_process(50, "new-job", 1_000)]),
        started + seconds(1.0),
    );
    collect(
        &mut session,
        snapshot_with(GIB, vec![make_process(50, "new-job", 1_500)]),
        started + seconds(2.0),
    );

    let summary = to_json(session.finish(started + seconds(2.5)).last().unwrap());

    assert_eq!(
        summary["top_swap_growth"],
        json!([{"pid": 50, "name": "new-job", "user": "user", "first_swap_bytes": 1_000, "last_swap_bytes": 1_500, "growth_bytes": 500}])
    );
}

#[test]
fn an_exited_process_that_grew_stays_and_one_that_did_not_is_forgotten() {
    let (mut session, started) = session_with(options(1, Some(5), 10));
    collect(
        &mut session,
        snapshot_with(
            GIB,
            vec![make_process(1, "grower", 10), make_process(2, "idle", 10)],
        ),
        started,
    );
    collect(
        &mut session,
        snapshot_with(
            GIB,
            vec![make_process(1, "grower", 90), make_process(2, "idle", 10)],
        ),
        started + seconds(1.0),
    );
    collect(
        &mut session,
        snapshot_with(GIB, vec![]),
        started + seconds(2.0),
    );
    collect(
        &mut session,
        snapshot_with(GIB, vec![make_process(2, "idle", 500)]),
        started + seconds(3.0),
    );

    let summary = to_json(session.finish(started + seconds(3.5)).last().unwrap());

    assert_eq!(
        summary["top_swap_growth"],
        json!([{"pid": 1, "name": "grower", "user": "user", "first_swap_bytes": 10, "last_swap_bytes": 90, "growth_bytes": 80}])
    );
}

#[test]
fn slots_missed_by_failed_collections_are_skipped_not_caught_up() {
    let (mut session, started) = session_with(options(2, Some(10), 0));
    session.handle(Action::TuningLoaded(make_tuning_snapshot()), started);

    let mut printed_at = Vec::new();
    for second in 0..14_u32 {
        let at = started + seconds(f64::from(second) + 0.05);
        let lines = if (5..10).contains(&second) {
            session.handle(Action::SetError("busy".to_string()), at);
            session.handle(Action::CollectFinished, at).lines
        } else {
            collect(&mut session, make_snapshot(), at)
        };
        if types(&lines).contains(&"sample".to_string()) {
            printed_at.push(second);
        }
    }

    assert_eq!(printed_at, [10, 11, 13]);
}

/// Swap on zram only, plus a disk when `with_disk`.
fn swap_snapshot(with_disk: bool) -> MemSnapshot {
    let mut zram = make_device("/dev/zram0");
    zram.kind = SwapKind::Zram;
    let mut devices = vec![zram];
    if with_disk {
        devices.push(make_device("/dev/nvme0n1p1"));
    }
    MemSnapshot {
        devices,
        ..make_snapshot()
    }
}

#[test]
fn summary_keeps_every_rule_seen_with_its_latest_text_in_rule_order() {
    let (mut session, started) = session_with(ReportOptions::default());
    let tuning = |swappiness, page_cluster| {
        let mut tuning = make_tuning_snapshot_with(TunableId::Swappiness, swappiness);
        tuning.set_current(TunableId::PageCluster, page_cluster);
        Action::TuningLoaded(tuning)
    };
    // Only page-cluster applies, then only swappiness, then swappiness with a new value.
    session.handle(tuning("100", 3), started);
    collect(&mut session, swap_snapshot(false), started);
    session.handle(tuning("15", 0), started);
    collect(&mut session, swap_snapshot(true), started);
    session.handle(tuning("20", 0), started);
    collect(&mut session, swap_snapshot(false), started);

    let summary = to_json(session.finish(started).last().unwrap());

    assert_eq!(
        summary["advice"],
        json!([
            {
                "id": "low_swappiness_in_memory_swap",
                "setup": "zram_only",
                "evidence": "vm.swappiness is 20 with zram only",
                "prescription": "vm.swappiness = 180 (Tuning tab: Enter applies, s saves)",
                "cost": "More anonymous memory is swapped so that more page cache stays.",
                "source": "kernel admin-guide/sysctl/vm.rst; 180 is the Pop!_OS zram default (pop-default-settings)",
            },
            {
                "id": "page_cluster_with_zram",
                "setup": "zram_only",
                "evidence": "vm.page-cluster is 3 with zram active",
                "prescription": "vm.page-cluster = 0 (Tuning tab: Enter applies, s saves)",
                "cost": "Swap on disk benefits from readahead, which this turns off too.",
                "source": "kernel admin-guide/sysctl/vm.rst, Pop!_OS zram default (pop-default-settings)",
            },
        ])
    );
}
