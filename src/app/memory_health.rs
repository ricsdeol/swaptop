use std::collections::VecDeque;
use std::time::{Duration, Instant};

use crate::platform::{KernelMemoryStats, MemoryPressure, VmCounters, ZswapCounters};

/// Window of the swap-in and swap-out averages the verdict reads.
pub const AVERAGE_WINDOW: Duration = Duration::from_secs(10);

/// How far back "nothing was read back from swap" looks.
pub const READ_BACK_WINDOW: Duration = Duration::from_secs(60);

/// Samples closer than this are skipped: a delta over a few milliseconds would turn one page
/// into a rate of hundreds, and the first tick fires right after the startup snapshot.
const MIN_RATE_INTERVAL: Duration = Duration::from_millis(500);

/// Page counters turned into rates, in pages per second.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PageRates {
    pub swap_in: f64,
    pub swap_out: f64,
    pub major_faults: f64,
}

impl PageRates {
    /// `None` when a counter went backwards (reset or wrapped) or no time has passed.
    fn between(previous: &VmCounters, current: &VmCounters, elapsed: Duration) -> Option<Self> {
        let elapsed_secs = elapsed.as_secs_f64();
        if elapsed_secs <= 0.0 {
            return None;
        }
        let rate = |previous: u64, current: u64| {
            current
                .checked_sub(previous)
                .map(|delta| delta as f64 / elapsed_secs)
        };
        Some(Self {
            swap_in: rate(previous.swap_in, current.swap_in)?,
            swap_out: rate(previous.swap_out, current.swap_out)?,
            major_faults: rate(previous.major_faults, current.major_faults)?,
        })
    }
}

/// What the swap counters did recently. Missing until two usable samples exist.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SwapActivity {
    /// Between the last two samples; what the sparklines show.
    pub latest: PageRates,
    /// Over the last `AVERAGE_WINDOW`, or whatever is observed so far.
    pub average: PageRates,
    pub pages_read_back: u64,
    /// How many seconds `pages_read_back` covers, up to `READ_BACK_WINDOW`.
    pub observed_secs: u64,
    pub page_size: u64,
}

/// zswap page counters turned into rates, in pages per second.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ZswapRates {
    pub store: f64,
    pub load: f64,
    /// `None` before kernel 6.8.
    pub writeback: Option<f64>,
}

impl ZswapRates {
    fn between(
        previous: &ZswapCounters,
        current: &ZswapCounters,
        elapsed: Duration,
    ) -> Option<Self> {
        let elapsed_secs = elapsed.as_secs_f64();
        if elapsed_secs <= 0.0 {
            return None;
        }
        let rate = |previous: u64, current: u64| {
            current
                .checked_sub(previous)
                .map(|delta| delta as f64 / elapsed_secs)
        };
        let writeback = match (previous.written_back_pages, current.written_back_pages) {
            (Some(previous), Some(current)) => Some(rate(previous, current)?),
            _ => None,
        };
        Some(Self {
            store: rate(previous.stored_pages, current.stored_pages)?,
            load: rate(previous.loaded_pages, current.loaded_pages)?,
            writeback,
        })
    }
}

/// What zswap did recently. Missing until two usable samples exist.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ZswapActivity {
    pub latest: ZswapRates,
    /// Over the newest interval of at least `AVERAGE_WINDOW` (longer after a collection gap),
    /// or over whatever is observed so far in a younger run.
    pub average: ZswapRates,
}

/// A bounded run of samples, newest last.
#[derive(Debug, Default)]
pub struct Series(VecDeque<f64>);

impl Series {
    fn push(&mut self, value: f64, capacity: usize) {
        self.0.push_back(value);
        let excess = self.0.len().saturating_sub(capacity);
        self.0.drain(..excess);
    }

    fn clear(&mut self) {
        self.0.clear();
    }

    /// The newest `count` samples, oldest first.
    pub fn recent(&self, count: usize) -> impl Iterator<Item = f64> + '_ {
        self.0
            .iter()
            .skip(self.0.len().saturating_sub(count))
            .copied()
    }

    #[cfg(test)]
    fn len(&self) -> usize {
        self.0.len()
    }
}

