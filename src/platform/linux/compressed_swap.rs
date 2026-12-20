//! zram figures from `/sys/block/zramN` and zswap figures from `/sys/module/zswap` and
//! `/proc/meminfo`. Readable without root. A missing or unparsable file is `None`, never an
//! error, so a collection cannot fail on it.

use std::path::Path;

use crate::platform::{CompressedSwap, ZswapStatus};

pub(super) const SYS_BLOCK: &str = "/sys/block";
pub(super) const ZSWAP_PARAMETERS: &str = "/sys/module/zswap/parameters";
pub(super) const MEMINFO: &str = "/proc/meminfo";

/// The first three `mm_stat` fields plus `huge_pages`, which older kernels do not have.
#[derive(Debug, PartialEq, Eq)]
struct MmStat {
    original: u64,
    ram_used: u64,
    huge_pages: Option<u64>,
}

pub(super) fn read_zram(
    sys_block: &Path,
    device_name: &str,
    page_size: u64,
) -> Option<CompressedSwap> {
    let directory = sys_block.join(device_name);
    let mm_stat = parse_mm_stat(&read_text(&directory.join("mm_stat"))?)?;
    Some(CompressedSwap {
        original: mm_stat.original,
        ram_used: mm_stat.ram_used,
        disksize: read_text(&directory.join("disksize")).and_then(|text| text.trim().parse().ok()),
        algorithm: read_text(&directory.join("comp_algorithm"))
            .and_then(|text| parse_comp_algorithm(&text)),
        incompressible: mm_stat
            .huge_pages
            .and_then(|pages| pages.checked_mul(page_size)),
    })
}

pub(super) fn read_zswap(parameters: &Path, meminfo: &Path) -> Option<ZswapStatus> {
    let enabled = read_text(&parameters.join("enabled"))?;
    parse_zswap(
        &enabled,
        read_text(&parameters.join("compressor")).as_deref(),
        read_text(&parameters.join("max_pool_percent")).as_deref(),
        &read_text(meminfo).unwrap_or_default(),
    )
}

fn read_text(path: &Path) -> Option<String> {
    std::fs::read_to_string(path).ok()
}

fn parse_mm_stat(content: &str) -> Option<MmStat> {
    let mut fields = content
        .split_whitespace()
        .map(|field| field.parse::<u64>().ok());
    let original = fields.next()??;
    let _compressed = fields.next()??;
    let ram_used = fields.next()??;
    let huge_pages = fields.nth(4).flatten();
    Some(MmStat {
        original,
        ram_used,
        huge_pages,
    })
}

/// `lzo lzo-rle [zstd] lz4` names the active algorithm in brackets.
fn parse_comp_algorithm(content: &str) -> Option<String> {
    let start = content.find('[')? + 1;
    let length = content[start..].find(']')?;
    let name = content[start..start + length].trim();
    (!name.is_empty()).then(|| name.to_string())
}

fn parse_zswap(
    enabled: &str,
    compressor: Option<&str>,
    max_pool_percent: Option<&str>,
    meminfo: &str,
) -> Option<ZswapStatus> {
    let enabled = match enabled.trim() {
        "Y" | "y" | "1" => true,
        "N" | "n" | "0" => false,
        _ => return None,
    };
    Some(ZswapStatus {
        enabled,
        compressor: compressor
            .map(str::trim)
            .filter(|name| !name.is_empty())
            .map(str::to_string),
        max_pool_percent: max_pool_percent.and_then(|text| text.trim().parse().ok()),
        pool: meminfo_bytes(meminfo, "Zswap"),
        stored: meminfo_bytes(meminfo, "Zswapped"),
    })
}

