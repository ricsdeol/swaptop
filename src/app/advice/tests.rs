use super::*;
use crate::actions::Action;
use crate::app::explain::tests::{activity, zram_state};
use crate::app::test_helpers::*;
use crate::app::verdict::{PSI_SOME_HIGH_PERCENT, SWAP_IN_WATCH_PAGES_PER_SEC};
use crate::platform::{
    MemoryPressure, PressureAverages, SwapInfo, SwapKind, TunableId, TuningSnapshot,
};
use rstest::rstest;

const GIB: u64 = 1024 * 1024 * 1024;
const CMDLINE: &str = "kernel command line: zswap.enabled=1 zswap.compressor=zstd";
const ZSTD_CAVEAT: &str = "If zstd is built as a module the kernel may fall back to its default compressor at boot: check /sys/module/zswap/parameters/compressor after the reboot.";
const REMOVE_ZRAM: &str = "kernel command line: zswap.enabled=1 zswap.compressor=zstd systemd.zram=0, then reboot; systemd.zram=0 turns off every zram-generator device, a zram set up another way has to be removed there";

fn device(path: &str, kind: SwapKind, priority: i16) -> SwapDevice {
    SwapDevice {
        kind,
        priority,
        ..make_device(path)
    }
}

fn zram() -> SwapDevice {
    device("/dev/zram0", SwapKind::Zram, 100)
}

fn disk() -> SwapDevice {
    device("/dev/nvme0n1p1", SwapKind::Partition, -1)
}

fn zswap(enabled: bool) -> Option<ZswapStatus> {
    Some(ZswapStatus {
        enabled,
        compressor: None,
        max_pool_percent: Some(20),
        pool: None,
        stored: None,
        ..ZswapStatus::default()
    })
}

/// 16 GiB of RAM, 8 GiB available, after the first snapshot.
fn machine(devices: Vec<SwapDevice>, zswap: Option<ZswapStatus>) -> AppState {
    let mut state = AppState::new(make_caps(), false);
    let mut snapshot = make_snapshot();
    snapshot.swap = SwapInfo::new(
        devices.iter().map(|device| device.total).sum(),
        devices.iter().map(|device| device.used).sum(),
    );
    snapshot.devices = devices;
    snapshot.zswap = zswap;
    state.handle_action(Action::UpdateSnapshot(snapshot));
    state.current.as_mut().unwrap().available = Some(8 * GIB);
    state
}

/// The full zram of the explanations, with the swap-in rate that makes it hurt.
fn overflowing() -> AppState {
    let mut state = zram_state();
    state.health.activity = Some(activity(SWAP_IN_WATCH_PAGES_PER_SEC, 0.0));
    state
}

fn load_tuning(state: &mut AppState, id: TunableId, value: &str) {
    state.handle_action(Action::TuningLoaded(make_tuning_snapshot_with(id, value)));
}

fn hibernating(state: &mut AppState) {
    let mut snapshot: TuningSnapshot = make_tuning_snapshot();
    snapshot.hibernation = true;
    state.handle_action(Action::TuningLoaded(snapshot));
}

fn rules(state: &AppState) -> Vec<RuleId> {
    advise(state).iter().map(|advice| advice.rule).collect()
}

fn only(state: &AppState, rule: RuleId) -> Advice {
    advise(state)
        .into_iter()
        .find(|advice| advice.rule == rule)
        .unwrap_or_else(|| panic!("no {rule:?} in {:?}", rules(state)))
}

