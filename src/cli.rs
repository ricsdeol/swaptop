use crate::report::{DURATION_RANGE, INTERVAL_RANGE, ReportOptions, TOP_RANGE};

mod help;

pub use help::help;

/// `swaptop 0.1.0`, taken from Cargo.toml at compile time.
pub const VERSION_LINE: &str = concat!(env!("CARGO_PKG_NAME"), " ", env!("CARGO_PKG_VERSION"));

#[derive(Debug, PartialEq, Eq)]
pub enum CliRequest {
    RunTui,
    PrintVersion,
    PrintHelp,
    Report(ReportOptions),
    UnknownArgument(String),
    /// A known option that is missing its value, given a value it rejects, or in conflict with
    /// another option; the text says which and why.
    InvalidArgument(String),
}

/// Arguments after the program name. The first one decides the request.
pub fn parse_args(args: impl IntoIterator<Item = String>) -> CliRequest {
    let mut args = args.into_iter();
    match args.next() {
        None => CliRequest::RunTui,
        Some(first) => match first.as_str() {
            "--help" | "-h" => CliRequest::PrintHelp,
            "--version" | "-V" => CliRequest::PrintVersion,
            "report" => parse_report(args),
            _ => CliRequest::UnknownArgument(first),
        },
    }
}

#[derive(Debug, Clone, Copy)]
enum ReportFlag {
    Interval,
    Duration,
    Top,
}

impl ReportFlag {
    fn from_name(name: &str) -> Option<Self> {
        match name {
            "--interval" => Some(Self::Interval),
            "--duration" => Some(Self::Duration),
            "--top" => Some(Self::Top),
            _ => None,
        }
    }

    fn name(self) -> &'static str {
        match self {
            Self::Interval => "--interval",
            Self::Duration => "--duration",
            Self::Top => "--top",
        }
    }

    fn range(self) -> std::ops::RangeInclusive<u32> {
        match self {
            Self::Interval => INTERVAL_RANGE,
            Self::Duration => DURATION_RANGE,
            Self::Top => TOP_RANGE,
        }
    }

    fn parse_value(self, text: &str) -> Result<u32, String> {
        let range = self.range();
        text.parse::<u32>()
            .ok()
            .filter(|value| range.contains(value))
            .ok_or_else(|| {
                format!(
                    "{} takes a whole number from {} to {}, got '{text}'",
                    self.name(),
                    range.start(),
                    range.end()
                )
            })
    }
}

