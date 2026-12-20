use crate::app::memory_health::{MemoryHealth, SwapActivity};
use crate::platform::SwapInfo;

/// Average swap-in at or above which swap counts as active, in pages per second.
pub const SWAP_IN_WATCH_PAGES_PER_SEC: f64 = 10.0;
/// PSI `some` (avg10) at or above which memory counts as under pressure, in percent.
pub const PSI_SOME_WATCH_PERCENT: f64 = 5.0;
/// PSI `some` (avg10) at or above which memory counts as short, in percent.
pub const PSI_SOME_HIGH_PERCENT: f64 = 20.0;
/// PSI `full` (avg10) at or above which memory counts as short, in percent.
pub const PSI_FULL_HIGH_PERCENT: f64 = 5.0;
/// Swap that would fill in less than this, at the current swap-out rate, is exhausting.
pub const EXHAUSTION_MINUTES: u64 = 10;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PressureLevel {
    Ok,
    Watch,
    High,
}

/// Why the level is what it is. The wording belongs to the UI.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VerdictKind {
    NoSwapInUse,
    /// No usable rate yet: right after start, when the counters span less than a second, or
    /// after a gap that left no sample inside the read-back window.
    Measuring {
        swap_used: u64,
    },
    /// The platform does not report the swap counters, so there will never be a rate.
    ActivityUnavailable {
        swap_used: u64,
    },
    IdleSwap {
        swap_used: u64,
        pages_read_back: u64,
        observed_secs: u64,
    },
    SwapActive,
    MemoryStalling,
    MemoryShort {
        swap_in_use: bool,
    },
    Exhausting {
        minutes: u64,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Verdict {
    pub level: PressureLevel,
    pub kind: VerdictKind,
}

impl PressureLevel {
    pub fn label(self) -> &'static str {
        match self {
            Self::Ok => "ok",
            Self::Watch => "watch",
            Self::High => "high",
        }
    }
}

impl Verdict {
    /// First match wins, worst first. Swap is assumed to fill at the swap-out rate: pages read
    /// back often stay in the swap cache and keep their slot, so swap-in does not offset it.
    pub fn assess(health: &MemoryHealth, swap: &SwapInfo) -> Self {
        let swap_in_use = swap.used > 0;
        let activity = health.activity.as_ref();
        let some = health.pressure.map_or(0.0, |pressure| pressure.some.avg10);
        let full = health.pressure.map_or(0.0, |pressure| pressure.full.avg10);

        if let Some(minutes) = activity
            .filter(|_| swap_in_use)
            .and_then(|activity| minutes_until_full(activity, swap))
        {
            return Self::new(PressureLevel::High, VerdictKind::Exhausting { minutes });
        }
        let psi = psi_level(some, full);
        if psi == PressureLevel::High {
            return Self::new(
                PressureLevel::High,
                VerdictKind::MemoryShort { swap_in_use },
            );
        }
        if is_swapping_in(activity) || psi == PressureLevel::Watch {
            let kind = if swap_in_use {
                VerdictKind::SwapActive
            } else {
                VerdictKind::MemoryStalling
            };
            return Self::new(PressureLevel::Watch, kind);
        }
        let swap_used = swap.used;
        let kind = match (swap_in_use, activity) {
            (false, _) => VerdictKind::NoSwapInUse,
            (true, None) if health.counters_available => VerdictKind::Measuring { swap_used },
            (true, None) => VerdictKind::ActivityUnavailable { swap_used },
            (true, Some(activity)) if activity.observed_secs == 0 => {
                VerdictKind::Measuring { swap_used }
            }
            (true, Some(activity)) => VerdictKind::IdleSwap {
                swap_used,
                pages_read_back: activity.pages_read_back,
                observed_secs: activity.observed_secs,
            },
        };
        Self::new(PressureLevel::Ok, kind)
    }

    fn new(level: PressureLevel, kind: VerdictKind) -> Self {
        Self { level, kind }
    }
}

/// How worrying the memory pressure alone is, from the `avg10` figures in percent.
pub fn psi_level(some_avg10: f64, full_avg10: f64) -> PressureLevel {
    if full_avg10 >= PSI_FULL_HIGH_PERCENT || some_avg10 >= PSI_SOME_HIGH_PERCENT {
        PressureLevel::High
    } else if some_avg10 >= PSI_SOME_WATCH_PERCENT {
        PressureLevel::Watch
    } else {
        PressureLevel::Ok
    }
}

/// Whether the average swap-in rate counts as swap being active.
pub fn is_swapping_in(activity: Option<&SwapActivity>) -> bool {
    activity.is_some_and(|activity| activity.average.swap_in >= SWAP_IN_WATCH_PAGES_PER_SEC)
}

