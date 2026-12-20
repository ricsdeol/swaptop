//! How sizes and rates read on screen and in the explanations: pure, shared by `ui/` and `app/`.

/// A swap rate below this, in either direction, counts as steady.
pub const NOTICEABLE_RATE_BYTES_PER_SEC: f64 = 1.0;

/// Human readable size of a byte count.
pub fn format_bytes(bytes: u64) -> String {
    #[expect(
        clippy::cast_precision_loss,
        reason = "the formatted size has three significant digits, far fewer than f64 holds"
    )]
    human_bytes::human_bytes(bytes as f64)
}

/// A swap rate with its sign, as the Swap delta column shows it.
pub fn format_signed_rate(rate: f64) -> String {
    if rate.abs() < NOTICEABLE_RATE_BYTES_PER_SEC {
        return "0 B/s".to_string();
    }
    let sign = if rate > 0.0 { '+' } else { '-' };
    format!("{sign}{}/s", human_bytes::human_bytes(rate.abs()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use rstest::rstest;

    #[rstest]
    #[case::growing(12.0 * 1024.0 * 1024.0, "+12 MiB/s")]
    #[case::shrinking(-1024.0, "-1 KiB/s")]
    #[case::flat(0.0, "0 B/s")]
    #[case::below_a_byte(-0.4, "0 B/s")]
    #[case::at_the_threshold(1.0, "+1 B/s")]
    fn signed_rates_show_sign_and_unit(#[case] rate: f64, #[case] expected: &str) {
        assert_eq!(format_signed_rate(rate), expected);
    }

    #[test]
    fn sizes_use_binary_units() {
        assert_eq!(format_bytes(1024 * 1024), "1 MiB");
    }
}
