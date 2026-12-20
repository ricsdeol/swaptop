use crate::platform::{
    DEFAULT_PAGE_SIZE_BYTES, KernelMemoryStats, MemoryPressure, PressureAverages, VmCounters,
};

/// Reads PSI and the vmstat counters; a missing or unreadable file leaves its field `None`.
/// `available` is left for the caller, whose memory refresh already has it.
pub fn read() -> KernelMemoryStats {
    let read_text = |path: &str| std::fs::read_to_string(path).ok();
    KernelMemoryStats {
        available: None,
        pressure: read_text("/proc/pressure/memory").and_then(|text| parse_pressure(&text)),
        counters: read_text("/proc/vmstat").and_then(|text| parse_vm_counters(&text)),
        page_size: page_size(),
    }
}

fn page_size() -> u64 {
    nix::unistd::sysconf(nix::unistd::SysconfVar::PAGE_SIZE)
        .ok()
        .flatten()
        .and_then(|bytes| u64::try_from(bytes).ok())
        .filter(|bytes| *bytes > 0)
        .unwrap_or(DEFAULT_PAGE_SIZE_BYTES)
}

/// Both the `some` and the `full` line are required: an incomplete file counts as no PSI.
pub(crate) fn parse_pressure(content: &str) -> Option<MemoryPressure> {
    let averages_of = |kind: &str| {
        content
            .lines()
            .find_map(|line| line.strip_prefix(kind)?.strip_prefix(' '))
            .and_then(parse_averages)
    };
    Some(MemoryPressure {
        some: averages_of("some")?,
        full: averages_of("full")?,
    })
}

fn parse_averages(fields: &str) -> Option<PressureAverages> {
    let field = |name: &str| {
        fields
            .split_whitespace()
            .find_map(|pair| pair.strip_prefix(name)?.strip_prefix('='))
            .and_then(|value| value.parse::<f64>().ok())
            .filter(|value| value.is_finite())
    };
    Some(PressureAverages {
        avg10: field("avg10")?,
        avg60: field("avg60")?,
        avg300: field("avg300")?,
    })
}

/// The three counters are required: a partial read could not give a consistent delta.
pub(crate) fn parse_vm_counters(content: &str) -> Option<VmCounters> {
    let counter = |name: &str| {
        content.lines().find_map(|line| {
            let (key, value) = line.split_once(' ')?;
            (key == name).then(|| value.trim().parse::<u64>().ok())?
        })
    };
    Some(VmCounters {
        swap_in: counter("pswpin")?,
        swap_out: counter("pswpout")?,
        major_faults: counter("pgmajfault")?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const PRESSURE: &str = "some avg10=18.40 avg60=9.20 avg300=4.00 total=235098311\n\
                            full avg10=6.10 avg60=3.00 avg300=1.10 total=214460586\n";

    const VMSTAT: &str = "nr_free_pages 524288\npgmajfault 32181443\npswpin 47073642\n\
                          pswpout 74162981\npgmajfault_extra 1\nthp_swpout 7\n";

    #[test]
    fn pressure_reads_some_and_full_with_all_three_averages() {
        let pressure = parse_pressure(PRESSURE).unwrap();

        assert_eq!(
            pressure.some,
            PressureAverages {
                avg10: 18.4,
                avg60: 9.2,
                avg300: 4.0
            }
        );
        assert_eq!(
            pressure.full,
            PressureAverages {
                avg10: 6.1,
                avg60: 3.0,
                avg300: 1.1
            }
        );
    }

    #[rstest::rstest]
    #[case::empty("")]
    #[case::only_some("some avg10=1.00 avg60=1.00 avg300=1.00 total=1\n")]
    #[case::missing_average(
        "some avg10=1.00 avg60=1.00 total=1\nfull avg10=0.00 avg60=0.00 avg300=0.00 total=0\n"
    )]
    #[case::not_a_number(
        "some avg10=abc avg60=1.00 avg300=1.00 total=1\nfull avg10=0.00 avg60=0.00 avg300=0.00 total=0\n"
    )]
    #[case::non_finite(
        "some avg10=NaN avg60=1.00 avg300=1.00 total=1\nfull avg10=0.00 avg60=0.00 avg300=0.00 total=0\n"
    )]
    #[case::garbage("not pressure at all")]
    fn pressure_is_none_when_the_file_is_incomplete_or_malformed(#[case] content: &str) {
        assert_eq!(parse_pressure(content), None);
    }

    #[test]
    fn vm_counters_match_the_exact_counter_names() {
        assert_eq!(
            parse_vm_counters(VMSTAT),
            Some(VmCounters {
                swap_in: 47_073_642,
                swap_out: 74_162_981,
                major_faults: 32_181_443,
            })
        );
    }

    #[rstest::rstest]
    #[case::empty("")]
    #[case::missing_swap_out("pswpin 1\npgmajfault 2\n")]
    #[case::not_a_number("pswpin x\npswpout 1\npgmajfault 2\n")]
    fn vm_counters_are_none_unless_all_three_are_present(#[case] content: &str) {
        assert_eq!(parse_vm_counters(content), None);
    }

    #[test]
    fn page_size_is_a_power_of_two() {
        assert!(page_size().is_power_of_two());
    }

    #[test]
    fn reading_the_running_system_finds_the_vmstat_counters() {
        let stats = read();

        assert!(stats.counters.is_some());
        assert!(stats.page_size.is_power_of_two());
    }
}
