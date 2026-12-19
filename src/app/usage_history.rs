use std::collections::VecDeque;

/// One resource's usage over time, kept as chart points ready for the overview: seconds
/// since start and percent of the latest total.
#[derive(Debug, Default)]
pub struct UsageHistory {
    samples: VecDeque<(f64, u64)>,
    points: Vec<(f64, f64)>,
    total: u64,
}

impl UsageHistory {
    pub fn points(&self) -> &[(f64, f64)] {
        &self.points
    }

    /// Earlier points are rescaled when the total changes (swap on/off), so the whole curve
    /// stays relative to the total shown in the gauges.
    pub(crate) fn push(&mut self, elapsed_secs: f64, used: u64, total: u64, capacity: usize) {
        self.samples.push_back((elapsed_secs, used));
        let excess = self.samples.len().saturating_sub(capacity);
        self.samples.drain(..excess);

        if total == self.total {
            self.points.push((elapsed_secs, percent_of(used, total)));
            let excess = self.points.len().saturating_sub(capacity);
            self.points.drain(..excess);
        } else {
            self.total = total;
            self.points = self
                .samples
                .iter()
                .map(|(sampled_secs, used)| (*sampled_secs, percent_of(*used, total)))
                .collect();
        }
    }
}

fn percent_of(used: u64, total: u64) -> f64 {
    (used as f64 / total.max(1) as f64 * 100.0).clamp(0.0, 100.0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use rstest::rstest;

    #[rstest]
    #[case::quarter(50, 200, 25.0)]
    #[case::full(200, 200, 100.0)]
    #[case::empty(0, 200, 0.0)]
    #[case::used_above_total_is_clamped(300, 200, 100.0)]
    #[case::zero_total_with_usage_is_full(10, 0, 100.0)]
    #[case::zero_total_without_usage_is_empty(0, 0, 0.0)]
    fn push_records_the_percent_of_the_total(
        #[case] used: u64,
        #[case] total: u64,
        #[case] expected_percent: f64,
    ) {
        let mut history = UsageHistory::default();
        history.push(3.0, used, total, 10);
        assert_eq!(history.points(), &[(3.0, expected_percent)]);
    }

    #[test]
    fn a_new_total_rescales_earlier_points() {
        let mut history = UsageHistory::default();
        history.push(0.0, 50, 100, 10);
        history.push(1.0, 100, 100, 10);

        history.push(2.0, 50, 200, 10);

        assert_eq!(history.points(), &[(0.0, 25.0), (1.0, 50.0), (2.0, 25.0)]);
    }

    #[test]
    fn push_drops_the_oldest_points_beyond_capacity() {
        let mut history = UsageHistory::default();
        for second in 0..5 {
            history.push(f64::from(second), 10, 100, 3);
        }
        assert_eq!(history.points(), &[(2.0, 10.0), (3.0, 10.0), (4.0, 10.0)]);
    }

    #[test]
    fn rescaling_after_eviction_keeps_only_retained_samples() {
        let mut history = UsageHistory::default();
        for second in 0..4 {
            history.push(f64::from(second), 50, 100, 2);
        }

        history.push(4.0, 50, 50, 2);

        assert_eq!(history.points(), &[(3.0, 100.0), (4.0, 100.0)]);
    }
}
