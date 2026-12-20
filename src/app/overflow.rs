use crate::platform::SwapDevice;

/// Usage at which the kernel is treated as about to skip a device for the next one.
pub(crate) const FULL_PERCENT: u64 = 95;

/// Some swap areas of the top priority are full, so their share of the new pages goes elsewhere.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Overflow<'a> {
    /// The full devices of the top priority.
    pub full: Vec<&'a SwapDevice>,
    /// Where the new pages go instead: the top priority devices with room, or else the best
    /// lower priority tier that still has room. Never empty.
    pub next: Vec<&'a SwapDevice>,
}

impl Overflow<'_> {
    pub fn is_full(&self, device: &SwapDevice) -> bool {
        self.full.iter().any(|full| full.path == device.path)
    }

    pub fn takes_overflow(&self, device: &SwapDevice) -> bool {
        self.next.iter().any(|next| next.path == device.path)
    }
}

/// The kernel fills active swap areas from the highest priority down, and equal priorities
/// take turns, skipping the full ones. So a full device of the top priority hands its share
/// to the rest of that tier, and when the whole tier is full, to the best lower priority tier
/// that still has room.
pub fn find_overflow(devices: &[SwapDevice]) -> Option<Overflow<'_>> {
    let active = || devices.iter().filter(|device| device.active);
    let top_priority = active().map(|device| device.priority).max()?;
    let (full, with_room): (Vec<_>, Vec<_>) = active()
        .filter(|device| device.priority == top_priority)
        .partition(|device| is_full(device));
    if full.is_empty() {
        return None;
    }
    let next = if with_room.is_empty() {
        let lower_with_room =
            || active().filter(|device| device.priority < top_priority && !is_full(device));
        let lower_priority = lower_with_room().map(|device| device.priority).max()?;
        lower_with_room()
            .filter(|device| device.priority == lower_priority)
            .collect()
    } else {
        with_room
    };
    Some(Overflow { full, next })
}