/// `Zswap:  412 kB` as bytes.
fn meminfo_bytes(meminfo: &str, key: &str) -> Option<u64> {
    let line = meminfo
        .lines()
        .find_map(|line| line.strip_prefix(key)?.strip_prefix(':'))?;
    let kilobytes: u64 = line.split_whitespace().next()?.parse().ok()?;
    kilobytes.checked_mul(1024)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::TempDir;
    use rstest::rstest;

    const MM_STAT: &str = "6060560384 1577528936 1617707008        0 1750462464    19383  1065738    40406   362136\n";
    const COMP_ALGORITHM: &str = "lzo-rle lzo lz4 lz4hc [zstd] deflate 842 \n";
    const MEMINFO_TEXT: &str = "MemTotal:       16000000 kB\nZswap:            412 kB\nZswapped:        1300 kB\nSwapCached:        0 kB\n";

    #[test]
    fn mm_stat_gives_the_stored_size_the_ram_cost_and_the_huge_pages() {
        assert_eq!(
            parse_mm_stat(MM_STAT),
            Some(MmStat {
                original: 6_060_560_384,
                ram_used: 1_617_707_008,
                huge_pages: Some(40_406),
            })
        );
    }

    #[test]
    fn mm_stat_without_the_huge_pages_field_still_parses() {
        let older_kernel = "100 50 60 0 70 1 0\n";

        assert_eq!(
            parse_mm_stat(older_kernel),
            Some(MmStat {
                original: 100,
                ram_used: 60,
                huge_pages: None,
            })
        );
    }

    #[rstest]
    #[case::empty("")]
    #[case::too_short("1 2")]
    #[case::not_a_number("1 2 three 4")]
    fn mm_stat_that_cannot_be_read_gives_nothing(#[case] content: &str) {
        assert_eq!(parse_mm_stat(content), None);
    }

    #[rstest]
    #[case::middle(COMP_ALGORITHM, Some("zstd"))]
    #[case::only("[lzo]", Some("lzo"))]
    #[case::none_selected("lzo lz4", None)]
    #[case::empty("", None)]
    fn the_bracketed_algorithm_is_the_active_one(
        #[case] content: &str,
        #[case] expected: Option<&str>,
    ) {
        assert_eq!(parse_comp_algorithm(content).as_deref(), expected);
    }

    #[test]
    fn zswap_settings_and_pool_come_from_parameters_and_meminfo() {
        assert_eq!(
            parse_zswap("Y\n", Some("lz4\n"), Some("20\n"), MEMINFO_TEXT),
            Some(ZswapStatus {
                enabled: true,
                compressor: Some("lz4".into()),
                max_pool_percent: Some(20),
                pool: Some(412 * 1024),
                stored: Some(1300 * 1024),
            })
        );
    }

    #[test]
    fn zswap_without_meminfo_fields_or_other_parameters_keeps_the_enabled_flag() {
        assert_eq!(
            parse_zswap("N", None, None, "MemTotal: 1 kB\n"),
            Some(ZswapStatus {
                enabled: false,
                compressor: None,
                max_pool_percent: None,
                pool: None,
                stored: None,
            })
        );
    }

    #[test]
    fn a_zswap_enabled_flag_nobody_knows_gives_nothing() {
        assert_eq!(parse_zswap("maybe", None, None, MEMINFO_TEXT), None);
    }

    #[test]
    fn the_zswapped_line_is_not_taken_for_the_zswap_line() {
        let only_zswapped = "Zswapped:        1300 kB\n";

        assert_eq!(meminfo_bytes(only_zswapped, "Zswap"), None);
        assert_eq!(meminfo_bytes(only_zswapped, "Zswapped"), Some(1300 * 1024));
    }

    fn write(directory: &Path, name: &str, content: &str) {
        std::fs::write(directory.join(name), content).unwrap();
    }

    #[test]
    fn a_zram_directory_gives_every_figure() {
        let sys_block = TempDir::new();
        let zram = sys_block.join("zram0");
        std::fs::create_dir(&zram).unwrap();
        write(&zram, "mm_stat", MM_STAT);
        write(&zram, "comp_algorithm", COMP_ALGORITHM);
        write(&zram, "disksize", "6442450944\n");

        let compressed = read_zram(sys_block.path(), "zram0", 4096).unwrap();

        assert_eq!(
            compressed,
            CompressedSwap {
                original: 6_060_560_384,
                ram_used: 1_617_707_008,
                disksize: Some(6_442_450_944),
                algorithm: Some("zstd".into()),
                incompressible: Some(40_406 * 4096),
            }
        );
    }

    #[test]
    fn a_zram_directory_with_only_mm_stat_leaves_the_rest_empty() {
        let sys_block = TempDir::new();
        let zram = sys_block.join("zram1");
        std::fs::create_dir(&zram).unwrap();
        write(&zram, "mm_stat", "100 50 60 0 70 1 0\n");

        let compressed = read_zram(sys_block.path(), "zram1", 4096).unwrap();

        assert_eq!(compressed.disksize, None);
        assert_eq!(compressed.algorithm, None);
        assert_eq!(compressed.incompressible, None);
    }

    #[test]
    fn a_missing_zram_directory_gives_nothing() {
        let sys_block = TempDir::new();

        assert_eq!(read_zram(sys_block.path(), "zram9", 4096), None);
    }

    #[test]
    fn a_missing_zswap_module_gives_nothing() {
        let parameters = TempDir::new();
        let meminfo = parameters.join("meminfo");

        assert_eq!(read_zswap(&parameters.join("absent"), &meminfo), None);
    }

    #[test]
    fn the_zswap_module_is_read_from_its_parameter_files_and_meminfo() {
        let directory = TempDir::new();
        write(directory.path(), "enabled", "Y\n");
        write(directory.path(), "compressor", "zstd\n");
        write(directory.path(), "max_pool_percent", "25\n");
        write(directory.path(), "meminfo", MEMINFO_TEXT);

        let status = read_zswap(directory.path(), &directory.join("meminfo")).unwrap();

        assert_eq!(status.compressor.as_deref(), Some("zstd"));
        assert_eq!(status.max_pool_percent, Some(25));
        assert_eq!(status.pool, Some(412 * 1024));
    }
}
