/// `swaptop 0.1.0`, taken from Cargo.toml at compile time.
pub const VERSION_LINE: &str = concat!(env!("CARGO_PKG_NAME"), " ", env!("CARGO_PKG_VERSION"));

#[derive(Debug, PartialEq, Eq)]
pub enum CliRequest {
    RunTui,
    PrintVersion,
}

/// Arguments after the program name. Anything unrecognised keeps the default: open the TUI.
pub fn parse_args(args: impl IntoIterator<Item = String>) -> CliRequest {
    if args
        .into_iter()
        .any(|arg| arg == "--version" || arg == "-V")
    {
        CliRequest::PrintVersion
    } else {
        CliRequest::RunTui
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rstest::rstest;

    #[rstest]
    #[case::long_flag(&["--version"], CliRequest::PrintVersion)]
    #[case::short_flag(&["-V"], CliRequest::PrintVersion)]
    #[case::flag_after_another_argument(&["--foo", "--version"], CliRequest::PrintVersion)]
    #[case::no_arguments(&[], CliRequest::RunTui)]
    #[case::unknown_argument(&["--foo"], CliRequest::RunTui)]
    #[case::lowercase_v_is_not_version(&["-v"], CliRequest::RunTui)]
    fn parse_args_picks_the_request(#[case] args: &[&str], #[case] expected: CliRequest) {
        let args = args.iter().map(|arg| (*arg).to_string());
        assert_eq!(parse_args(args), expected);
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