/// Memory pressure and swap activity over time, next to `UsageHistory` and capped the same way.
#[derive(Debug, Default)]
pub struct MemoryHealth {
    counters: VecDeque<(Instant, VmCounters)>,
    /// Whether the platform reports the swap counters at all.
    pub counters_available: bool,
    pub pressure: Option<MemoryPressure>,
    pub activity: Option<SwapActivity>,
    pub some_avg10: Series,
    pub full_avg10: Series,
    pub swap_in: Series,
    pub swap_out: Series,
    pub major_faults: Series,
    zswap_counters: VecDeque<(Instant, ZswapCounters)>,
    pub zswap: Option<ZswapActivity>,
}

impl MemoryHealth {
    /// A platform that reports the swap counters, with the given latest readings.
    #[cfg(test)]
    pub(crate) fn reporting(
        pressure: Option<MemoryPressure>,
        activity: Option<SwapActivity>,
    ) -> Self {
        Self {
            counters_available: true,
            pressure,
            activity,
            ..Self::default()
        }
    }

    pub(crate) fn push(&mut self, timestamp: Instant, stats: &KernelMemoryStats, capacity: usize) {
        self.pressure = stats.pressure;
        self.counters_available = stats.counters.is_some();
        match &stats.pressure {
            Some(pressure) => {
                self.some_avg10.push(pressure.some.avg10, capacity);
                self.full_avg10.push(pressure.full.avg10, capacity);
            }
            None => {
                self.some_avg10.clear();
                self.full_avg10.clear();
            }
        }
        match &stats.counters {
            Some(counters) => self.push_counters(timestamp, *counters, stats.page_size, capacity),
            None => self.forget_counters(),
        }
    }

    /// Same sample rules as the swap counters.
    pub(crate) fn push_zswap(&mut self, timestamp: Instant, counters: Option<ZswapCounters>) {
        let Some(counters) = counters else {
            self.zswap_counters.clear();
            self.zswap = None;
            return;
        };
        let Some(&(previous_time, previous)) = self.zswap_counters.back() else {
            self.zswap_counters.push_back((timestamp, counters));
            return;
        };
        let elapsed = timestamp.saturating_duration_since(previous_time);
        if elapsed < MIN_RATE_INTERVAL {
            return;
        }
        let Some(latest) = ZswapRates::between(&previous, &counters, elapsed) else {
            self.zswap_counters.clear();
            self.zswap_counters.push_back((timestamp, counters));
            self.zswap = None;
            return;
        };

        self.zswap_counters.push_back((timestamp, counters));
        // Keeps one sample at least as old as the window, the average's baseline.
        while self.zswap_counters.get(1).is_some_and(|(sampled_at, _)| {
            timestamp.saturating_duration_since(*sampled_at) >= AVERAGE_WINDOW
        }) {
            self.zswap_counters.pop_front();
        }
        let average = self
            .zswap_counters
            .front()
            .and_then(|(sampled_at, baseline)| {
                let age = timestamp.saturating_duration_since(*sampled_at);
                ZswapRates::between(baseline, &counters, age)
            })
            .unwrap_or(latest);
        self.zswap = Some(ZswapActivity { latest, average });
    }

    fn forget_counters(&mut self) {
        self.counters.clear();
        self.activity = None;
        self.swap_in.clear();
        self.swap_out.clear();
        self.major_faults.clear();
    }

    fn push_counters(
        &mut self,
        timestamp: Instant,
        counters: VmCounters,
        page_size: u64,
        capacity: usize,
    ) {
        let Some(&(previous_time, previous)) = self.counters.back() else {
            self.counters.push_back((timestamp, counters));
            return;
        };
        let elapsed = timestamp.saturating_duration_since(previous_time);
        if elapsed < MIN_RATE_INTERVAL {
            return;
        }
        let Some(latest) = PageRates::between(&previous, &counters, elapsed) else {
            self.forget_counters();
            self.counters.push_back((timestamp, counters));
            return;
        };

        self.counters.push_back((timestamp, counters));
        while self.counters.len() > 1
            && self.counters.front().is_some_and(|(sampled_at, _)| {
                timestamp.saturating_duration_since(*sampled_at) > READ_BACK_WINDOW
            })
        {
            self.counters.pop_front();
        }

        self.swap_in.push(latest.swap_in, capacity);
        self.swap_out.push(latest.swap_out, capacity);
        self.major_faults.push(latest.major_faults, capacity);
        self.activity = Some(self.summarize(timestamp, counters, latest, page_size));
    }

