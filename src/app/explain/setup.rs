//! The `i` popover of the swap setup block: how swap is arranged and what the rules say about
//! it, never more than that.

use super::{
    Assessment, CONFUSING_TERMS, Explanation, HOW_IT_ADDS_UP, RIGHT_NOW, SOURCES, Section,
    WHAT_IT_IS, WHAT_TO_DO,
};
use crate::app::verdict::PressureLevel;
use crate::app::{AppState, SwapSetup, advise, classify_swap_setup};
use crate::format::format_bytes;
use crate::platform::SwapKind;

const TITLE: &str = "Swap setup";

fn arrangement(setup: SwapSetup) -> &'static str {
    match setup {
        SwapSetup::NoSwap => "No swap device is active.",
        SwapSetup::DiskOnly => "Swap is on disk only.",
        SwapSetup::ZswapDisk => {
            "zswap keeps a compressed pool in RAM in front of the swap on disk."
        }
        SwapSetup::ZramOnly => "Swap is on zram only: compressed pages in RAM, nothing on disk.",
        SwapSetup::ZramDisk => "Swap is on zram with a disk behind it.",
        SwapSetup::ZramZswap => "zswap is on in front of swap that includes zram.",
    }
}

pub(super) fn explain_setup(state: &AppState) -> Explanation {
    let Some(current) = &state.current else {
        return super::waiting(TITLE);
    };
    let setup = classify_swap_setup(&state.devices, state.zswap.as_ref());
    let advices = advise(state);

    let mut numbers: Vec<String> = state
        .devices
        .iter()
        .filter(|device| device.active)
        .map(|device| {
            format!(
                "{}: {}, priority {}, {} of {} used.",
                device.path.display(),
                if device.kind == SwapKind::Zram {
                    "zram"
                } else {
                    "disk"
                },
                device.priority,
                format_bytes(device.used),
                format_bytes(device.total)
            )
        })
        .collect();
    if let Some(zswap) = &state.zswap {
        let switch = if zswap.enabled { "on" } else { "off" };
        numbers.push(format!("zswap is {switch}."));
    }
    numbers.push(format!("RAM: {}.", format_bytes(current.ram.total)));

    let assessment = match advices.len() {
        0 => Assessment::ok("No change suggested."),
        count => Assessment::new(
            PressureLevel::Watch,
            format!("Changes suggested: {count}. swaptop applies none of them on its own."),
        ),
    };
    let evidence = advices
        .iter()
        .map(|advice| format!("{}: {}.", advice.headline, advice.evidence))
        .collect();
    let steps = advices
        .iter()
        .map(|advice| {
            format!(
                "{}: {}. Cost: {}",
                advice.headline, advice.prescription, advice.cost
            )
        })
        .collect();
    let mut sources = vec![
        "Devices: /proc/swaps. zswap: /sys/module/zswap/parameters/enabled. Settings: \
             /proc/sys/vm/*. Pressure: /proc/pressure/memory. Swap-in: /proc/vmstat. RAM: \
             MemTotal and MemAvailable in /proc/meminfo. Hibernation: resume= in /proc/cmdline."
            .to_string(),
    ];
    sources.extend(
        advices
            .iter()
            .map(|advice| format!("{}: {}.", advice.headline, advice.source)),
    );

    Explanation {
        title: format!("{TITLE}: {}", setup.label()),
        summary: vec![arrangement(setup).to_string()],
        assessment,
        sections: vec![
            Section::new(WHAT_IT_IS, vec![
                "How the active swap devices and zswap are arranged, and the changes swaptop's rules suggest for it.".to_string(),
            ]),
            Section::new(HOW_IT_ADDS_UP, numbers),
            Section::new(RIGHT_NOW, evidence),
            Section::new(CONFUSING_TERMS, terms(state)),
            Section::new(WHAT_TO_DO, steps),
            Section::new(SOURCES, sources),
        ],
    }
}

fn terms(state: &AppState) -> Vec<String> {
    let priorities = |zram: bool| {
        state
            .devices
            .iter()
            .filter(move |device| device.active && (device.kind == SwapKind::Zram) == zram)
            .map(|device| device.priority)
    };
    let zram_above_disk = priorities(true)
        .max()
        .zip(priorities(false).max())
        .is_some_and(|(zram, disk)| zram > disk);
    let mut terms = vec![
        "Priority: the kernel fills the device with the higher priority first, and only then the next. Devices with the same priority take turns.".to_string(),
    ];
    if zram_above_disk {
        terms.push("LRU inversion: once a zram above a disk is full, old pages stay in zram and newer ones go to the slower disk.".to_string());
    }
    terms.push("zswap is a cache in front of a swap device and can write pages out to it. zram is a swap device that lives in RAM.".to_string());
    terms
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::test_helpers::make_zram_tuning_state;

    #[test]
    fn lru_inversion_is_only_a_term_with_a_zram_and_a_disk() {
        let explanation = explain_setup(&make_zram_tuning_state());

        assert!(
            !section(&explanation, CONFUSING_TERMS)
                .iter()
                .any(|term| term.starts_with("LRU"))
        );
    }

    #[test]
    fn lru_inversion_needs_the_zram_above_the_disk() {
        let mut state = make_zram_tuning_state();
        let mut disk = state.devices[0].clone();
        disk.kind = SwapKind::Partition;
        disk.priority = state.devices[0].priority + 1;
        state.devices.push(disk);
        let has_term = |state: &AppState| {
            section(&explain_setup(state), CONFUSING_TERMS)
                .iter()
                .any(|term| term.starts_with("LRU"))
        };

        assert!(!has_term(&state));
        state.devices[1].priority = state.devices[0].priority - 1;
        assert!(has_term(&state));
    }

    fn section<'a>(explanation: &'a Explanation, heading: &str) -> &'a [String] {
        explanation
            .sections
            .iter()
            .find(|section| section.heading == heading)
            .map_or(&[], |section| section.paragraphs.as_slice())
    }

    #[test]
    fn the_sections_come_in_the_fixed_order_and_say_what_the_rules_say() {
        let explanation = explain_setup(&make_zram_tuning_state());

        assert_eq!(explanation.title, "Swap setup: zram only");
        let headings: Vec<_> = explanation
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
        assert_eq!(
            section(&explanation, RIGHT_NOW),
            ["Raise vm.swappiness to 180: vm.swappiness is 15 with zram only."]
        );
        assert_eq!(
            section(&explanation, WHAT_TO_DO),
            [
                "Raise vm.swappiness to 180: vm.swappiness = 180 (Tuning tab: Enter applies, s saves). \
                 Cost: More anonymous memory is swapped so that more page cache stays."
            ]
        );
    }

    #[test]
    fn the_sources_name_everything_the_rules_read() {
        let explanation = explain_setup(&make_zram_tuning_state());

        assert_eq!(
            section(&explanation, SOURCES)[0],
            "Devices: /proc/swaps. zswap: /sys/module/zswap/parameters/enabled. \
             Settings: /proc/sys/vm/*. Pressure: /proc/pressure/memory. Swap-in: /proc/vmstat. \
             RAM: MemTotal and MemAvailable in /proc/meminfo. Hibernation: resume= in \
             /proc/cmdline."
        );
    }

    #[test]
    fn waits_for_the_first_reading() {
        let state = AppState::new(crate::app::test_helpers::make_caps(), false);

        assert!(explain_setup(&state).sections.is_empty());
    }
}