pub(crate) fn is_full(device: &SwapDevice) -> bool {
    device.total > 0
        && u128::from(device.used) * 100 >= u128::from(device.total) * u128::from(FULL_PERCENT)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::platform::SwapKind;
    use rstest::rstest;

    fn device(path: &str, used_percent: u64, priority: i16, active: bool) -> SwapDevice {
        SwapDevice {
            path: path.into(),
            total: 1000,
            used: used_percent * 10,
            priority,
            kind: SwapKind::Partition,
            active,
            compressed: None,
        }
    }

    fn overflow_paths(devices: &[SwapDevice]) -> Option<(Vec<String>, Vec<String>)> {
        let paths = |devices: &[&SwapDevice]| {
            devices
                .iter()
                .map(|device| device.path.display().to_string())
                .collect::<Vec<_>>()
        };
        find_overflow(devices).map(|overflow| (paths(&overflow.full), paths(&overflow.next)))
    }

    fn paths(names: &[&str]) -> Vec<String> {
        names.iter().map(ToString::to_string).collect()
    }

    #[test]
    fn a_full_top_priority_device_spills_to_the_next_priority() {
        let devices = [
            device("/dev/zram0", 100, 100, true),
            device("/dev/nvme0n1p1", 38, -1, true),
        ];

        assert_eq!(
            overflow_paths(&devices),
            Some((paths(&["/dev/zram0"]), paths(&["/dev/nvme0n1p1"])))
        );
    }

    #[rstest]
    #[case::at_the_threshold(95, true)]
    #[case::just_below(94, false)]
    fn the_threshold_is_ninety_five_percent(#[case] used_percent: u64, #[case] spills: bool) {
        let devices = [
            device("/dev/zram0", used_percent, 100, true),
            device("/swapfile", 0, -2, true),
        ];

        assert_eq!(find_overflow(&devices).is_some(), spills);
    }

    #[test]
    fn nothing_spills_when_there_is_nowhere_to_go() {
        let inactive_lower = [
            device("/dev/zram0", 100, 100, true),
            device("/swapfile", 0, -2, false),
        ];
        let alone = [device("/dev/zram0", 100, 100, true)];
        let whole_tier_full = [
            device("/dev/zram0", 100, 100, true),
            device("/dev/zram1", 100, 100, true),
        ];

        assert_eq!(find_overflow(&inactive_lower), None);
        assert_eq!(find_overflow(&alone), None);
        assert_eq!(find_overflow(&whole_tier_full), None);
    }

    #[test]
    fn only_the_highest_priority_tier_counts() {
        let devices = [
            device("/dev/zram0", 10, 100, true),
            device("/swapfile", 100, -2, true),
        ];

        assert_eq!(find_overflow(&devices), None);
    }

    #[test]
    fn a_full_device_in_a_tied_top_tier_hands_its_share_to_the_rest_of_the_tier() {
        let devices = [
            device("/disk", 10, 100, true),
            device("/dev/zram0", 100, 100, true),
            device("/swapfile", 0, -2, true),
        ];

        assert_eq!(
            overflow_paths(&devices),
            Some((paths(&["/dev/zram0"]), paths(&["/disk"])))
        );
    }

    #[test]
    fn a_fully_full_tied_top_tier_spills_to_the_lower_tier() {
        let devices = [
            device("/dev/zram0", 100, 100, true),
            device("/dev/zram1", 99, 100, true),
            device("/swapfile", 0, -2, true),
        ];

        assert_eq!(
            overflow_paths(&devices),
            Some((paths(&["/dev/zram0", "/dev/zram1"]), paths(&["/swapfile"])))
        );
    }

    #[test]
    fn every_device_of_a_tied_lower_tier_takes_the_overflow() {
        let devices = [
            device("/dev/zram0", 100, 100, true),
            device("/slow", 0, -3, true),
            device("/fast", 0, 10, true),
            device("/fast2", 50, 10, true),
        ];

        assert_eq!(
            overflow_paths(&devices),
            Some((paths(&["/dev/zram0"]), paths(&["/fast", "/fast2"])))
        );
    }

    #[test]
    fn a_full_lower_tier_is_skipped_for_the_next_one_with_room() {
        let devices = [
            device("/dev/zram0", 100, 100, true),
            device("/full_swap", 100, 10, true),
            device("/roomy", 0, 5, true),
            device("/roomy_too", 100, 5, true),
        ];

        assert_eq!(
            overflow_paths(&devices),
            Some((paths(&["/dev/zram0"]), paths(&["/roomy"])))
        );
    }

    #[test]
    fn nothing_spills_when_every_lower_device_is_full_too() {
        let devices = [
            device("/dev/zram0", 100, 100, true),
            device("/swapfile", 100, -2, true),
        ];

        assert_eq!(find_overflow(&devices), None);
    }

    #[test]
    fn inactive_devices_and_empty_lists_never_spill() {
        let inactive_top = [
            device("/dev/zram0", 100, 100, false),
            device("/swapfile", 0, -2, true),
        ];

        assert_eq!(find_overflow(&inactive_top), None);
        assert_eq!(find_overflow(&[]), None);
    }

    #[test]
    fn a_device_without_size_is_not_full() {
        let mut empty = device("/dev/zram0", 0, 100, true);
        empty.total = 0;
        let devices = [empty, device("/swapfile", 0, -2, true)];

        assert_eq!(find_overflow(&devices), None);
    }

    #[test]
    fn the_overflow_knows_which_devices_it_involves() {
        let devices = [
            device("/dev/zram0", 100, 100, true),
            device("/swapfile", 0, -2, true),
        ];

        let overflow = find_overflow(&devices).unwrap();

        assert!(overflow.is_full(&devices[0]) && !overflow.is_full(&devices[1]));
        assert!(overflow.takes_overflow(&devices[1]) && !overflow.takes_overflow(&devices[0]));
    }
}