    fn summarize(
        &self,
        timestamp: Instant,
        counters: VmCounters,
        latest: PageRates,
        page_size: u64,
    ) -> SwapActivity {
        let age = |sampled_at: Instant| timestamp.saturating_duration_since(sampled_at);
        let average = self
            .counters
            .iter()
            .rev()
            .find(|(sampled_at, _)| age(*sampled_at) >= AVERAGE_WINDOW)
            .or_else(|| self.counters.front())
            .and_then(|(sampled_at, baseline)| {
                PageRates::between(baseline, &counters, age(*sampled_at))
            })
            .unwrap_or(latest);
        let (oldest_time, oldest) = self
            .counters
            .front()
            .copied()
            .unwrap_or((timestamp, counters));
        SwapActivity {
            latest,
            average,
            pages_read_back: counters.swap_in.saturating_sub(oldest.swap_in),
            observed_secs: age(oldest_time).as_secs(),
            page_size,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::platform::PressureAverages;

    const CAPACITY: usize = 3600;

    fn counters(swap_in: u64, swap_out: u64, major_faults: u64) -> VmCounters {
        VmCounters {
            swap_in,
            swap_out,
            major_faults,
        }
    }

    fn stats_with(counters: VmCounters) -> KernelMemoryStats {
        KernelMemoryStats {
            counters: Some(counters),
            ..KernelMemoryStats::default()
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

    fn after(start: Instant, secs: u64) -> Instant {
        start + Duration::from_secs(secs)
    }

    #[rstest::rstest]
    #[case::steady(counters(100, 200, 50), counters(130, 260, 80), 2, Some((15.0, 30.0, 15.0)))]
    #[case::idle(counters(5, 5, 5), counters(5, 5, 5), 1, Some((0.0, 0.0, 0.0)))]
    #[case::swap_in_went_backwards(counters(100, 0, 0), counters(99, 0, 0), 1, None)]
    #[case::swap_out_went_backwards(counters(0, 100, 0), counters(0, 99, 0), 1, None)]
    #[case::major_faults_went_backwards(counters(0, 0, 100), counters(0, 0, 0), 1, None)]
    #[case::no_time_passed(counters(0, 0, 0), counters(10, 10, 10), 0, None)]
    fn rates_come_from_the_counter_delta_over_the_elapsed_time(
        #[case] previous: VmCounters,
        #[case] current: VmCounters,
        #[case] elapsed_secs: u64,
        #[case] expected: Option<(f64, f64, f64)>,
    ) {
        let rates = PageRates::between(&previous, &current, Duration::from_secs(elapsed_secs))
            .map(|rates| (rates.swap_in, rates.swap_out, rates.major_faults));

        assert_eq!(rates, expected);
    }

    #[test]
    fn the_first_sample_has_no_rate() {
        let mut health = MemoryHealth::default();

        health.push(Instant::now(), &stats_with(counters(1, 2, 3)), CAPACITY);

        assert_eq!(health.activity, None);
        assert_eq!(health.swap_in.len(), 0);
    }

    #[test]
    fn the_second_sample_gives_the_rates_and_feeds_the_sparklines() {
        let start = Instant::now();
        let mut health = MemoryHealth::default();
        health.push(start, &stats_with(counters(0, 0, 0)), CAPACITY);

        health.push(after(start, 2), &stats_with(counters(20, 40, 60)), CAPACITY);

        let activity = health.activity.unwrap();
        assert_eq!(
            activity.latest,
            PageRates {
                swap_in: 10.0,
                swap_out: 20.0,
                major_faults: 30.0
            }
        );
        assert_eq!(activity.average, activity.latest);
        assert_eq!(health.swap_in.recent(10).collect::<Vec<_>>(), vec![10.0]);
        assert_eq!(health.swap_out.recent(10).collect::<Vec<_>>(), vec![20.0]);
        assert_eq!(
            health.major_faults.recent(10).collect::<Vec<_>>(),
            vec![30.0]
        );
    }

    #[test]
    fn a_sample_too_close_to_the_baseline_is_skipped_and_the_baseline_kept() {
        let start = Instant::now();
        let mut health = MemoryHealth::default();
        health.push(start, &stats_with(counters(0, 0, 0)), CAPACITY);

        health.push(
            start + Duration::from_millis(50),
            &stats_with(counters(1, 0, 0)),
            CAPACITY,
        );
        assert_eq!(health.activity, None);

        health.push(after(start, 1), &stats_with(counters(4, 0, 0)), CAPACITY);
        assert_eq!(health.activity.unwrap().latest.swap_in, 4.0);
    }

    #[test]
    fn a_counter_that_went_backwards_drops_the_rate_and_restarts_the_baseline() {
        let start = Instant::now();
        let mut health = MemoryHealth::default();
        health.push(start, &stats_with(counters(100, 100, 100)), CAPACITY);
        health.push(
            after(start, 1),
            &stats_with(counters(110, 110, 110)),
            CAPACITY,
        );
        assert!(health.activity.is_some());

        health.push(after(start, 2), &stats_with(counters(5, 5, 5)), CAPACITY);
        assert_eq!(health.activity, None);

        health.push(after(start, 3), &stats_with(counters(15, 5, 5)), CAPACITY);
        assert_eq!(health.activity.unwrap().latest.swap_in, 10.0);
    }

    #[test]
    fn missing_counters_clear_the_activity() {
        let start = Instant::now();
        let mut health = MemoryHealth::default();
        health.push(start, &stats_with(counters(0, 0, 0)), CAPACITY);
        health.push(after(start, 1), &stats_with(counters(1, 1, 1)), CAPACITY);

        health.push(after(start, 2), &KernelMemoryStats::default(), CAPACITY);

        assert_eq!(health.activity, None);
    }

    #[test]
    fn the_average_covers_the_last_ten_seconds_not_the_last_sample() {
        let start = Instant::now();
        let mut health = MemoryHealth::default();
        let mut swap_in = 0;
        health.push(start, &stats_with(counters(swap_in, 0, 0)), CAPACITY);
        for second in 1..=10 {
            swap_in += if second == 10 { 1000 } else { 0 };
            health.push(
                after(start, second),
                &stats_with(counters(swap_in, 0, 0)),
                CAPACITY,
            );
        }

        let activity = health.activity.unwrap();

        assert_eq!(activity.latest.swap_in, 1000.0);
        assert_eq!(activity.average.swap_in, 100.0);
    }

    #[test]
    fn pages_read_back_cover_at_most_the_last_minute() {
        let start = Instant::now();
        let mut health = MemoryHealth::default();
        health.push(start, &stats_with(counters(0, 0, 0)), CAPACITY);
        health.push(after(start, 1), &stats_with(counters(500, 0, 0)), CAPACITY);
        for second in 2..=90 {
            health.push(
                after(start, second),
                &stats_with(counters(500, 0, 0)),
                CAPACITY,
            );
        }

        let activity = health.activity.unwrap();

        assert_eq!(activity.pages_read_back, 0);
        assert_eq!(activity.observed_secs, 60);
    }

    #[test]
    fn a_long_gap_between_samples_does_not_stretch_the_read_back_window() {
        let start = Instant::now();
        let mut health = MemoryHealth::default();
        health.push(start, &stats_with(counters(0, 0, 0)), CAPACITY);
        health.push(after(start, 1), &stats_with(counters(10, 0, 0)), CAPACITY);

        health.push(
            after(start, 301),
            &stats_with(counters(9000, 0, 0)),
            CAPACITY,
        );

        let activity = health.activity.unwrap();
        assert_eq!((activity.pages_read_back, activity.observed_secs), (0, 0));
    }

    #[test]
    fn losing_psi_or_the_counters_clears_their_sparkline_series() {
        let start = Instant::now();
        let mut health = MemoryHealth::default();
        let with_everything = |second: u64| KernelMemoryStats {
            pressure: Some(pressure(1.0, 1.0)),
            counters: Some(counters(second, second, second)),
            ..KernelMemoryStats::default()
        };
        health.push(start, &with_everything(0), CAPACITY);
        health.push(after(start, 1), &with_everything(5), CAPACITY);
        assert_eq!((health.some_avg10.len(), health.swap_in.len()), (2, 1));

        health.push(after(start, 2), &KernelMemoryStats::default(), CAPACITY);

        assert_eq!(
            (
                health.some_avg10.len(),
                health.full_avg10.len(),
                health.swap_in.len(),
                health.swap_out.len(),
                health.major_faults.len()
            ),
            (0, 0, 0, 0, 0)
        );
    }

    #[test]
    fn right_after_start_the_read_back_window_is_what_was_observed() {
        let start = Instant::now();
        let mut health = MemoryHealth::default();
        health.push(start, &stats_with(counters(7, 0, 0)), CAPACITY);
        health.push(after(start, 4), &stats_with(counters(7, 0, 0)), CAPACITY);

        let activity = health.activity.unwrap();

        assert_eq!((activity.pages_read_back, activity.observed_secs), (0, 4));
    }

    #[test]
    fn pressure_is_stored_and_its_averages_feed_the_series() {
        let mut health = MemoryHealth::default();
        let stats = KernelMemoryStats {
            pressure: Some(pressure(18.4, 6.1)),
            ..KernelMemoryStats::default()
        };

        health.push(Instant::now(), &stats, CAPACITY);

        assert_eq!(health.pressure, Some(pressure(18.4, 6.1)));
        assert_eq!(health.some_avg10.recent(5).collect::<Vec<_>>(), vec![18.4]);
        assert_eq!(health.full_avg10.recent(5).collect::<Vec<_>>(), vec![6.1]);
    }

    #[test]
    fn without_psi_the_pressure_is_none_and_the_series_stay_empty() {
        let mut health = MemoryHealth::default();

        health.push(Instant::now(), &KernelMemoryStats::default(), CAPACITY);

        assert_eq!(health.pressure, None);
        assert_eq!(health.some_avg10.len(), 0);
    }

    #[test]
    fn series_are_capped_and_recent_returns_the_newest_in_order() {
        let mut series = Series::default();
        for value in 0..6 {
            series.push(f64::from(value), 4);
        }

        assert_eq!(series.len(), 4);
        assert_eq!(
            series.recent(10).collect::<Vec<_>>(),
            vec![2.0, 3.0, 4.0, 5.0]
        );
        assert_eq!(series.recent(2).collect::<Vec<_>>(), vec![4.0, 5.0]);
        assert_eq!(series.recent(0).count(), 0);
    }

    fn zswap_counters(stored: u64, loaded: u64, written_back: Option<u64>) -> ZswapCounters {
        ZswapCounters {
            stored_pages: stored,
            loaded_pages: loaded,
            written_back_pages: written_back,
        }
    }

    fn zswap_rates(store: f64, load: f64, writeback: Option<f64>) -> ZswapRates {
        ZswapRates {
            store,
            load,
            writeback,
        }
    }

    fn zswap_health(samples: &[(u64, ZswapCounters)]) -> MemoryHealth {
        let start = Instant::now();
        let mut health = MemoryHealth::default();
        for &(secs, counters) in samples {
            health.push_zswap(after(start, secs), Some(counters));
        }
        health
    }

    #[test]
    fn zswap_rates_need_two_samples() {
        let health = zswap_health(&[(0, zswap_counters(10, 10, Some(0)))]);

        assert_eq!(health.zswap, None);
    }

    #[test]
    fn zswap_rates_give_the_last_interval_and_the_ten_second_average() {
        let health = zswap_health(&[
            (0, zswap_counters(0, 0, Some(0))),
            (10, zswap_counters(100, 50, Some(20))),
            (12, zswap_counters(300, 54, Some(20))),
        ]);

        let activity = health.zswap.unwrap();

        assert_eq!(activity.latest, zswap_rates(100.0, 2.0, Some(0.0)));
        assert_eq!(activity.average, zswap_rates(25.0, 4.5, Some(20.0 / 12.0)));
    }

    #[test]
    fn a_zswap_counter_that_went_backwards_restarts_the_baseline() {
        let health = zswap_health(&[
            (0, zswap_counters(100, 0, None)),
            (1, zswap_counters(200, 0, None)),
            (2, zswap_counters(5, 0, None)),
        ]);

        assert_eq!(health.zswap, None);
    }

    #[test]
    fn a_zswap_sample_too_close_to_the_previous_one_is_skipped() {
        let start = Instant::now();
        let mut health = MemoryHealth::default();
        health.push_zswap(start, Some(zswap_counters(0, 0, None)));

        health.push_zswap(
            start + Duration::from_millis(100),
            Some(zswap_counters(9, 9, None)),
        );
        health.push_zswap(after(start, 2), Some(zswap_counters(20, 4, None)));

        assert_eq!(health.zswap.unwrap().latest, zswap_rates(10.0, 2.0, None));
    }

    #[test]
    fn missing_zswap_counters_forget_the_rates() {
        let mut health = zswap_health(&[
            (0, zswap_counters(0, 0, None)),
            (1, zswap_counters(1, 1, None)),
        ]);

        health.push_zswap(Instant::now(), None);

        assert_eq!(health.zswap, None);
    }
}