#[rstest]
#[case::no_swap(vec![], false, SwapSetup::NoSwap, "no_swap", "no swap")]
#[case::disk_only(vec![disk()], false, SwapSetup::DiskOnly, "disk_only", "disk only")]
#[case::zswap_disk(vec![disk()], true, SwapSetup::ZswapDisk, "zswap_disk", "zswap + disk")]
#[case::zram_only(vec![zram()], false, SwapSetup::ZramOnly, "zram_only", "zram only")]
#[case::zram_disk(vec![zram(), disk()], false, SwapSetup::ZramDisk, "zram_disk", "zram + disk")]
#[case::zram_zswap(vec![zram(), disk()], true, SwapSetup::ZramZswap, "zram_zswap", "zram + zswap")]
fn the_six_setups(
    #[case] devices: Vec<SwapDevice>,
    #[case] enabled: bool,
    #[case] expected: SwapSetup,
    #[case] id: &str,
    #[case] label: &str,
) {
    let setup = classify_swap_setup(&devices, zswap(enabled).as_ref());

    assert_eq!(setup, expected);
    assert_eq!((setup.id(), setup.label()), (id, label));
}

#[test]
fn inactive_devices_do_not_count() {
    let mut inactive = disk();
    inactive.active = false;

    assert_eq!(classify_swap_setup(&[inactive], None), SwapSetup::NoSwap);
}

#[test]
fn rule_ids_are_snake_case() {
    let ids = [
        RuleId::ZramFullOverDisk,
        RuleId::ZramWithZswap,
        RuleId::DiskWithoutZswap,
        RuleId::NoSwapUnderPressure,
        RuleId::LowSwappinessInMemorySwap,
        RuleId::PageClusterWithZram,
        RuleId::HighSwappinessDiskOnly,
    ]
    .map(RuleId::id);

    assert_eq!(
        ids,
        [
            "zram_full_over_disk",
            "zram_with_zswap",
            "disk_without_zswap",
            "no_swap_under_pressure",
            "low_swappiness_in_memory_swap",
            "page_cluster_with_zram",
            "high_swappiness_disk_only",
        ]
    );
}

#[test]
fn nothing_is_advised_before_the_first_snapshot() {
    let mut state = AppState::new(make_caps(), false);
    load_tuning(&mut state, TunableId::Swappiness, "200");

    assert_eq!(advise(&state), []);
}

#[test]
fn the_full_zram_over_a_disk() {
    assert_eq!(
        advise(&overflowing()),
        [Advice {
            rule: RuleId::ZramFullOverDisk,
            headline: "Replace the full zram with zswap (zstd)".to_string(),
            evidence: "/dev/zram0 100% full, /dev/nvme0n1p1 holds 20 GiB, swap-in 10 pages/s"
                .to_string(),
            prescription: format!("{REMOVE_ZRAM}; or in zram-generator.conf: zram-size = ram / 2"),
            cost: format!(
                "CPU time, and pages pushed out of the pool still reach the disk. {ZSTD_CAVEAT}"
            ),
            source: "kernel admin-guide/mm/zswap.rst, zram-generator.conf(5)",
            suggestion: None,
        }]
    );
}

#[rstest]
#[case::grow_only(None, 7 * GIB, Some("in zram-generator.conf: zram-size = ram / 2"))]
#[case::zswap_only(zswap(false), 8 * GIB, Some(REMOVE_ZRAM))]
#[case::neither(None, 8 * GIB, None)]
fn the_full_zram_offers_only_what_applies(
    #[case] kernel_zswap: Option<ZswapStatus>,
    #[case] disksize: u64,
    #[case] expected: Option<&str>,
) {
    let mut state = overflowing();
    state.zswap = kernel_zswap;
    if let Some(compressed) = &mut state.devices[0].compressed {
        compressed.disksize = Some(disksize);
    }

    let prescription = advise(&state).pop().map(|advice| advice.prescription);

    assert_eq!(prescription.as_deref(), expected);
}

#[test]
fn the_full_zram_needs_swap_in_and_pages_on_the_disk() {
    let mut calm = overflowing();
    calm.health.activity = Some(activity(SWAP_IN_WATCH_PAGES_PER_SEC - 0.1, 0.0));
    let mut untouched_disk = overflowing();
    untouched_disk.devices[1].used = 0;
    let mut roomy_zram = overflowing();
    roomy_zram.devices[0].used = roomy_zram.devices[0].total / 100 * 94;

    for state in [calm, untouched_disk, roomy_zram] {
        assert_eq!(rules(&state), []);
    }
}

