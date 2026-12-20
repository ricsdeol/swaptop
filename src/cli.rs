/// `swaptop 0.1.0`, taken from Cargo.toml at compile time.
pub const VERSION_LINE: &str = concat!(env!("CARGO_PKG_NAME"), " ", env!("CARGO_PKG_VERSION"));

pub const HELP: &str = "\
swaptop: interactive swap and memory monitor for Linux

Usage: swaptop [OPTIONS]

Opens a terminal UI with RAM and swap usage, per-process swap and the swap
devices. Reading needs no privileges. Activating, deactivating or creating swap
needs root, so run it with sudo for those.

Options:
  -h, --help     Print this help and exit
  -V, --version  Print the version and exit";

#[derive(Debug, PartialEq, Eq)]
pub enum CliRequest {
    RunTui,
    PrintVersion,
    PrintHelp,
    UnknownArgument(String),
}

/// Arguments after the program name. The first one decides the request.
pub fn parse_args(args: impl IntoIterator<Item = String>) -> CliRequest {
    match args.into_iter().next() {
        None => CliRequest::RunTui,
        Some(first) => match first.as_str() {
            "--help" | "-h" => CliRequest::PrintHelp,
            "--version" | "-V" => CliRequest::PrintVersion,
            _ => CliRequest::UnknownArgument(first),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rstest::rstest;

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
        let args = args.iter().map(|arg| (*arg).to_string());
        assert_eq!(parse_args(args), expected);
    }

    #[test]
    fn help_lists_every_option_and_the_root_requirement() {
        for expected in ["Usage: swaptop", "--help", "--version", "root"] {
            assert!(HELP.contains(expected), "help is missing {expected:?}");
        }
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
