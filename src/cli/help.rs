use crate::app::FULL_PERCENT;
use crate::app::advice::{
    DISK_ONLY_SWAPPINESS, HIGH_SWAPPINESS, IN_MEMORY_SWAPPINESS, LOW_AVAILABLE_PERCENT,
    LOW_SWAPPINESS, ZRAM_ONLY_SWAPPINESS, ZRAM_PAGE_CLUSTER, ZRAM_RAM_DIVISOR,
};
use crate::app::memory_health::{AVERAGE_WINDOW, READ_BACK_WINDOW};
use crate::app::verdict::{
    EXHAUSTION_MINUTES, PSI_FULL_HIGH_PERCENT, PSI_SOME_HIGH_PERCENT, PSI_SOME_WATCH_PERCENT,
    SWAP_IN_WATCH_PAGES_PER_SEC,
};
use crate::app::{RuleId, SwapSetup};
use crate::report::{
    DEFAULT_TOP, DURATION_RANGE, INTERVAL_RANGE, SCHEMA_VERSION, TOP_RANGE, WARM_UP,
};

/// The text of `swaptop --help` and `swaptop report --help`. The verdict thresholds come from
/// the constants the verdict uses, so the help cannot drift from the code.
pub fn help() -> String {
    let average_seconds = AVERAGE_WINDOW.as_secs();
    let read_back_seconds = READ_BACK_WINDOW.as_secs();
    let warm_up_seconds = WARM_UP.as_secs();
    let (interval_min, interval_max) = (INTERVAL_RANGE.start(), INTERVAL_RANGE.end());
    let (duration_min, duration_max) = (DURATION_RANGE.start(), DURATION_RANGE.end());
    let (top_min, top_max) = (TOP_RANGE.start(), TOP_RANGE.end());
    let setups = [
        SwapSetup::NoSwap,
        SwapSetup::DiskOnly,
        SwapSetup::ZswapDisk,
        SwapSetup::ZramOnly,
        SwapSetup::ZramDisk,
        SwapSetup::ZramZswap,
    ]
    .map(SwapSetup::id)
    .join(" | ");
    let zram_full = RuleId::ZramFullOverDisk.id();
    let zram_zswap = RuleId::ZramWithZswap.id();
    let no_zswap = RuleId::DiskWithoutZswap.id();
    let no_swap = RuleId::NoSwapUnderPressure.id();
    let low_swappiness = RuleId::LowSwappinessInMemorySwap.id();
    let page_cluster = RuleId::PageClusterWithZram.id();
    let high_swappiness = RuleId::HighSwappinessDiskOnly.id();
    format!(
        "\
swaptop: interactive swap and memory monitor for Linux

Usage: swaptop [OPTIONS]
       swaptop report [--interval SECONDS] [--duration SECONDS] [--top COUNT]

Without a command, swaptop opens a terminal UI with RAM and swap usage,
per-process swap and the swap devices. It needs a terminal. Reading needs no
privileges. Activating, deactivating or creating swap needs root, so run it
with sudo for those.

Options:
  -h, --help     Print this help and exit
  -V, --version  Print the version and exit

FOR AI AGENTS AND SCRIPTS: swaptop report

  `swaptop report` collects the same data as the UI without a terminal and
  prints it as JSON Lines on stdout: one JSON object per line, flushed as soon
  as it is written. It is read-only: it never changes swap, processes, fstab or
  kernel settings, and needs no root (as root it reads the same things). It
  always exits on its own.

  Options:
    --interval SECONDS  Seconds between samples, {interval_min} to {interval_max} (default 1)
    --duration SECONDS  Seconds of sampling, {duration_min} to {duration_max}, at least --interval:
                        duration/interval samples. The run lasts longer
                        (see Timing). Without it, a single sample.
    --top COUNT         Processes listed per sample, biggest swap first,
                        {top_min} to {top_max} (default {DEFAULT_TOP})
  Options also accept the --option=value form.

  Timing: data is collected every second whatever --interval is, so rates and
  the summary peaks see every second. The first sample comes about
  {warm_up_seconds}s after the start, once the collections span enough time for rates
  and the verdict; then one every --interval seconds, duration/interval samples
  in all (rounded down, at least 1). A run takes about {warm_up_seconds}s plus
  (samples - 1) x --interval: --interval 5 --duration 60 ends after ~60s.
  A failed collection gives no sample and its slot is skipped, not caught up:
  the run still prints every planned sample, so failures make it longer.

  Examples:
    swaptop report                                  one sample, after ~{warm_up_seconds}s
    swaptop report --interval 5 --duration 60       12 samples over a minute
    swaptop report --duration 30 --top 3 | tail -1  only the summary
    swaptop report | jq '.verdict? // empty'        the current verdict

  Output, in this order. Every line has a \"type\" field:
    meta     first line, after the first collection: schema_version ({SCHEMA_VERSION}),
             swaptop_version, started_at (RFC 3339, UTC, null if the clock is
             off), kernel_release, is_root, interval_seconds, duration_seconds
             (null for a single sample), samples_planned, top, tuning (read once
             at the start), swap_setup (see below, null if nothing was
             collected).
    sample   one per interval: index (from 0), elapsed_seconds, memory,
             verdict, pressure, swap_activity, biggest_swap_out, devices,
             zswap, processes.
    error    a recoverable failure, of a collection or of reading the tuning:
             elapsed_seconds, message. The run goes on; a failed collection
             gives no sample, the next one that succeeds does.
    summary  last line: samples, collections, elapsed_seconds, interrupted,
             ram and swap (min, max and average used bytes, max used
             percent), worst_verdict (with when it was first seen),
             max_pressure, max_swap_in_pages_per_sec,
             max_swap_out_pages_per_sec, top_swap_growth (processes whose swap
             grew the most over the run), zswap (max_pool_bytes,
             max_pool_used_percent, written_back_pages over the run), advice
             (see below).

  Units are in the field names: *_bytes are bytes, *_pages are memory pages
  (pages_read_back too), *_percent are 0 to 100, *_per_sec are per second,
  *_seconds and *_minutes are time. A value the system does not give is null;
  fields never disappear. New fields may appear without a
  schema_version bump; a field that changes meaning bumps it.

  sample fields:
    memory.ram, memory.swap         total_bytes, used_bytes, used_percent
    memory.ram_available_bytes      RAM applications can get without swapping
                                    (MemAvailable)
    verdict.level                   ok | watch | high
    verdict.kind                    why, see below
    verdict.minutes_until_swap_full only for kind exhausting
    pressure                        PSI from /proc/pressure/memory: some_* is
                                    the share of time at least one task waited
                                    for memory, full_* the share all tasks did,
                                    averaged over 10, 60 and 300 seconds
    swap_activity.last_interval     swap_in/swap_out in pages and bytes per
                                    second, major_faults_per_sec, over the last
                                    second (/proc/vmstat)
    swap_activity.average_{average_seconds}s     the same over at least the last {average_seconds}
                                    seconds (longer after a collection gap),
                                    or over the seconds seen so far
    swap_activity.pages_read_back   pages swapped back in over the last
                                    read_back_window_seconds (up to {read_back_seconds})
    biggest_swap_out                the process whose swap grows fastest, only
                                    while the verdict is watch or high
    devices[]                       path, kind (partition | file | zram),
                                    active, priority, total_bytes, used_bytes,
                                    used_percent, boot, compressed
    devices[].boot.status           configured | lost (active, but nothing
                                    brings it back after a reboot) | untraced
                                    (an active zram swaptop cannot trace) |
                                    not_listed (inactive) | unknown
    devices[].boot.origin           fstab | zram_generator | systemd_unit
    devices[].compressed            zram only: algorithm, original_bytes,
                                    ram_used_bytes, disksize_bytes,
                                    incompressible_bytes, ratio
    zswap                           enabled, compressor, max_pool_percent,
                                    pool_bytes, stored_bytes, shrinker_enabled,
                                    accept_threshold_percent, pool_limit_bytes,
                                    pool_used_percent, ratio, saved_bytes,
                                    activity, debugfs
    zswap.activity                  last_interval and average_10s, each with
                                    store_pages_per_sec, load_pages_per_sec and
                                    writeback_pages_per_sec (null before kernel
                                    6.8). average_10s covers the newest interval
                                    of at least {average_seconds}s (longer after a gap), or
                                    the seconds seen so far. These count the
                                    pool, swap_activity the swap devices only
    zswap.debugfs                   root only, null otherwise: pool_limit_hit,
                                    written_back_pages, reject_compress_poor,
                                    reject_alloc_fail, reject_reclaim_fail,
                                    stored_incompressible_pages
    processes[]                     pid, name, user, swap_bytes, rss_bytes,
                                    swap_growth_bytes_per_sec, cpu_percent,
                                    oom_score, exe_path (user is null when
                                    the uid has no name)

  meta.tuning[]: name (vm.swappiness, zswap.enabled...), current, default,
  persisted_value and persisted_in (the sysctl.d file or kernel cmdline the
  next boot applies), read_only (zswap settings), range.

  Swap setup, over the active devices and zswap (meta.swap_setup):
    {setups}

  summary.advice[]: every rule that applied in any collection, with its latest
  id, setup, evidence, prescription, cost and source. Nothing is applied.
    {zram_full}
        a zram at least {FULL_PERCENT}% full over a disk that holds pages, swap-in
        averages >= {SWAP_IN_WATCH_PAGES_PER_SEC} pages/s: zswap, or zram = RAM / {ZRAM_RAM_DIVISOR}
    {zram_zswap}
        zram and zswap both on: keep only one
    {no_zswap}
        swap on disk only, zswap off: turn it on
    {no_swap}
        no swap, and PSI at the high levels below or
        less than {LOW_AVAILABLE_PERCENT}% of RAM available: create a swap file
    {low_swappiness}
        zram or zswap, vm.swappiness < {LOW_SWAPPINESS}: {ZRAM_ONLY_SWAPPINESS} with zram only, else {IN_MEMORY_SWAPPINESS}
        (not while a full zram spills to another device)
    {page_cluster}
        zram and vm.page-cluster > {ZRAM_PAGE_CLUSTER}: {ZRAM_PAGE_CLUSTER}
    {high_swappiness}
        swap on disk only, vm.swappiness > {HIGH_SWAPPINESS}: {DISK_ONLY_SWAPPINESS}

  Verdict, the worst matching rule wins:
    high  exhausting       swap fills in under {EXHAUSTION_MINUTES} minutes at the {average_seconds}s average
                           swap-out rate
    high  memory_short     PSI full avg10 >= {PSI_FULL_HIGH_PERCENT}% or some avg10 >= {PSI_SOME_HIGH_PERCENT}%
    watch swap_active      swap in use and swap-in averages >= {SWAP_IN_WATCH_PAGES_PER_SEC} pages/s
                           over {average_seconds}s, or PSI some avg10 >= {PSI_SOME_WATCH_PERCENT}%
    watch memory_stalling  the same without swap in use
    ok    idle_swap        swap holds pages, but they are not being read back
    ok    no_swap_in_use   nothing is swapped out
    ok    measuring        no rate yet
    ok    activity_unavailable  the kernel does not report swap counters

  Exit status: 0 when the run completes, is interrupted by SIGINT, SIGTERM or
  SIGHUP (the summary is still printed, with interrupted true) or stdout is
  closed; 1 when collection cannot go on; 2 for an invalid option."
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn help_lists_every_option_and_the_root_requirement() {
        let text = help();
        for expected in [
            "Usage: swaptop",
            "--help",
            "--version",
            "root",
            "swaptop report",
            "--interval SECONDS",
            "--duration SECONDS",
            "--top COUNT",
        ] {
            assert!(text.contains(expected), "help is missing {expected:?}");
        }
    }

    #[test]
    fn help_prints_the_verdict_thresholds_the_code_uses() {
        let text = help();
        for expected in [
            "under 10 minutes",
            "PSI full avg10 >= 5% or some avg10 >= 20%",
            ">= 10 pages/s",
            "PSI some avg10 >= 5%",
        ] {
            assert!(text.contains(expected), "help is missing {expected:?}");
        }
    }

    #[test]
    fn help_names_every_line_type_and_verdict_kind() {
        let text = help();
        for expected in [
            "meta ",
            "sample ",
            "error ",
            "summary ",
            "exhausting",
            "memory_short",
            "swap_active",
            "memory_stalling",
            "idle_swap",
            "no_swap_in_use",
            "measuring",
            "activity_unavailable",
        ] {
            assert!(text.contains(expected), "help is missing {expected:?}");
        }
    }

    #[test]
    fn help_lists_the_swap_setups_the_advice_rules_and_their_thresholds() {
        let text = help();
        for expected in [
            "swap_setup",
            "no_swap | disk_only | zswap_disk | zram_only | zram_disk | zram_zswap",
            "zram_full_over_disk",
            "zram at least 95% full",
            "zram_with_zswap",
            "disk_without_zswap",
            "no_swap_under_pressure",
            "less than 10% of RAM available",
            "low_swappiness_in_memory_swap",
            "vm.swappiness < 60: 180 with zram only, else 100",
            "page_cluster_with_zram",
            "vm.page-cluster > 0: 0",
            "high_swappiness_disk_only",
            "vm.swappiness > 100: 60",
        ] {
            assert!(text.contains(expected), "help is missing {expected:?}");
        }
    }

    #[test]
    fn help_shows_the_option_limits() {
        let text = help();
        for expected in ["1 to 60 (default 1)", "5 to 3600", "0 to 100 (default 10)"] {
            assert!(text.contains(expected), "help is missing {expected:?}");
        }
    }

    #[test]
    fn help_fits_an_80_column_terminal() {
        for line in help().lines() {
            assert!(line.chars().count() <= 80, "line too long: {line:?}");
        }
    }
}