#[test]
fn zram_under_zswap_with_a_disk() {
    let state = machine(vec![zram(), disk()], zswap(true));

    let advice = only(&state, RuleId::ZramWithZswap);

    assert_eq!(advice.headline, "Remove zram, keep zswap");
    assert_eq!(advice.evidence, "zswap enabled with /dev/zram0 active");
    assert_eq!(advice.prescription, REMOVE_ZRAM);
    assert_eq!(
        advice.cost,
        format!("Pages pushed out of the zswap pool go to the disk. {ZSTD_CAVEAT}")
    );
    assert_eq!(advice.source, "kernel admin-guide/mm/zswap.rst");
}

#[test]
fn zram_under_zswap_without_a_disk() {
    let mut state = machine(vec![zram()], zswap(true));
    hibernating(&mut state);

    let advice = only(&state, RuleId::ZramWithZswap);

    assert_eq!(advice.headline, "Turn zswap off (zswap.enabled=0)");
    assert_eq!(advice.prescription, "kernel command line: zswap.enabled=0");
    assert_eq!(
        advice.cost,
        "Without the pool in front, pages go straight to zram, which compresses them once."
    );
}

#[test]
fn a_disk_without_zswap() {
    let state = machine(vec![disk()], zswap(false));

    assert_eq!(
        advise(&state),
        [Advice {
            rule: RuleId::DiskWithoutZswap,
            headline: "Turn zswap on (zstd)".to_string(),
            evidence: "zswap off, /dev/nvme0n1p1 holds 1 GiB of 4 GiB".to_string(),
            prescription: CMDLINE.to_string(),
            cost: format!("CPU time to compress and decompress. {ZSTD_CAVEAT}"),
            source: "kernel admin-guide/mm/zswap.rst",
            suggestion: None,
        }]
    );
}

#[test]
fn a_kernel_without_zswap_is_not_told_to_turn_it_on() {
    assert_eq!(rules(&machine(vec![disk()], None)), []);
}

#[test]
fn hibernation_keeps_the_disk_swap() {
    let mut full_zram = overflowing();
    hibernating(&mut full_zram);
    let mut both = machine(vec![zram(), disk()], zswap(true));
    hibernating(&mut both);
    let mut plain_disk = machine(vec![disk()], zswap(false));
    hibernating(&mut plain_disk);

    for (state, rule) in [
        (full_zram, RuleId::ZramFullOverDisk),
        (both, RuleId::ZramWithZswap),
        (plain_disk, RuleId::DiskWithoutZswap),
    ] {
        let ram = crate::format::format_bytes(state.current.as_ref().unwrap().ram.total);
        let expected = format!(
            " resume= is set (hibernation): keep the disk swap, it has to fit the RAM ({ram})."
        );
        assert!(only(&state, rule).cost.ends_with(&expected), "{rule:?}");
    }
}

fn starved(available: u64) -> AppState {
    let mut state = machine(vec![], zswap(false));
    state.current.as_mut().unwrap().ram = SwapInfo::new(20 * GIB, 0);
    state.current.as_mut().unwrap().available = Some(available);
    state
}

#[test]
fn no_swap_with_little_ram_available() {
    assert_eq!(
        advise(&starved(GIB)),
        [Advice {
            rule: RuleId::NoSwapUnderPressure,
            headline: "Create a swap file of 8 GiB".to_string(),
            evidence: "1 GiB of 20 GiB RAM available".to_string(),
            prescription: format!(
                "Devices tab, key n (root): create a swap file of 8 GiB; {CMDLINE}"
            ),
            cost: format!("Disk space, and a disk is much slower than RAM. {ZSTD_CAVEAT}"),
            source: "swaptop wizard size suggestion, kernel admin-guide/mm/zswap.rst",
            suggestion: None,
        }]
    );
}

