//! The swap size to start from: the wizard suggests it and the swap advice prescribes it.

use crate::format::format_bytes;
use crate::platform::required_space;

const GIB: u64 = 1024 * 1024 * 1024;
const SMALL_MACHINE_RAM: u64 = 2 * GIB;
const MEDIUM_MACHINE_RAM: u64 = 8 * GIB;
const MAX_OVERFLOW_ON_ZRAM: u64 = 4 * GIB;
const MAX_SPIKE_BUFFER: u64 = 16 * GIB;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SizeSuggestion {
    /// Whole GiB, or zero when not even one fits.
    pub bytes: u64,
    pub reason: String,
}

/// A size to start from, in whole GiB: with a zram only the overflow needs room, a small
/// machine wants twice its RAM, and a big one a quarter of it. The free space has the last word.
pub fn suggest_size(ram: u64, has_zram: bool, free_bytes: Option<u64>) -> SizeSuggestion {
    let (wanted, reason) = if has_zram {
        let size = (ram / 4).clamp(GIB, MAX_OVERFLOW_ON_ZRAM);
        (
            size,
            "zram present: {size} is enough for overflow".to_string(),
        )
    } else if ram <= SMALL_MACHINE_RAM {
        (
            ram * 2,
            "twice the RAM, as a small machine needs".to_string(),
        )
    } else if ram <= MEDIUM_MACHINE_RAM {
        (ram, "as much as the RAM".to_string())
    } else {
        (
            (ram / 4).clamp(MEDIUM_MACHINE_RAM, MAX_SPIKE_BUFFER),
            "a quarter of it covers spikes, hibernation needs the whole RAM".to_string(),
        )
    };
    let whole_gib = wanted.max(GIB).div_ceil(GIB) * GIB;
    let ram_text = format_bytes(ram);
    let fitting = free_bytes
        .filter(|free| required_space(whole_gib) > *free)
        .map(|free| (free - free / 11) / GIB * GIB);
    match fitting {
        Some(bytes) => SizeSuggestion {
            bytes,
            reason: format!(
                "RAM {ram_text}: {} fit in {} free",
                if bytes == 0 {
                    "no whole GiB".to_string()
                } else {
                    format_bytes(bytes)
                },
                format_bytes(free_bytes.unwrap_or_default())
            ),
        },
        None => SizeSuggestion {
            bytes: whole_gib,
            reason: format!(
                "RAM {ram_text}, {}",
                reason.replace("{size}", &format_bytes(whole_gib))
            ),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rstest::rstest;

    const MIB: u64 = 1024 * 1024;

    #[rstest]
    #[case::with_zram(30 * GIB, true, None, 4 * GIB)]
    #[case::with_zram_on_a_small_machine(2 * GIB, true, None, GIB)]
    #[case::tiny_ram(GIB, false, None, 2 * GIB)]
    #[case::small_ram_is_doubled(2 * GIB, false, None, 4 * GIB)]
    #[case::medium_ram_matches(8 * GIB, false, None, 8 * GIB)]
    #[case::big_ram_gets_a_quarter(30 * GIB, false, None, 8 * GIB)]
    #[case::just_past_medium_does_not_shrink(9 * GIB, false, None, 8 * GIB)]
    #[case::huge_ram_is_capped(256 * GIB, false, None, 16 * GIB)]
    #[case::odd_ram_rounds_up_to_whole_gib(3 * GIB / 2, false, None, 3 * GIB)]
    #[case::free_space_has_the_last_word(30 * GIB, false, Some(5 * GIB), 4 * GIB)]
    #[case::free_space_too_small_for_a_gib(30 * GIB, false, Some(GIB), 0)]
    #[case::plenty_of_room_changes_nothing(30 * GIB, false, Some(100 * GIB), 8 * GIB)]
    fn the_suggestion_follows_ram_zram_and_room(
        #[case] ram: u64,
        #[case] has_zram: bool,
        #[case] free: Option<u64>,
        #[case] expected: u64,
    ) {
        assert_eq!(suggest_size(ram, has_zram, free).bytes, expected);
    }

    #[test]
    fn a_suggestion_always_fits_what_it_was_given() {
        for free in [GIB, 2 * GIB, 3 * GIB + 1, 5 * GIB, 100 * GIB] {
            let suggestion = suggest_size(30 * GIB, false, Some(free));
            assert!(required_space(suggestion.bytes) <= free, "free {free}");
        }
    }

    #[test]
    fn the_reason_names_the_ram_and_why() {
        assert_eq!(
            suggest_size(30 * GIB, true, None).reason,
            "RAM 30 GiB, zram present: 4 GiB is enough for overflow"
        );
        assert_eq!(
            suggest_size(30 * GIB, false, Some(2 * GIB)).reason,
            "RAM 30 GiB: 1 GiB fit in 2 GiB free"
        );
        assert_eq!(
            suggest_size(30 * GIB, false, Some(MIB)).reason,
            "RAM 30 GiB: no whole GiB fit in 1 MiB free"
        );
    }
}
