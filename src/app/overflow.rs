use crate::platform::SwapDevice;

/// Usage at which the kernel is treated as about to skip a device for the next one.
const FULL_PERCENT: u64 = 95;

/// The swap area new pages prefer is full, so they go to a slower one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Overflow<'a> {
    pub full: &'a SwapDevice,
    pub next: &'a SwapDevice,
}

impl Overflow<'_> {
    /// Every device sharing the top priority is full together.
    pub fn is_full(&self, device: &SwapDevice) -> bool {
        device.active && device.priority == self.full.priority
    }

    pub fn takes_overflow(&self, device: &SwapDevice) -> bool {
        device.path == self.next.path
    }
}

/// The kernel fills active swap areas from the highest priority down, and equal priorities
/// take turns. So the top priority is full only when every device at that priority is, and
/// the overflow lands on the best of the lower priorities.
pub fn find_overflow(devices: &[SwapDevice]) -> Option<Overflow<'_>> {
    let top_priority = devices
        .iter()
        .filter(|device| device.active)
        .map(|device| device.priority)
        .max()?;
    let mut top_devices = devices
        .iter()
        .filter(|device| device.active && device.priority == top_priority);
    if !top_devices.clone().all(is_full) {
        return None;
    }
    let full = top_devices.next()?;
    let next = devices
        .iter()
        .filter(|device| device.active && device.priority < top_priority)
        .max_by_key(|device| device.priority)?;
    Some(Overflow { full, next })
}

fn is_full(device: &SwapDevice) -> bool {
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

    fn overflow_paths(devices: &[SwapDevice]) -> Option<(String, String)> {
        find_overflow(devices).map(|overflow| {
            (
                overflow.full.path.display().to_string(),
                overflow.next.path.display().to_string(),
            )
        })
    }

    #[test]
    fn a_full_top_priority_device_spills_to_the_next_priority() {
        let devices = [
            device("/dev/zram0", 100, 100, true),
            device("/dev/nvme0n1p1", 38, -1, true),
        ];

        assert_eq!(
            overflow_paths(&devices),
            Some(("/dev/zram0".into(), "/dev/nvme0n1p1".into()))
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
    fn nothing_spills_when_no_lower_priority_device_is_active() {
        let devices = [
            device("/dev/zram0", 100, 100, true),
            device("/swapfile", 0, -2, false),
        ];

        assert_eq!(find_overflow(&devices), None);
    }

    #[test]
    fn only_the_highest_priority_device_counts() {
        let devices = [
            device("/dev/zram0", 10, 100, true),
            device("/swapfile", 100, -2, true),
        ];

        assert_eq!(find_overflow(&devices), None);
    }

    #[test]
    fn devices_sharing_the_top_priority_spill_only_when_all_are_full() {
        let one_has_room = [
            device("/dev/zram0", 100, 100, true),
            device("/dev/zram1", 50, 100, true),
            device("/swapfile", 0, -2, true),
        ];
        let all_full = [
            device("/dev/zram0", 100, 100, true),
            device("/dev/zram1", 99, 100, true),
            device("/swapfile", 0, -2, true),
        ];

        assert_eq!(find_overflow(&one_has_room), None);
        assert_eq!(
            overflow_paths(&all_full),
            Some(("/dev/zram0".into(), "/swapfile".into()))
        );
    }

    #[test]
    fn the_overflow_lands_on_the_best_lower_priority() {
        let devices = [
            device("/dev/zram0", 100, 100, true),
            device("/slow", 0, -3, true),
            device("/fast", 0, 10, true),
        ];

        assert_eq!(
            overflow_paths(&devices),
            Some(("/dev/zram0".into(), "/fast".into()))
        );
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
}