#[rstest]
#[case::at_the_low_line(2 * GIB, false)]
#[case::just_below(2 * GIB - 1, true)]
fn low_available_ram_is_below_a_tenth(#[case] available: u64, #[case] advised: bool) {
    assert_eq!(!rules(&starved(available)).is_empty(), advised);
}

#[rstest]
#[case::high(PSI_SOME_HIGH_PERCENT, true)]
#[case::watch(PSI_SOME_HIGH_PERCENT - 0.1, false)]
fn no_swap_under_high_pressure(#[case] some: f64, #[case] advised: bool) {
    let mut state = machine(vec![], None);
    let averages = |avg10| PressureAverages {
        avg10,
        avg60: 0.0,
        avg300: 0.0,
    };
    state.health.pressure = Some(MemoryPressure {
        some: averages(some),
        full: averages(1.0),
    });

    let advice = advise(&state);

    assert_eq!(!advice.is_empty(), advised);
    if let Some(advice) = advice.first() {
        assert_eq!(advice.evidence, "memory PSI some 20.0%, full 1.0% (avg10)");
        assert_eq!(
            advice.prescription,
            "Devices tab, key n (root): create a swap file of 8 GiB"
        );
        assert_eq!(
            advice.cost,
            "Disk space, and a disk is much slower than RAM."
        );
    }
}

#[rstest]
#[case::zram_only(vec![zram()], false, 180)]
#[case::zram_and_disk(vec![zram(), disk()], false, 100)]
#[case::zswap_and_disk(vec![disk()], true, 100)]
fn low_swappiness_with_swap_in_ram(
    #[case] devices: Vec<SwapDevice>,
    #[case] enabled: bool,
    #[case] value: i64,
) {
    let mut state = machine(devices, zswap(enabled));
    load_tuning(&mut state, TunableId::Swappiness, "15");

    let advice = only(&state, RuleId::LowSwappinessInMemorySwap);

    assert_eq!(advice.headline, format!("Raise vm.swappiness to {value}"));
    assert_eq!(
        advice.prescription,
        format!("vm.swappiness = {value} (Tuning tab: Enter applies, s saves)")
    );
    assert_eq!(
        advice.suggestion,
        Some(TunableChange {
            id: TunableId::Swappiness,
            value
        })
    );
}

#[test]
fn the_low_swappiness_text() {
    let mut state = machine(vec![zram()], None);
    load_tuning(&mut state, TunableId::Swappiness, "15");

    let advice = only(&state, RuleId::LowSwappinessInMemorySwap);

    assert_eq!(advice.evidence, "vm.swappiness is 15 with zram only");
    assert_eq!(
        advice.cost,
        "More anonymous memory is swapped so that more page cache stays."
    );
    assert_eq!(
        advice.source,
        "kernel admin-guide/sysctl/vm.rst; 180 is the Pop!_OS zram default (pop-default-settings)"
    );
}

#[rstest]
#[case::below("59", true)]
#[case::at("60", false)]
fn swappiness_is_low_below_sixty(#[case] value: &str, #[case] advised: bool) {
    let mut state = machine(vec![zram()], None);
    load_tuning(&mut state, TunableId::Swappiness, value);

    assert_eq!(
        rules(&state).contains(&RuleId::LowSwappinessInMemorySwap),
        advised
    );
}

