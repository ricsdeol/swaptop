use std::time::{SystemTime, UNIX_EPOCH};

const SECONDS_PER_DAY: u64 = 86_400;

/// `2026-12-20T14:03:05Z`, to the second. A clock set before 1970 reads as the epoch.
pub fn rfc3339_utc(time: SystemTime) -> String {
    let seconds = time
        .duration_since(UNIX_EPOCH)
        .map_or(0, |since_epoch| since_epoch.as_secs());
    let (year, month, day) = civil_from_days(seconds / SECONDS_PER_DAY);
    let second_of_day = seconds % SECONDS_PER_DAY;
    format!(
        "{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}Z",
        second_of_day / 3600,
        second_of_day % 3600 / 60,
        second_of_day % 60
    )
}

/// The proleptic Gregorian date `days_since_epoch` days after 1970-01-01, from Howard Hinnant's
/// `civil_from_days`, restricted to dates on or after the epoch.
fn civil_from_days(days_since_epoch: u64) -> (u64, u64, u64) {
    let shifted = days_since_epoch + 719_468;
    let era = shifted / 146_097;
    let day_of_era = shifted % 146_097;
    let year_of_era =
        (day_of_era - day_of_era / 1460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let month_index = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * month_index + 2) / 5 + 1;
    let month = if month_index < 10 {
        month_index + 3
    } else {
        month_index - 9
    };
    let year = year_of_era + era * 400 + u64::from(month <= 2);
    (year, month, day)
}

#[cfg(test)]
mod tests {
    use super::*;
    use rstest::rstest;
    use std::time::Duration;

    #[rstest]
    #[case::epoch(0, "1970-01-01T00:00:00Z")]
    #[case::end_of_first_day(86_399, "1970-01-01T23:59:59Z")]
    #[case::leap_day_2024(1_709_208_000, "2024-02-29T12:00:00Z")]
    #[case::day_after_leap_day(1_709_251_200, "2024-03-01T00:00:00Z")]
    #[case::century_leap_day_2000(951_782_400, "2000-02-29T00:00:00Z")]
    #[case::new_year_eve(1_798_761_599, "2026-12-31T23:59:59Z")]
    #[case::arbitrary_afternoon(1_797_689_585, "2026-12-19T14:13:05Z")]
    fn formats_utc_to_the_second(#[case] seconds: u64, #[case] expected: &str) {
        let time = UNIX_EPOCH + Duration::from_secs(seconds);
        assert_eq!(rfc3339_utc(time), expected);
    }

    #[test]
    fn drops_the_fraction_of_a_second() {
        let time = UNIX_EPOCH + Duration::from_millis(1_999);
        assert_eq!(rfc3339_utc(time), "1970-01-01T00:00:01Z");
    }

    #[test]
    fn a_clock_before_the_epoch_reads_as_the_epoch() {
        let time = UNIX_EPOCH - Duration::from_secs(10);
        assert_eq!(rfc3339_utc(time), "1970-01-01T00:00:00Z");
    }
}