fn minutes_until_full(activity: &SwapActivity, swap: &SwapInfo) -> Option<u64> {
    if swap.total == 0 {
        return None;
    }
    let swap_out_pages = activity.average.swap_out;
    if swap_out_pages <= 0.0 {
        return None;
    }
    let free_bytes = swap.total.saturating_sub(swap.used) as f64;
    let fill_bytes_per_sec = swap_out_pages * activity.page_size as f64;
    let minutes = free_bytes / fill_bytes_per_sec / 60.0;
    if minutes >= EXHAUSTION_MINUTES as f64 {
        return None;
    }
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "bounded to 0..EXHAUSTION_MINUTES just above"
    )]
    Some((minutes.ceil() as u64).max(1))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::MemoryUsage;
    use crate::app::memory_health::PageRates;
    use crate::platform::{MemoryPressure, PressureAverages};

    const GIB: u64 = 1024 * 1024 * 1024;
    const PAGE: u64 = 4096;

    fn usage(swap_total: u64, swap_used: u64) -> MemoryUsage {
        MemoryUsage {
            ram: SwapInfo::new(16 * GIB, 8 * GIB),
            swap: SwapInfo::new(swap_total, swap_used),
            available: None,
        }
    }

    fn pressure(some_avg10: f64, full_avg10: f64) -> MemoryPressure {
        let averages = |avg10| PressureAverages {
            avg10,
            avg60: 0.0,
            avg300: 0.0,
        };
        MemoryPressure {
            some: averages(some_avg10),
            full: averages(full_avg10),
        }
    }

    fn activity(swap_in: f64, swap_out: f64, pages_read_back: u64) -> SwapActivity {
        let rates = PageRates {
            swap_in,
            swap_out,
            major_faults: 0.0,
        };
        SwapActivity {
            latest: rates,
            average: rates,
            pages_read_back,
            observed_secs: 60,
            page_size: PAGE,
        }
    }

    fn assess(
        pressure: Option<MemoryPressure>,
        activity: Option<SwapActivity>,
        usage: &MemoryUsage,
    ) -> Verdict {
        Verdict::assess(&MemoryHealth::reporting(pressure, activity), &usage.swap)
    }

    #[test]
    fn a_rate_that_covers_no_time_yet_is_still_being_measured() {
        let mut fresh = activity(0.0, 0.0, 0);
        fresh.observed_secs = 0;

        let verdict = assess(None, Some(fresh), &usage(8 * GIB, GIB));

        assert_eq!(verdict.kind, VerdictKind::Measuring { swap_used: GIB });
    }

    #[test]
    fn without_swap_counters_the_activity_is_reported_unavailable() {
        let health = MemoryHealth::default();

        let verdict = Verdict::assess(&health, &SwapInfo::new(8 * GIB, GIB));

        assert_eq!(
            verdict,
            Verdict::new(
                PressureLevel::Ok,
                VerdictKind::ActivityUnavailable { swap_used: GIB }
            )
        );
    }

    #[test]
    fn swap_out_with_nothing_in_swap_is_not_exhausting() {
        let verdict = assess(None, Some(activity(0.0, 9000.0, 0)), &usage(8 * GIB, 0));

        assert_eq!(verdict.kind, VerdictKind::NoSwapInUse);
    }

    #[test]
    fn no_swap_in_use_is_ok() {
        let verdict = assess(
            Some(pressure(0.0, 0.0)),
            Some(activity(0.0, 0.0, 0)),
            &usage(8 * GIB, 0),
        );

        assert_eq!(
            verdict,
            Verdict::new(PressureLevel::Ok, VerdictKind::NoSwapInUse)
        );
    }

    #[test]
    fn idle_swap_with_nothing_read_back_is_ok() {
        let verdict = assess(
            Some(pressure(1.0, 0.0)),
            Some(activity(0.0, 0.0, 0)),
            &usage(38 * GIB, 18 * GIB),
        );

        assert_eq!(
            verdict,
            Verdict::new(
                PressureLevel::Ok,
                VerdictKind::IdleSwap {
                    swap_used: 18 * GIB,
                    pages_read_back: 0,
                    observed_secs: 60
                }
            )
        );
    }

    #[test]
    fn a_trickle_of_swap_in_below_the_threshold_is_still_ok() {
        let verdict = assess(None, Some(activity(9.9, 0.0, 600)), &usage(8 * GIB, GIB));

        assert_eq!(verdict.level, PressureLevel::Ok);
    }

    #[test]
    fn right_after_start_swap_in_use_is_being_measured() {
        let verdict = assess(Some(pressure(0.0, 0.0)), None, &usage(8 * GIB, GIB));

        assert_eq!(
            verdict,
            Verdict::new(PressureLevel::Ok, VerdictKind::Measuring { swap_used: GIB })
        );
    }

    #[rstest::rstest]
    #[case::swap_in_at_threshold(None, Some(activity(10.0, 0.0, 600)))]
    #[case::psi_some_at_threshold(Some(pressure(5.0, 0.0)), Some(activity(0.0, 0.0, 0)))]
    #[case::psi_some_without_activity(Some(pressure(7.0, 0.0)), None)]
    fn swap_in_use_with_a_watch_signal_is_swap_active(
        #[case] pressure: Option<MemoryPressure>,
        #[case] activity: Option<SwapActivity>,
    ) {
        let verdict = assess(pressure, activity, &usage(38 * GIB, 18 * GIB));

        assert_eq!(
            verdict,
            Verdict::new(PressureLevel::Watch, VerdictKind::SwapActive)
        );
    }

    #[test]
    fn a_watch_signal_without_swap_in_use_is_memory_stalling() {
        let verdict = assess(Some(pressure(6.0, 0.0)), None, &usage(0, 0));

        assert_eq!(
            verdict,
            Verdict::new(PressureLevel::Watch, VerdictKind::MemoryStalling)
        );
    }

    #[rstest::rstest]
    #[case::full_at_threshold(pressure(0.0, 5.0))]
    #[case::some_at_threshold(pressure(20.0, 0.0))]
    #[case::both_high(pressure(40.0, 15.0))]
    fn psi_over_the_high_threshold_is_memory_short(#[case] pressure: MemoryPressure) {
        let verdict = assess(
            Some(pressure),
            Some(activity(0.0, 0.0, 0)),
            &usage(38 * GIB, 18 * GIB),
        );

        assert_eq!(
            verdict,
            Verdict::new(
                PressureLevel::High,
                VerdictKind::MemoryShort { swap_in_use: true }
            )
        );
    }

    #[test]
    fn memory_short_without_swap_says_so() {
        let verdict = assess(Some(pressure(25.0, 0.0)), None, &usage(0, 0));

        assert_eq!(
            verdict.kind,
            VerdictKind::MemoryShort { swap_in_use: false }
        );
    }

    #[test]
    fn swap_in_alone_never_makes_the_level_high() {
        let verdict = assess(
            None,
            Some(activity(5000.0, 5000.0, 90_000)),
            &usage(38 * GIB, 18 * GIB),
        );

        assert_eq!(verdict.level, PressureLevel::Watch);
    }

    #[test]
    fn swap_filling_in_under_ten_minutes_is_exhausting() {
        // 1 GiB free, filling at 4096 pages/s = 16 MiB/s: 64 s, rounded up to 2 min.
        let verdict = assess(
            Some(pressure(0.0, 0.0)),
            Some(activity(0.0, 4096.0, 0)),
            &usage(8 * GIB, 7 * GIB),
        );

        assert_eq!(
            verdict,
            Verdict::new(PressureLevel::High, VerdictKind::Exhausting { minutes: 2 })
        );
    }

    #[test]
    fn exhaustion_outranks_the_psi_rules() {
        let verdict = assess(
            Some(pressure(50.0, 20.0)),
            Some(activity(0.0, 4096.0, 0)),
            &usage(8 * GIB, 7 * GIB),
        );

        assert!(matches!(verdict.kind, VerdictKind::Exhausting { .. }));
    }

    #[test]
    fn exhaustion_is_never_zero_minutes() {
        let verdict = assess(
            None,
            Some(activity(0.0, 100_000.0, 0)),
            &usage(8 * GIB, 8 * GIB),
        );

        assert_eq!(verdict.kind, VerdictKind::Exhausting { minutes: 1 });
    }

    #[rstest::rstest]
    #[case::exactly_ten_minutes(245_760_000, PressureLevel::Ok)]
    #[case::just_under_ten_minutes(245_760_000 - PAGE * 100, PressureLevel::High)]
    fn the_exhaustion_threshold_is_ten_minutes(
        #[case] free_bytes: u64,
        #[case] expected_level: PressureLevel,
    ) {
        // 100 pages/s of 4096 bytes is 409,600 B/s, so 245,760,000 B last exactly 600 s.
        let swap_total = 8 * GIB;
        let verdict = assess(
            None,
            Some(activity(0.0, 100.0, 0)),
            &usage(swap_total, swap_total - free_bytes),
        );

        assert_eq!(verdict.level, expected_level, "{verdict:?}");
    }

    #[test]
    fn swap_in_does_not_offset_swap_out_in_the_fill_rate() {
        let verdict = assess(
            None,
            Some(activity(3000.0, 3000.0, 0)),
            &usage(8 * GIB, 7 * GIB),
        );

        assert!(matches!(verdict.kind, VerdictKind::Exhausting { .. }));
    }

    #[test]
    fn full_swap_with_no_swap_out_is_not_exhausting() {
        let verdict = assess(None, Some(activity(0.0, 0.0, 0)), &usage(8 * GIB, 8 * GIB));

        assert_eq!(verdict.level, PressureLevel::Ok);
    }

    #[test]
    fn a_machine_without_swap_never_reports_exhaustion() {
        let verdict = assess(None, Some(activity(0.0, 9000.0, 0)), &usage(0, 0));

        assert_eq!(verdict.kind, VerdictKind::NoSwapInUse);
    }
}