#[test]
fn page_cluster_with_a_zram() {
    let mut state = machine(vec![zram()], None);
    load_tuning(&mut state, TunableId::PageCluster, "3");

    assert_eq!(
        advise(&state),
        [Advice {
            rule: RuleId::PageClusterWithZram,
            headline: "Set vm.page-cluster to 0".to_string(),
            evidence: "vm.page-cluster is 3 with zram active".to_string(),
            prescription: "vm.page-cluster = 0 (Tuning tab: Enter applies, s saves)".to_string(),
            cost: "Swap on disk benefits from readahead, which this turns off too.".to_string(),
            source: "kernel admin-guide/sysctl/vm.rst, Pop!_OS zram default (pop-default-settings)",
            suggestion: Some(TunableChange {
                id: TunableId::PageCluster,
                value: 0
            }),
        }]
    );
}

#[test]
fn page_cluster_zero_or_no_zram_is_fine() {
    let mut zero = machine(vec![zram()], None);
    load_tuning(&mut zero, TunableId::PageCluster, "0");
    let mut no_zram = machine(vec![disk()], None);
    load_tuning(&mut no_zram, TunableId::PageCluster, "3");

    assert_eq!(rules(&zero), []);
    assert_eq!(rules(&no_zram), []);
}

#[rstest]
#[case::above("101", true)]
#[case::at("100", false)]
fn swappiness_above_a_hundred_with_disk_only(#[case] value: &str, #[case] advised: bool) {
    let mut state = machine(vec![disk()], None);
    load_tuning(&mut state, TunableId::Swappiness, value);

    let advice = advise(&state);

    assert_eq!(!advice.is_empty(), advised);
    if let Some(advice) = advice.first() {
        assert_eq!(advice.rule, RuleId::HighSwappinessDiskOnly);
        assert_eq!(advice.headline, "Lower vm.swappiness to 60");
        assert_eq!(
            advice.evidence,
            "vm.swappiness is 101 with swap on disk only"
        );
        assert_eq!(
            advice.cost,
            "Less swapping means less page cache under memory pressure."
        );
        assert_eq!(advice.source, "kernel admin-guide/sysctl/vm.rst");
    }
}

#[test]
fn swappiness_is_left_alone_without_swap() {
    let mut state = machine(vec![], zswap(true));
    load_tuning(&mut state, TunableId::Swappiness, "15");

    assert_eq!(rules(&state), []);
}

#[test]
fn swappiness_is_not_raised_while_a_full_zram_overflows_to_disk() {
    let mut state = overflowing();
    load_tuning(&mut state, TunableId::Swappiness, "15");

    assert!(!rules(&state).contains(&RuleId::LowSwappinessInMemorySwap));
}

#[test]
fn zswap_on_silences_the_disk_only_rules() {
    let mut state = machine(vec![disk()], zswap(true));
    load_tuning(&mut state, TunableId::Swappiness, "101");

    assert_eq!(rules(&state), []);
}

#[test]
fn pressure_with_swap_active_asks_for_no_swap_file() {
    let mut state = starved(GIB);
    state.devices = vec![disk()];

    assert!(!rules(&state).contains(&RuleId::NoSwapUnderPressure));
}

#[test]
fn hibernation_asks_for_a_swap_file_that_fits_the_ram() {
    let mut state = machine(vec![], zswap(true));
    state.current.as_mut().unwrap().available = Some(GIB);
    hibernating(&mut state);

    let advice = only(&state, RuleId::NoSwapUnderPressure);

    assert_eq!(advice.headline, "Create a swap file of 16 GiB");
    assert_eq!(
        advice.prescription,
        "Devices tab, key n (root): create a swap file of 16 GiB (type this size, the wizard suggests less)"
    );
    assert!(
        advice
            .cost
            .ends_with("resume= is set (hibernation): the swap has to fit the RAM (16 GiB)."),
        "{}",
        advice.cost
    );
}

#[test]
fn a_zram_below_the_disk_in_priority_is_never_told_it_overflows() {
    let mut state = overflowing();
    for device in &mut state.devices {
        device.priority = if device.kind == SwapKind::Zram {
            -2
        } else {
            10
        };
    }

    assert!(!rules(&state).contains(&RuleId::ZramFullOverDisk));
}