/// Options accept `--flag value` and `--flag=value`; a repeated option keeps its last value.
fn parse_report(args: impl Iterator<Item = String>) -> CliRequest {
    let mut args = args;
    let mut options = ReportOptions::default();
    while let Some(argument) = args.next() {
        if matches!(argument.as_str(), "--help" | "-h") {
            return CliRequest::PrintHelp;
        }
        let (name, inline_value) = match argument.split_once('=') {
            Some((name, value)) => (name, Some(value.to_string())),
            None => (argument.as_str(), None),
        };
        let Some(flag) = ReportFlag::from_name(name) else {
            return CliRequest::UnknownArgument(argument);
        };
        let Some(text) = inline_value.or_else(|| args.next()) else {
            return CliRequest::InvalidArgument(format!("{} needs a value", flag.name()));
        };
        let value = match flag.parse_value(&text) {
            Ok(value) => value,
            Err(message) => return CliRequest::InvalidArgument(message),
        };
        match flag {
            ReportFlag::Interval => options.interval_seconds = value,
            ReportFlag::Duration => options.duration_seconds = Some(value),
            ReportFlag::Top => options.top = value,
        }
    }
    match options.duration_seconds {
        Some(duration) if duration < options.interval_seconds => {
            CliRequest::InvalidArgument(format!(
                "--duration ({duration}) must be at least --interval ({})",
                options.interval_seconds
            ))
        }
        _ => CliRequest::Report(options),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rstest::rstest;

    fn parse(args: &[&str]) -> CliRequest {
        parse_args(args.iter().map(|arg| (*arg).to_string()))
    }

    fn report(interval_seconds: u32, duration_seconds: Option<u32>, top: u32) -> CliRequest {
        CliRequest::Report(ReportOptions {
            interval_seconds,
            duration_seconds,
            top,
        })
    }

    #[rstest]
    #[case::version_long_flag(&["--version"], CliRequest::PrintVersion)]
    #[case::version_short_flag(&["-V"], CliRequest::PrintVersion)]
    #[case::help_long_flag(&["--help"], CliRequest::PrintHelp)]
    #[case::help_short_flag(&["-h"], CliRequest::PrintHelp)]
    #[case::no_arguments(&[], CliRequest::RunTui)]
    #[case::unknown_argument(&["--foo"], CliRequest::UnknownArgument("--foo".into()))]
    #[case::unknown_before_known(&["--foo", "--help"], CliRequest::UnknownArgument("--foo".into()))]
    #[case::known_before_unknown(&["--help", "--foo"], CliRequest::PrintHelp)]
    #[case::lowercase_v_is_not_version(&["-v"], CliRequest::UnknownArgument("-v".into()))]
    #[case::positional_argument(&["file"], CliRequest::UnknownArgument("file".into()))]
    fn parse_args_picks_the_request(#[case] args: &[&str], #[case] expected: CliRequest) {
        assert_eq!(parse(args), expected);
    }

    #[rstest]
    #[case::defaults(&["report"], report(1, None, 10))]
    #[case::separate_values(&["report", "--interval", "5", "--duration", "60"], report(5, Some(60), 10))]
    #[case::inline_values(&["report", "--interval=5", "--duration=60", "--top=3"], report(5, Some(60), 3))]
    #[case::duration_alone(&["report", "--duration", "30"], report(1, Some(30), 10))]
    #[case::shortest_duration(&["report", "--duration", "5"], report(1, Some(5), 10))]
    #[case::duration_equal_to_interval(&["report", "--interval", "10", "--duration", "10"], report(10, Some(10), 10))]
    #[case::no_processes(&["report", "--top", "0"], report(1, None, 0))]
    #[case::last_value_wins(&["report", "--top", "3", "--top", "4"], report(1, None, 4))]
    #[case::help_inside_report(&["report", "--interval", "5", "--help"], CliRequest::PrintHelp)]
    #[case::short_help_inside_report(&["report", "-h"], CliRequest::PrintHelp)]
    #[case::unknown_report_option(&["report", "--follow"], CliRequest::UnknownArgument("--follow".into()))]
    #[case::unknown_inline_option(&["report", "--every=5"], CliRequest::UnknownArgument("--every=5".into()))]
    fn parse_args_reads_the_report_options(#[case] args: &[&str], #[case] expected: CliRequest) {
        assert_eq!(parse(args), expected);
    }

    #[rstest]
    #[case::missing_value(&["report", "--interval"], "--interval needs a value")]
    #[case::not_a_number(&["report", "--interval", "fast"], "--interval takes a whole number from 1 to 60, got 'fast'")]
    #[case::interval_zero(&["report", "--interval", "0"], "--interval takes a whole number from 1 to 60, got '0'")]
    #[case::interval_too_long(&["report", "--interval=61"], "--interval takes a whole number from 1 to 60, got '61'")]
    #[case::fractional_interval(&["report", "--interval", "0.5"], "--interval takes a whole number from 1 to 60, got '0.5'")]
    #[case::duration_below_the_warm_up(&["report", "--duration", "4"], "--duration takes a whole number from 5 to 3600, got '4'")]
    #[case::duration_too_long(&["report", "--duration", "3601"], "--duration takes a whole number from 5 to 3600, got '3601'")]
    #[case::negative_top(&["report", "--top", "-1"], "--top takes a whole number from 0 to 100, got '-1'")]
    #[case::top_too_large(&["report", "--top", "101"], "--top takes a whole number from 0 to 100, got '101'")]
    #[case::duration_below_interval(&["report", "--interval", "10", "--duration", "6"], "--duration (6) must be at least --interval (10)")]
    fn parse_args_rejects_bad_report_values(#[case] args: &[&str], #[case] message: &str) {
        assert_eq!(parse(args), CliRequest::InvalidArgument(message.into()));
    }

    #[test]
    fn version_line_shows_the_version_declared_in_cargo_toml() {
        let declared_version = include_str!("../Cargo.toml")
            .lines()
            .find_map(|line| line.strip_prefix("version = "))
            .expect("package version in Cargo.toml")
            .trim_matches('"');
        assert_eq!(VERSION_LINE, format!("swaptop {declared_version}"));
    }
}
